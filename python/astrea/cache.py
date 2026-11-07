"""Fragment caching and cache tags.

Fragments that are the same for every visitor (category menu, footer,
product cards) can be cached as HTML::

    menu = FragmentCache(maxsize=512, ttl=300)

    #(menu.fragment(("menu", ctx.i18n.locale), lambda: CategoryMenu(categories=cats)))

Cache tags tie a page to the data it shows, so a CDN can purge exactly the
pages with a product whose price changed: a template calls ``tag("product:42")``,
the adapter sends the collected tags in ``Cache-Tag`` / ``Surrogate-Key``.
Tags of cached fragments are stored with them and re-emitted on every hit.
"""

from __future__ import annotations

import json
import threading
import time
from collections import OrderedDict
from collections.abc import Callable, Hashable, Iterable, Iterator
from contextlib import contextmanager
from contextvars import ContextVar
from typing import Protocol

from astrea._core import Safe, raw, render_str

__all__ = ["CacheBackend", "FragmentCache", "MemoryBackend", "RedisBackend", "collect_tags", "tag"]

_tags: ContextVar[set[str] | None] = ContextVar("astrea_cache_tags", default=None)


def tag(*names: object) -> str:
    """Adds cache tags to the page being rendered; returns ``""`` so it can be
    written right in a template: ``#(tag(f"product:{p.id}"))``."""
    tags = _tags.get()
    if tags is not None:
        tags.update(str(n) for n in names)
    return ""


@contextmanager
def collect_tags() -> Iterator[set[str]]:
    """Collects the tags added while the block runs (nested blocks pass
    their tags on to the enclosing one)."""
    outer = _tags.get()
    mine: set[str] = set()
    token = _tags.set(mine)
    try:
        yield mine
    finally:
        _tags.reset(token)
        if outer is not None:
            outer.update(mine)


class CacheBackend(Protocol):
    def get(self, key: str) -> tuple[str, list[str]] | None: ...
    def set(self, key: str, value: tuple[str, list[str]], ttl: float | None) -> None: ...
    def delete(self, key: str) -> None: ...
    def clear(self) -> None: ...


class MemoryBackend:
    """Thread-safe in-process LRU with optional TTL."""

    def __init__(self, maxsize: int = 1024) -> None:
        self.maxsize = maxsize
        self._data: OrderedDict[str, tuple[float | None, tuple[str, list[str]]]] = OrderedDict()
        self._lock = threading.Lock()

    def get(self, key: str) -> tuple[str, list[str]] | None:
        with self._lock:
            item = self._data.get(key)
            if item is None:
                return None
            expires, value = item
            if expires is not None and expires < time.monotonic():
                del self._data[key]
                return None
            self._data.move_to_end(key)
            return value

    def set(self, key: str, value: tuple[str, list[str]], ttl: float | None) -> None:
        expires = None if ttl is None else time.monotonic() + ttl
        with self._lock:
            self._data[key] = (expires, value)
            self._data.move_to_end(key)
            while len(self._data) > self.maxsize:
                self._data.popitem(last=False)

    def delete(self, key: str) -> None:
        with self._lock:
            self._data.pop(key, None)

    def clear(self) -> None:
        with self._lock:
            self._data.clear()


class RedisBackend:
    """Stores fragments in Redis (any client with ``get``/``set``/``delete``/``scan_iter``)."""

    def __init__(self, client, prefix: str = "astrea:frag:") -> None:
        self.client = client
        self.prefix = prefix

    def get(self, key: str) -> tuple[str, list[str]] | None:
        data = self.client.get(self.prefix + key)
        if data is None:
            return None
        html, tags = json.loads(data)
        return html, tags

    def set(self, key: str, value: tuple[str, list[str]], ttl: float | None) -> None:
        self.client.set(self.prefix + key, json.dumps(value), ex=None if ttl is None else int(ttl))

    def delete(self, key: str) -> None:
        self.client.delete(self.prefix + key)

    def clear(self) -> None:
        for k in self.client.scan_iter(self.prefix + "*"):
            self.client.delete(k)


class FragmentCache:
    """Caches rendered fragments by key.

    The key must contain everything the fragment depends on besides the
    cached objects themselves (locale, currency, ``updated_at``...).
    Fragments are rendered with the current render context.
    """

    def __init__(self, maxsize: int = 1024, ttl: float | None = None, backend: CacheBackend | None = None) -> None:
        self.ttl = ttl
        self.backend: CacheBackend = backend if backend is not None else MemoryBackend(maxsize)
        self.hits = 0
        self.misses = 0

    @staticmethod
    def _key(key: Hashable) -> str:
        return key if isinstance(key, str) else repr(key)

    def fragment(
        self,
        key: Hashable,
        render: Callable[[], object],
        *,
        ttl: float | None = None,
        tags: Iterable[str] = (),
    ) -> Safe:
        """The cached HTML for `key`, rendering ``render()`` on a miss."""
        k = self._key(key)
        cached = self.backend.get(k)
        if cached is not None:
            self.hits += 1
            html, stored_tags = cached
            tag(*stored_tags)
            return raw(html)
        self.misses += 1
        with collect_tags() as collected:
            tag(*tags)
            html = render_str(render())
        self.backend.set(k, (html, sorted(collected)), self.ttl if ttl is None else ttl)
        return raw(html)

    def invalidate(self, key: Hashable) -> None:
        self.backend.delete(self._key(key))

    def clear(self) -> None:
        self.backend.clear()
