"""Astrea — strict and fast HTML templating engine for Python.

Core API: components are imported from `.astrea` files (``from views import
Page``), rendered with :func:`render_bytes` / :func:`render_str`. Everything
else lives in submodules: :mod:`astrea.starlette` (the FastAPI adapter),
:mod:`astrea.htmx`, :mod:`astrea.i18n`, :mod:`astrea.forms`,
:mod:`astrea.cache`, :mod:`astrea.assets`, :mod:`astrea.email`,
:mod:`astrea.testing`, :mod:`astrea.contrib`.
"""

from __future__ import annotations

from contextlib import contextmanager
from typing import Any as _Any

from astrea._core import (
    CompileError,
    Component,
    Safe,
    Tag,
    UnsafeURLError,
    current_ctx,
    raw,
    render_bytes,
    render_str,
)
from astrea.components import component
from astrea.config import configure, get_config, load_pyproject
from astrea.html import script_json
from astrea.loader import ComponentFactory, install
from astrea.urls import Query, url

#: Type of slot parameters in `.astrea` signatures (`children: Slot`).
Slot = _Any


@contextmanager
def use_ctx(ctx: object):
    """Makes `ctx` the render context outside of ``render_*`` calls, e.g. for
    ``component.__html__()``. Inside ``render_*`` the ctx passed to it always
    wins. Safe with asyncio: the value is held in a ``ContextVar``.
    """
    from astrea import _core

    token = _core.ctx_var.set(ctx)
    try:
        yield ctx
    finally:
        _core.ctx_var.reset(token)


install()

__all__ = [
    "CompileError",
    "Component",
    "ComponentFactory",
    "Query",
    "Safe",
    "Slot",
    "Tag",
    "UnsafeURLError",
    "component",
    "configure",
    "current_ctx",
    "get_config",
    "load_pyproject",
    "raw",
    "render_bytes",
    "render_str",
    "script_json",
    "url",
    "use_ctx",
]
