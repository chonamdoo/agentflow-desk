# Rust Review Rules

Focus on soundness, fail-closed error handling, concurrency, and runtime bugs that `rustc` and `clippy` do not prove. Do not repeat formatting or lint nits already enforced by `rustfmt`/`clippy`.

- **Fail-closed error paths**: Flag `unwrap()`, `expect()`, `unwrap_or(false)`, `.ok()`, or `let _ =` on I/O, lock, security, or parser checks where an error silently turns into an "allow", "empty", or "not found" result.
- **Unsafe & FFI boundaries**: Verify every `unsafe` block has a tight scope and documented invariant covering validity, alignment, aliasing, and lifetime; flag unchecked `transmute`, `static mut`, or missing length/NUL checks.
- **Concurrency & lock ordering**: Flag locks (`Mutex`, `RwLock`, file `flock`) held across blocking I/O, child waits, or `.await`, check-then-act races outside locks, and missing re-checks after re-acquiring a lock.
- **Integer & UTF-8 boundaries**: Check `as` casts, unchecked indexing/slicing on UTF-8 strings (byte vs char boundary panics), and arithmetic overflow/underflow in size or timeout calculations.
- **Resource & cancellation safety**: Flag dropped `JoinHandle`s, leaked temp files/locks on early `?` returns, and unbounded retry loops without deadline or backoff.
- **Macro hygiene**: On `macro_rules!` or proc-macro definitions, check for double-evaluated `$x:expr` arguments, missing `$crate::` paths, or panics on malformed input.
