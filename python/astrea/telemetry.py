"""Render metrics and tracing.

Adapters wrap every render in :func:`render_span`. By default it costs
nothing; after :func:`instrument` (OpenTelemetry) each render is a span
``astrea.render`` and its duration and size go to the histograms
``astrea.render.duration`` (s) and ``astrea.render.size`` (bytes).
Custom hooks can be added with :func:`add_hook`.
"""

from __future__ import annotations

import time
from collections.abc import Callable, Iterator
from contextlib import AbstractContextManager, contextmanager, nullcontext
from dataclasses import dataclass, field

__all__ = ["RenderInfo", "add_hook", "instrument", "render_span", "uninstrument"]


@dataclass(slots=True)
class RenderInfo:
    """One adapter render: component names, response size, duration, status."""

    components: list[str] = field(default_factory=list)
    size: int = 0
    duration: float = 0.0
    status: int = 200
    error: BaseException | None = None


_hooks: list[Callable[[RenderInfo], None]] = []
_tracer = None
_remove_metrics: Callable[[], None] | None = None


def add_hook(hook: Callable[[RenderInfo], None]) -> Callable[[], None]:
    """Calls `hook(info)` after every adapter render; returns a remover."""
    _hooks.append(hook)
    return lambda: _hooks.remove(hook)


def _names(parts) -> list[str]:
    out = []
    for p in parts:
        r = repr(p)
        out.append(r[1:].split(" ", 1)[0].rstrip(">") if r.startswith("<") else type(p).__name__)
    return out


@contextmanager
def _span(parts) -> Iterator[RenderInfo]:
    info = RenderInfo(_names(parts))
    span_cm = _tracer.start_as_current_span("astrea.render") if _tracer is not None else nullcontext()
    t0 = time.perf_counter()
    with span_cm as span:
        try:
            yield info
        except BaseException as e:
            info.error = e
            raise
        finally:
            info.duration = time.perf_counter() - t0
            if span is not None:
                span.set_attribute("astrea.components", info.components)
                span.set_attribute("astrea.size", info.size)
                span.set_attribute("http.response.status_code", info.status)
            for hook in list(_hooks):
                hook(info)


def render_span(parts) -> AbstractContextManager[RenderInfo]:
    """Context manager around a render; yields a :class:`RenderInfo` to fill."""
    if _tracer is None and not _hooks:
        return nullcontext(RenderInfo())
    return _span(parts)


def instrument(tracer_provider=None, meter_provider=None) -> None:
    """Sends render spans and metrics to OpenTelemetry (``opentelemetry-api``)."""
    from opentelemetry import metrics, trace

    global _tracer, _remove_metrics
    uninstrument()
    meter = metrics.get_meter("astrea", meter_provider=meter_provider)
    duration = meter.create_histogram("astrea.render.duration", unit="s", description="Render time")
    size = meter.create_histogram("astrea.render.size", unit="By", description="Rendered HTML size")

    def record(info: RenderInfo) -> None:
        attrs = {"astrea.component": info.components[0] if info.components else ""}
        duration.record(info.duration, attrs)
        size.record(info.size, attrs)

    _tracer = trace.get_tracer("astrea", tracer_provider=tracer_provider)
    _remove_metrics = add_hook(record)


def uninstrument() -> None:
    global _tracer, _remove_metrics
    _tracer = None
    if _remove_metrics is not None:
        _remove_metrics()
        _remove_metrics = None
