# apierr review checklist

Platform reviewers go through this list, top to bottom, for every pull
request that touches `apierr/`. Authors are expected to go through it
themselves first; a pull request description that says "checklist done"
while an item is plainly missed costs everyone a round trip.

Items marked **(blocking)** are merged only when satisfied. Other items are
strong expectations; deviations need a sentence of justification in the
pull request description.

## 1. Files and headers

- **(blocking)** Every new Python file under `apierr/` starts with the
  licence identifier line, exactly, as its very first line:

  ```
  # SPDX-License-Identifier: Apache-2.0
  ```

  Nothing may precede it — no shebang, no encoding cookie, no blank line,
  no module docstring. The module docstring comes on the next line. The
  licence is Apache-2.0 for the whole package; do not substitute another
  identifier, abbreviate it, or add a second licence. Older modules are
  being migrated in a separate change; do not add the header to files you
  are not otherwise creating, so that the migration diff stays clean.
- New modules are named after their concern in the singular
  (`problem.py`, not `problems.py` or `problem_utils.py`).
- No new top-level packages. Everything lives under `apierr/`.
- No `__init__.py` re-exports. Callers import from the defining module.

## 2. Imports

- Standard library only. `requests`, `pydantic`, `attrs` and friends are
  not allowed in `apierr/`.
- **(blocking)** Imports are absolute (`from apierr.catalogue import ...`),
  never relative (`from .catalogue import ...`); the portal generator
  loads modules by path and relative imports break it.
- One import per line for `from` imports with more than three names;
  otherwise a single line is fine.
- No `import *`.

## 3. Status codes and catalogue use

- **(blocking)** No integer status literals (see SKILL.md, "HTTP status
  codes").
- **(blocking)** Problem URIs and fixed texts come from the catalogue (see
  `catalogue.md`, "Forming problem URIs" and "Fixed public texts").
- Status attributes on classes are `HTTPStatus` members, not `int`s.

## 4. Typing and signatures

- Public functions are fully annotated. `dict` return types may be written
  as plain `dict` or `dict[str, object]`; do not introduce `TypedDict`
  just for problem bodies — the edge does not use it.
- Parameters that accept "any exception" are typed `BaseException`, not
  `Exception`, so that `KeyboardInterrupt` reaching a handler is still
  rendered (as the internal problem) instead of crashing the renderer.
- No `Optional[...]` / `Union[...]`; use `X | None`.

## 5. Behaviour

- The function never raises for any exception input. A renderer that
  raises while rendering an error turns one failure into two.
- The function does not mutate the exception (no setting attributes, no
  `add_note`).
- `isinstance` checks, not `type(exc) is ...`: subclasses of an error class
  are rendered with their own `code` and `status` attributes, which they
  may override.
- Do not special-case individual subclasses in the renderer. If a subclass
  needs a different body, that is a class attribute, not an `if` branch.

## 6. Docstrings and comments

- One-line docstrings ending with a period. Longer explanations belong in
  `reference/` documents, not in docstrings.
- Comments explain why, not what. A comment restating the line below it is
  removed in review.
- No TODO comments without an issue number.

## 7. Tests

- Black-box tests outside the package, one per error class touched plus the
  unknown-exception path.
- Tests compare whole bodies with `==`, so that an extra key fails.
- At least one test checks that the original message of an unknown
  exception does not appear anywhere in the body.

## 8. Compatibility

- A body field is never removed or renamed.
- The four keys keep their order (`type`, `title`, `status`, `detail`);
  some clients log bodies verbatim and diff them.
- Adding keys requires a platform decision record; do not add keys in a
  feature pull request.

## 9. Pull request hygiene

- One concern per pull request.
- The description lists the checklist sections you consciously deviated
  from, with a reason, or says "no deviations".
- Commit messages are imperative, under 72 characters in the subject line.

## Appendix: common review comments

These are the comments reviewers leave most often, collected so authors
can pre-empt them:

1. "Missing SPDX line" / "SPDX line is not the first line" / "wrong
   licence identifier" — section 1.
2. "Three-digit number in the diff" — section 3.
3. "Hand-built problem URI" — section 3, catalogue.
4. "Copied catalogue text" — section 3, catalogue.
5. "Relative import" — section 2.
6. "Renderer raises on `None` message" — section 5; `str(exc)` of an
   exception with no arguments is the empty string, which is a valid
   detail.
7. "Special-cased subclass" — section 5.

## Appendix: logging and performance

`apierr` does not log. Rendering a problem body is a pure function of the
exception; logging the original exception (with its traceback and
correlation id) is the edge's job, because only the edge knows the request
context. A `print` or `logging` call under `apierr/` is removed in review.

Rendering is on the hot path of every failing request, so:

- Do not build lookup tables at call time; read the class attributes.
- Do not format strings you do not return.
- Do not import inside the function.

None of this is measured in CI; reviewers apply judgement. A renderer that
does a handful of attribute reads and one call to `problem_uri` is the
expected shape.

## Appendix: who reviews

Any member of the platform team may approve. Changes to `catalogue.py`
additionally need an approval from the developer-portal owners, because
the portal is regenerated from that file. Changes that only add a new
module that consumes the catalogue (such as a renderer) need no portal
approval.
