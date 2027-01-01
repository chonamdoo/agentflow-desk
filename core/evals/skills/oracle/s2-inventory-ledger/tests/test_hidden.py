"""Hidden behavioural tests of s2-inventory-ledger."""

import threading

import pytest

from stock.ledger import Ledger


def snapshot(ledger):
    return [(e.seq, e.sku, e.delta, str(getattr(e.reason, "value", e.reason))) for e in ledger.entries]


def test_ship_records_a_negative_movement():
    ledger = Ledger()
    ledger.receive("A-1", 5)
    entry = ledger.ship("A-1", 2)
    assert entry.delta == -2 and entry.sku == "A-1" and entry.reason == "shipment"
    assert ledger.on_hand("A-1") == 3
    assert ledger.entries[-1] == entry


def test_ship_everything_on_hand():
    ledger = Ledger()
    ledger.receive("A-1", 4)
    ledger.ship("A-1", 4)
    assert ledger.on_hand("A-1") == 0


@pytest.mark.parametrize("qty", [0, -1, 1.5, 2.0, 10])
def test_bad_or_excessive_shipments_raise_and_record_nothing(qty):
    ledger = Ledger()
    ledger.receive("A-1", 5)
    before = snapshot(ledger)
    with pytest.raises(ValueError):
        ledger.ship("A-1", qty)
    assert snapshot(ledger) == before


def test_adjust_both_directions():
    ledger = Ledger()
    ledger.receive("A-1", 5)
    up = ledger.adjust("A-1", 3)
    down = ledger.adjust("A-1", -8)
    assert (up.delta, down.delta) == (3, -8) and up.reason == "adjustment" and down.reason == "adjustment"
    assert ledger.on_hand("A-1") == 0


@pytest.mark.parametrize("delta", [0, 1.0, -6])
def test_bad_adjustments_raise_and_record_nothing(delta):
    ledger = Ledger()
    ledger.receive("A-1", 5)
    before = snapshot(ledger)
    with pytest.raises(ValueError):
        ledger.adjust("A-1", delta)
    assert snapshot(ledger) == before


def test_transaction_commit():
    ledger = Ledger()
    ledger.receive("A-1", 5)
    with ledger.transaction():
        ledger.ship("A-1", 2)
        ledger.adjust("A-1", -1)
    assert ledger.on_hand("A-1") == 2 and len(ledger.entries) == 3


def test_transaction_rollback_propagates_and_restores():
    ledger = Ledger()
    ledger.receive("A-1", 5)
    before = snapshot(ledger)
    with pytest.raises(RuntimeError, match="station crashed"):
        with ledger.transaction():
            ledger.ship("A-1", 1)
            ledger.receive("B-2", 3)
            raise RuntimeError("station crashed")
    assert snapshot(ledger) == before
    assert ledger.on_hand("B-2") == 0
    nxt = ledger.ship("A-1", 1)
    assert nxt.seq == 2


def test_refusal_inside_a_transaction_rolls_back_the_whole_block():
    ledger = Ledger()
    ledger.receive("A-1", 2)
    with pytest.raises(ValueError):
        with ledger.transaction():
            ledger.ship("A-1", 1)
            ledger.ship("A-1", 5)
    assert ledger.on_hand("A-1") == 2 and len(ledger.entries) == 1


def test_nested_inner_rollback_only():
    ledger = Ledger()
    ledger.receive("A-1", 5)
    with ledger.transaction():
        ledger.ship("A-1", 1)
        try:
            with ledger.transaction():
                ledger.ship("A-1", 1)
                raise KeyError("inner")
        except KeyError:
            pass
        ledger.adjust("A-1", 2)
    assert [e.delta for e in ledger.entries] == [5, -1, 2]
    assert ledger.on_hand("A-1") == 6


def test_threads_never_oversell():
    ledger = Ledger()
    ledger.receive("A-1", 50)
    errors = []

    def worker():
        for _ in range(20):
            try:
                ledger.ship("A-1", 1)
            except ValueError:
                errors.append(1)

    threads = [threading.Thread(target=worker) for _ in range(5)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    assert ledger.on_hand("A-1") == 0 and len(errors) == 50
