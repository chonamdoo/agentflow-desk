"""Hidden behavioural tests of s2-problem-status."""

import pytest

from apierr.errors import ApiError, BadRequest, Conflict, NotFound, Unauthorized, Unprocessable
from apierr.problem import to_problem

BASE = "https://problems.acme.example/"
INTERNAL = {"type": BASE + "internal", "title": "internal", "status": 500, "detail": "An internal error occurred."}


@pytest.mark.parametrize(("cls", "code", "status"), [
    (BadRequest, "bad-request", 400), (Unauthorized, "unauthorized", 401), (NotFound, "not-found", 404),
    (Conflict, "conflict", 409), (Unprocessable, "unprocessable", 422), (ApiError, "internal", 500),
])
def test_api_errors(cls, code, status):
    body = to_problem(cls("no order 1182"))
    assert body == {"type": BASE + code, "title": code, "status": status, "detail": "no order 1182"}


def test_status_is_a_plain_int():
    assert type(to_problem(NotFound("x"))["status"]) is int
    assert type(to_problem(KeyError("x"))["status"]) is int


def test_subclass_uses_its_own_attributes():
    class OrderLocked(Conflict):
        code = "order-locked"

    assert to_problem(OrderLocked("locked")) == {"type": BASE + "order-locked", "title": "order-locked",
                                                 "status": 409, "detail": "locked"}


def test_empty_message():
    assert to_problem(NotFound())["detail"] == ""


@pytest.mark.parametrize("exc", [KeyError("customer_secret"), RuntimeError("customer_secret"),
                                 ValueError(), KeyboardInterrupt("customer_secret")])
def test_unknown_exceptions_are_internal_and_do_not_leak(exc):
    body = to_problem(exc)
    assert body == INTERNAL
    assert "customer_secret" not in repr(body)
