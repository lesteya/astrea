from dataclasses import dataclass


@dataclass(frozen=True, slots=True)
class AppCtx:
    csrf_token: str
