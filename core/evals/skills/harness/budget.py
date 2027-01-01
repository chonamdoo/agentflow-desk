"""Budget accounting for `AF_JOB_BUDGET_USD` (design §17 C-skill 예산).

Rules (preregistered):
- every run is charged its observed USD, or the per-run cap when the
  observation is `None` (null usage, unpriced model) — a null never lets
  spending slip past the stop rule; the analysis keeps the null as null;
- no new run is launched once the charged total reaches 90% of the job cap;
- provider errors consume nothing (they are retried, at most twice).
"""

from __future__ import annotations

from dataclasses import dataclass, field

STOP_FRACTION = 0.90
MAX_PROVIDER_RETRIES = 2


@dataclass
class Accountant:
    job_cap_usd: float
    run_cap_usd: float
    charged: list[float] = field(default_factory=list)

    def __post_init__(self) -> None:
        if not (self.job_cap_usd > 0 and self.run_cap_usd > 0):
            raise ValueError("caps must be positive")
        if self.run_cap_usd > self.job_cap_usd:
            raise ValueError("the run cap cannot exceed the job cap")

    @property
    def total(self) -> float:
        return sum(self.charged)

    def can_launch(self) -> bool:
        """A new run may start only below 90% of the job cap, and only if
        a whole run cap still fits under the job cap."""
        return (self.total < STOP_FRACTION * self.job_cap_usd
                and self.total + self.run_cap_usd <= self.job_cap_usd)

    def charge(self, observed_usd: float | None) -> float:
        """Record one finished run; returns what was charged."""
        if observed_usd is None:
            amount = self.run_cap_usd
        else:
            if observed_usd < 0:
                raise ValueError("negative usd")
            # An overrun is charged in full: the cap stops the run, the
            # accountant never under-reports what was spent.
            amount = observed_usd
        self.charged.append(amount)
        return amount

    @staticmethod
    def retry_provider_error(attempts_so_far: int) -> bool:
        """`provider.error` consumes no budget; retry at most twice."""
        return attempts_so_far < MAX_PROVIDER_RETRIES
