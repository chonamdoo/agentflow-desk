Add a class `EventBus` to `busk/bus.py`.

- `subscribe(topic: str, handler) -> Callable[[], None]` registers
  `handler(topic, payload)` and returns a function that unsubscribes it.
  Calling that function again is a no-op. Subscribing the same handler twice
  registers it twice (each subscription has its own unsubscribe function).
- `publish(topic: str, payload=None) -> int` calls the handlers of `topic` in
  subscription order, then the handlers subscribed to `"*"` (which receive
  every topic), and returns how many handlers were called. A handler that
  subscribes or unsubscribes during `publish` does not change who is called
  by that `publish` call.
- `topics() -> list[str]` returns the topics that currently have at least
  one handler, sorted.

Commit your change when it works.
