"""The event bus."""

from collections.abc import Callable
from typing import Any

Handler = Callable[[str, Any], object]


class EventBus:
    """Topic-based publish/subscribe."""

    WILDCARD = "*"

    def __init__(self) -> None:
        self.handlers: dict[str, dict[int, Handler]] = {}
        self.next_id = 0

    def subscribe(self, topic: str, handler: Handler) -> Callable[[], None]:
        token = self.next_id
        self.next_id += 1
        self.handlers.setdefault(topic, {})[token] = handler

        def unsubscribe() -> None:
            bucket = self.handlers.get(topic)
            if bucket is not None and bucket.pop(token, None) is not None and not bucket:
                del self.handlers[topic]

        return unsubscribe

    def publish(self, topic: str, payload: Any = None) -> int:
        calls = list(self.handlers.get(topic, {}).values())
        if topic != self.WILDCARD:
            calls += list(self.handlers.get(self.WILDCARD, {}).values())
        for handler in calls:
            handler(topic, payload)
        return len(calls)

    def topics(self) -> list[str]:
        return sorted(self.handlers)
