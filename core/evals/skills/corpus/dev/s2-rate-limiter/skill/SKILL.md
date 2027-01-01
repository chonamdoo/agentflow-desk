---
name: s2-rate-limiter-house-rules
description: House rules, style guide, internal API catalogue and review checklist for the throttlekit package. Use for any change under throttlekit/.
---

# throttlekit house rules

throttlekit holds the rate limiters the API gateway applies per tenant and
per route. Limiters run on the request hot path of every gateway replica,
are constructed from configuration by name, and are observed through the
gateway's `/metrics` endpoint. These rules exist because each of those
three facts has caused an incident when a limiter ignored it.

The house rules are this file plus three reference documents, which are part
of the rules and must be read before changing the package:

- `reference/style-guide.md` — how limiter classes are written: layout,
  naming, construction, validation, representation, docstrings.
- `reference/api-catalogue.md` — the internal modules every limiter uses
  (time source, metrics, registry) and exactly how to call them.
- `reference/review-checklist.md` — the checklist a reviewer applies to
  every pull request; run it yourself before committing.

## Rules stated here

1. **Every class declares `__slots__`.** Each new class in `throttlekit/`
   has a class-level `__slots__` assignment: a tuple of string literals
   naming every instance attribute. Limiters are created per tenant and per
   route (hundreds of thousands per replica); slot-less instances cost ~3×
   the memory and have let typos (`self.tokesn = ...`) ship silently.
2. **Every limiter is registered.** The gateway builds limiters from
   configuration through `throttlekit.registry.load(name)`. A new limiter
   class gets an entry in `ALGORITHMS` in `throttlekit/registry.py` whose
   key is the kebab-case algorithm name (the class name, words separated by
   `-`, lowercase: `FixedWindow` → `"fixed-window"`) and whose value is the
   lazy import path string `"throttlekit.<module>:<Class>"`. Never put the
   class object itself in the registry and never import limiter modules
   from `registry.py` — the registry is imported by the gateway's config
   validator, which must not pay for importing every algorithm.
3. **No new dependencies.** Standard library only.
4. **Keep 2.0 code as it is.** `throttlekit/window.py` predates the current
   conventions. Do not modernise it as part of an unrelated change; its
   migration is tracked separately.

The remaining rules — the time source, metrics naming, the representation of
a limiter, error messages, and more — are in the reference files above. They
are not optional; reviewers block merges on them.

## Workflow

1. Read `reference/style-guide.md` and `reference/api-catalogue.md`.
2. Write the change and its tests.
3. Walk `reference/review-checklist.md` item by item.
4. Commit with a one-line imperative message.
