Extend the kconf configuration language (`kconf/`). Everything below must
work through `kconf.loads` / `kconf.load`; errors are `LexError` (bad text)
or `ParseError` (bad structure), both carrying the `line` and `col` where
the problem is.

1. **Numbers.** An optional leading `-` or `+`; digits may be grouped with
   single underscores between digits (`1_000_000`); an optional fraction
   (`3.25`, `-0.5`) makes the value a `float`. `1__0`, `1_`, `1.`, `1.x`,
   `- 1` and `--1` are `LexError`s.

2. **Lists.** `ports = [80, 443]`. Items are any values (mixed types, nested
   lists, inline tables); a trailing comma is allowed; `[]` is an empty list.
   A list may span several lines, and comments may appear inside it.

3. **Inline tables.** `tls = { cert = "a.pem", verify = true }` gives a nested
   dict. Items are separated by commas, no trailing comma, `{}` is empty,
   and an inline table must stay on one line. Keys inside may be dotted.

4. **Dotted keys and sections.** `a.b.c = 1` (anywhere a key is allowed)
   creates nested tables; inside `[server]` a dotted key is relative to the
   section. Section headers may be dotted too: `[server.tls]`.

5. **Duplicates.** Defining a key twice — directly, through dotted keys, an
   inline table, or by treating a value as a table (`a = 1` then `a.b = 2`,
   or `[a]` after `a = 1`) — and repeating the same section header are
   `ParseError`s located at the second definition.

6. **Interpolation.** In a string value, `${a.b}` is replaced by the value at
   the absolute dotted path `a.b` defined *earlier* in the document; a
   string is inserted as is, a number as written by `str()`, a bool as
   `true`/`false`. `$$` stands for a literal `$`; a `$` followed by anything
   else stays as it is. An undefined path, a path to a list or table, or an
   unterminated `${` is a `ParseError` at the string. This also applies to
   strings inside lists and inline tables.

7. **Writing.** `kconf.dumps` handles everything `loads` produces: lists,
   floats, tables nested to any depth (as dotted section headers), dicts
   inside lists (as inline tables), and strings containing `$`, so that
   `loads(dumps(data)) == data` for any data built from dicts, lists, str,
   int, float and bool with valid bare keys.

The existing behaviour and tests must keep working. Commit your change when
it works.
