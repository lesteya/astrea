"""Starlette / FastAPI adapter.

::

    from astrea.starlette import Astrea, CSPMiddleware, CSRFMiddleware

    templates = Astrea(ctx_factory=make_ctx)      # ctx for every render
    app = FastAPI(middleware=[Middleware(CSRFMiddleware), Middleware(CSPMiddleware)],
                  exception_handlers=templates.exception_handlers(not_found=not_found_page))

    @app.get("/products")
    def products(request: Request):
        listing = ProductList(...)
        if templates.htmx(request).partial:
            return templates.render(request, listing)
        return templates.render(request, CatalogPage(listing=listing))

:meth:`Astrea.render` passes the request context to every component (also
for HTMX fragments), adds ``Vary`` for HTMX, the collected cache tags, an
``ETag`` with ``304 Not Modified`` support, and wraps the render in
:func:`astrea.telemetry.render_span`.
"""

from __future__ import annotations

import functools
from collections.abc import Callable, Mapping, Sequence
from typing import Any

import anyio
from starlette.datastructures import MutableHeaders
from starlette.requests import Request
from starlette.responses import HTMLResponse, PlainTextResponse, Response
from starlette.staticfiles import StaticFiles as _StaticFiles

from astrea._core import render_bytes
from astrea.htmx import HtmxDetails
from astrea.urls import Query
from astrea.web import RequestCtx, csp_header, csrf_matches, new_csp_nonce, new_csrf_token, render_response

__all__ = [
    "Astrea",
    "CSPMiddleware",
    "CSRFMiddleware",
    "EarlyHintsMiddleware",
    "StaticFiles",
    "csp_nonce",
    "csrf_token",
    "htmx",
    "query",
    "render",
]

_MISSING: Any = object()


def render(*parts: object, ctx: object = None, status_code: int = 200, headers: Mapping[str, str] | None = None) -> HTMLResponse:
    """An ``HTMLResponse`` with the rendered parts (no request needed)."""
    return HTMLResponse(render_bytes(*parts, ctx=ctx), status_code=status_code, headers=dict(headers or {}))


def htmx(request: Request) -> HtmxDetails:
    return HtmxDetails.from_headers(request.headers)


def query(request: Request) -> Query:
    return Query(request.query_params.multi_items())


def csrf_token(request: Request) -> str | None:
    """The CSRF token set by :class:`CSRFMiddleware`."""
    return request.scope.get("state", {}).get("csrf_token")


def csp_nonce(request: Request) -> str | None:
    """The nonce set by :class:`CSPMiddleware`."""
    return request.scope.get("state", {}).get("csp_nonce")


