"""Components written in Python.

A plain function used as a component (``<Price amount=#(x) />``) is called
right away, when the tag is built, and does not get ``ctx``. The
:func:`component` decorator makes it a real component instead: rendered
lazily like `.astrea` components, with ``ctx``, argument validation and the
``class_`` → ``class`` / ``hx_post`` → ``hx-post`` renaming for ``**attrs``::

    from astrea import component

    @component
    def Price(ctx, *, amount, **attrs):
        return PriceTag(text=ctx.i18n.money(amount), **attrs)   # an .astrea component

    @component
    def Stars(*, rating: float):
        return "★" * round(rating)          # str: escaped on output

The function may return anything renderable: ``str``, a component instance,
``raw(...)`` with trusted HTML, a list of those.
"""

from __future__ import annotations

import inspect
from collections.abc import Callable

from astrea.loader import ComponentFactory

__all__ = ["component"]

_P = inspect.Parameter


def _meta(fn: Callable, name: str) -> tuple[dict, bool]:
    params = list(inspect.signature(fn).parameters.values())
    takes_ctx = bool(params) and params[0].name == "ctx" and params[0].kind in (_P.POSITIONAL_ONLY, _P.POSITIONAL_OR_KEYWORD)
    if takes_ctx:
        params = params[1:]
    names, required, attrs, signature = [], [], None, []
    for p in params:
        if p.kind is _P.VAR_KEYWORD:
            attrs = p.name
            continue
        if p.kind in (_P.VAR_POSITIONAL, _P.POSITIONAL_ONLY):
            raise TypeError(f"@component {name}: parameter `{p.name}` must accept a keyword argument")
        if p.name == "ctx":
            raise TypeError(f"@component {name}: `ctx` must be the first parameter")
        names.append(p.name)
        if p.default is _P.empty:
            required.append(p.name)
        ann = None if p.annotation is _P.empty else (p.annotation if isinstance(p.annotation, str) else getattr(p.annotation, "__name__", repr(p.annotation)))
        default = None if p.default is _P.empty else repr(p.default)
        signature.append((p.name, ann, default, 0))
    try:
        filename = inspect.getsourcefile(fn) or ""
    except TypeError:
        filename = ""
    meta = {
        "name": name,
        "filename": filename,
        "params": names,
        "required": required,
        "attrs": attrs,
        "docstring": inspect.getdoc(fn) or "",
        "signature": signature,
        "imports": [],
        "calls": [],
        "spans": [],
    }
    return meta, takes_ctx


def component(fn: Callable | None = None, /, *, name: str | None = None):
    """Decorator: a Python function becomes a lazily rendered component.

    The function gets ``ctx`` if its first parameter is named ``ctx``; all
    other parameters are passed by keyword. It may return anything that can
    be rendered (a ``Tag``, a component, ``str``, ``raw(...)``, a list, ...).
    """

    def wrap(f: Callable) -> ComponentFactory:
        cname = name or f.__name__
        meta, takes_ctx = _meta(f, cname)

        if takes_ctx:
            def render(ctx, **kwargs):
                return f(ctx, **kwargs)
        else:
            def render(ctx, **kwargs):
                return f(**kwargs)

        render.__name__ = cname
        render.__qualname__ = getattr(f, "__qualname__", cname)
        render.__astrea_file__ = meta["filename"]
        render.__wrapped__ = f
        factory = ComponentFactory(render, meta)
        factory.__module__ = getattr(f, "__module__", None)
        factory.__wrapped__ = f
        return factory

    return wrap(fn) if fn is not None else wrap
