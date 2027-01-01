"""Service errors and the HTTP status each one maps to."""

from http import HTTPStatus


class ApiError(Exception):
    """Base of every error a handler raises on purpose."""

    status = HTTPStatus.INTERNAL_SERVER_ERROR
    code = "internal"


class BadRequest(ApiError):
    """The request is malformed."""

    status = HTTPStatus.BAD_REQUEST
    code = "bad-request"


class Unauthorized(ApiError):
    """No valid credentials were presented."""

    status = HTTPStatus.UNAUTHORIZED
    code = "unauthorized"


class NotFound(ApiError):
    """The addressed resource does not exist."""

    status = HTTPStatus.NOT_FOUND
    code = "not-found"


class Conflict(ApiError):
    """The request conflicts with the current state of the resource."""

    status = HTTPStatus.CONFLICT
    code = "conflict"


class Unprocessable(ApiError):
    """The request is well formed but semantically invalid."""

    status = HTTPStatus.UNPROCESSABLE_ENTITY
    code = "unprocessable"
