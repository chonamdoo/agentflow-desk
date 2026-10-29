"""Corpus shape checks (design §17 C-skill 코퍼스·strata·소형 과제 라벨): every
dev task declares its stratum and size label, skill sizes fit the stratum,
and the Stage P plan is derived from the declarations alone."""

from __future__ import annotations

import json
import os
import re
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from harness import corpus, oracle  # noqa: E402

# `CSKILL_SPLIT=sealed` (+ `CSKILL_SEALED_ROOT`) validates the sealed set with the same checks.
SPLIT = os.environ.get("CSKILL_SPLIT", "dev")
EVALS = Path(__file__).resolve().parents[1]
TASKS = corpus.tasks(SPLIT)


@pytest.mark.parametrize("task", TASKS)
def test_every_task_declares_its_stratum_and_size_label(task):
    meta = json.loads((oracle.task_dir(task, SPLIT) / "meta.json").read_text(encoding="utf-8"))
    assert set(meta) == {"stratum", "small"} and isinstance(meta["small"], bool)
    assert meta["stratum"] in (None, "S1", "S2", "S3", "S4")


@pytest.mark.parametrize("task", TASKS)
def test_the_skill_size_fits_the_stratum(task):
    stratum = corpus.meta(task, SPLIT)["stratum"]
    skill = oracle.task_dir(task, SPLIT) / "skill"
    size = corpus.skill_bytes(task, SPLIT)
    if stratum == "S2":
        assert 16 * 1024 <= size <= 40 * 1024, size
        manifest = (skill / "manifest.yaml").read_text(encoding="utf-8")
        injected = re.findall(r"reference/[\w.-]+\.md", manifest)
        assert injected and all((skill / p).is_file() for p in injected)
        text = (skill / "SKILL.md").read_text(encoding="utf-8")
        assert all(p in text for p in injected), "SKILL.md names its reference files (native arm parity)"
    elif stratum is not None:
        assert (skill / "SKILL.md").stat().st_size <= 4 * 1024 and not (skill / "manifest.yaml").exists()


@pytest.mark.parametrize("task", TASKS)
def test_the_task_statement_never_restates_a_rule(task):
    text = (oracle.task_dir(task, SPLIT) / "task.md").read_text(encoding="utf-8").lower()
    assert "house rule" not in text and "skill" not in text


@pytest.mark.skipif(SPLIT != "dev", reason="the Stage P plan is the dev set")
def test_the_stage_p_plan_is_derived_from_the_declarations_only():
    plan = corpus.plan()
    assert all(corpus.meta(t)["stratum"] == s for t, s in plan)
    assert "rs-clamp" not in {t for t, _ in plan}  # Stage P is Python only (§17)
    assert plan == sorted(plan, key=lambda e: (e[1], e[0]))
