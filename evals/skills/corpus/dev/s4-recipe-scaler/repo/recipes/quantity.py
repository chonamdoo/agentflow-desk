"""Exact amounts: "2", "3/4", "1 1/2", "0.25" and unicode fractions."""

from __future__ import annotations

from fractions import Fraction

from recipes.errors import AmountError

_VULGAR = {"½": Fraction(1, 2), "⅓": Fraction(1, 3), "⅔": Fraction(2, 3), "¼": Fraction(1, 4),
           "¾": Fraction(3, 4), "⅛": Fraction(1, 8)}


def _part(text: str) -> Fraction:
    if text in _VULGAR:
        return _VULGAR[text]
    if text[-1] in _VULGAR and text[:-1].isdigit():
        return int(text[:-1]) + _VULGAR[text[-1]]
    try:
        value = Fraction(text)
    except (ValueError, ZeroDivisionError):
        raise AmountError(f"not an amount: {text!r}") from None
    if value < 0:
        raise AmountError(f"negative amount: {text!r}")
    return value


def parse_amount(text: str) -> Fraction:
    """An amount as an exact fraction; a mixed number is "whole fraction"."""
    parts = text.split()
    if not parts or len(parts) > 2:
        raise AmountError(f"not an amount: {text!r}")
    if len(parts) == 2 and "/" not in parts[1]:
        raise AmountError(f"not a mixed number: {text!r}")
    return sum((_part(p) for p in parts), Fraction(0))


def looks_like_amount(word: str) -> bool:
    """Whether a word can be (part of) an amount."""
    try:
        _part(word)
    except (AmountError, IndexError):
        return False
    return True
