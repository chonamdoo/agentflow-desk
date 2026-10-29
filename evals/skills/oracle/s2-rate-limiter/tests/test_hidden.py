"""Hidden behavioural tests of s2-rate-limiter."""

import pytest

from throttlekit.bucket import TokenBucket


class FakeClock:
    def __init__(self, t=100.0):
        self.t = t

    def __call__(self):
        return self.t


def test_starts_full_and_exhausts():
    clock = FakeClock()
    bucket = TokenBucket(3, 1.0, clock=clock)
    assert bucket.available() == pytest.approx(3.0)
    assert [bucket.try_acquire() for _ in range(4)] == [True, True, True, False]


def test_refills_continuously_and_clamps():
    clock = FakeClock()
    bucket = TokenBucket(4, 2.0, clock=clock)
    assert bucket.try_acquire(4)
    clock.t += 0.5
    assert bucket.available() == pytest.approx(1.0)
    assert not bucket.try_acquire(2)
    assert bucket.available() == pytest.approx(1.0)
    clock.t += 100
    assert bucket.available() == pytest.approx(4.0)
    assert bucket.try_acquire(3) and bucket.try_acquire(1) and not bucket.try_acquire(1)


def test_fractional_rate():
    clock = FakeClock()
    bucket = TokenBucket(1, 0.25, clock=clock)
    assert bucket.try_acquire()
    clock.t += 3.9
    assert not bucket.try_acquire()
    clock.t += 0.2
    assert bucket.try_acquire()


@pytest.mark.parametrize("capacity, rate", [(0, 1.0), (-1, 1.0), (2, 0), (2, -0.5)])
def test_invalid_construction(capacity, rate):
    with pytest.raises(ValueError):
        TokenBucket(capacity, rate, clock=FakeClock())


@pytest.mark.parametrize("tokens", [0, -1, 6])
def test_invalid_request_sizes(tokens):
    bucket = TokenBucket(5, 1.0, clock=FakeClock())
    with pytest.raises(ValueError):
        bucket.try_acquire(tokens)
    assert bucket.available() == pytest.approx(5.0)


def test_default_clock_works():
    bucket = TokenBucket(2, 1.0)
    assert bucket.try_acquire() and bucket.try_acquire()
    assert 0.0 <= bucket.available() < 1.0