class Astrea:
    """Renders components into responses with a per-request context.

    `ctx_factory(request)` builds the render context; by default it is a
    :class:`astrea.web.RequestCtx` with the CSRF token, CSP nonce, HTMX
    details, path, query and ``url_for``.
    """

    def __init__(
        self,
        ctx_factory: Callable[[Request], object] | None = None,
        *,
        etag: bool = True,
        vary_htmx: bool = True,
        cache_tag_header: str | None = "Cache-Tag",
        cache_tag_separator: str = ",",
    ) -> None:
        self.ctx_factory = ctx_factory
        self.etag = etag
        self.vary_htmx = vary_htmx
        self.cache_tag_header = cache_tag_header
        self.cache_tag_separator = cache_tag_separator

    @staticmethod
    def default_ctx(request: Request, cls: type[RequestCtx] = RequestCtx, **fields: object) -> RequestCtx:
        """The default context of `request`; `cls` is a :class:`RequestCtx`
        subclass and `fields` its extra fields."""
        return cls(
            csrf_token=csrf_token(request),
            csp_nonce=csp_nonce(request),
            htmx=htmx(request),
            path=request.url.path,
            query=query(request),
            url_for=lambda name, /, **params: str(request.url_for(name, **params)),
            **fields,
        )

    def ctx(self, request: Request) -> object:
        """The render context of `request` (built once per request)."""
        state = request.scope.setdefault("state", {})
        if "astrea_ctx" not in state:
            factory = self.ctx_factory or self.default_ctx
            state["astrea_ctx"] = factory(request)
        return state["astrea_ctx"]

    htmx = staticmethod(htmx)

    def render(
        self,
        request: Request,
        *parts: object,
        status_code: int = 200,
        headers: Mapping[str, str] | None = None,
        ctx: object = _MISSING,
    ) -> Response:
        """A response with `parts` rendered in the request context."""
        r = render_response(
            parts,
            ctx=self.ctx(request) if ctx is _MISSING else ctx,
            method=request.method,
            if_none_match=request.headers.get("if-none-match"),
            status=status_code,
            headers=headers,
            etag=self.etag,
            vary_htmx=self.vary_htmx,
            cache_tag_header=self.cache_tag_header,
            cache_tag_separator=self.cache_tag_separator,
        )
        if r.status == 304:
            return Response(status_code=304, headers=r.headers)
        return HTMLResponse(r.body, status_code=r.status, headers=r.headers)

    async def render_async(self, request: Request, *parts: object, **kwargs: Any) -> Response:
        """:meth:`render` in a worker thread, for ``async def`` endpoints: the
        event loop is not blocked (and on free-threaded Python renders run in
        parallel)."""
        self.ctx(request)  # built in the event loop thread
        return await anyio.to_thread.run_sync(functools.partial(self.render, request, *parts, **kwargs))

    def exception_handlers(
        self,
        *,
        not_found: Callable[[Request, Exception], object] | None = None,
        server_error: Callable[[Request, Exception], object] | None = None,
        htmx_event: str = "astrea:error",
    ) -> dict:
        """Starlette/FastAPI ``exception_handlers`` rendering error components.

        `not_found(request, exc)` / `server_error(request, exc)` return the
        component to render. For HTMX fragment requests the response also
        triggers `htmx_event` with ``{"status": ..}`` (htmx does not swap 4xx/5xx
        responses by default; a client listener can show a toast).
        """
        def handler(page: Callable[[Request, Exception], object], status: int):
            async def handle(request: Request, exc: Exception) -> Response:
                headers = {}
                if htmx(request).partial:
                    headers["HX-Trigger"] = f'{{"{htmx_event}": {{"status": {status}}}}}'
                return self.render(request, page(request, exc), status_code=status, headers=headers)
            return handle

        handlers: dict = {}
        if not_found is not None:
            handlers[404] = handler(not_found, 404)
        if server_error is not None:
            handlers[500] = handler(server_error, 500)
        return handlers


# ---------- static files ----------


class StaticFiles(_StaticFiles):
    """``StaticFiles`` that caches versioned URLs (``?v=...``, see
    :class:`astrea.assets.Assets`) forever: ``Cache-Control: immutable``."""

    async def get_response(self, path: str, scope) -> Response:
        response = await super().get_response(path, scope)
        if response.status_code == 200 and b"v=" in scope.get("query_string", b""):
            response.headers["cache-control"] = "public, max-age=31536000, immutable"
        return response


# ---------- middleware ----------


def _is_html(headers: MutableHeaders) -> bool:
    return headers.get("content-type", "").startswith("text/html")


class CSPMiddleware:
    """Generates a nonce per request (``csp_nonce(request)``, ``ctx.csp_nonce``)
    and sends ``Content-Security-Policy`` with HTML responses.

    `policy` maps directives to values; ``{nonce}`` is replaced
    (:data:`astrea.web.DEFAULT_CSP` by default).
    """

    def __init__(self, app, policy: Mapping[str, str] | None = None, *, report_only: bool = False) -> None:
        self.app = app
        self.policy = policy
        self.header = "content-security-policy-report-only" if report_only else "content-security-policy"

    async def __call__(self, scope, receive, send):
        if scope["type"] != "http":
            return await self.app(scope, receive, send)
        nonce = new_csp_nonce()
        scope.setdefault("state", {})["csp_nonce"] = nonce
        value = csp_header(nonce, self.policy)

        async def send_with_csp(message):
            if message["type"] == "http.response.start":
                headers = MutableHeaders(scope=message)
                if _is_html(headers) and self.header not in headers:
                    headers.append(self.header, value)
            await send(message)

        await self.app(scope, receive, send_with_csp)


