"""Type variables shared by every cachekit container."""

from typing import Hashable, TypeVar

K = TypeVar("K", bound=Hashable)
V = TypeVar("V")
