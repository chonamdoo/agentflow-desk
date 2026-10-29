---
name: s2-template-render-house-rules
description: House guide for the tmpl package (placeholder templates of the notification service). Use for any change under tmpl/.
---

# tmpl house guide

`tmpl` renders the short templates of the Acme notification service:
e-mail subjects, SMS bodies, push-notification titles. Templates are written
by the content team in the admin console, not by engineers, so the renderer
must fail clearly on bad templates and must be fast on good ones — a
campaign renders one template a few million times.

This page is the entry point of the guide. The reference documents next to
it are part of the guide and are reviewed just as strictly:

- `reference/filters.md` — the filter catalogue: every filter, its exact
  semantics, and how filters are defined and registered.
- `reference/performance.md` — the performance rules for the render path:
  what is cached, how, and what must never happen per call.
- `reference/language.md` — the normative grammar of the template
  language, error offsets, and a table of examples.

## Package layout

| module | owns |
|---|---|
| `tmpl/render.py` | `render(template, context)` and its private helpers |
| `tmpl/filters.py` | the filter registry `FILTERS`, the `filter_` decorator and every filter |
| `tmpl/errors.py` | `TemplateError` |
| `tmpl/__init__.py` | the package docstring only |

`render.py` knows nothing about individual filters (see
`reference/filters.md`). `filters.py` knows nothing about templates.

## Template language

The language is deliberately tiny; requests to extend it go to the
notification platform team first.

- `{{ path }}` and `{{ path | filter | filter }}` — nothing else. No
  conditionals, no loops, no arithmetic, no function calls, no literals.
- Paths are dotted mapping lookups. No attribute access, no indexing; the
  context is plain data assembled by the campaign service.
- Whitespace inside the braces is insignificant. Text outside placeholders,
  including lone braces, is copied verbatim.

## Errors and positions

Content editors see the renderer's error messages in the admin console,
next to the template they typed, and the console highlights the offending
spot. It can only do that if the error says where the problem is.

**Every error raised from `tmpl/render.py` is a `tmpl.errors.TemplateError`
constructed with the `pos=` keyword argument**, the zero-based offset into
the template of the placeholder (its opening `{{`) that caused the error.
Never raise `ValueError`, `KeyError`, `LookupError` or any other built-in
directly, and never raise `TemplateError` without `pos=` — the parameter is
optional only because `TemplateError` predates positions; new code always
passes it. Do not let a `KeyError` from a context lookup escape; translate
it.

Messages are short, lower-case, and name the thing that is wrong:
`undefined variable 'user.name'`, `unknown filter 'shout'`,
`unclosed placeholder`, `empty placeholder`. `TemplateError` appends the
offset itself; do not repeat it in the message.

## Typing

**Every function in `tmpl/` — public or private, top-level or nested,
including decorator inner functions — has a type annotation on every
parameter (`self` and `cls` excepted) and a return annotation.** Unannotated helpers are a blocking
review comment, because the notification service type-checks its use of
`tmpl` in strict mode and an unannotated function becomes an `Any` hole in
its checks. Use `collections.abc` types (`Mapping`, `Callable`) in
annotations, and `X | None` rather than `Optional[X]`.

## Style

- Python 3.11+, standard library only. No `re`-based template engines, no
  `string.Template`, no `str.format` on the template text (a template
  containing `{0}` must not be interpreted).
- One-line docstrings on public functions. Private helpers start with `_`.
- No module-level mutable state in `render.py` other than what
  `reference/performance.md` allows.
- No printing or logging; errors are reported by raising.

## Tests

Black-box tests import `tmpl.render.render`. Cover plain text, lone braces,
dotted paths, every filter, filter chains, each error case (checking that
it is a `ValueError`), and rendering one template with several contexts.
