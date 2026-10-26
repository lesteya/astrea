"""Import machinery for `.astrea` files.

Registers a path hook so that `views/BuyButton.astrea` can be imported as
`from views import BuyButton`. Each file compiles (once, at import) to a Python
module whose component is exposed as a :class:`ComponentFactory`.
"""

import importlib.abc
import importlib.machinery
import importlib.util
import os
import sys

from astrea import _core


class ComponentFactory(_core.ComponentFactory):
    """Callable wrapper around a compiled `.astrea` component.

    Validates keyword arguments (in Rust) and produces immutable
    :class:`astrea._core.Component` instances.
    """

    def __init__(self, func, meta):
        self.__name__ = meta["name"]
        doc = meta.get("docstring") or ""
        self.__doc__ = doc.strip('"\' \n') or None


class AstreaLoader(importlib.abc.Loader):
    def __init__(self, name, path):
        self.name = name
        self.path = path

    def create_module(self, spec):
        return None

    def exec_module(self, module):
        with open(self.path, "r", encoding="utf-8") as f:
            source = f.read()
        code, meta = _core.compile_source(source, self.path)
        module.__dict__["__rt"] = _core
        module.__dict__["__file__"] = self.path
        module.__dict__["__loader__"] = self
        exec(compile(code, self.path, "exec"), module.__dict__)
        factory = ComponentFactory(module.__dict__["__astrea_render__"], meta)
        factory.__module__ = module.__name__
        setattr(module, meta["name"], factory)
        # `from views import Button` should yield the component itself,
        # not the wrapper module object
        sys.modules[module.__name__] = factory


class AstreaFinder(importlib.abc.MetaPathFinder):
    """Fallback finder: handles `pkg.Name` when `pkg/Name.astrea` exists.

    Needed because `from pkg import Name` only tries a submodule import when
    `Name` is not already an attribute — the FileFinder path hook below covers
    the common case; this class additionally supports namespace packages and
    explicit `import pkg.Name` for `.astrea` files.
    """


def _path_hook(path):
    if not os.path.isdir(path):
        raise ImportError("only directories are supported")
    m = importlib.machinery
    return m.FileFinder(
        path,
        (AstreaLoader, [".astrea"]),
        (m.SourceFileLoader, m.SOURCE_SUFFIXES),
        (m.SourcelessFileLoader, m.BYTECODE_SUFFIXES),
        (m.ExtensionFileLoader, m.EXTENSION_SUFFIXES),
    )


def install():
    if any(getattr(h, "__name__", "") == "_path_hook" and getattr(h, "__module__", "") == __name__ for h in sys.path_hooks):
        return
    sys.path_hooks.insert(0, _path_hook)
    sys.path_importer_cache.clear()
