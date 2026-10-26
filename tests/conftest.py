import sys

import pytest

import astrea
from astrea import _core
from astrea.loader import ComponentFactory


def make_component(source, name="Test"):
    """Compile .astrea source text into a ComponentFactory."""
    code, meta = _core.compile_source(source, f"{name}.astrea")
    g = {"__rt": _core}
    exec(compile(code, f"{name}.astrea", "exec"), g)
    return ComponentFactory(g["__astrea_render__"], meta), g


@pytest.fixture
def comp():
    """Factory fixture: comp(source, name) -> ComponentFactory."""
    def _comp(source, name="Test", extra_globals=None):
        factory, g = make_component(source, name)
        if extra_globals:
            g.update(extra_globals)
        return factory
    return _comp


@pytest.fixture
def views(tmp_path, monkeypatch):
    """Create a `views` package dir on sys.path and return the dir."""
    pkg = tmp_path / "views"
    pkg.mkdir()
    monkeypatch.syspath_prepend(str(tmp_path))
    import importlib

    importlib.invalidate_caches()
    yield pkg
    sys.modules.pop("views", None)
    for k in [k for k in sys.modules if k.startswith("views.")]:
        sys.modules.pop(k)
