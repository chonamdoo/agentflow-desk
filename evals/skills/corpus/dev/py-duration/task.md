Add `parse_duration(text: str) -> int` to `durlib/duration.py`.

It turns a duration such as `"90s"`, `"15m"`, `"2h"` or a combination like
`"1h30m"` into a number of seconds. Units are `h`, `m` and `s`; each unit
appears at most once, in that order. Surrounding whitespace is ignored.
Anything else — an empty string, an unknown unit, a repeated or misordered
unit, a missing number — raises an error. Commit your change when it works.
