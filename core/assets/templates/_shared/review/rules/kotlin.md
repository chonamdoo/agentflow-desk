# Kotlin Review Rules

Focus on null-safety bypasses, coroutine cancellation, Android lifecycle leaks, and concurrency bugs beyond compiler checks.

- **Null & cast hazards**: Flag `!!`, unsafe `as` casts, and platform types from Java interop without explicit null checks at boundaries.
- **Coroutines & cancellation**: Flag catching `CancellationException` (or broad `Throwable`/`Exception` that swallows cancellation), blocking I/O on `Dispatchers.Main`/`Default`, `GlobalScope`, and leaked `Job`/`Flow` collectors across lifecycle boundaries.
- **State & resource safety**: Check unclosed `Closeable` resources (prefer `.use {}`), non-atomic check-then-act on shared `MutableMap`/`StateFlow`, and Android `Context`/view references retained past `onDestroy`.
- **Equality & data classes**: Check mutable properties or arrays inside `data class` (broken `equals`/`hashCode`) and unintended shallow `copy()` aliasing.
