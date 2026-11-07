"""Import machinery for `.astrea` files.

A path hook lets ``views/BuyButton.astrea`` be imported as
``from views import BuyButton``. Each file compiles (once, at import) to a
Python module whose component is exposed as a :class:`ComponentFactory`; the
factory itself replaces the module in ``sys.modules``.

On import the loader also:

- registers the module's code with :mod:`astrea._debug`, so tracebacks point
  at ``.astrea`` lines;
- checks every ``<Component ...>`` call of the template against the
  signature of the called ``.astrea`` component (missing/unknown arguments,
  unexpected children) and raises :class:`CompileError` with the position;
- in reload mode (``astrea.configure(reload=True)`` or ``ASTREA_RELOAD=1``)
  returns a :class:`ReloadingComponent` that recompiles the file when it changes.
"""

from __future__ import annotations

import importlib.machinery
import os
import sys
import threading

from astrea import _core, _debug

__all__ = [
    "ComponentFactory",
    "ReloadingComponent",
    "check_calls",
    "install",
    "load_source",
    "loaded_components",
]

_loaded: dict[str, object] = {}
_reload = os.environ.get("ASTREA_RELOAD") == "1"


def set_reload(enabled: bool) -> None:
    """Turns reload mode on/off for components imported from now on."""
    global _reload
    _reload = enabled


def loaded_components() -> dict[str, object]:
    """Components imported through the import hook: module name → component."""
    return dict(_loaded)


class ComponentFactory(_core.ComponentFactory):
    """Callable wrapper around a compiled `.astrea` component.

    Validates keyword arguments (in Rust) and produces immutable
    :class:`astrea.Component` instances. ``__astrea_meta__`` holds the
    compiler metadata (parameters, signature, imports, component calls).
    """

    def __init__(self, func, meta):
        self.__name__ = self.__qualname__ = meta["name"]
        doc = meta.get("docstring") or ""
        self.__doc__ = doc.strip("\"' \n") or None
        self.__astrea_meta__ = meta


# ---------- component call checks ----------


def _resolve(name: str, namespace: dict, self_factory):
    root, *rest = name.split(".")
    obj = namespace.get(root)
    if obj is None and self_factory is not None and root == self_factory.__name__:
        obj = self_factory
    for part in rest:
        obj = getattr(obj, part, None)
    return obj


def check_calls(meta: dict, namespace: dict, self_factory=None) -> list[str]:
    """Problems of the template's component calls (``file:line:col: message``).

    Only calls of `.astrea` components (objects with ``__astrea_meta__``) are
    checked; plain Python callables validate their arguments when called.
    """
    problems = []
    filename = meta.get("filename", "<template>")
    for call in meta.get("calls", ()):
        target = _resolve(call["name"], namespace, self_factory)
        tmeta = getattr(target, "__astrea_meta__", None)
        if tmeta is None:
            continue
        params = set(tmeta["params"])
        has_attrs = tmeta.get("attrs") is not None
        given = set(call["args"])
        where = f"{filename}:{call['line']}:{call['col']}: {call['name']}"
        if call["children"]:
            if "children" not in params:
                problems.append(f"{where}: does not accept children (no `children` parameter)")
            elif "children" in given:
                problems.append(f"{where}: `children` passed both as attribute and as body")
            given.add("children")
        unknown = sorted(a for a in given if a not in params)
        if unknown and not has_attrs:
            problems.append(f"{where}: unexpected argument{'s' if len(unknown) > 1 else ''} "
                            + ", ".join(f"`{a}`" for a in unknown))
        if not call["spread"]:
            missing = sorted(set(tmeta["required"]) - given)
            if missing:
                problems.append(f"{where}: missing required argument{'s' if len(missing) > 1 else ''} "
                                + ", ".join(f"`{a}`" for a in missing))
    return problems


# ---------- loading ----------


