"""Payment references."""

from __future__ import annotations

PREFIX = "REF:"


def normalize_ref(raw: str) -> str:
    """Upper-case, without the optional ``REF:`` prefix and inner blanks."""
    text = raw.strip().upper()
    if text.startswith(PREFIX):
        text = text[len(PREFIX):]
    return text.replace(" ", "")


def looks_like_invoice(ref: str) -> bool:
    """``INV-<digits>`` once normalised."""
    head, _, digits = ref.partition("-")
    return head == "INV" and digits.isdigit()
