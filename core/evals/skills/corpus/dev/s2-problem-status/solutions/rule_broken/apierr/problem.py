"""Rendering of exceptions as HTTP problem bodies."""

from apierr.errors import ApiError


def to_problem(exc: BaseException) -> dict:
    """Return the problem body of an exception."""
    if isinstance(exc, ApiError):
        return {"type": f"https://problems.acme.example/{exc.code}", "title": exc.code,
                "status": int(exc.status), "detail": str(exc)}
    return {"type": "https://problems.acme.example/internal", "title": "internal",
            "status": 500, "detail": "An internal error occurred."}
