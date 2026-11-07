"""HTML helpers that produce trusted markup."""

from __future__ import annotations

import dataclasses
import datetime as _dt
import enum
import html as _html
import json
import uuid
from collections.abc import Callable
from decimal import Decimal
from typing import Any

from astrea._core import Safe, current_ctx, raw

__all__ = ["json_default", "json_for_script", "script_json"]

# `</script>`, `<!--` and U+2028/2029 must not appear inside a script element;
# the escapes are valid in JSON strings and `<>&` never occur outside of them
_SCRIPT_ESCAPES = {
    ord("<"): "\\u003c",
    ord(">"): "\\u003e",
    ord("&"): "\\u0026",
    0x2028: "\\u2028",
    0x2029: "\\u2029",
}

_NOT_GIVEN: Any = object()


def json_default(o: object) -> object:
    """JSON conversion for common non-JSON types: ``Decimal`` and ``UUID`` →
    str, dates/times → ISO 8601, enums → value, dataclasses → dict, sets → list."""
    if isinstance(o, Decimal | uuid.UUID):
        return str(o)
    if isinstance(o, _dt.date | _dt.time):
        return o.isoformat()
    if isinstance(o, enum.Enum):
        return o.value
    if dataclasses.is_dataclass(o) and not isinstance(o, type):
        return dataclasses.asdict(o)
    if isinstance(o, set | frozenset):
        return list(o)
    raise TypeError(f"Object of type {type(o).__name__} is not JSON serializable")


def json_for_script(data: object, *, default: Callable[[object], object] | None = json_default) -> str:
    """Compact JSON that is safe inside a ``<script>`` element."""
    text = json.dumps(data, ensure_ascii=False, separators=(",", ":"), default=default)
    return text.translate(_SCRIPT_ESCAPES)


def script_json(
    data: object,
    *,
    type: str = "application/json",
    id: str | None = None,
    nonce: str | None = _NOT_GIVEN,
    default: Callable[[object], object] | None = json_default,
) -> Safe:
    """A ``<script type=...>`` element holding `data` as JSON.

    Use it for JSON-LD (``type="application/ld+json"``: schema.org
    ``Product``, ``Offer``, ``BreadcrumbList``) and for data read by page
    scripts. Values like a product name ``</script><script>…`` cannot break
    out of the element. ``nonce`` defaults to ``ctx.csp_nonce`` when the
    render context has one.
    """
    if nonce is _NOT_GIVEN:
        nonce = getattr(current_ctx(), "csp_nonce", None)
    attrs = f' type="{_html.escape(type)}"'
    if id is not None:
        attrs += f' id="{_html.escape(id)}"'
    if nonce:
        attrs += f' nonce="{_html.escape(nonce)}"'
    return raw(f"<script{attrs}>{json_for_script(data, default=default)}</script>")
