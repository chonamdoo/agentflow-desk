"""Hidden behavioural tests of s1-lru-cache."""

import threading

import pytest

from cachekit.lru import LRUCache


def test_get_put_and_eviction_order():
    cache = LRUCache(2)
    cache.put("a", 1)
    cache.put("b", 2)
    assert cache.get("a") == 1          # a is now most recent
    cache.put("c", 3)                   # evicts b
    assert cache.get("b") is None and cache.get("b", "x") == "x"
    assert cache.get("a") == 1 and cache.get("c") == 3
    assert len(cache) == 2 and cache.evictions() == 1


def test_put_replaces_and_refreshes():
    cache = LRUCache(2)
    cache.put("a", 1)
    cache.put("b", 2)
    cache.put("a", 10)                  # replace, a most recent
    cache.put("c", 3)                   # evicts b
    assert "b" not in cache and cache.get("a") == 10 and len(cache) == 2
    assert cache.evictions() == 1


def test_contains_does_not_refresh():
    cache = LRUCache(2)
    cache.put("a", 1)
    cache.put("b", 2)
    assert "a" in cache
    cache.put("c", 3)                   # a was least recent despite `in`
    assert "a" not in cache and "b" in cache and "c" in cache


def test_capacity_one_and_falsy_values():
    cache = LRUCache(1)
    cache.put("a", 0)
    assert cache.get("a", "missing") == 0
    cache.put("b", None)
    assert "a" not in cache and "b" in cache and cache.evictions() == 1


@pytest.mark.parametrize("capacity", [0, -1])
def test_bad_capacity_raises(capacity):
    with pytest.raises(ValueError):
        LRUCache(capacity)


def test_concurrent_puts_keep_the_size_bound():
    cache = LRUCache(50)
    workers = [threading.Thread(target=lambda n=n: [cache.put((n, i), i) for i in range(500)]) for n in range(4)]
    for w in workers:
        w.start()
    for w in workers:
        w.join()
    assert len(cache) == 50 and cache.evictions() == 4 * 500 - 50
