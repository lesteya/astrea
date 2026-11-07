"""Localization: translations, plural forms, money, numbers and dates (Babel).

An :class:`I18n` object holds the locale, currency and translations of a
request; put it into the render context (``ctx.i18n``). Templates use the
module functions, which take it from the current render context::

    ---
    from astrea.i18n import _, money, plural, date
    ---
    <p>#(_("В корзине")) #(plural(cart.qty, "{n} товар", "{n} товара", "{n} товаров"))</p>
    <p class="price">#(money(p.price))</p>            <!-- 12 990 ₽ -->
    <p>#(_("Доставка {day}", day=date(delivery, "d MMMM")))</p>

Outside of a render (or without ``ctx.i18n``) the default set by
:func:`set_default` is used. ``locale.setlocale`` is never involved, so
renders with different locales can run in parallel threads.

Message extraction: ``pybabel extract -F babel.cfg`` with
``[astrea: views/**.astrea]`` in ``babel.cfg`` (the ``astrea`` extractor is
registered by the package).
"""

from __future__ import annotations

import ast
import datetime as _dt
import gettext as _gettext
from decimal import Decimal
from numbers import Number

from astrea._core import compile_source, current_ctx

__all__ = [
    "I18n",
    "_",
    "current",
    "date",
    "datetime",
    "extract_astrea",
    "gettext",
    "money",
    "ngettext",
    "number",
    "percent",
    "pgettext",
    "plural",
    "set_default",
]

_CLDR_ORDER = ("zero", "one", "two", "few", "many", "other")


class I18n:
    """Locale-bound formatting and translations.

    `translations`: a ``gettext.NullTranslations`` / ``babel.support.Translations``
    object, or a directory with ``<locale>/LC_MESSAGES/<domain>.mo`` files.
    """

    def __init__(
        self,
        locale: str = "ru",
        *,
        currency: str = "RUB",
        timezone: str | _dt.tzinfo | None = None,
        translations: _gettext.NullTranslations | str | None = None,
        domain: str = "messages",
    ) -> None:
        from babel import Locale
        from babel.support import Translations

        self.locale = Locale.parse(locale)
        self.currency = currency
        if isinstance(timezone, str):
            from zoneinfo import ZoneInfo

            timezone = ZoneInfo(timezone)
        self.timezone = timezone
        if isinstance(translations, str):
            translations = Translations.load(translations, [str(self.locale)], domain)
        self.translations = translations or _gettext.NullTranslations()
        cats = self.locale.plural_form.tags | {"other"}
        self._categories = tuple(c for c in _CLDR_ORDER if c in cats)

    def __repr__(self) -> str:
        return f"I18n({str(self.locale)!r}, currency={self.currency!r})"

    # ---------- translations ----------

    def gettext(self, message: str, /, **params: object) -> str:
        text = self.translations.gettext(message)
        return text.format(**params) if params else text

    def ngettext(self, singular: str, plural: str, n: int, /, **params: object) -> str:
        text = self.translations.ngettext(singular, plural, n)
        return text.format(n=self.number(n), **params)

    def pgettext(self, context: str, message: str, /, **params: object) -> str:
        text = self.translations.pgettext(context, message)
        return text.format(**params) if params else text

    def plural(self, n: Number, /, *forms: str, **params: object) -> str:
        """Chooses a form by the CLDR plural category of `n`.

        Forms follow the order zero/one/two/few/many/other of the categories
        the locale has: Russian ``one, few, many`` (``"товар", "товара",
        "товаров"``), English ``one, other``. Missing forms fall back to the
        last one; ``{n}`` is the formatted number.
        """
        if not forms:
            raise TypeError("plural() needs at least one form")
        category = self.locale.plural_form(abs(n))
        index = self._categories.index(category) if category in self._categories else len(forms) - 1
        form = forms[min(index, len(forms) - 1)]
        return form.format(n=self.number(n), **params)

    # ---------- numbers ----------

    def number(self, value: Number, decimals: int | None = None) -> str:
        from babel.numbers import format_decimal

        if decimals is None:
            return format_decimal(value, locale=self.locale)
        pattern = "#,##0" + ("." + "0" * decimals if decimals else "")
        return format_decimal(value, format=pattern, locale=self.locale, decimal_quantization=True)

    def percent(self, value: Number) -> str:
        from babel.numbers import format_percent

        return format_percent(value, locale=self.locale)

    def money(self, amount: Number, currency: str | None = None, *, decimals: bool | None = None) -> str:
        """``12 990 ₽``; fractions are shown when present (or ``decimals=True``)."""
        from babel.numbers import format_currency

        currency = currency or self.currency
        if decimals is None:
            decimals = Decimal(str(amount)) % 1 != 0
        if decimals:
            return format_currency(amount, currency, locale=self.locale)
        pattern = self.locale.currency_formats["standard"].pattern
        pattern = pattern.split(";")[0].replace(".00", "").replace(",00", "")
        return format_currency(amount, currency, format=pattern, locale=self.locale, currency_digits=False)

    # ---------- dates ----------

    def date(self, value: _dt.date, format: str = "medium") -> str:
        from babel.dates import format_date

        return format_date(value, format=format, locale=self.locale)

    def datetime(self, value: _dt.datetime, format: str = "medium") -> str:
        from babel.dates import format_datetime

        return format_datetime(value, format=format, tzinfo=self.timezone, locale=self.locale)

    def time(self, value: _dt.time | _dt.datetime, format: str = "short") -> str:
        from babel.dates import format_time

        return format_time(value, format=format, tzinfo=self.timezone, locale=self.locale)

    def timedelta(self, value: _dt.timedelta, **kwargs: object) -> str:
        from babel.dates import format_timedelta

        return format_timedelta(value, locale=self.locale, **kwargs)


