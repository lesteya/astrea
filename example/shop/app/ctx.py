"""Render context of the shop: request data (CSRF token, CSP nonce, HTMX
headers, query) plus site settings and the locale."""

from __future__ import annotations

from dataclasses import dataclass

from starlette.requests import Request

from astrea.starlette import Astrea
from astrea.web import RequestCtx

SITE_NAME = "SneakerShop"


@dataclass(frozen=True, slots=True, kw_only=True)
class AppCtx(RequestCtx):
    site_name: str = SITE_NAME
    base_url: str = "http://localhost:8877"

    def absolute(self, path: str) -> str:
        return self.base_url + path


def make_ctx(request: Request) -> AppCtx:
    from app.site import i18n

    return Astrea.default_ctx(request, AppCtx, i18n=i18n, base_url=str(request.base_url).rstrip("/"))
