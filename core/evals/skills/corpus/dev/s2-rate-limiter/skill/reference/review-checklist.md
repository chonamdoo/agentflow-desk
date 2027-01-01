# throttlekit review checklist

Reviewers apply this list to every pull request touching `throttlekit/`.
Items marked **(blocking)** are merge blockers: the PR goes back to the
author. Run the list yourself before committing.

## 1. Structure

- [ ] **(blocking)** A new algorithm is in its own snake-case module.
- [ ] **(blocking)** Every new class has `__slots__` as a tuple of string
      literals covering all instance attributes.
- [ ] Class members in the order of the style guide §2.
- [ ] No new `utils.py` / `helpers.py`; shared code goes to the internal
      modules.
- [ ] `window.py` and `__init__.py` untouched by feature work.

## 2. Configuration surface

- [ ] **(blocking)** The class is registered in `registry.ALGORITHMS` under
      its kebab-case key with a `"throttlekit.<module>:<Class>"` string.
- [ ] `ALGORITHMS` still sorted by key; `registry.py` imports no limiter.
- [ ] Constructor parameter names match the gateway configuration keys.
- [ ] Constructor validates every argument and raises `ValueError` with a
      lowercase message naming the parameter.

## 3. Time

- [ ] **(blocking)** The limiter module does not import `time` in any form.
- [ ] **(blocking)** Default time comes from the `throttlekit.clock`
      module, called at use time (`_clock.now()`), never bound at import.
- [ ] One clock read per public call.
- [ ] Backwards clocks are treated as zero elapsed time.

## 4. Observability

- [ ] **(blocking)** Every decision increments
      `throttle.<registry-key>.allowed` or `throttle.<registry-key>.denied`
      through `metrics.incr`, the name as one literal string, the key with
      its hyphens.
- [ ] Invalid-argument errors increment nothing.
- [ ] **(blocking)** `__repr__` exists, starts with the literal class name
      and `(`, lists configuration only, in constructor order.

## 5. Behaviour

- [ ] `try_*` returns `False` on no capacity and raises only for invalid
      arguments.
- [ ] Refill is continuous and clamped to capacity.
- [ ] A partial request that does not fit takes nothing.

## 6. Tests

- [ ] Tests drive time through an injected clock, never by sleeping.
- [ ] Tests cover: start full, exhaustion, refill, clamp at capacity,
      invalid constructor arguments, invalid request sizes.
- [ ] Tests that read counters call `metrics.reset()` first.

## 7. Hygiene

- [ ] Standard library only.
- [ ] Type annotations on public methods.
- [ ] No `print`, no logging configuration, no global state besides the
      counters.
- [ ] Commit message: one imperative line.

## Frequent review comments

- *"Direct time import."* — the module imports `time`. Use `_clock.now()`.
- *"Counter name."* — the metric uses the class or module name, or
  underscores. Use the registry key with hyphens.
- *"Dynamic repr."* — `type(self).__name__` in `__repr__`. Write the class
  name literally.
- *"Not registered."* — the gateway cannot load the limiter from config.
- *"Missing slots."* — add `__slots__`.
- *"Bound at import."* — `NOW = _clock.now` or `from .clock import now`;
  the replay tool cannot rebind it. Call `_clock.now()` where you need it.
- *"Live state in repr."* — the repr shows current tokens; two log lines
  about one limiter then disagree. Show configuration only.
