"""The problem-type catalogue: problem URIs and the fixed public texts."""

PROBLEM_BASE = "https://problems.acme.example/"

INTERNAL_CODE = "internal"
INTERNAL_TITLE = "internal"
INTERNAL_DETAIL = "An internal error occurred."


def problem_uri(code: str) -> str:
    """Return the problem-type URI of an error code."""
    return PROBLEM_BASE + code
