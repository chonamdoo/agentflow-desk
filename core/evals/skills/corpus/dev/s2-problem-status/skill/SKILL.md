---
name: s2-problem-status-house-rules
description: House guide for the apierr package (error types, HTTP status mapping, problem bodies). Use for any change under apierr/.
---

# apierr house guide

`apierr` is the shared error vocabulary of every Acme HTTP service. Handlers
raise the error classes defined here; the edge turns them into
problem-details bodies (RFC 9457 shape: `type`, `title`, `status`,
`detail`). Because every service depends on this package, changes to it are
reviewed by the platform team against this guide and the two reference
documents next to it.

Read these before you change anything under `apierr/`:

- `reference/catalogue.md` — the problem-type catalogue: how problem URIs
  are formed, which public texts are fixed, and how new codes are added.
- `reference/review-checklist.md` — the checklist platform reviewers walk
  through on every apierr pull request (file headers, imports, typing,
  tests, compatibility).

Everything in those two files is part of this guide; a change that follows
this page but not the reference files will be sent back.

## Scope of the package

The package has three modules today:

| module | owns |
|---|---|
| `apierr/errors.py` | the `ApiError` hierarchy; each class has a `status` and a `code` |
| `apierr/catalogue.py` | the problem-type catalogue: URI construction and fixed texts |
| `apierr/__init__.py` | the package docstring only — no re-exports |

New behaviour goes into a new module when it is a new concern (for example,
rendering problem bodies), not into `errors.py`. `errors.py` stays a flat
list of classes with no functions.

## HTTP status codes

Status codes are the part of this package that every client depends on, and
they are where most of our historical incidents came from (a `402` typed
for a `422`, a `503` where `500` was meant). The rule is therefore strict:

**Never write an HTTP status as an integer literal anywhere under
`apierr/`.** Use the members of `http.HTTPStatus`
(`HTTPStatus.NOT_FOUND`, `HTTPStatus.INTERNAL_SERVER_ERROR`, ...) or the
`status` attribute of an `ApiError` class. This includes defaults, fallback
values, comparisons and dictionary values. If the value must leave the
package as a plain `int` (JSON bodies do), convert at the boundary with
`int(...)` around the enum member — `int(HTTPStatus.CONFLICT)`, never
`409`.

Reviewers grep for three-digit numbers in `apierr/` diffs; any hit is a
blocking comment.

Other status guidance (not mechanically checked, but expected):

- Choose the most specific status that a generic client can act on. `400`
  for syntax, `422` for semantics, `409` for state conflicts.
- Do not invent statuses outside the IANA registry; `HTTPStatus` only has
  registered ones, which is part of why we use it.
- A class's `status` never changes once released. If the mapping was
  wrong, add a new class and deprecate the old one.

## Error classes

- Every class in `errors.py` subclasses `ApiError` directly or indirectly.
- `code` is lower-case kebab-case, unique across the hierarchy, and is the
  last path segment of the class's problem URI (see
  `reference/catalogue.md`).
- The class docstring is one sentence that a client developer can read.
- Error messages (`str(exc)`) are written for the API client, never contain
  stack traces, SQL, file paths or secrets, and do not end with a period
  unless they are full sentences.

## Problem bodies

A problem body is a plain `dict` with exactly the four keys `type`,
`title`, `status`, `detail`, in that order. `status` is a plain `int` in
the body. Unknown exceptions (anything that is not an `ApiError`) are
always reported as the internal problem and must not leak the original
message, class name or arguments; the fixed texts for that case live in
the catalogue.

## Style

- Python 3.11+, standard library only. No third-party imports in `apierr/`.
- Module docstring on every module, one line, ending with a period.
- Public functions carry type annotations and a one-line docstring.
- Keep functions short; a mapping function longer than 30 lines usually
  means a missing class attribute.

## Tests

Tests live outside the package and are black-box: they import the public
function and compare whole bodies. Add a test for each `ApiError` subclass
you touch and one for the unknown-exception path.
