import importlib
import sys

import pytest

import astrea  # noqa: F401  (installs the import hook)
from astrea import loader

pytest_plugins = ["astrea.testing"]  # the `astrea_snapshot` fixture


def make_component(source, name="Test", **compile_options):
    """Compile .astrea source text the way the import hook does.

    Returns (factory, module namespace).
    """
    g = {}
    factory = loader.load_source(source, f"{name}.astrea", f"test_{name}", g, **compile_options)
    return factory, g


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
    importlib.invalidate_caches()
    yield pkg
    sys.modules.pop("views", None)
    for k in [k for k in sys.modules if k.startswith("views.")]:
        sys.modules.pop(k)
