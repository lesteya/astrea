"""Objects shared by views and routes: the renderer, assets, i18n, caches."""

from __future__ import annotations

from pathlib import Path

from astrea.assets import Assets
from astrea.cache import FragmentCache
from astrea.i18n import I18n, set_default
from astrea.starlette import Astrea

from app.ctx import make_ctx

STATIC_DIR = Path(__file__).resolve().parent.parent / "static"

assets = Assets(STATIC_DIR, url_prefix="/static")
i18n = I18n("ru", currency="RUB", timezone="Europe/Moscow")
set_default(i18n)

#: fragments that are the same for every visitor (the category menu)
fragments = FragmentCache(maxsize=256, ttl=300)

templates = Astrea(ctx_factory=make_ctx)
