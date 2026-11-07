"""Web helpers independent of the framework code: the default request
context, CSRF tokens, Content-Security-Policy, ETags and the response render
step. The FastAPI/Starlette adapter (:mod:`astrea.starlette`) builds on these."""

from __future__ import annotations

import hashlib
import hmac
import secrets
from collections.abc import Callable, Mapping
from dataclasses import dataclass, field
from typing import Any

from astrea import cache, telemetry
from astrea._core import render_bytes
from astrea.htmx import VARY, HtmxDetails
from astrea.urls import Query

__all__ = [
    "DEFAULT_CSP",
    "Rendered",
    "RequestCtx",
    "csp_header",
    "csrf_matches",
    "etag_for",
    "etag_matches",
    "new_csp_nonce",
    "new_csrf_token",
    "render_response",
]


@dataclass(slots=True)
class Rendered:
    """A rendered response for an adapter to wrap: body, status, headers."""

    body: bytes
    status: int
    headers: dict[str, str]


def _merge_vary(headers: dict[str, str], value: str) -> None:
    key = next((k for k in headers if k.lower() == "vary"), "Vary")
    current = [v.strip() for v in headers.get(key, "").split(",") if v.strip()]
    lower = {c.lower() for c in current}
    current += [v.strip() for v in value.split(",") if v.strip() and v.strip().lower() not in lower]
    headers[key] = ", ".join(current)


def render_response(
    parts: tuple,
    *,
    ctx: object,
    method: str = "GET",
    if_none_match: str | None = None,
    status: int = 200,
    headers: Mapping[str, str] | None = None,
    etag: bool = True,
    vary_htmx: bool = True,
    cache_tag_header: str | None = "Cache-Tag",
    cache_tag_separator: str = ",",
) -> Rendered:
    """Renders `parts` for an HTTP response (shared by all adapters).

    Adds ``Vary`` for HTMX, the cache tags collected during the render, an
    ``ETag`` (and answers ``304`` with an empty body when ``If-None-Match``
    matches); the render is reported to :mod:`astrea.telemetry`.
    """
    out = dict(headers or {})
    with telemetry.render_span(parts) as info, cache.collect_tags() as tags:
        body = render_bytes(*parts, ctx=ctx)
        info.size, info.status = len(body), status
    if vary_htmx:
        _merge_vary(out, VARY)
    if tags and cache_tag_header:
        out[cache_tag_header] = cache_tag_separator.join(sorted(tags))
    if etag and status == 200 and method in ("GET", "HEAD"):
        tag = etag_for(body)
        out["ETag"] = tag
        if etag_matches(if_none_match, tag):
            return Rendered(b"", 304, out)
    return Rendered(body, status, out)


@dataclass(frozen=True, slots=True, kw_only=True)
class RequestCtx:
    """Default render context of the adapters; subclass it to add fields::

        @dataclass(frozen=True, slots=True, kw_only=True)
        class AppCtx(RequestCtx):
            user: User | None = None

    ``cache_tags`` collects the cache tags of the page (:func:`astrea.cache.tag`).
    """

    csrf_token: str | None = None
    csp_nonce: str | None = None
    htmx: HtmxDetails = field(default_factory=HtmxDetails)
    path: str = "/"
    query: Query = field(default_factory=Query)
    i18n: Any = None
    url_for: Callable[..., str] | None = None


# ---------- CSRF ----------

def new_csrf_token() -> str:
    return secrets.token_urlsafe(32)


def csrf_matches(expected: str | None, given: str | None) -> bool:
    """Constant-time comparison of tokens (False if either is missing)."""
    if not expected or not given:
        return False
    return hmac.compare_digest(expected.encode(), given.encode())


# ---------- Content-Security-Policy ----------

def new_csp_nonce() -> str:
    return secrets.token_urlsafe(16)


#: A strict policy: scripts and styles only from the site or with the nonce.
DEFAULT_CSP: Mapping[str, str] = {
    "default-src": "'self'",
    "script-src": "'self' 'nonce-{nonce}'",
    "style-src": "'self' 'nonce-{nonce}'",
    "img-src": "'self' data:",
    "object-src": "'none'",
    "base-uri": "'self'",
    "form-action": "'self'",
    "frame-ancestors": "'self'",
}


def csp_header(nonce: str, policy: Mapping[str, str] | None = None) -> str:
    """``Content-Security-Policy`` value; ``{nonce}`` in the policy is replaced."""
    policy = DEFAULT_CSP if policy is None else policy
    return "; ".join(f"{k} {v.replace('{nonce}', nonce)}".strip() for k, v in policy.items())


# ---------- ETag ----------

def etag_for(body: bytes) -> str:
    """A strong ETag of a response body."""
    return '"' + hashlib.blake2b(body, digest_size=16).hexdigest() + '"'


def etag_matches(if_none_match: str | None, etag: str) -> bool:
    """Whether an ``If-None-Match`` header matches `etag` (weak comparison)."""
    if not if_none_match:
        return False
    if if_none_match.strip() == "*":
        return True
    bare = etag.removeprefix("W/")
    return any(tag.strip().removeprefix("W/") == bare for tag in if_none_match.split(","))
