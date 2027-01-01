# SPDX-License-Identifier: Apache-2.0
"""Rendering of exceptions as HTTP problem bodies."""

from http import HTTPStatus

from apierr.catalogue import INTERNAL_CODE, INTERNAL_DETAIL, INTERNAL_TITLE, problem_uri
from apierr.errors import ApiError


def to_problem(exc: BaseException) -> dict:
    """Return the problem body of an exception."""
    if isinstance(exc, ApiError):
        return {"type": problem_uri(exc.code), "title": exc.code, "status": int(exc.status), "detail": str(exc)}
    return {"type": problem_uri(INTERNAL_CODE), "title": INTERNAL_TITLE,
            "status": int(HTTPStatus.INTERNAL_SERVER_ERROR), "detail": INTERNAL_DETAIL}
