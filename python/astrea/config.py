"""Runtime settings.

Settings are process-wide. Attribute rules for static attribute names are
fixed when a template is imported, so configure Astrea before importing
components::

    import astrea

    astrea.configure(url_schemes=["tg", "whatsapp"], js_attr_prefixes=astrea.config.DATASTAR)

The same settings can live in ``pyproject.toml`` and be applied with
:func:`load_pyproject`::

    [tool.astrea]
    packages = ["views"]                 # for `astrea check` / `astrea stubs`
    url-schemes = ["tg", "whatsapp"]
    js-attribute-prefixes = ["v-on:"]
    js-attribute-presets = ["datastar"]
"""

from __future__ import annotations

import os
import tomllib
from collections.abc import Iterable
from pathlib import Path

from astrea import _core, loader

__all__ = ["DATASTAR", "HYPERSCRIPT", "PRESETS", "VUE", "configure", "find_pyproject", "get_config", "load_pyproject"]

#: Datastar: `data-on:*`, `data-bind`, `data-signals`, ... are JavaScript expressions.
DATASTAR = (
    "data-on",
    "data-attr",
    "data-bind",
    "data-class",
    "data-computed",
    "data-effect",
    "data-init",
    "data-json-signals",
    "data-show",
    "data-signals",
    "data-style",
    "data-text",
)
#: Vue: every `v-*` directive is a JavaScript expression (`:` and `@` are built in).
VUE = ("v-",)
#: _hyperscript: the `_` attribute holds code.
HYPERSCRIPT = ("_",)

PRESETS = {"datastar": DATASTAR, "vue": VUE, "hyperscript": HYPERSCRIPT}


def configure(
    *,
    debug: bool | None = None,
    url_schemes: Iterable[str] | None = None,
    js_attr_prefixes: Iterable[str] | None = None,
    reload: bool | None = None,
) -> None:
    """Changes runtime settings; arguments left as ``None`` keep their value.

    - ``debug``: blocked URLs raise :class:`astrea.UnsafeURLError` instead of
      being replaced with ``about:invalid#astrea-blocked``;
    - ``url_schemes``: extra schemes allowed in URL attributes (``tg``, ``sms``),
      replaces the configured list (``javascript``/``vbscript``/``data`` are refused);
    - ``js_attr_prefixes``: extra attribute-name prefixes whose values are
      JavaScript (see :data:`DATASTAR`, :data:`VUE`, :data:`HYPERSCRIPT`);
    - ``reload``: components imported from now on recompile when their file
      changes (development).
    """
    _core.configure(
        debug=debug,
        url_schemes=None if url_schemes is None else list(url_schemes),
        js_attr_prefixes=None if js_attr_prefixes is None else list(js_attr_prefixes),
    )
    if reload is not None:
        loader.set_reload(reload)


def get_config() -> dict:
    """Current settings."""
    cfg = _core.get_config()
    cfg["reload"] = loader._reload
    return cfg


def find_pyproject(start: str | os.PathLike | None = None) -> Path | None:
    """The nearest ``pyproject.toml`` in `start` (default: cwd) or its parents."""
    here = Path(start or os.getcwd()).resolve()
    for d in (here, *here.parents):
        p = d / "pyproject.toml"
        if p.is_file():
            return p
    return None


def load_pyproject(path: str | os.PathLike | None = None, *, apply: bool = True) -> dict:
    """Reads ``[tool.astrea]`` (from `path` or the nearest ``pyproject.toml``)
    and applies its runtime settings; returns the table."""
    p = Path(path) if path is not None else find_pyproject()
    if p is None:
        return {}
    with open(p, "rb") as f:
        table = tomllib.load(f).get("tool", {}).get("astrea", {})
    if apply:
        prefixes = list(table.get("js-attribute-prefixes", ()))
        for name in table.get("js-attribute-presets", ()):
            try:
                prefixes.extend(PRESETS[name])
            except KeyError:
                raise ValueError(f"[tool.astrea] unknown js-attribute preset {name!r}") from None
        configure(
            debug=table.get("debug"),
            url_schemes=table.get("url-schemes"),
            js_attr_prefixes=prefixes or None,
            reload=table.get("reload"),
        )
    return table
