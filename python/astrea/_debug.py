"""Error locations for templates.

The loader registers the code of every compiled template together with its
position table (``meta["spans"]`` from the compiler). On errors, the Rust
runtime calls into this module:

- ``rewrite_traceback`` replaces frames of generated template code with frames
  at the matching ``.astrea`` lines (locals are kept, so post-mortem debuggers
  still work);
- ``push_frame`` adds a frame for code executed by the Rust runtime itself
  (fast loops and component bodies), which has no Python frame;
- ``add_stack_note`` adds a note listing the components being rendered.

All of it runs only when an exception is propagating.
"""

from __future__ import annotations

import ast
import linecache
import os
import threading
from bisect import bisect_right
from dataclasses import dataclass
from types import CodeType, TracebackType

__all__ = ["register", "register_source", "rewrite_traceback", "push_frame", "add_stack_note"]


@dataclass(frozen=True, slots=True)
class Span:
    """Generated code `[start, end)` (1-based lines, 0-based byte columns)
    tied to a source position (1-based line and character column)."""

    gen_line: int
    gen_col: int
    gen_end_line: int
    gen_end_col: int
    src_line: int
    src_col: int
    verbatim: bool

    def contains(self, line: int, col: int) -> bool:
        return (self.gen_line, self.gen_col) <= (line, col) < (self.gen_end_line, self.gen_end_col)


class Positions:
    """Maps positions in a template's generated code to its source."""

    def __init__(self, filename: str, name: str, spans: list[tuple]) -> None:
        self.filename = filename
        self.name = name
        self._raw = spans  # parsed on the first lookup (errors only)
        self._spans: list[Span] | None = None
        self._starts: list[tuple[int, int]] = []

    @property
    def spans(self) -> list[Span]:
        if self._spans is None:
            self._spans = [Span(*s) for s in self._raw]
            self._starts = [(s.gen_line, s.gen_col) for s in self._spans]
        return self._spans

    def _innermost(self, line: int, col: int) -> Span | None:
        # spans are sorted by start, enclosing spans first: the innermost one
        # containing the position is the last containing span that starts before it
        spans = self.spans
        i = bisect_right(self._starts, (line, col))
        for s in reversed(spans[:i]):
            if s.contains(line, col):
                return s
        return None

    def _fallback(self, line: int, col: int) -> Span | None:
        spans = self.spans
        for s in spans:
            if s.gen_line == line:
                return s
        i = bisect_right(self._starts, (line, col))
        return spans[i - 1] if i else None

    def source_position(self, line: int, col: int) -> tuple[int, int | None]:
        """Source (line, 0-based byte column or None) of a generated position."""
        span = self._innermost(line, col)
        if span is None:
            span = self._fallback(line, col)
            if span is None:
                return 1, None
            return span.src_line, None
        if not span.verbatim:
            return span.src_line, _byte_col(self.filename, span.src_line, span.src_col)
        src_line = span.src_line + (line - span.gen_line)
        if line != span.gen_line:
            # continuation lines of a verbatim span are copied with their indentation
            return src_line, col
        start = _byte_col(self.filename, span.src_line, span.src_col)
        return src_line, None if start is None else start + (col - span.gen_col)


def _byte_col(filename: str, line: int, char_col: int) -> int | None:
    text = linecache.getline(filename, line)
    if not text:
        return None
    return len(text[: char_col - 1].encode("utf-8"))


_lock = threading.Lock()
_codes: dict[int, tuple[CodeType, Positions]] = {}


def _walk(code: CodeType):
    yield code
    for c in code.co_consts:
        if isinstance(c, CodeType):
            yield from _walk(c)


def register(code: CodeType, filename: str, name: str, spans: list[tuple]) -> None:
    """Registers a compiled template module (and its nested functions)."""
    positions = Positions(filename, name, spans)
    with _lock:
        for c in _walk(code):
            _codes[id(c)] = (c, positions)


def register_source(filename: str, source: str) -> None:
    """Makes template source not backed by a file visible to tracebacks."""
    linecache.cache[filename] = (len(source), None, source.splitlines(True), filename)


# ---------- fake frames ----------

_fake_codes: dict[tuple, CodeType] = {}


