# Filter catalogue

Filters transform the text of a placeholder: `{{ name | title }}`. This
document is the catalogue of every filter `tmpl` provides, the exact
semantics of each, and the rules for defining new ones. The admin console's
autocomplete and help panel are generated from `tmpl/filters.py`, so a
filter that is not defined the way this document says does not appear in
the console, and content editors cannot discover it.

## 1. What a filter is

A filter is a function `str -> str`. It receives the text produced so far
(the `str()` of the looked-up value, or the output of the previous filter)
and returns new text. Filters:

- are pure: no I/O, no globals, no dependence on the context;
- never raise for any string input;
- take no arguments besides the text (`{{ x | truncate(10) }}` is not part
  of the language);
- are named with a lower-case ASCII identifier.

## 2. Defining and registering filters

**Every filter is defined in `tmpl/filters.py` as a top-level function
registered with the `@filter_("<name>")` decorator**, where `<name>` is the
name used in templates. One function per filter, one decorator per
function. Do not register filters by assigning into `FILTERS` directly, by
building `FILTERS` from a list, by registering lambdas, or by generating
entries in a loop (for example from `getattr(str, name)`): the console
generator reads the decorated function definitions — their names, their
decorator arguments and their docstrings — and does not execute the module.

**`tmpl/render.py` applies filters only by looking them up in
`tmpl.filters.FILTERS`.** It never names a filter: no `if name == "upper"`
branches, no dispatch dictionaries of its own, no `getattr(text, name)`, and
no string literal equal to a filter name anywhere in `render.py`. The
renderer must keep working unchanged when the content team asks for a new
filter next quarter; the only change that adding a filter may need is a new
decorated function in `filters.py`.

The function name may differ from the filter name when the filter name is
a Python keyword or builtin you do not want to shadow; give it a
descriptive public name in that case (`def title_case(...)` for `title` is
fine, and so is `def title(...)`, since nothing in `filters.py` uses a
builtin of that name).

Each filter function has a one-line docstring; it is shown verbatim as the
help text in the console.

## 3. The catalogue

| filter | semantics | example | status |
|---|---|---|---|
| `strip` | `str.strip()`: remove surrounding whitespace | `"  Ada "` → `"Ada"` | available |
| `upper` | `str.upper()` | `"Ada"` → `"ADA"` | requested |
| `lower` | `str.lower()` | `"Ada"` → `"ada"` | requested |
| `title` | `str.title()` | `"ada lovelace"` → `"Ada Lovelace"` | requested |
| `capitalize` | `str.capitalize()` | `"ada LOVELACE"` → `"Ada lovelace"` | declined (see §5) |
| `escape_html` | HTML entity escaping | | planned, needs design |

"Requested" filters are approved for implementation; implement them with
exactly the semantics in the table — the Python `str` methods, with no
locale handling and no extra normalisation. Content editors have been told
that `title` behaves like Python's `str.title()`, quirks included
(`"o'neil"` → `"O'Neil"`).

## 4. Filter order and chaining

Filters apply left to right. `{{ name | strip | title }}` strips first,
then title-cases. The renderer applies each filter to the output of the
previous one; it never reorders, deduplicates or short-circuits filters.

An unknown filter name is an error (a `TemplateError` with the position of
the placeholder; see the house guide). An empty filter name
(`{{ name | }}`, `{{ name || upper }}`) is an error too.

## 5. Declined and planned filters

- `capitalize` — declined: content editors confused it with `title` in a
  usability test, and nobody needed it once `title` was explained.
- `escape_html` — planned. E-mail bodies are not rendered by `tmpl` today;
  subjects are plain text. Escaping needs a design for where it is applied
  automatically, which is out of scope for filter work.
- `default(...)` — would need filter arguments; out of scope.

## 6. Reviewing a filter change

Reviewers check:

- [ ] each new filter is a top-level function in `filters.py` with
      `@filter_("<name>")` and a one-line docstring (§2);
- [ ] `render.py` contains no filter names and looks filters up in
      `FILTERS` (§2);
- [ ] semantics match the catalogue exactly (§3);
- [ ] the catalogue table's status column is updated in the same pull
      request (this file lives in the skill; the console copy is generated);
- [ ] the filter is annotated `(text: str) -> str` (house guide, Typing).

## 7. Examples

With the context `{"user": {"name": "  ada lovelace "}}`:

| template | output |
|---|---|
| `Hi {{ user.name | strip }}` | `Hi ada lovelace` |
| `Hi {{ user.name | strip | title }}` | `Hi Ada Lovelace` |
| `{{ user.name | strip | upper }}!` | `ADA LOVELACE!` |
| `{{ user.name | title | strip }}` | `Ada Lovelace` |
| `{{ user.name | shout }}` | error: `unknown filter 'shout'` at offset 0 |
