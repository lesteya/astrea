"""Testing helpers.

::

    from astrea.testing import render_html, HtmxClient

    def test_buy_button(product):
        dom = render_html(BuyButton(product=product))
        button = dom.select_one("button.btn")
        assert button.get("hx-post") == f"/cart/add/{product.id}"
        assert button.text == "В корзину"

    def test_add_to_cart(app):
        client = HtmxClient(app)
        r = client.post("/cart/add/1", target="buy-btn-1")
        assert "cart-badge" in r.oob                     # OOB fragments by id

- :func:`render_html` renders and parses into a :class:`Node` tree with
  :meth:`Node.select` (CSS selectors); it fails if a URL was blocked
  (``about:invalid#astrea-blocked``), which means an unsafe or broken link;
- :func:`assert_snapshot` / the ``astrea_snapshot`` fixture compare HTML with
  a stored file (``ASTREA_UPDATE_SNAPSHOTS=1`` rewrites the files); enable the
  fixture with ``pytest_plugins = ["astrea.testing"]`` in ``conftest.py``;
- :class:`HtmxClient` sends requests as htmx does and parses the response.
"""

from __future__ import annotations

import os
import re
from pathlib import Path

from astrea._core import render_str
from astrea._htmlparse import Node, parse

__all__ = ["BLOCKED_URL", "HtmxClient", "HtmxResponse", "Node", "assert_no_blocked_urls", "assert_snapshot",
           "parse", "render_html"]

BLOCKED_URL = "about:invalid#astrea-blocked"


def assert_no_blocked_urls(html: str) -> None:
    """Fails when the output contains a URL replaced by the URL check."""
    if BLOCKED_URL in html:
        lines = [line.strip() for line in html.splitlines() if BLOCKED_URL in line]
        raise AssertionError("blocked URL in the output:\n  " + "\n  ".join(lines[:10]))


def render_html(*parts: object, ctx: object = None, allow_blocked_urls: bool = False) -> Node:
    """Renders `parts` and parses the HTML (the root node has tag ``#root``)."""
    html = render_str(*parts, ctx=ctx)
    if not allow_blocked_urls:
        assert_no_blocked_urls(html)
    return parse(html)


def _normalize(html: str) -> str:
    # one tag per line keeps snapshot diffs readable
    return re.sub(r">\s*<", ">\n<", html.strip()) + "\n"


def assert_snapshot(html: str, path: str | os.PathLike) -> None:
    """Compares `html` with the file at `path` (written when missing or when
    ``ASTREA_UPDATE_SNAPSHOTS=1``)."""
    path = Path(path)
    text = _normalize(html)
    if os.environ.get("ASTREA_UPDATE_SNAPSHOTS") == "1" or not path.exists():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return
    expected = path.read_text(encoding="utf-8")
    if text != expected:
        import difflib

        diff = "".join(difflib.unified_diff(expected.splitlines(True), text.splitlines(True), str(path), "rendered"))
        raise AssertionError(f"snapshot mismatch (ASTREA_UPDATE_SNAPSHOTS=1 to update):\n{diff}")


class HtmxResponse:
    """A response of :class:`HtmxClient`: the httpx response plus parsed HTML."""

    def __init__(self, response) -> None:
        self.response = response
        self.status_code = response.status_code
        self.headers = response.headers
        self.text = response.text
        self.dom = parse(response.text)

    @property
    def oob(self) -> dict[str, Node]:
        """Out-of-band elements (``hx-swap-oob``) by ``id``."""
        return {n.id or f"#{i}": n for i, n in enumerate(self.dom.select("[hx-swap-oob]"))}

    @property
    def main(self) -> list[Node]:
        """Top-level elements that are not out-of-band."""
        return [c for c in self.dom.children if isinstance(c, Node) and "hx-swap-oob" not in c.attrs]

    def select(self, selector: str) -> list[Node]:
        return self.dom.select(selector)

    def select_one(self, selector: str) -> Node | None:
        return self.dom.select_one(selector)

    def trigger(self) -> str | None:
        return self.headers.get("hx-trigger")


class HtmxClient:
    """Wraps Starlette's ``TestClient`` (an app or a client) and sends htmx
    request headers. A CSRF token from the ``csrftoken`` cookie is sent in
    ``X-CSRF-Token`` (as ``hx-headers`` on the page would do)."""

    def __init__(self, app_or_client, *, csrf_cookie: str = "csrftoken", csrf_header: str = "X-CSRF-Token") -> None:
        if hasattr(app_or_client, "request") and hasattr(app_or_client, "cookies"):
            self.client = app_or_client
        else:
            from starlette.testclient import TestClient

            self.client = TestClient(app_or_client)
        self.csrf_cookie = csrf_cookie
        self.csrf_header = csrf_header

    def request(self, method: str, url: str, *, target: str | None = None, trigger: str | None = None,
                boosted: bool = False, current_url: str | None = None, headers: dict | None = None, **kw) -> HtmxResponse:
        h = {"HX-Request": "true"}
        if target:
            h["HX-Target"] = target
        if trigger:
            h["HX-Trigger"] = trigger
        if boosted:
            h["HX-Boosted"] = "true"
        if current_url:
            h["HX-Current-URL"] = current_url
        token = self.client.cookies.get(self.csrf_cookie)
        if token and method.upper() not in ("GET", "HEAD", "OPTIONS"):
            h[self.csrf_header] = token
        h.update(headers or {})
        return HtmxResponse(self.client.request(method, url, headers=h, **kw))

    def get(self, url: str, **kw) -> HtmxResponse:
        return self.request("GET", url, **kw)

    def post(self, url: str, **kw) -> HtmxResponse:
        return self.request("POST", url, **kw)

    def put(self, url: str, **kw) -> HtmxResponse:
        return self.request("PUT", url, **kw)

    def patch(self, url: str, **kw) -> HtmxResponse:
        return self.request("PATCH", url, **kw)

    def delete(self, url: str, **kw) -> HtmxResponse:
        return self.request("DELETE", url, **kw)


try:  # the pytest plugin part: `pytest_plugins = ["astrea.testing"]`
    import pytest
except ImportError:  # pragma: no cover
    pytest = None

if pytest is not None:

    @pytest.fixture
    def astrea_snapshot(request):
        """``astrea_snapshot(html, name=None)``: snapshot in ``__snapshots__/<test module>/``."""
        base = Path(request.node.fspath).parent / "__snapshots__" / Path(request.node.fspath).stem
        counter = iter(range(1000))

        def check(html: str, name: str | None = None) -> None:
            stem = name or f"{request.node.name}-{next(counter)}"
            assert_snapshot(html, base / f"{re.sub(r'[^\w.-]+', '_', stem)}.html")

        return check
