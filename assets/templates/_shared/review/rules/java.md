# Java Review Rules

Focus on nullability, concurrency, resource leaks, and security boundaries beyond `javac` checks.

- **Null & optional misuse**: Flag unguarded dereferences of nullable returns, `Optional.get()` without `isPresent()`, and `==` on boxed primitives or `String` values.
- **Concurrency & visibility**: Check unsynchronized shared mutable fields (`HashMap`, `ArrayList`, non-`volatile` flags), lock ordering across multiple monitors, and double-checked locking without `volatile`.
- **Resource & exception handling**: Verify streams, sockets, and DB connections use `try-with-resources`; flag swallowed `InterruptedException` (missing `Thread.currentThread().interrupt()`) and empty catch blocks.
- **Security & injection**: Flag SQL/LDAP/OS command string concatenation, unsafe deserialization, XXE in XML parsers, and path traversal via `new File(base, untrusted)` without canonical prefix checks.
