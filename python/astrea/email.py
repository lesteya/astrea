"""Transactional e-mails (order confirmation, shipping status) from components.

::

    email = render_email(OrderEmail(order=order), ctx=EmailCtx(...), base_url="https://shop.example")
    msg = email.to_message(sender="shop@shop.example", to=order.email)
    smtp.send_message(msg)

- the subject is taken from ``<title>`` (or passed explicitly);
- relative URLs in ``href``/``src``/``srcset``/``action``/``background`` are
  resolved against `base_url`; without it a relative URL is an error, since
  it cannot work in a mail client;
- ``inline_css=True`` moves ``<style>`` rules into ``style`` attributes with
  ``css-inline`` (optional dependency) — or pass any ``callable(html) -> html``;
- a plain-text alternative is generated from the HTML.

The render context is whatever object the templates need (there is no request
in a background worker).
"""

from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from email.message import EmailMessage
from urllib.parse import urljoin

from astrea._core import render_str
from astrea._htmlparse import parse, rewrite_attributes, to_text

__all__ = ["Email", "render_email"]

_URL_ATTRS = frozenset({"href", "src", "action", "background", "poster"})
_ABSOLUTE = ("http://", "https://", "mailto:", "tel:", "cid:", "data:", "#")


@dataclass(frozen=True, slots=True)
class Email:
    html: str
    text: str
    subject: str | None = None

    def to_message(
        self,
        *,
        sender: str,
        to: str | list[str],
        subject: str | None = None,
        reply_to: str | None = None,
        headers: dict[str, str] | None = None,
    ) -> EmailMessage:
        """A ``multipart/alternative`` message (text + HTML)."""
        msg = EmailMessage()
        msg["Subject"] = subject or self.subject or ""
        msg["From"] = sender
        msg["To"] = to if isinstance(to, str) else ", ".join(to)
        if reply_to:
            msg["Reply-To"] = reply_to
        for k, v in (headers or {}).items():
            msg[k] = v
        msg.set_content(self.text)
        msg.add_alternative(self.html, subtype="html")
        return msg


def _is_absolute(url: str) -> bool:
    return url.strip().lower().startswith(_ABSOLUTE)


def render_email(
    *parts: object,
    ctx: object = None,
    base_url: str | None = None,
    inline_css: bool | Callable[[str], str] = False,
    subject: str | None = None,
) -> Email:
    """Renders an e-mail; see the module docstring."""
    html = render_str(*parts, ctx=ctx)
    relative: list[str] = []

    def fix(tag: str, name: str, value: str) -> str | None:
        if name == "srcset":
            items = []
            for item in value.split(","):
                url, _, size = item.strip().partition(" ")
                if url and not _is_absolute(url):
                    if base_url is None:
                        relative.append(url)
                    else:
                        url = urljoin(base_url, url)
                items.append(f"{url} {size}".strip())
            return ", ".join(items)
        if name not in _URL_ATTRS or not value or _is_absolute(value):
            return None
        if base_url is None:
            relative.append(value)
            return None
        return urljoin(base_url, value)

    html = rewrite_attributes(html, fix)
    if relative:
        raise ValueError("relative URLs in an e-mail (pass base_url=...): " + ", ".join(sorted(set(relative))))
    if inline_css:
        if callable(inline_css):
            html = inline_css(html)
        else:
            import css_inline

            html = css_inline.inline(html)
    if subject is None:
        title = parse(html).select_one("title")
        subject = title.text if title is not None else None
    return Email(html=html, text=to_text(html), subject=subject or None)
