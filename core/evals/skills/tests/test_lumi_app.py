"""S5 app chain pilot preparation (design §17 S5 앱 체인 파일럿): the contract
sentence leaves every step's statement, on and native get the same skill
bytes, and a step's files land as one base commit. Needs the private evals
checkout; skipped without it."""

from __future__ import annotations

import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import lumi_app_pilot as pilot  # noqa: E402

pytestmark = pytest.mark.skipif(not (pilot.CHAIN / "b0.bundle").is_file(), reason="private evals checkout absent")


@pytest.mark.parametrize("step", pilot.STEPS)
def test_the_statement_no_longer_names_the_contract_file(step):
    text = pilot.task_text(step)
    assert "architecture.md" not in text.replace("ARCHITECTURE.md", "")
    assert pilot.case(step)["bare_note"] in text


def test_on_and_native_receive_the_same_skill_bytes(tmp_path):
    _, native = pilot.seed("native", tmp_path / "native", Path("/nonexistent"))
    skill = (native / ".claude" / "skills" / "architecture" / "SKILL.md").read_bytes()
    assert skill == pilot.skill_bytes() and skill.startswith(b"---\nname: architecture\n")


def test_a_step_lands_as_one_base_commit_without_the_contract(tmp_path):
    home, repo = pilot.seed("off", tmp_path / "off", Path("/nonexistent"))
    before = pilot.git(repo, "rev-parse", "HEAD", home=home)
    base = pilot.add_step_files("F2", repo, home)
    assert pilot.git(repo, "rev-parse", "HEAD~1", home=home) == before
    changed = pilot.git(repo, "diff", "--name-only", before, base, home=home).splitlines()
    assert "task/chain/F2/architecture.md" not in changed
    assert any(p.endswith("ReportedMessageRepository.kt") for p in changed)
    (repo / changed[-1]).write_text("tampered\n", encoding="utf-8")
    pilot.git(repo, "commit", "-qam", "tamper", home=home)
    with pytest.raises(RuntimeError, match="harness-error"):
        pilot.add_step_files("F2", repo, home)
