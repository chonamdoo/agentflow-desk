# plugkit API stability contract

`plugkit` is imported by more than forty services, most of which pin a
minor range (`plugkit>=0.2,<1`) and upgrade without reading release notes.
This document lists what we promise those callers and the mechanics we use
to keep the promise. It is binding for every change to the public API,
which is everything in `plugkit/registry.py` that does not start with an
underscore.

## 1. What is public

- The `Registry` class, its constructor, and every method whose name does
  not start with `_`.
- The error classes in `plugkit/errors.py` and their bases.
- `plugkit.log.audit` and `plugkit.log.AUDIT` (read-only for callers).
- `plugkit.names.canonical`.

Private attributes (`_factories`, `_aliases`, ...) may change at any time.

## 2. What we never do in a minor release

- Remove a public method or rename it without a deprecation period.
- Change the meaning of an existing positional parameter.
- Add a required parameter.
- Narrow the accepted input of a parameter (for example, rejecting names
  that used to be accepted).
- Change the exception type raised for a given failure in a way that breaks
  an existing `except` clause. Adding a base class is fine; removing one is
  not.

## 3. Deprecating a method

When a public method is replaced (renamed, or superseded by a method with
clearer semantics), the old method stays for at least two minor releases as
a deprecation shim. A shim:

1. keeps the old name and the old signature;
2. **first calls `warnings.warn(<message>, DeprecationWarning,
   stacklevel=2)`** — the category is exactly `DeprecationWarning` (not
   `UserWarning`, not `PendingDeprecationWarning`, not `FutureWarning`), and
   `stacklevel=2` is passed by keyword so that the warning points at the
   caller's line, not at plugkit;
3. then delegates to the replacement method (`return self.resolve(name)`)
   and contains no logic of its own — no copy of the old body;
4. has a docstring whose first line starts with `Deprecated:` and names the
   replacement.

The message reads `"<old> is deprecated; use <new>"`, for example
`"Registry.get is deprecated; use Registry.resolve"`.

Deleting a method outright — even one "nobody uses" — is a blocking review
comment. We cannot see who uses it; forty services can.

## 4. Optional parameters

Every optional parameter added to a public method is **keyword-only**:
declare it after a bare `*` in the signature,

```python
def register(self, name: str, factory: Callable[[], object], *, aliases: Iterable[str] = ()) -> None:
```

never as a positional parameter with a default
(`def register(self, name, factory, aliases=())`). Positional optional
parameters freeze the parameter order forever and make call sites such as
`register("csv", Csv, ["tsv"])` unreadable. This applies to every public
method, including decorator factories (`plugin(name, *, aliases=())`) and
the constructor.

Existing positional parameters (`name`, `factory`) stay positional; do not
make them keyword-only, that would break callers.

Defaults are immutable (`()` rather than `[]`, `None` rather than `{}`).

## 5. Behaviour changes

- New validation is introduced as a warning first (one minor release), then
  as an error (next minor release), and is announced in the changelog of
  both releases.
- Error messages are not part of the API; error types are.
- The order of `names()` is part of the API: sorted, ascending, by
  canonical name.

## 6. Decorators

Decorator methods return the decorated object unchanged — not a wrapper,
not `None`. Callers routinely stack them:

```python
@exporters.plugin("csv")
@importers.plugin("csv")
class Csv: ...
```

so a decorator that returns anything other than its argument breaks the
second registration.

## 7. Type annotations

Annotations are part of the documentation, not of the runtime contract, but
they are reviewed:

- factories are `Callable[[], object]`;
- iterables of names are `Iterable[str]` (accept any iterable, store a
  tuple or a set internally);
- methods that return nothing are annotated `-> None`.

## 8. Versioning

`plugkit` follows semantic versioning below 1.0 in the conventional way:
minor releases may add API and deprecate API; patch releases only fix
bugs. The version lives in the packaging metadata of the monorepo and is
bumped by the release tooling, not by feature changes.

## 9. Review checklist for API changes

Reviewers check, for every pull request that touches the public API:

- [ ] no public method removed or renamed without a shim (section 3);
- [ ] every shim warns with `DeprecationWarning`, `stacklevel=2`, then
      delegates (section 3);
- [ ] every new optional parameter is keyword-only (section 4);
- [ ] no new required parameter (section 2);
- [ ] decorators return their argument (section 6);
- [ ] names go through `canonical` (`naming.md`, section 2);
- [ ] changes are audited (`SKILL.md`, "Auditing registry changes").

## 10. Frequently asked questions

**The old method has a bug. Does the shim have to keep the bug?** No. The
shim delegates to the replacement, so it gets the replacement's behaviour.
If the replacement's behaviour differs from the old method's in a way that
breaks callers, the replacement needs a different name and the old method
stays as it was until the deprecation period ends.

**Can a shim be an assignment (`get = resolve`)?** No. An alias assignment
emits no warning, so callers never learn they must migrate, and the
deprecation period is meaningless.

**Can I warn once per process instead of on every call?** The default
warning filters already show a given `DeprecationWarning` once per call
site; do not add your own de-duplication.

**Should tests exercise the shim?** One test that the shim warns and
returns the same result as the replacement is enough. Use
`pytest.deprecated_call()`.

**Do keyword-only rules apply to private helpers?** No; private helpers may
take positional parameters freely. The rule exists to protect callers, and
private helpers have none outside the module.

**When is a deprecated method finally removed?** In the first minor release
at least two minor releases after the one that introduced the shim, and only
after the platform team has searched the monorepo for remaining callers.
The removal is its own pull request.

## 11. Decision log

| release | decision |
|---|---|
| 0.1 | `register(name, factory)`, `get(name)` |
| 0.2 | `names.canonical` introduced; audit trail introduced |
| 0.3 (current work) | aliases, `resolve` supersedes `get`, `unregister`, `names`, `plugin` decorator |
| 0.5 (planned) | earliest release in which `get` may be removed |
