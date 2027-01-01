# Python Review Rules

Focus on runtime correctness, resource/process hygiene, security, and test integrity that `ruff`/`mypy` do not prove.

- **Exception swallowing**: Flag broad `except Exception:` or bare `except:` blocks that silently return defaults or pass on I/O, subprocess, or validation errors.
- **Subprocess & path safety**: Flag `shell=True` with variable input, missing `timeout` on blocking `subprocess.run`/`communicate`, unclosed pipes/temp dirs, and path joins without canonical base containment checks.
- **Mutable state & concurrency**: Check mutable default arguments, shared module-level state mutated across tests/threads, and TOCTOU file checks (`exists()` before `open()`/`unlink()`).
- **Test integrity**: Verify tests assert real behavior (no weakened assertions, no silent `skip`/`xfail`, no fake/mocked outputs replacing the device under test, no arbitrary `time.sleep` replacing deterministic polling).
- **Encoding & platform assumptions**: Specify explicit `encoding="utf-8"` on file I/O and avoid macOS/Linux path or line-ending assumptions in portable helpers.
