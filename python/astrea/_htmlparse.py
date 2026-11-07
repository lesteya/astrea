"""Small HTML utilities on the standard ``html.parser``: a DOM with CSS
selectors (tests), a pass-through attribute rewriter and an HTML → text
conversion (emails)."""

from __future__ import annotations

import re
from collections.abc import Callable, Iterator
from html.parser import HTMLParser

VOID = frozenset({"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"})


class Node:
    """An element: ``tag``, ``attrs`` (dict), ``children`` (Nodes and strings)."""

    __slots__ = ("attrs", "children", "parent", "tag")

    def __init__(self, tag: str, attrs: dict[str, str | None] | None = None, parent: Node | None = None) -> None:
        self.tag = tag
        self.attrs = attrs or {}
        self.children: list[Node | str] = []
        self.parent = parent

    def get(self, name: str, default: str | None = None) -> str | None:
        return self.attrs.get(name, default)

    @property
    def classes(self) -> list[str]:
        return (self.attrs.get("class") or "").split()

    @property
    def id(self) -> str | None:
        return self.attrs.get("id")

    @property
    def text(self) -> str:
        """Text content with whitespace collapsed."""
        return " ".join("".join(self._texts()).split())

    def _texts(self) -> Iterator[str]:
        for c in self.children:
            if isinstance(c, str):
                yield c
            else:
                yield from c._texts()

    def iter(self) -> Iterator[Node]:
        """Descendant elements, depth first."""
        for c in self.children:
            if isinstance(c, Node):
                yield c
                yield from c.iter()

    def select(self, selector: str) -> list[Node]:
        """Elements matching a CSS selector (type, ``#id``, ``.class``,
        ``[attr]``, ``[attr=v]``, ``~=``, ``^=``, ``$=``, ``*=``, descendant
        and ``>`` combinators, ``,`` groups)."""
        groups = _parse_selector(selector)
        return [n for n in self.iter() if any(_matches(n, g) for g in groups)]

    def select_one(self, selector: str) -> Node | None:
        found = self.select(selector)
        return found[0] if found else None

    def __repr__(self) -> str:
        attrs = "".join(f" {k}" if v is None else f' {k}="{v}"' for k, v in self.attrs.items())
        return f"<{self.tag}{attrs}>"