def _fake_code(filename: str, name: str, line: int, col: int | None, end: int | None) -> CodeType:
    key = (filename, name, line, col, end)
    code = _fake_codes.get(key)
    if code is not None:
        return code
    text = linecache.getline(filename, line).rstrip("\n")
    raw = text.encode("utf-8")
    indent = len(raw) - len(raw.lstrip())
    if col is None or col < indent or col > len(raw):
        # unknown column: span the whole line (tracebacks then show no carets)
        col, end = indent, len(raw)
    elif end is None or end <= col or end > len(raw):
        end = len(raw)
    node = ast.Raise(exc=ast.Name(id="__astrea_exc__", ctx=ast.Load()), cause=None)
    for n in (node, node.exc):
        n.lineno, n.end_lineno, n.col_offset, n.end_col_offset = line, line, col, max(end, col)
    code = compile(ast.Module(body=[node], type_ignores=[]), filename, "exec")
    code = code.replace(co_name=name, co_qualname=name)
    if len(_fake_codes) > 4096:
        _fake_codes.clear()
    _fake_codes[key] = code
    return code


def _fake_tb(exc: BaseException, code: CodeType, f_globals: dict, f_locals: dict) -> TracebackType:
    """A traceback entry whose frame runs `code` (with the given namespaces)."""
    saved = exc.__traceback__
    try:
        exec(code, f_globals, {**f_locals, "__astrea_exc__": exc})
    except BaseException as e:  # noqa: BLE001 - the exception raised by `code`
        tb = e.__traceback__
    finally:
        exc.__traceback__ = saved
    while tb.tb_frame.f_code is not code:
        tb = tb.tb_next
    return tb


def push_frame(
    exc: BaseException, filename: str, name: str, line: int, col: int, end: int, f_locals: dict | None = None
) -> None:
    """Puts a frame at `filename:line` (1-based character columns) on top of
    the traceback of `exc`; `f_locals` are the template variables there."""
    bcol = _byte_col(filename, line, col) if col else None
    bend = _byte_col(filename, line, end) if end else None
    tb = _fake_tb(exc, _fake_code(filename, name, line, bcol, bend), {"__name__": name}, f_locals or {})
    exc.__traceback__ = TracebackType(exc.__traceback__, tb.tb_frame, tb.tb_lasti, tb.tb_lineno)


def rewrite_traceback(exc: BaseException) -> None:
    """Replaces frames of generated template code in `exc`'s traceback with
    frames at the corresponding template lines."""
    entries = []
    tb = exc.__traceback__
    while tb is not None:
        entries.append(tb)
        tb = tb.tb_next
    if not any(id(t.tb_frame.f_code) in _codes for t in entries):
        return
    head = None
    for t in reversed(entries):
        found = _codes.get(id(t.tb_frame.f_code))
        if found is None or found[0] is not t.tb_frame.f_code:
            t.tb_next = head
            head = t
            continue
        code, positions = found
        gen_line, gen_end_line, gen_col, gen_end_col = _instruction_position(code, t.tb_lasti, t.tb_lineno)
        line, col = positions.source_position(gen_line, gen_col)
        end = None
        if col is not None and gen_end_line == gen_line and gen_end_col > gen_col:
            # the end is exclusive: map its last character
            end_line, last = positions.source_position(gen_end_line, gen_end_col - 1)
            if end_line == line and last is not None and last >= col:
                end = last + 1
        fake = _fake_code(positions.filename, positions.name, line, col, end)
        frame = t.tb_frame
        ftb = _fake_tb(exc, fake, frame.f_globals, dict(frame.f_locals))
        head = TracebackType(head, ftb.tb_frame, ftb.tb_lasti, ftb.tb_lineno)
    exc.__traceback__ = head


def _instruction_position(code: CodeType, lasti: int, lineno: int) -> tuple[int, int, int, int]:
    positions = list(code.co_positions())
    i = lasti // 2
    if 0 <= i < len(positions):
        line, end_line, col, end_col = positions[i]
        if line is not None:
            return line, end_line or line, col or 0, end_col or 0
    return lineno, lineno, 0, 0


# ---------- component stack ----------


def _component_file(func) -> str | None:
    path = getattr(func, "__astrea_file__", None)
    if path is None:
        code = getattr(func, "__code__", None)
        path = getattr(code, "co_filename", None)
    if not path:
        return None
    try:
        rel = os.path.relpath(path)
    except ValueError:
        return path
    return path if rel.startswith("..") else rel


def add_stack_note(exc: BaseException, stack: list[tuple[str, object]]) -> None:
    """Notes which components were being rendered (once, innermost first call)."""
    if getattr(exc, "__astrea_stack__", False) or not stack:
        return
    try:
        exc.__astrea_stack__ = True
    except AttributeError:
        return
    items: list[list] = []
    for name, func in stack:
        if items and items[-1][0] == name:
            items[-1][2] += 1
        else:
            items.append([name, _component_file(func), 1])
    parts = []
    for name, path, n in items:
        s = f"{name} ({path})" if path else str(name)
        parts.append(f"{s} ×{n}" if n > 1 else s)
    exc.add_note("astrea: while rendering " + " → ".join(parts))
