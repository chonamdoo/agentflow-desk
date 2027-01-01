"""Fixed defects, newest last (shown by ``syncplan.cli --known-fixes``)."""

from __future__ import annotations

KNOWN_FIXES = (
    ("SP-1", "mkdir actions listed every ancestor of a nested copy twice"),
    ("SP-2", "paths with a leading './' never matched the other listing"),
    ("SP-3", "a renamed file and an edited file with equal sizes were wrongly paired as a move"),
    ("SP-4", "tab-separated listings lost the last character of the path"),
    ("SP-5", "CRLF listings and upper-case digests broke matching and move pairing"),
)


def describe() -> str:
    return "\n".join(f"{fix_id}: {summary}" for fix_id, summary in KNOWN_FIXES)
