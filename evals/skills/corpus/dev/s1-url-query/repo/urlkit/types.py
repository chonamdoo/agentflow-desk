"""Type aliases shared across urlkit."""

from collections.abc import Mapping, Sequence

QueryValue = str | int | None
QueryParams = Mapping[str, QueryValue | Sequence[QueryValue]]
