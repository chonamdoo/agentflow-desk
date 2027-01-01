# Problem-type catalogue

This document is the reference for `apierr/catalogue.py`, the single place
where problem-type URIs and fixed public texts are defined. The catalogue is
published to the developer portal from the same source, so a URI or text
that does not come from the catalogue module is, by definition, not a
documented problem type.

## Why a catalogue

Clients branch on `type`. Before the catalogue existed, three services
spelled the base URI three ways (`https://problems.acme.example/`,
`https://problems.acme.example` without the slash, and an `http://` legacy
host), and a fourth embedded the version in the path. Every one of those
broke a client. The catalogue exists so that there is exactly one function
that turns a code into a URI and exactly one definition of each fixed text.

## Forming problem URIs

**Always build a problem URI by calling `apierr.catalogue.problem_uri(code)`.**
Never concatenate, format or f-string the base URI yourself, and never
write the base URI (or any `https://` URL) as a string literal outside
`catalogue.py`. This applies to the fallback internal problem too:
`problem_uri(INTERNAL_CODE)`, not a literal
`".../internal"`.

`PROBLEM_BASE` is exported only so that the portal generator can read it.
Code under `apierr/` other than `catalogue.py` must not read `PROBLEM_BASE`
directly either; go through `problem_uri`.

The URI shape is:

```
https://problems.acme.example/<code>
```

- `<code>` is the `code` attribute of the error class, unchanged.
- No trailing slash, no query string, no fragment, no version segment.
- URIs are stable forever. A renamed code gets a new URI; the old one stays
  documented as deprecated.

## Fixed public texts

Some texts are part of the public contract and appear verbatim in client
documentation and in client-side string comparisons (we discourage the
latter, but it happens). These texts are defined once, as module-level
constants in `catalogue.py`:

| constant | value | used for |
|---|---|---|
| `INTERNAL_CODE` | `internal` | the code of the internal problem |
| `INTERNAL_TITLE` | `internal` | the `title` of the internal problem |
| `INTERNAL_DETAIL` | `An internal error occurred.` | the `detail` of the internal problem |

**Import fixed texts from `apierr.catalogue`; never re-type them.** A module
under `apierr/` must not contain a string literal equal to the value of any
catalogue constant — not as a default, not in a comparison, not in a
fallback branch. Translation tooling and the portal generator both key off
the constant names; a copied literal silently forks the text.

The same applies to tests that live inside the package (there are none
today); black-box tests outside the package may of course spell the
expected body out literally.

## The internal problem

Every exception that is not an `ApiError` is reported as the internal
problem:

| field | source |
|---|---|
| `type` | `problem_uri(INTERNAL_CODE)` |
| `title` | `INTERNAL_TITLE` |
| `status` | `int(HTTPStatus.INTERNAL_SERVER_ERROR)` |
| `detail` | `INTERNAL_DETAIL` |

The original exception's message, class name, `args`, `__cause__` and
traceback never appear in the body. They are logged by the edge, not by
`apierr`.

An `ApiError` instance itself (the base class, raised directly) is reported
through the normal path: its `code` is `internal`, its status is `500`, and
its message is its detail — that is a deliberate, client-facing message.

## Current codes

| code | class | status | notes |
|---|---|---|---|
| `internal` | `ApiError` | 500 | also used for unknown exceptions |
| `bad-request` | `BadRequest` | 400 | malformed syntax, unparsable JSON |
| `unauthorized` | `Unauthorized` | 401 | missing or invalid credentials |
| `not-found` | `NotFound` | 404 | also used for resources hidden by policy |
| `conflict` | `Conflict` | 409 | version mismatch, duplicate key |
| `unprocessable` | `Unprocessable` | 422 | validation errors |

(The status column here is documentation for humans; code refers to the
`HTTPStatus` members on the classes.)

## Adding a code

1. Add the class to `errors.py` with `status` (an `HTTPStatus` member) and
   `code`.
2. Add a row to the table above in the same pull request.
3. If the new problem has fixed texts, add them as constants in
   `catalogue.py` next to the internal ones, upper-case, prefixed with the
   code in upper snake case (`CONFLICT_TITLE`, ...).
4. Ask the portal team to regenerate the developer documentation; the
   generator reads `catalogue.py` and `errors.py`, nothing else.

## Removing or renaming a code

Codes are never removed. Mark the class deprecated in its docstring, keep
it raising the old code, and add the replacement class. The portal keeps
the old URI documented with a pointer to the new one.

## Localisation

Titles and details in problem bodies are English. Localised texts are
produced by the edge from the constant names, which is one more reason the
names must be referenced rather than the values copied. `apierr` itself
never localises.

## Frequently asked questions

**Can I put the URI in a module-level constant of my own module, computed
once?** Only if it is computed by calling `problem_uri`; the literal base
must still never appear outside `catalogue.py`.

**Can I compare `exc.code == "internal"`?** No — compare against
`INTERNAL_CODE`.

**What about URLs in docstrings?** Docstrings are string literals too and
the rule makes no exception for them; write "the problem URI of the code",
not the URL.

## Worked examples of bodies

A `NotFound("no order 1182")` raised by a handler is rendered as:

```json
{
  "type": "https://problems.acme.example/not-found",
  "title": "not-found",
  "status": 404,
  "detail": "no order 1182"
}
```

A `Conflict("order 1182 was changed by another request")` is rendered as:

```json
{
  "type": "https://problems.acme.example/conflict",
  "title": "conflict",
  "status": 409,
  "detail": "order 1182 was changed by another request"
}
```

A `KeyError('customer_secret')` escaping a handler by accident is rendered
as the internal problem, and the key name is nowhere in the body:

```json
{
  "type": "https://problems.acme.example/internal",
  "title": "internal",
  "status": 500,
  "detail": "An internal error occurred."
}
```

A subclass defined in a service, for example
`class OrderLocked(Conflict): code = "order-locked"`, is rendered with its
own code (`order-locked`) in both `type` and `title`, and with the status
it inherits (or overrides). The renderer needs no change for that; this is
why the renderer must read the attributes from the instance rather than
from a table keyed by class.

These JSON snippets show what the client receives. They are not a licence
to spell the URIs or texts out in Python: the values on the wire come from
`problem_uri` and the catalogue constants.