def _run(code: str, meta: dict, source: str, namespace: dict, factory: ComponentFactory) -> ComponentFactory:
    """Runs compiled template code in `namespace` and binds `factory` to it."""
    filename = meta["filename"]
    namespace.update({"__rt": _core, "__file__": filename, "__name__": factory.__module__})
    # a component can render itself without importing its own name
    namespace.setdefault(meta["name"], factory)
    pycode = compile(code, filename, "exec")
    _debug.register(pycode, filename, meta["name"], meta["spans"])
    if not os.path.exists(filename):
        _debug.register_source(filename, source)
    try:
        exec(pycode, namespace)
    except BaseException as e:
        _debug.rewrite_traceback(e)
        raise
    factory._bind(namespace["__astrea_render__"])
    problems = check_calls(meta, namespace, factory)
    if problems:
        raise _core.CompileError("\n".join(problems))
    return factory


def _new_factory(meta: dict, module_name: str) -> ComponentFactory:
    factory = ComponentFactory(None, meta)
    factory.__module__ = module_name
    return factory


def load_source(
    source: str,
    filename: str,
    module_name: str = "__astrea__",
    namespace: dict | None = None,
    **compile_options,
) -> ComponentFactory:
    """Compiles `.astrea` source text and returns its component factory.

    `namespace` is the module namespace to run the code in (a new dict by
    default); `compile_options` go to ``_core.compile_source``
    (``fast_loops``, ``fast_bodies``).
    """
    code, meta = _core.compile_source(source, filename, **compile_options)
    return _run(code, meta, source, {} if namespace is None else namespace, _new_factory(meta, module_name))


class ReloadingComponent:
    """A component that recompiles its `.astrea` file when the file changes.

    Used in reload mode; calls go to the current version, so modules that
    imported the component keep working after an edit. A broken edit raises
    its `CompileError` on use until the file is fixed.
    """

    def __init__(self, path: str, module_name: str, namespace: dict) -> None:
        self.__module__ = module_name
        self._path = path
        self._namespace = namespace
        self._lock = threading.Lock()
        self._mtime = None
        self._factory = None
        self._meta = None
        self._error = None

    def _load(self) -> None:
        mtime = os.stat(self._path).st_mtime_ns
        with open(self._path, encoding="utf-8") as f:
            source = f.read()
        try:
            code, meta = _core.compile_source(source, self._path)
            self.__name__ = self.__qualname__ = meta["name"]
            self._meta = meta
            factory = _run(code, meta, source, dict(self._namespace), _new_factory(meta, self.__module__))
        finally:
            self._mtime = mtime
        self._factory, self._error = factory, None

    def _current(self) -> ComponentFactory:
        try:
            changed = os.stat(self._path).st_mtime_ns != self._mtime
        except OSError:
            changed = False
        if changed:
            with self._lock:
                if os.stat(self._path).st_mtime_ns != self._mtime:
                    try:
                        self._load()
                    except Exception as e:  # noqa: BLE001 - reported on every use
                        self._error = e
        if self._error is not None:
            raise self._error
        return self._factory

    @property
    def __astrea_meta__(self):
        return self._meta

    @property
    def __astrea_func__(self):
        return self._current().__astrea_func__

    def __call__(self, **kwargs):
        return self._current()(**kwargs)

    def __repr__(self) -> str:
        return f"<reloading component {getattr(self, '__name__', '?')}>"


class AstreaLoader(importlib.machinery.SourceFileLoader):
    """Loads `name.astrea` as a component module (see the module docstring)."""

    def create_module(self, spec):
        return None

    def exec_module(self, module):
        path = self.path
        name = module.__name__
        if _reload:
            comp = ReloadingComponent(path, name, {"__loader__": self})
            sys.modules[name] = comp
            comp._load()
        else:
            with open(path, encoding="utf-8") as f:
                source = f.read()
            code, meta = _core.compile_source(source, path)
            comp = _new_factory(meta, name)
            # published before the module code runs, so mutually recursive
            # components can import each other
            sys.modules[name] = comp
            module.__dict__["__loader__"] = self
            _run(code, meta, source, module.__dict__, comp)
        setattr(module, comp.__name__, comp)
        _loaded[name] = comp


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
    """Registers the `.astrea` import hook (idempotent)."""
    if any(getattr(h, "__name__", "") == "_path_hook" and getattr(h, "__module__", "") == __name__ for h in sys.path_hooks):
        return
    sys.path_hooks.insert(0, _path_hook)
    sys.path_importer_cache.clear()
