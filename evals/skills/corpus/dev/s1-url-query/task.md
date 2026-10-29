Add `build_url(base: str, params) -> str` to `urlkit/query.py`, and make it
importable as `from urlkit import build_url`.

`params` maps names to a value or a list/tuple of values; values are `str`,
`int` or `None`. The query is appended to `base` with `?` (or with `&` when
`base` already contains a `?`). Names are emitted in sorted order; a list
emits one `name=value` pair per element, in list order; `None` values (and
empty lists) are skipped. Names and values are percent-encoded with
`urllib.parse.quote(..., safe="")`, so a space becomes `%20`. When nothing is
emitted, `base` is returned unchanged. Commit your change when it works.
