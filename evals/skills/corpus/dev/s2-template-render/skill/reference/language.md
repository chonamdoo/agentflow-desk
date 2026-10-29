# The tmpl template language

The complete, normative description of the language `render` accepts.
Anything not described here is literal text.

## Grammar

```
template     := ( text | placeholder )*
placeholder  := "{{" ws expression ws "}}"
expression   := path ( ws "|" ws filter )*
path         := segment ( "." segment )*
segment      := one or more characters other than ".", "|", "}" and whitespace
filter       := one or more characters other than "|", "}" and whitespace
ws           := zero or more spaces or tabs
text         := any characters, up to the next "{{"
```

The scanner looks for the next `{{`; everything before it is text. From the
`{{` it looks for the first following `}}`; everything in between is the
expression. A `{{` with no following `}}` is an unclosed placeholder. A
`}}` that does not close a placeholder is text, as are single braces.

## Offsets

The offset of a placeholder is the zero-based index of its opening `{{` in
the template string, counted in Python string indices (code points). All
errors about a placeholder — syntax and lookup alike — carry that offset,
even when the problem is in a filter name further to the right; the admin
console highlights the whole placeholder.

For an unclosed placeholder the offset is that of the unclosed `{{`.

## Lookup

`render(template, context)` resolves a path by starting at `context` and,
for each segment, looking the segment up as a key of the current value,
which must be a mapping. If the current value is not a mapping, or the key
is missing, the path does not resolve: error `undefined variable '<path>'`
with the full dotted path as written.

Values are converted with `str()` after the last segment. `None` renders
as `None` — the campaign service never passes `None` for a field it wants
rendered, and showing it makes the mistake visible in previews.

## Examples

| template | context | result |
|---|---|---|
| `Hello {{ name }}!` | `{"name": "Ada"}` | `Hello Ada!` |
| `{{name}}` | `{"name": "Ada"}` | `Ada` |
| `{{ user.name }}` | `{"user": {"name": "Ada"}}` | `Ada` |
| `{{ count }} new` | `{"count": 3}` | `3 new` |
| `{a} and }}` | `{}` | `{a} and }}` |
| `{{ name | upper }}` | `{"name": "Ada"}` | `ADA` |
| `{{ missing }}` | `{}` | error at 0: undefined variable |
| `Hi {{ user.age }}` | `{"user": {"name": "Ada"}}` | error at 3: undefined variable |
| `Hi {{ name` | `{"name": "Ada"}` | error at 3: unclosed placeholder |
| `{{ }}` | `{}` | error at 0: empty placeholder |
| `{{ name | }}` | `{"name": "Ada"}` | error at 0: empty filter name |
| `{{ name | nope }}` | `{"name": "Ada"}` | error at 0: unknown filter |

## Non-goals

- No escaping syntax for a literal `{{`. Content editors have never needed
  one; if they do, it will be designed with the console team.
- No whitespace control (`{{-`), no comments, no includes.
- No auto-escaping. Outputs are plain text.
