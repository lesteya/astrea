"""Astrea — strict and fast HTML templating engine for Python."""

from typing import Any as _Any

from astrea._core import (
    CompileError,
    Component,
    Safe,
    Tag,
    UnsafeURLError,
    raw,
    render_bytes,
    render_str,
)
from astrea.loader import ComponentFactory, install

# type alias for slot parameters in .astrea signatures
Slot = _Any

install()

__all__ = [
    "CompileError",
    "Component",
    "ComponentFactory",
    "Safe",
    "Slot",
    "Tag",
    "UnsafeURLError",
    "raw",
    "render_bytes",
    "render_str",
]
