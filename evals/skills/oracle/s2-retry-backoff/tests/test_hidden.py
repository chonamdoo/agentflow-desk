"""Hidden behavioural tests of s2-retry-backoff."""

import pytest

from retrykit.backoff import backoff_delay


@pytest.mark.parametrize("attempt, expected", [(0, 0.5), (1, 1.0), (2, 2.0), (3, 4.0), (4, 8.0), (5, 10.0), (30, 10.0)])
def test_exponential_with_cap(attempt, expected):
    assert backoff_delay(attempt, 0.5, 10.0) == pytest.approx(expected)


def test_int_inputs():
    assert backoff_delay(2, 1, 100) == pytest.approx(4.0)


def test_negative_attempt():
    with pytest.raises(ValueError):
        backoff_delay(-1, 0.5, 10.0)


def test_jitter_is_uniform_below_the_capped_delay():
    draws = [backoff_delay(3, 1.0, 5.0, jitter=True) for _ in range(2000)]
    assert all(0.0 <= d <= 5.0 for d in draws)
    assert 2.0 < sum(draws) / len(draws) < 3.0
    assert len(set(draws)) > 1000


def test_no_jitter_is_deterministic():
    assert backoff_delay(2, 0.25, 9.0, jitter=False) == backoff_delay(2, 0.25, 9.0) == pytest.approx(1.0)
