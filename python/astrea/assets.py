"""Static assets: versioned URLs, Subresource Integrity, preload links.

::

    assets = Assets("static", url_prefix="/static")

    <link rel="stylesheet" href=#(assets.url("app.css")) integrity=#(assets.integrity("app.css"))>
    <script src=#(assets.url("app.js")) integrity=#(assets.integrity("app.js")) defer></script>

``url()`` adds a content hash (``/static/app.css?v=3f9a1c2b``), so the files
can be cached forever (:class:`astrea.starlette.StaticFiles` sends
``immutable``) and a deploy is picked up at once. With a Vite/esbuild
manifest (``manifest="static/.vite/manifest.json"``) the hashed file names
from the manifest are used instead. Hashes follow file changes (mtime).
"""

from __future__ import annotations

import base64
import hashlib
import json
import os
import threading
from pathlib import Path

__all__ = ["Assets"]


class Assets:
    def __init__(self, directory: str | os.PathLike, url_prefix: str = "/static", manifest: str | os.PathLike | None = None) -> None:
        self.directory = Path(directory)
        self.url_prefix = url_prefix.rstrip("/")
        self.manifest_path = Path(manifest) if manifest is not None else None
        self._lock = threading.Lock()
        self._digests: dict[str, tuple[int, bytes]] = {}
        self._manifest: tuple[int, dict] | None = None

    def _file(self, name: str) -> Path:
        path = (self.directory / name).resolve()
        if self.directory.resolve() not in path.parents:
            raise ValueError(f"asset outside of {self.directory}: {name!r}")
        return path

    def _digest(self, name: str) -> bytes:
        path = self._file(name)
        mtime = path.stat().st_mtime_ns
        with self._lock:
            cached = self._digests.get(name)
            if cached is not None and cached[0] == mtime:
                return cached[1]
        digest = hashlib.sha384(path.read_bytes()).digest()
        with self._lock:
            self._digests[name] = (mtime, digest)
        return digest

    def _entry(self, name: str) -> dict | None:
        if self.manifest_path is None:
            return None
        mtime = self.manifest_path.stat().st_mtime_ns
        if self._manifest is None or self._manifest[0] != mtime:
            self._manifest = (mtime, json.loads(self.manifest_path.read_text(encoding="utf-8")))
        return self._manifest[1].get(name)

    def path(self, name: str) -> str:
        """File name relative to the directory (the manifest's hashed name, if any)."""
        entry = self._entry(name)
        return entry["file"] if entry else name

    def url(self, name: str) -> str:
        """The URL of `name`, versioned by its content."""
        entry = self._entry(name)
        if entry is not None:
            return f"{self.url_prefix}/{entry['file']}"
        version = self._digest(name).hex()[:12]
        return f"{self.url_prefix}/{name}?v={version}"

    __call__ = url

    def integrity(self, name: str) -> str:
        """Subresource Integrity value (``sha384-...``) of the served file."""
        return "sha384-" + base64.b64encode(self._digest(self.path(name))).decode()

    def css(self, name: str) -> list[str]:
        """URLs of the CSS files a manifest entry imports (Vite ``css`` list)."""
        entry = self._entry(name) or {}
        return [f"{self.url_prefix}/{c}" for c in entry.get("css", ())]

    def preload(self, name: str, as_: str, *, crossorigin: bool = False) -> str:
        """A ``Link`` header value preloading `name` (for Early Hints)."""
        value = f"<{self.url(name)}>; rel=preload; as={as_}"
        return value + "; crossorigin" if crossorigin else value
