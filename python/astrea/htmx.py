"""HTMX helpers, independent of the web framework.

- :class:`HtmxDetails` reads the ``HX-*`` request headers;
- response header builders: :func:`trigger`, :func:`redirect`, :func:`location`,
  :func:`push_url`, :func:`replace_url`, :func:`refresh`, :func:`retarget`,
  :func:`reswap`, :func:`reselect` — each returns a ``dict`` of headers, combine
  them with ``|``;
- :func:`oob` marks a rendered component as an out-of-band swap, so the
  component itself does not need an ``oob`` parameter.
"""

from __future__ import annotations

import json
import re
from collections.abc import Mapping
from dataclasses import dataclass
from urllib.parse import unquote

from astrea._core import render_str

__all__ = [
    "VARY",
    "HtmxDetails",
    "location",
    "oob",
    "push_url",
    "redirect",
    "refresh",
    "replace_url",
    "reselect",
    "reswap",
    "retarget",
    "trigger",
]

#: `Vary` value for URLs that return either a page or a fragment.
VARY = "HX-Request, HX-Boosted, HX-History-Restore-Request"


@dataclass(frozen=True, slots=True)
class HtmxDetails:
    """The ``HX-*`` headers of a request (header lookup is case-insensitive)."""

    request: bool = False
    boosted: bool = False
    history_restore: bool = False
    target: str | None = None
    trigger: str | None = None
    trigger_name: str | None = None
    current_url: str | None = None
    prompt: str | None = None

    @classmethod
    def from_headers(cls, headers: Mapping[str, str]) -> HtmxDetails:
        get = headers.get
        if hasattr(headers, "items") and not _case_insensitive(headers):
            lowered = {k.lower(): v for k, v in headers.items()}
            get = lowered.get
        prompt = get("hx-prompt")
        if prompt is not None and get("hx-prompt-uri-autoencoded") == "true":
            prompt = unquote(prompt)
        return cls(
            request=get("hx-request") == "true",
            boosted=get("hx-boosted") == "true",
            history_restore=get("hx-history-restore-request") == "true",
            target=get("hx-target"),
            trigger=get("hx-trigger"),
            trigger_name=get("hx-trigger-name"),
            current_url=get("hx-current-url"),
            prompt=prompt,
        )

    @property
    def partial(self) -> bool:
        """An HTMX request for a fragment: not boosted navigation and not a
        history restore (those need the full page)."""
        return self.request and not self.boosted and not self.history_restore

    def __bool__(self) -> bool:
        return self.request


def _case_insensitive(headers: Mapping) -> bool:
    # Starlette `Headers` are case-insensitive already
    return type(headers).__name__ in {"Headers", "MutableHeaders"}


def _event_value(events: str | list[str] | Mapping[str, object]) -> str:
    if isinstance(events, str):
        return events
    if isinstance(events, Mapping):
        return json.dumps(events, ensure_ascii=False, separators=(",", ":"))
    return ", ".join(events)


def trigger(events: str | list[str] | Mapping[str, object], *, after: str | None = None) -> dict[str, str]:
    """``HX-Trigger`` (``after="swap"`` / ``"settle"``: the -After-* variants).

    A mapping sends event details as JSON: ``trigger({"cart:updated": {"qty": 3}})``.
    """
    name = {None: "HX-Trigger", "swap": "HX-Trigger-After-Swap", "settle": "HX-Trigger-After-Settle"}[after]
    return {name: _event_value(events)}


def redirect(url: str) -> dict[str, str]:
    """Client-side redirect with a full page load."""
    return {"HX-Redirect": url}


def location(url: str, **options: object) -> dict[str, str]:
    """AJAX navigation (``HX-Location``); options: ``target``, ``swap``, ``select``, ..."""
    return {"HX-Location": json.dumps({"path": url, **options}) if options else url}


def push_url(url: str | bool) -> dict[str, str]:
    return {"HX-Push-Url": url if isinstance(url, str) else ("true" if url else "false")}


def replace_url(url: str | bool) -> dict[str, str]:
    return {"HX-Replace-Url": url if isinstance(url, str) else ("true" if url else "false")}


def refresh() -> dict[str, str]:
    return {"HX-Refresh": "true"}


def retarget(selector: str) -> dict[str, str]:
    return {"HX-Retarget": selector}


def reswap(style: str) -> dict[str, str]:
    return {"HX-Reswap": style}


def reselect(selector: str) -> dict[str, str]:
    return {"HX-Reselect": selector}


_FIRST_TAG = re.compile(r"<([A-Za-z][A-Za-z0-9:._-]*)")


class oob:
    """Renders `part` with ``hx-swap-oob`` added to its root element.

    ``render(BuyButton(product=p), oob(CartBadge(cart=cart)))`` — the badge
    (its root element must carry an ``id``) is swapped out of band.
    `swap` is the attribute value: ``"true"``, ``"outerHTML"``,
    ``"beforeend:#toasts"``, ...
    """

    __slots__ = ("part", "swap")

    def __init__(self, part: object, swap: str = "true") -> None:
        self.part = part
        self.swap = swap

    def __html__(self) -> str:
        html = render_str(self.part)
        m = _FIRST_TAG.search(html)
        if m is None:
            raise ValueError("oob(): the rendered part has no root element")
        value = self.swap.replace("&", "&amp;").replace('"', "&quot;")
        return f'{html[: m.end()]} hx-swap-oob="{value}"{html[m.end():]}'

    def __repr__(self) -> str:
        return f"oob({self.part!r}, swap={self.swap!r})"