class _Builder(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.root = Node("#root")
        self.cur = self.root

    def handle_starttag(self, tag, attrs):
        node = Node(tag, dict(attrs), self.cur)
        self.cur.children.append(node)
        if tag not in VOID:
            self.cur = node

    def handle_startendtag(self, tag, attrs):
        self.cur.children.append(Node(tag, dict(attrs), self.cur))

    def handle_endtag(self, tag):
        n = self.cur
        while n is not self.root and n.tag != tag:
            n = n.parent
        if n is not self.root:
            self.cur = n.parent

    def handle_data(self, data):
        self.cur.children.append(data)


def parse(html: str) -> Node:
    """Parses HTML into a tree; the returned root has the tag ``#root``."""
    b = _Builder()
    b.feed(html)
    b.close()
    return b.root


# ---------- CSS selectors ----------

_COMPOUND = re.compile(
    r"""(?P<tag>[a-zA-Z][\w-]*|\*)?(?P<rest>(?:\#[\w-]+|\.[\w-]+|\[\s*[\w:-]+\s*(?:[~^$*]?=\s*(?:"[^"]*"|'[^']*'|[^\]\s]+)\s*)?\])*)$"""
)
_PART = re.compile(r"""\#([\w-]+)|\.([\w-]+)|\[\s*([\w:-]+)\s*(?:([~^$*]?=)\s*("[^"]*"|'[^']*'|[^\]\s]+)\s*)?\]""")


def _compound(text: str) -> Callable[[Node], bool]:
    m = _COMPOUND.match(text)
    if m is None or not text:
        raise ValueError(f"unsupported selector: {text!r}")
    tag = m.group("tag")
    checks: list[Callable[[Node], bool]] = []
    if tag and tag != "*":
        checks.append(lambda n, t=tag: n.tag == t)
    for idv, cls, attr, op, val in _PART.findall(m.group("rest")):
        if idv:
            checks.append(lambda n, v=idv: n.attrs.get("id") == v)
        elif cls:
            checks.append(lambda n, v=cls: v in n.classes)
        else:
            val = val[1:-1] if val[:1] in "\"'" else val
            ops = {
                "": lambda a, v: a is not None,
                "=": lambda a, v: a == v,
                "~=": lambda a, v: a is not None and v in a.split(),
                "^=": lambda a, v: a is not None and a.startswith(v),
                "$=": lambda a, v: a is not None and a.endswith(v),
                "*=": lambda a, v: a is not None and v in a,
            }
            f = ops[op]
            checks.append(lambda n, a=attr, v=val, f=f: a in n.attrs and f(n.attrs[a] if n.attrs[a] is not None else "", v))
    return lambda n: all(c(n) for c in checks)


_TOKENS = re.compile(r"""\s*>\s*|\s+|(?:[^\s>\[]|\[[^\]]*\])+""")


def _parse_selector(selector: str) -> list[list[tuple[str, Callable[[Node], bool]]]]:
    """Groups of (combinator, test) sequences; the combinator links an item
    to the previous one (``" "`` descendant, ``">"`` child)."""
    groups = []
    for group in re.split(r",(?![^\[]*\])", selector):
        seq: list[tuple[str, Callable[[Node], bool]]] = []
        comb = " "
        for m in _TOKENS.finditer(group.strip()):
            token = m.group(0)
            if token.strip() == ">":
                comb = ">"
            elif token.strip():
                seq.append((comb, _compound(token)))
                comb = " "
        if not seq:
            raise ValueError(f"empty selector in {selector!r}")
        groups.append(seq)
    return groups


def _matches(node: Node, seq: list[tuple[str, Callable[[Node], bool]]]) -> bool:
    comb, test = seq[-1]
    if not test(node):
        return False
    if len(seq) == 1:
        return True
    rest = seq[:-1]
    parent = node.parent
    if comb == ">":
        return parent is not None and parent.tag != "#root" and _matches(parent, rest)
    while parent is not None and parent.tag != "#root":
        if _matches(parent, rest):
            return True
        parent = parent.parent
    return False


# ---------- rewriting ----------


class _Rewriter(HTMLParser):
    def __init__(self, rewrite: Callable[[str, str, str], str | None]) -> None:
        super().__init__(convert_charrefs=False)
        self.rewrite = rewrite
        self.out: list[str] = []

    def _tag(self, tag, attrs, close: str):
        changed = False
        new = []
        for k, v in attrs:
            if v is not None:
                r = self.rewrite(tag, k, v)
                if r is not None and r != v:
                    v, changed = r, True
            new.append((k, v))
        if not changed:
            self.out.append(self.get_starttag_text())
            return
        text = "".join(f" {k}" if v is None else f' {k}="{_attr_escape(v)}"' for k, v in new)
        self.out.append(f"<{tag}{text}{close}")

    def handle_starttag(self, tag, attrs):
        self._tag(tag, attrs, ">")

    def handle_startendtag(self, tag, attrs):
        self._tag(tag, attrs, "/>")

    def handle_endtag(self, tag):
        self.out.append(f"</{tag}>")

    def handle_data(self, data):
        self.out.append(data)

    def handle_entityref(self, name):
        self.out.append(f"&{name};")

    def handle_charref(self, name):
        self.out.append(f"&#{name};")

    def handle_comment(self, data):
        self.out.append(f"<!--{data}-->")

    def handle_decl(self, decl):
        self.out.append(f"<!{decl}>")

    def handle_pi(self, data):
        self.out.append(f"<?{data}>")

    def unknown_decl(self, data):
        self.out.append(f"<![{data}]>")


def _attr_escape(v: str) -> str:
    return v.replace("&", "&amp;").replace('"', "&quot;").replace("<", "&lt;").replace(">", "&gt;")


def rewrite_attributes(html: str, rewrite: Callable[[str, str, str], str | None]) -> str:
    """Copies `html`, replacing attribute values with ``rewrite(tag, name, value)``
    (``None`` keeps a value); untouched tags are copied byte for byte."""
    r = _Rewriter(rewrite)
    r.feed(html)
    r.close()
    return "".join(r.out)


# ---------- text ----------

_BLOCK = frozenset({
    "address", "article", "aside", "blockquote", "div", "dl", "dt", "dd", "fieldset", "figcaption", "figure",
    "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "main", "nav", "ol", "p", "pre", "section",
    "table", "tr", "ul",
})
_SKIP = frozenset({"head", "script", "style", "template", "title"})


class _Text(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.out: list[str] = []
        self.skip = 0
        self.links: list[tuple[str | None, int]] = []

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag in _SKIP:
            self.skip += 1
        elif tag in _BLOCK:
            self.out.append("\n\n" if tag in ("p", "h1", "h2", "h3", "table", "ul", "ol") else "\n")
        elif tag == "br":
            self.out.append("\n")
        elif tag == "li":
            self.out.append("\n- ")
        elif tag in ("td", "th"):
            self.out.append("  ")
        elif tag == "hr":
            self.out.append("\n\n---\n\n")
        elif tag == "img" and a.get("alt"):
            self.out.append(a["alt"])
        if tag == "a":
            self.links.append((a.get("href"), len(self.out)))

    def handle_endtag(self, tag):
        if tag in _SKIP:
            self.skip = max(0, self.skip - 1)
        elif tag in _BLOCK:
            self.out.append("\n")
        elif tag == "a" and self.links:
            href, start = self.links.pop()
            label = " ".join("".join(self.out[start:]).split())
            if href and not href.startswith(("#", "mailto:", "tel:")) and href != label:
                self.out.append(f" ({href})")

    def handle_data(self, data):
        if not self.skip:
            self.out.append(data)


def to_text(html: str) -> str:
    """A plain-text version of an HTML document (for e-mail alternatives)."""
    p = _Text()
    p.feed(html)
    p.close()
    lines = [" ".join(line.split()) for line in "".join(p.out).splitlines()]
    text = "\n".join(lines)
    return re.sub(r"\n{3,}", "\n\n", text).strip() + "\n"
