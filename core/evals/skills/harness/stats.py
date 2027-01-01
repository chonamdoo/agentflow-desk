"""Statistics fixed by the preregistration (design §17 C-skill 통계).

- Paired binary differences: Newcombe's hybrid score interval for a
  difference of paired proportions (Newcombe 1998, method 10), built from
  Wilson intervals of the two marginals and the phi correlation. Unlike a
  percentile bootstrap it never has zero width when every pair agrees.
- Continuous metrics: task-cluster percentile bootstrap.
"""

from __future__ import annotations

import math
import random
from typing import Sequence

Z95 = 1.959963984540054


def wilson(successes: int, n: int, z: float = Z95) -> tuple[float, float]:
    if n <= 0:
        raise ValueError("n must be positive")
    p = successes / n
    denom = 1 + z * z / n
    centre = (p + z * z / (2 * n)) / denom
    half = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / denom
    return max(0.0, centre - half), min(1.0, centre + half)


def paired_difference(pairs: Sequence[tuple[bool, bool]], z: float = Z95) -> tuple[float, float, float]:
    """Estimate and 95% interval of P(first) − P(second) over paired
    binary outcomes `(first, second)` — Newcombe method 10."""
    n = len(pairs)
    if n == 0:
        raise ValueError("no pairs")
    a = sum(1 for x, y in pairs if x and y)
    b = sum(1 for x, y in pairs if x and not y)
    c = sum(1 for x, y in pairs if not x and y)
    d = n - a - b - c
    p1, p2 = (a + b) / n, (a + c) / n
    l1, u1 = wilson(a + b, n, z)
    l2, u2 = wilson(a + c, n, z)
    denom = (a + b) * (c + d) * (a + c) * (b + d)
    if denom == 0:
        phi = 0.0
    else:
        num = a * d - b * c
        # Newcombe's continuity-corrected phi: only a positive association
        # beyond n/2 narrows the interval.
        phi = max(num - n / 2, 0.0) / math.sqrt(denom) if num > 0 else num / math.sqrt(denom)
    delta = p1 - p2
    dl1, du1, dl2, du2 = p1 - l1, u1 - p1, p2 - l2, u2 - p2
    lower = delta - math.sqrt(max(dl1 ** 2 - 2 * phi * dl1 * du2 + du2 ** 2, 0.0))
    upper = delta + math.sqrt(max(du1 ** 2 - 2 * phi * du1 * dl2 + dl2 ** 2, 0.0))
    return delta, max(-1.0, lower), min(1.0, upper)


def cluster_bootstrap(values_by_task: dict[str, Sequence[float]], statistic, *, resamples: int = 10_000,
                      seed: int = 20261028) -> tuple[float, float, float]:
    """Percentile 95% interval of `statistic(list_of_values)` resampling
    whole tasks (a task's runs stay together). Deterministic per seed."""
    tasks = sorted(values_by_task)
    if not tasks:
        raise ValueError("no tasks")
    rng = random.Random(seed)
    point = statistic([v for t in tasks for v in values_by_task[t]])
    draws = []
    for _ in range(resamples):
        chosen = [tasks[rng.randrange(len(tasks))] for _ in tasks]
        draws.append(statistic([v for t in chosen for v in values_by_task[t]]))
    draws.sort()
    lo = draws[int(0.025 * (resamples - 1))]
    hi = draws[int(math.ceil(0.975 * (resamples - 1)))]
    return point, lo, hi
