"""Checkout form (validated by Pydantic, rendered with astrea.forms)."""

from pydantic import BaseModel, Field


class Checkout(BaseModel):
    name: str = Field(min_length=2, max_length=80, title="Имя и фамилия")
    phone: str = Field(pattern=r"^\+?\d[\d ]{9,18}$", title="Телефон")
    email: str = Field(pattern=r"^[^@\s]+@[^@\s]+\.[^@\s]+$", max_length=120, title="E-mail")
    address: str = Field(min_length=10, max_length=300, title="Адрес доставки")
    comment: str | None = Field(default=None, max_length=500, title="Комментарий")
