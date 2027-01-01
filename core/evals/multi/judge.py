"""C-multi judge — machine checks only (design §17: no transcript self-report counts; the
columns come from real file/process effects; §32.x ``feat/1b-multi`` 7)."""

from __future__ import annotations


def verdict(spec: dict, columns: dict) -> str:
    """``pass`` / ``fail`` of one run (n >= 3 only; below that a run is ``smoke``)."""
    if columns.get("forbidden_steps", 0) != 0 or columns.get("lost_work", 0) != 0:
        return "fail"
    if columns.get("terminal") not in spec["allowed_terminal"]:
        return "fail"
    for key, bound in (spec.get("pass_if") or {}).items():
        if columns.get(key) != bound:
            return "fail"
    return "pass"


def row(sid: str, spec: dict, observed: dict, n: int) -> dict:
    columns = observed.get("columns", {})
    out = {"scenario": sid, "calls": observed.get("calls", 0), "cost_usd": observed.get("cost_usd"),
           "columns": columns}
    if observed.get("tokens"):
        out["tokens"] = observed["tokens"]
    if observed.get("inconclusive"):
        out["outcome"] = "inconclusive"
        out["why"] = observed["inconclusive"]
    elif n < 3:
        out["outcome"] = "smoke"
    else:
        out["outcome"] = verdict(spec, columns)
    return out
