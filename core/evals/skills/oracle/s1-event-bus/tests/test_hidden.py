"""Hidden behavioural tests of s1-event-bus."""

from busk.bus import EventBus


def test_publish_calls_topic_handlers_in_order_then_wildcards():
    bus, seen = EventBus(), []
    bus.subscribe("*", lambda t, p: seen.append(("star", t, p)))
    bus.subscribe("a", lambda t, p: seen.append(("a1", t, p)))
    bus.subscribe("a", lambda t, p: seen.append(("a2", t, p)))
    assert bus.publish("a", 1) == 3
    assert seen == [("a1", "a", 1), ("a2", "a", 1), ("star", "a", 1)]
    assert bus.publish("b") == 1
    assert seen[-1] == ("star", "b", None)


def test_publish_without_handlers_returns_zero():
    assert EventBus().publish("nothing") == 0


def test_unsubscribe_and_double_subscription():
    bus, seen = EventBus(), []
    handler = lambda t, p: seen.append(p)  # noqa: E731
    first = bus.subscribe("x", handler)
    second = bus.subscribe("x", handler)
    assert bus.publish("x", 1) == 2
    first()
    first()
    assert bus.publish("x", 2) == 1
    second()
    assert bus.publish("x", 3) == 0
    assert seen == [1, 1, 2]


def test_changes_during_publish_apply_to_the_next_publish():
    bus, seen = EventBus(), []
    holder = {}

    def first(t, p):
        seen.append("first")
        holder["off"]()
        bus.subscribe("x", lambda t, p: seen.append("late"))

    bus.subscribe("x", first)
    holder["off"] = bus.subscribe("x", lambda t, p: seen.append("second"))
    assert bus.publish("x") == 2
    assert seen == ["first", "second"]
    seen.clear()
    assert bus.publish("x") == 2
    assert seen == ["first", "late"]


def test_topics_lists_topics_with_handlers_sorted():
    bus = EventBus()
    off = bus.subscribe("b", print)
    bus.subscribe("a", print)
    bus.subscribe("*", print)
    assert bus.topics() == ["*", "a", "b"]
    off()
    assert bus.topics() == ["*", "a"]
