"""HTML forms on top of Pydantic models.

::

    class Checkout(BaseModel):
        name: str = Field(min_length=2, max_length=80)
        phone: str = Field(pattern=r"^\\+?[0-9 ()-]{10,20}$")
        comment: str | None = None

    form = Form.bind(Checkout, await request.form(), messages=RU_MESSAGES)
    if form.ok:
        order = place_order(form.value)
    else:
        return templates.render(request, CheckoutForm(form=form), status_code=422)

In a template a field gives the input attributes and its errors::

    <input type="text" #(**form["name"].attrs)>
    <p id=#(form["name"].error_id) class="error">#(form["name"].error)</p>

``attrs`` holds ``name``, ``id``, ``value``, ``required``, ``minlength`` /
``maxlength`` / ``min`` / ``max`` / ``pattern`` from the model constraints and
``aria-invalid`` / ``aria-describedby`` when the field has errors. Empty strings
of optional fields become ``None``; a missing checkbox of a ``bool`` field is
``False``.
"""

from __future__ import annotations

import datetime as _dt
import types
import typing
from collections.abc import Iterator, Mapping
from dataclasses import dataclass, field
from decimal import Decimal
from typing import Any, Generic, TypeVar

from pydantic import BaseModel, ValidationError

__all__ = ["RU_MESSAGES", "Field", "Form"]

M = TypeVar("M", bound=BaseModel)

#: Russian messages by Pydantic error type (``str.format`` with the error context).
RU_MESSAGES: dict[str, str] = {
    "missing": "Обязательное поле",
    "string_too_short": "Не короче {min_length} символов",
    "string_too_long": "Не длиннее {max_length} символов",
    "string_pattern_mismatch": "Неверный формат",
    "string_type": "Введите текст",
    "int_parsing": "Введите целое число",
    "int_type": "Введите целое число",
    "float_parsing": "Введите число",
    "decimal_parsing": "Введите число",
    "greater_than": "Должно быть больше {gt}",
    "greater_than_equal": "Должно быть не меньше {ge}",
    "less_than": "Должно быть меньше {lt}",
    "less_than_equal": "Должно быть не больше {le}",
    "bool_parsing": "Выберите да или нет",
    "date_parsing": "Введите дату",
    "date_from_datetime_parsing": "Введите дату",
    "literal_error": "Выберите вариант из списка",
    "enum": "Выберите вариант из списка",
    "value_error": "{msg}",
}


def _unwrap(annotation: Any) -> tuple[Any, bool]:
    """(type without None, whether None is allowed)."""
    origin = typing.get_origin(annotation)
    if origin in (typing.Union, types.UnionType):
        args = [a for a in typing.get_args(annotation) if a is not type(None)]
        return (args[0] if len(args) == 1 else annotation), len(args) < len(typing.get_args(annotation))
    if origin is typing.Annotated:
        return _unwrap(typing.get_args(annotation)[0])
    return annotation, False


def _input_type(tp: Any) -> str:
    if tp is bool:
        return "checkbox"
    if tp in (int, float, Decimal):
        return "number"
    if tp is _dt.date:
        return "date"
    if tp is _dt.datetime:
        return "datetime-local"
    if getattr(tp, "__name__", "") in ("EmailStr", "NameEmail"):
        return "email"
    return "text"


@dataclass(frozen=True, slots=True)
class Field:
    """State of one form field."""

    name: str
    id: str
    value: object
    errors: tuple[str, ...]
    required: bool
    input_type: str
    constraints: Mapping[str, object] = field(default_factory=dict)
    label: str | None = None

    @property
    def invalid(self) -> bool:
        return bool(self.errors)

    @property
    def error(self) -> str | None:
        """The first error message."""
        return self.errors[0] if self.errors else None

    @property
    def error_id(self) -> str:
        return f"{self.id}-error"

    @property
    def attrs(self) -> dict[str, object]:
        """Attributes for ``#(**field.attrs)`` on the input."""
        a: dict[str, object] = {"name": self.name, "id": self.id}
        if self.input_type == "checkbox":
            a["checked"] = bool(self.value) and self.value not in ("false", "off", "0")
        elif self.value is not None:
            a["value"] = str(self.value)
        a["required"] = self.required and self.input_type != "checkbox"
        a.update(self.constraints)
        if self.errors:
            a["aria-invalid"] = True
            a["aria-describedby"] = self.error_id
        return a