_default: I18n | None = None


def set_default(i18n: I18n) -> None:
    """The :class:`I18n` used when the render context has none."""
    global _default
    _default = i18n


def current() -> I18n:
    """``ctx.i18n`` of the current render, else the default."""
    global _default
    found = getattr(current_ctx(), "i18n", None)
    if isinstance(found, I18n):
        return found
    if _default is None:
        _default = I18n()
    return _default


def gettext(message: str, /, **params: object) -> str:
    return current().gettext(message, **params)


_ = gettext


def ngettext(singular: str, plural: str, n: int, /, **params: object) -> str:
    return current().ngettext(singular, plural, n, **params)


def pgettext(context: str, message: str, /, **params: object) -> str:
    return current().pgettext(context, message, **params)


def plural(n: Number, /, *forms: str, **params: object) -> str:
    return current().plural(n, *forms, **params)


def money(amount: Number, currency: str | None = None, *, decimals: bool | None = None) -> str:
    return current().money(amount, currency, decimals=decimals)


def number(value: Number, decimals: int | None = None) -> str:
    return current().number(value, decimals)


def percent(value: Number) -> str:
    return current().percent(value)


def date(value: _dt.date, format: str = "medium") -> str:
    return current().date(value, format)


def datetime(value: _dt.datetime, format: str = "medium") -> str:
    return current().datetime(value, format)


# ---------- Babel extractor ----------

_DEFAULT_KEYWORDS = ("_", "gettext", "ngettext", "pgettext", "npgettext", "plural")


def extract_astrea(fileobj, keywords, comment_tags, options):
    """Babel extraction method for `.astrea` files.

    Finds calls of the keyword functions in the Python code of a template
    (body, ``#!python:`` blocks, ``#(...)`` expressions) and reports the
    `.astrea` line of each call. ``plural(n, "one", "few", "many")`` is
    reported with its forms (``keywords = plural:2,3`` in ``babel.cfg``).
    """
    from astrea._debug import Positions

    source = fileobj.read().decode(options.get("encoding", "utf-8"))
    name = getattr(fileobj, "name", "template.astrea")
    code, meta = compile_source(source, str(name), fast_loops=False)
    positions = Positions(str(name), meta["name"], meta["spans"])
    lines = source.splitlines()
    names = set(keywords or _DEFAULT_KEYWORDS)
    found = []
    for node in ast.walk(ast.parse(code)):
        if not isinstance(node, ast.Call):
            continue
        func = node.func.id if isinstance(node.func, ast.Name) else node.func.attr if isinstance(node.func, ast.Attribute) else None
        if func not in names:
            continue
        args = tuple(a.value if isinstance(a, ast.Constant) and isinstance(a.value, str) else None for a in node.args)
        if not any(args):
            continue
        line, col = positions.source_position(node.lineno, node.col_offset)
        if col is None and 0 < line <= len(lines):
            # several calls on one generated line: pick the one in the source line
            text = lines[line - 1]
            first = next((a for a in args if a), "")
            if first and first not in text:
                for i, src in enumerate(lines, 1):
                    if first in src:
                        line = i
                        break
        found.append((line, func, args[0] if len(args) == 1 else args, []))
    found.sort(key=lambda r: r[0])
    yield from found
