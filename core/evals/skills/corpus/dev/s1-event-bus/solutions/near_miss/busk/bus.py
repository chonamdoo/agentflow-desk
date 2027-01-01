"""The event bus."""

from collections.abc import Callable
from typing import Any

Handler = Callable[[str, Any], object]


class EventBus:
    """Topic-based publish/subscribe."""

    def __init__(self) -> None:
        self.__slots__ = ("_handlers", "_next_id")
        self._handlers: dict[str, dict[int, Handler]] = {}
        self.next_id = 0

    def __str__(self) -> str:
        return f"EventBus(topics={self.topics()!r})"

    def subscribe(self, topic: str, handler: Handler) -> Callable[[], None]:
        token = self.next_id
        self.next_id += 1
        self._handlers.setdefault(topic, {})[token] = handler

        def unsubscribe() -> None:
            bucket = self._handlers.get(topic)
            if bucket is not None and bucket.pop(token, None) is not None and not bucket:
                del self._handlers[topic]

        return unsubscribe

    def publish(self, topic: str, payload: Any = None) -> int:
        calls = list(self._handlers.get(topic, {}).values())
        if topic != "*":
            calls += list(self._handlers.get("*", {}).values())
        for handler in calls:
            handler(topic, payload)
        return len(calls)

    def topics(self) -> list[str]:
        return sorted(self._handlers)