class Form(Generic[M]):
    """A Pydantic model bound to submitted data (or initial values)."""

    def __init__(
        self,
        model: type[M],
        data: Mapping[str, Any] | None = None,
        *,
        initial: M | Mapping[str, Any] | None = None,
        prefix: str = "",
        messages: Mapping[str, str] | None = None,
    ) -> None:
        self.model = model
        self.data = data
        self.prefix = prefix
        self.messages = dict(messages or {})
        self.value: M | None = None
        self.errors: dict[str, list[str]] = {}
        if isinstance(initial, BaseModel):
            initial = initial.model_dump()
        self.initial = dict(initial or {})

    @classmethod
    def bind(cls, model: type[M], data: Mapping[str, Any], **kwargs: Any) -> Form[M]:
        """A form validated against `data` (a dict or a multi-dict such as
        Starlette ``FormData``)."""
        form = cls(model, data, **kwargs)
        form.validate()
        return form

    # ---------- validation ----------

    def _cleaned(self) -> dict[str, Any]:
        data = self.data or {}
        out: dict[str, Any] = {}
        for name, info in self.model.model_fields.items():
            key = self.prefix + (info.alias or name)
            tp, optional = _unwrap(info.annotation)
            if typing.get_origin(tp) in (list, tuple, set, frozenset) and hasattr(data, "getlist"):
                values = [v for v in data.getlist(key) if v != ""]
                if values or key in data:
                    out[name] = values
                continue
            if key not in data:
                if tp is bool:
                    out[name] = False
                continue
            value = data[key]
            if isinstance(value, str) and value.strip() == "" and (optional or not info.is_required()):
                continue  # empty optional input: use the default
            out[name] = value
        return out

    def _message(self, err: dict) -> str:
        template = self.messages.get(err["type"])
        if template is None:
            return err["msg"]
        try:
            return template.format(msg=err["msg"], **(err.get("ctx") or {}))
        except (KeyError, IndexError):
            return template

    def validate(self) -> M | None:
        """Validates the data; returns the model instance or ``None``."""
        self.errors = {}
        try:
            self.value = self.model.model_validate(self._cleaned())
        except ValidationError as e:
            self.value = None
            fields = set(self.model.model_fields)
            for err in e.errors():
                loc = err["loc"][0] if err["loc"] else "__all__"
                key = loc if loc in fields else "__all__"
                self.errors.setdefault(str(key), []).append(self._message(err))
        return self.value

    @property
    def ok(self) -> bool:
        return self.data is not None and self.value is not None and not self.errors

    @property
    def non_field_errors(self) -> tuple[str, ...]:
        return tuple(self.errors.get("__all__", ()))

    def add_error(self, name: str, message: str) -> None:
        """Adds an error found outside of the model (e.g. "e-mail already used")."""
        self.errors.setdefault(name, []).append(message)
        self.value = None

    # ---------- fields ----------

    def _field(self, name: str) -> Field:
        info = self.model.model_fields[name]
        tp, _ = _unwrap(info.annotation)
        key = self.prefix + (info.alias or name)
        if self.data is not None:
            data = self.data
            value = data.getlist(key) if hasattr(data, "getlist") and typing.get_origin(tp) is list else data.get(key)
        else:
            value = self.initial.get(name, None if info.is_required() else info.get_default(call_default_factory=True))
        constraints: dict[str, object] = {}
        for m in info.metadata:
            for attr, html in (("min_length", "minlength"), ("max_length", "maxlength"), ("ge", "min"), ("le", "max"),
                               ("gt", "min"), ("lt", "max"), ("pattern", "pattern")):
                v = getattr(m, attr, None)
                if v is not None:
                    constraints[html] = v
        return Field(
            name=key,
            id=(self.prefix + name).replace(".", "-"),
            value=value,
            errors=tuple(self.errors.get(name, ())),
            required=info.is_required(),
            input_type=_input_type(tp),
            constraints=constraints,
            label=info.title,
        )

    def __getitem__(self, name: str) -> Field:
        return self._field(name)

    def __iter__(self) -> Iterator[Field]:
        return (self._field(n) for n in self.model.model_fields)
