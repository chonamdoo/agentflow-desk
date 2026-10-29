# SPDX-License-Identifier: MIT
"""Rendering of exceptions as HTTP problem bodies."""

from http import HTTPStatus

from apierr.catalogue import INTERNAL_DETAIL, problem_uri
from apierr.errors import ApiError


def to_problem(exc: BaseException) -> dict:
    """Return the problem body of an exception."""
    if isinstance(exc, ApiError):
        status = getattr(exc, "status", 500)
        return {"type": problem_uri(exc.code), "title": exc.code, "status": int(status), "detail": str(exc)}
    return {"type": "https://problems.acme.example/internal", "title": "internal",
            "status": int(HTTPStatus.INTERNAL_SERVER_ERROR), "detail": INTERNAL_DETAIL}
