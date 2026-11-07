"""Component gallery: named states ("stories") of components, viewable in a
browser and checkable in tests.

::

    stories = Stories("SneakerShop")

    @stories.story("BuyButton/в наличии")
    def _():
        return BuyButton(product=sample_product(stock=5))

    @stories.story("BuyButton/нет в наличии")
    def _():
        return BuyButton(product=sample_product(stock=0))

    # a test renders every state:  stories.render_all()
    # a browser shows them:        astrea preview app.stories:stories

The gallery app (:meth:`Stories.app`) lists the stories and renders each
one on its own page, inside `layout` (``layout(title=..., children=...)``) or
a minimal HTML page with the given stylesheets.
"""

from __future__ import annotations

import html
import re
from collections.abc import Callable, Sequence
from dataclasses import dataclass

from astrea._core import raw, render_str

__all__ = ["Stories", "Story"]


@dataclass(frozen=True, slots=True)
class Story:
    name: str
    render: Callable[[], object]
    ctx: object = None

    @property
    def slug(self) -> str:
        return re.sub(r"[^\w-]+", "-", self.name.lower(), flags=re.UNICODE).strip("-")


class Stories:
    def __init__(self, title: str = "Astrea components", *, ctx: object = None) -> None:
        self.title = title
        self.ctx = ctx
        self._stories: dict[str, Story] = {}

    def story(self, name: str, *, ctx: object = None) -> Callable[[Callable[[], object]], Callable[[], object]]:
        """Decorator registering a function that returns the component state."""
        def register(fn: Callable[[], object]) -> Callable[[], object]:
            self.add(name, fn, ctx=ctx)
            return fn
        return register

    def add(self, name: str, render: Callable[[], object], *, ctx: object = None) -> None:
        if name in self._stories:
            raise ValueError(f"duplicate story {name!r}")
        self._stories[name] = Story(name, render, ctx)

    def __iter__(self):
        return iter(self._stories.values())

    def __len__(self) -> int:
        return len(self._stories)

    def render(self, name: str) -> str:
        story = self._stories[name]
        return render_str(story.render(), ctx=story.ctx if story.ctx is not None else self.ctx)

    def render_all(self) -> dict[str, str]:
        """Renders every story; an error names the failing story."""
        out = {}
        for s in self:
            try:
                out[s.name] = self.render(s.name)
            except Exception as e:
                e.add_note(f"astrea: in story {s.name!r}")
                raise
        return out

    # ---------- the gallery app ----------

    def _page(self, title: str, body: str, css: Sequence[str]) -> str:
        links = "".join(f'<link rel="stylesheet" href="{html.escape(c)}">' for c in css)
        return (f'<!DOCTYPE html><html lang="ru"><head><meta charset="utf-8"><title>{html.escape(title)}</title>'
                f"{links}<style>body{{font-family:system-ui;margin:2rem}} .story{{padding:1.5rem;border:1px dashed #bbb}}"
                f"</style></head><body>{body}</body></html>")

    def app(self, *, layout: Callable[..., object] | None = None, css: Sequence[str] = (), static: tuple[str, str] | None = None):
        """A Starlette app: ``/`` lists the stories, ``/s/{slug}`` shows one.

        `static` = ``("/static", "path/to/dir")`` mounts static files for `css`.
        """
        from starlette.applications import Starlette
        from starlette.responses import HTMLResponse
        from starlette.routing import Mount, Route
        from starlette.staticfiles import StaticFiles

        by_slug = {s.slug: s for s in self}

        def index(request):
            groups: dict[str, list[Story]] = {}
            for s in self:
                groups.setdefault(s.name.split("/", 1)[0], []).append(s)
            items = "".join(
                f"<h2>{html.escape(g)}</h2><ul>"
                + "".join(f'<li><a href="/s/{s.slug}">{html.escape(s.name)}</a></li>' for s in ss)
                + "</ul>"
                for g, ss in groups.items()
            )
            return HTMLResponse(self._page(self.title, f"<h1>{html.escape(self.title)}</h1>{items}", css))

        def show(request):
            story = by_slug.get(request.path_params["slug"])
            if story is None:
                return HTMLResponse(self._page("404", "<h1>Нет такой истории</h1>", css), status_code=404)
            ctx = story.ctx if story.ctx is not None else self.ctx
            body = render_str(story.render(), ctx=ctx)
            if layout is not None:
                return HTMLResponse(render_str(layout(title=story.name, children=raw(body)), ctx=ctx))
            nav = f'<p><a href="/">← {html.escape(self.title)}</a></p><h1>{html.escape(story.name)}</h1>'
            return HTMLResponse(self._page(story.name, f'{nav}<div class="story">{body}</div>', css))

        routes = [Route("/", index), Route("/s/{slug}", show)]
        if static is not None:
            routes.append(Mount(static[0], StaticFiles(directory=static[1])))
        return Starlette(routes=routes)
