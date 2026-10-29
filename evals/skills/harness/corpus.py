"""The dev corpus declarations (design §17 C-skill 코퍼스): `meta.json` per
task names its stratum and small-task label; the Stage P plan is derived
from them alone (no post-hoc task choice, §33.5)."""

from __future__ import annotations

import json
from pathlib import Path

from . import oracle

STRATA = ("S1", "S2", "S3", "S4")


def meta(task: str, split: str = "dev") -> dict:
    return json.loads((oracle.task_dir(task, split) / "meta.json").read_text(encoding="utf-8"))


def tasks(split: str = "dev") -> list[str]:
    root = oracle.root(split) / "corpus" / split
    return sorted(p.name for p in root.iterdir() if p.is_dir()) if root.is_dir() else []


def skill_bytes(task: str, split: str = "dev") -> int:
    skill = oracle.task_dir(task, split) / "skill"
    return sum(p.stat().st_size for p in skill.rglob("*.md") if p.is_file())


def plan(split: str = "dev") -> list[tuple[str, str]]:
    entries = [(t, meta(t, split)["stratum"]) for t in tasks(split)]
    return sorted(((t, s) for t, s in entries if s in STRATA), key=lambda e: (e[1], e[0]))
