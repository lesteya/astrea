"""URL building.

:func:`url` turns a t-string into a URL, percent-encoding every interpolation
according to where it stands::

    url(t"/products/{p.slug}")                 # path segment: `/` is encoded too
    url(t"/search?q={query}&page={page}")      # query values: `&`, `=`, `+` encoded
    url(t"/products?{query}")                  # a mapping or Query: urlencode
    url(t"{settings.cdn}/img/{p.image}")       # a leading interpolation is a base, kept as is

In URL attributes of templates t-strings are handled the same way
automatically: ``<a href=#(t"/products/{p.slug}")>``.

:class:`Query` is an immutable multi-valued query string for links that
change one parameter of the current page (filters, sorting, pagination)::

    q = Query.parse("brand=nike&size=42&page=3")
    q.toggle("size", "43").without("page").url("/products")
"""

from __future__ import annotations

from collections.abc import Iterable, Iterator, Mapping
from string.templatelib import Interpolation, Template
from urllib.parse import parse_qsl, quote, quote_plus, urlencode

__all__ = ["Query", "url"]


def _convert(item: Interpolation) -> object:
    value = item.value
    if item.conversion == "r":
        value = repr(value)
    elif item.conversion == "s":
        value = str(value)
    elif item.conversion == "a":
        value = ascii(value)
    if item.format_spec:
        value = format(value, item.format_spec)
    return value


def _text(value: object) -> str:
    return "" if value is None else str(value)


def _query_pairs(value: object) -> list[tuple[str, str]] | None:
    """Pairs of a mapping / Query / sequence of pairs; None for scalars."""
    if isinstance(value, Mapping):
        items: Iterable = value.items()
    elif isinstance(value, list | tuple) and all(isinstance(p, tuple) and len(p) == 2 for p in value):
        items = value
    else:
        return None
    pairs = []
    for k, v in items:
        values = v if isinstance(v, list | tuple) else (v,)
        pairs.extend((str(k), _text(x)) for x in values if x is not None)
    return pairs


def url(template: Template | str, /) -> str:
    """Builds a URL from a t-string (a plain ``str`` is returned unchanged).

    - static text is kept as written;
    - an interpolation at the very start is a base URL/path, inserted as is;
    - in the path: ``quote(str(value), safe="")``; a list/tuple becomes path
      segments joined with ``/``;
    - in the query: after ``=`` a value (``quote_plus``); elsewhere a mapping,
      :class:`Query` or list of pairs is ``urlencode``-d (``None`` values are
      dropped), any other value is ``quote_plus``-ed;
    - in the fragment: ``quote(str(value), safe="")``;
    - ``None`` gives an empty string; a trailing ``?`` or ``&`` is removed.
    """
    if isinstance(template, str):
        return template
    out: list[str] = []
    part = "path"
    for item in template:
        if isinstance(item, str):
            out.append(item)
            for ch in item:
                if ch == "?" and part == "path":
                    part = "query"
                elif ch == "#":
                    part = "fragment"
            continue
        value = _convert(item)
        if not out:
            out.append(_text(value))
        elif part == "path":
            if isinstance(value, list | tuple):
                out.append("/".join(quote(_text(v), safe="") for v in value))
            else:
                out.append(quote(_text(value), safe=""))
        elif part == "query":
            pairs = None if out[-1].endswith("=") else _query_pairs(value)
            out.append(urlencode(pairs) if pairs is not None else quote_plus(_text(value)))
        else:
            out.append(quote(_text(value), safe=""))
    # an empty mapping at the end leaves a dangling `?` / `&`
    return "".join(out).rstrip("&").removesuffix("?")


class Query(Mapping[str, tuple[str, ...]]):
    """Immutable multi-valued query string; every change returns a new Query.

    Keys keep their first-seen order, values their order. Empty strings and
    ``None`` are dropped, so an empty form field does not end up in links.
    """

    __slots__ = ("_items",)

    def __init__(self, items: Iterable[tuple[str, object]] | Mapping[str, object] = (), /, **params: object) -> None:
        data: dict[str, list[str]] = {}
        source = items.items() if isinstance(items, Mapping) else items
        for k, v in [*source, *params.items()]:
            values = v if isinstance(v, list | tuple | set | frozenset) else (v,)
            for x in values:
                s = _text(x)
                if s != "":
                    data.setdefault(str(k), []).append(s)
        self._items = {k: tuple(v) for k, v in data.items()}

    @classmethod
    def parse(cls, query_string: str) -> Query:
        """From ``a=1&b=2`` (a leading ``?`` is ignored)."""
        return cls(parse_qsl(query_string.removeprefix("?"), keep_blank_values=False))

    # Mapping protocol: key -> all values
    def __getitem__(self, key: str) -> tuple[str, ...]:
        return self._items[key]

    def __iter__(self) -> Iterator[str]:
        return iter(self._items)

    def __len__(self) -> int:
        return len(self._items)

    def __eq__(self, other: object) -> bool:
        if isinstance(other, Query):
            return self._items == other._items
        return NotImplemented

    def __hash__(self) -> int:
        return hash(tuple(self._items.items()))

    def first(self, key: str, default: str | None = None) -> str | None:
        """The first value of `key`."""
        values = self._items.get(key)
        return values[0] if values else default

    def has(self, key: str, value: object | None = None) -> bool:
        """Whether `key` is present (with `value`, if given) — for checkbox states."""
        values = self._items.get(key, ())
        return bool(values) if value is None else _text(value) in values

    def set(self, **params: object) -> Query:
        """Replaces the given keys (``None`` or ``""`` removes a key)."""
        rest = [(k, v) for k, vs in self._items.items() if k not in params for v in vs]
        return Query([*rest, *params.items()])

    def add(self, key: str, value: object) -> Query:
        """Adds a value (kept once)."""
        if self.has(key, value):
            return self
        return Query([*self._pairs(), (key, value)])

    def remove(self, key: str, value: object | None = None) -> Query:
        """Removes a value of `key`, or the whole key."""
        if value is None:
            return self.without(key)
        s = _text(value)
        return Query([(k, v) for k, v in self._pairs() if not (k == key and v == s)])

    def toggle(self, key: str, value: object) -> Query:
        """Adds the value if missing, removes it if present (facet checkboxes)."""
        return self.remove(key, value) if self.has(key, value) else self.add(key, value)

    def without(self, *keys: str) -> Query:
        """Removes whole keys."""
        return Query([(k, v) for k, v in self._pairs() if k not in keys])

    def only(self, *keys: str) -> Query:
        """Keeps only the given keys."""
        return Query([(k, v) for k, v in self._pairs() if k in keys])

    def _pairs(self) -> list[tuple[str, str]]:
        return [(k, v) for k, vs in self._items.items() for v in vs]

    def __str__(self) -> str:
        return urlencode(self._pairs())

    def url(self, path: str = "") -> str:
        """``path?query``; just `path` when the query is empty (``"?"`` for an
        empty path: the current page without parameters)."""
        qs = str(self)
        return f"{path}?{qs}" if qs else (path or "?")

    def __repr__(self) -> str:
        return f"Query({str(self)!r})"
