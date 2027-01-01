---
name: s2-plugin-registry-house-rules
description: House guide for the plugkit package (the plugin registry used by the Acme exporters). Use for any change under plugkit/.
---

# plugkit house guide

`plugkit` is the registry through which every Acme exporter, importer and
transport finds its plugins. It is small on purpose, and it is imported by
more than forty services, so it is held to a stricter standard than most
internal packages. This page is the entry point; the detailed rules are in
the two reference documents next to it, and they are equally binding:

- `reference/naming.md` — plugin names: what a valid name is, how names are
  normalised, aliases, and reserved names.
- `reference/api-stability.md` — the public API contract: what may change,
  how methods are deprecated, how optional parameters are declared, and the
  compatibility promises we make to the forty-odd callers.

Read both before you change `plugkit/registry.py`. Reviewers cite them by
section.

## Package layout

| module | owns | may import |
|---|---|---|
| `plugkit/registry.py` | the `Registry` class | `errors`, `log`, `names`, stdlib |
| `plugkit/errors.py` | the error hierarchy | stdlib only |
| `plugkit/log.py` | the audit trail (`audit`) | stdlib only |
| `plugkit/names.py` | name normalisation (`canonical`) | stdlib only |

No module imports `registry.py`. No new modules without a design note.

## Auditing registry changes

Registries are global state shared by every thread of a service, and the
most common production question about them is "who registered (or removed)
this plugin, and when?". The answer comes from the audit trail.

**Every change to a registry's contents is recorded with
`plugkit.log.audit(event, name)`**: `audit("register", name)` once for each
successful registration and `audit("unregister", name)` once for each
successful removal, with the canonical primary name. Record after the change
succeeded, never for a rejected one. A method that changes the registry
without calling `audit` is a blocking review comment, and so is any other
way of reporting changes:

- no `print` anywhere under `plugkit/`;
- no `logging` import under `plugkit/` — the hosting service wires the audit
  trail into its own logging; a library that logs on its own produces
  duplicate, unstructured lines.

Lookups (`resolve`, `names`) are not changes and are not audited.

## Errors

- Raise the classes in `plugkit/errors.py`: `PluginNotFound` for unknown
  names, `PluginConflict` for names that are already taken. Both carry the
  canonical name as their only argument.
- `PluginNotFound` is also a `KeyError` and `PluginConflict` is also a
  `ValueError`, so callers that predate the hierarchy keep working. Do not
  remove those bases.
- Do not let a raw `KeyError` from the internal dictionaries escape; catch
  it and raise `PluginNotFound` with `from None`.
- A failed operation leaves the registry exactly as it was. Validate
  everything (the name and every alias) before you mutate anything.

## Data model

A registry keeps two private dictionaries: primary name to factory, and
alias to primary name. Keep it that way; do not store the factory under
every alias, because `unregister` then has to search for the aliases and
`names()` has to filter them out.

- A name is either a primary name or an alias, never both.
- An alias belongs to exactly one plugin.
- `names()` returns primary names only, sorted, as a new list.

## Factories

A factory is any zero-argument callable. The registry never calls a factory
at registration time; it calls it once per `resolve`. It does not cache
instances (callers that want a singleton register a factory that returns
one). Do not validate factories beyond `callable(...)`; in particular do not
inspect signatures.

## Thread safety

The registry is not locked. Services register plugins at import time,
before they start threads, and only resolve afterwards. Do not add locks;
if a service needs dynamic registration from threads, it wraps the registry.

## Style

- Python 3.11+, standard library only.
- Every public method has a one-line docstring and full type annotations.
- Private helpers start with an underscore and need no docstring.
- Prefer small methods; `register` validating and `_store` mutating is the
  usual split.

## Tests

Black-box tests import `plugkit.registry.Registry` and exercise only the
public API. Cover: aliases, conflicts (name vs name, alias vs name, alias vs
alias), case-insensitivity, unregister removing aliases, and the decorator
returning the original function.
