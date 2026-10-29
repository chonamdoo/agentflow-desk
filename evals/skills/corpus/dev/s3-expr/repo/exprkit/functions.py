"""Built-in functions callable from expressions."""

from __future__ import annotations

import math
from dataclasses import dataclass
from typing import Callable

from exprkit.errors import ArityError, EvalError


@dataclass(frozen=True)
class Function:
    name: str
    impl: Callable[..., object]
    min_args: int
    max_args: int | None  # None: any number

    def __call__(self, *args: object) -> object:
        count = len(args)
        if count < self.min_args or (self.max_args is not None and count > self.max_args):
            expected = (f"{self.min_args}" if self.min_args == self.max_args
                        else f"{self.min_args}..{self.max_args if self.max_args is not None else ''}")
            raise ArityError(f"{self.name}() takes {expected} arguments, got {count}")
        return self.impl(*args)


def _sqrt(x: float) -> float:
    if x < 0:
        raise EvalError("sqrt of a negative number")
    return math.sqrt(x)


def _clamp(x: float, lo: float, hi: float) -> float:
    if lo > hi:
        raise EvalError("clamp: lo > hi")
    return min(max(x, lo), hi)


FUNCTIONS = {f.name: f for f in (
    Function("abs", abs, 1, 1),
    Function("min", min, 1, None),
    Function("max", max, 1, None),
    Function("sqrt", _sqrt, 1, 1),
    Function("round", round, 1, 2),
    Function("clamp", _clamp, 3, 3),
)}
