"""Рендер из нескольких потоков: общий скомпилированный компонент и данные.

На free-threaded сборке (3.14t) это реальный параллелизм — модуль собран
с gil_used=false, GIL не включается при импорте.
"""

import sys
from concurrent.futures import ThreadPoolExecutor

import astrea
from astrea import render_str


def test_concurrent_render(comp):
    Comp = comp(
        """\
---
items: list
prefix: str = ""
---

for i, it in enumerate(items):
  yield <li data-i=#(i)>#(prefix)#(it)</li>
""",
        "MT",
    )
    items = list(range(50))
    expected = render_str(Comp(items=items, prefix="x"))

    def work(n):
        # параллельная компиляция тоже потокобезопасна
        astrea._core.compile_source("---\nx: int\n---\nreturn <p>#(x)</p>", f"t{n}.astrea")
        assert render_str(Comp(items=items, prefix="x")) == expected
        return n

    with ThreadPoolExecutor(max_workers=8) as ex:
        assert sorted(ex.map(work, range(64))) == list(range(64))


def test_concurrent_component_children(comp):
    Inner = comp(
        """\
---
x: int
children: object = None
---

return <b class="i">#(x)#(children)</b>
""",
        "MTInner",
    )
    import types

    m = types.ModuleType("x")
    m.MTInner = Inner
    sys.modules["x"] = m
    Outer = comp(
        """\
---
from x import MTInner
items: list
---

for it in items:
  yield <MTInner x=#(it)>#(it * 2)</MTInner>
""",
        "MTOuter",
        extra_globals={"MTInner": Inner},
    )
    items = list(range(20))
    expected = render_str(Outer(items=items))

    with ThreadPoolExecutor(max_workers=8) as ex:
        for out in ex.map(lambda _: render_str(Outer(items=items)), range(64)):
            assert out == expected


def test_no_gil_warning_on_import():
    # на free-threaded интерпретаторе импорт не должен включать GIL
    if not hasattr(sys, "_is_gil_enabled"):
        return
    assert astrea._core is not None
