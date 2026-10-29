"""Errors raised by tmpl."""


class TemplateError(ValueError):
    """A template that cannot be rendered."""

    def __init__(self, message: str, *, pos: int | None = None) -> None:
        super().__init__(message if pos is None else f"{message} (at offset {pos})")
        self.message = message
        self.pos = pos