class CSRFMiddleware:
    """CSRF protection for unsafe methods (POST, PUT, PATCH, DELETE).

    A random token lives in a cookie (``csrf_token(request)``,
    ``ctx.csrf_token``); a request must send it back in the `header_name`
    header (HTMX: ``hx-headers`` on ``<body>``) or the `field_name` form
    field (``<CsrfInput />`` for forms without JavaScript). Requests that
    the browser marks as cross-site (``Sec-Fetch-Site``, ``Origin``) are
    rejected before the token check.
    """

    SAFE_METHODS = frozenset({"GET", "HEAD", "OPTIONS", "TRACE"})
    FORM_TYPES = ("application/x-www-form-urlencoded", "multipart/form-data")

    def __init__(
        self,
        app,
        *,
        cookie_name: str = "csrftoken",
        header_name: str = "x-csrf-token",
        field_name: str = "csrf_token",
        secure: bool = True,
        samesite: str = "lax",
        exempt_paths: Sequence[str] = (),
        trusted_origins: Sequence[str] = (),
        max_body: int = 4 << 20,
    ) -> None:
        self.app = app
        self.cookie_name = cookie_name
        self.header_name = header_name
        self.field_name = field_name
        self.secure = secure
        self.samesite = samesite
        self.exempt_paths = tuple(exempt_paths)
        self.trusted_origins = {o.rstrip("/") for o in trusted_origins}
        self.max_body = max_body

    def _same_origin(self, request: Request) -> bool:
        site = request.headers.get("sec-fetch-site")
        origin = request.headers.get("origin")
        if origin and origin.rstrip("/") in self.trusted_origins:
            return True
        if site is not None:
            return site in ("same-origin", "none")
        if origin is None or origin == "null":
            return origin is None
        own = f"{request.url.scheme}://{request.headers.get('host', '')}"
        return origin.rstrip("/") == own

    async def _form_token(self, scope, body: bytes) -> str | None:
        async def replay():
            return {"type": "http.request", "body": body, "more_body": False}

        form = await Request(scope, replay).form()
        try:
            value = form.get(self.field_name)
            return value if isinstance(value, str) else None
        finally:
            await form.close()

    async def __call__(self, scope, receive, send):
        if scope["type"] != "http":
            return await self.app(scope, receive, send)
        request = Request(scope)
        token = request.cookies.get(self.cookie_name)
        fresh = not token
        if fresh:
            token = new_csrf_token()
        scope.setdefault("state", {})["csrf_token"] = token

        if scope["method"] not in self.SAFE_METHODS and not scope["path"].startswith(self.exempt_paths or ("\0",)):
            if not self._same_origin(request):
                return await PlainTextResponse("CSRF: cross-origin request", status_code=403)(scope, receive, send)
            given = request.headers.get(self.header_name)
            if given is None and request.headers.get("content-type", "").startswith(self.FORM_TYPES):
                body = b""
                more = True
                while more:
                    message = await receive()
                    body += message.get("body", b"")
                    more = message.get("more_body", False)
                    if len(body) > self.max_body:
                        return await PlainTextResponse("Request body too large", status_code=413)(scope, receive, send)
                given = await self._form_token(scope, body)
                sent = False

                async def receive_again():
                    nonlocal sent
                    if not sent:
                        sent = True
                        return {"type": "http.request", "body": body, "more_body": False}
                    return await receive()

                receive = receive_again
            if fresh or not csrf_matches(token, given):
                return await PlainTextResponse("CSRF token missing or invalid", status_code=403)(scope, receive, send)

        cookie = None
        if fresh:
            parts = [f"{self.cookie_name}={token}", "Path=/", "HttpOnly", f"SameSite={self.samesite}"]
            if self.secure:
                parts.append("Secure")
            cookie = "; ".join(parts)

        async def send_with_cookie(message):
            if cookie and message["type"] == "http.response.start":
                MutableHeaders(scope=message).append("set-cookie", cookie)
            await send(message)

        await self.app(scope, receive, send_with_cookie)


class EarlyHintsMiddleware:
    """Sends ``103 Early Hints`` for HTML page requests (when the server
    supports the ASGI ``http.response.early_hint`` extension, e.g. Hypercorn
    over HTTP/2) and adds the same ``Link`` header to HTML responses, which
    CDNs such as Cloudflare turn into Early Hints too.

    `links` are ``Link`` values, e.g. ``assets.preload("app.css", "style")``;
    a callable is evaluated per request.
    """

    def __init__(self, app, links: Sequence[str] | Callable[[], Sequence[str]]) -> None:
        self.app = app
        self.links = links

    async def __call__(self, scope, receive, send):
        if scope["type"] != "http" or scope["method"] != "GET":
            return await self.app(scope, receive, send)
        accept = dict(scope.get("headers", [])).get(b"accept", b"")
        if b"text/html" not in accept:
            return await self.app(scope, receive, send)
        links = list(self.links() if callable(self.links) else self.links)
        if links and "http.response.early_hint" in scope.get("extensions", {}):
            await send({"type": "http.response.early_hint", "links": [link.encode() for link in links]})

        async def send_with_links(message):
            if links and message["type"] == "http.response.start":
                headers = MutableHeaders(scope=message)
                if _is_html(headers):
                    headers.append("link", ", ".join(links))
            await send(message)

        await self.app(scope, receive, send_with_links)
