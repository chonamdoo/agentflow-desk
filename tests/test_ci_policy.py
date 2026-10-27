from __future__ import annotations

import re
from itertools import chain
from pathlib import Path

import pytest
import yaml

FULL_SHA = re.compile(r"[0-9a-fA-F]{40}")
DOCKER_DIGEST = re.compile(r"docker://[^@\s]+@sha256:[0-9a-f]{64}")


def unpinned_refs(text: str) -> list[str]:
    """Every action or reusable-workflow reference not pinned to a 40-hex commit."""
    workflow = yaml.safe_load(text) or {}
    unpinned = []
    for job in (workflow.get("jobs") or {}).values():
        for entry in chain((job,), job.get("steps") or []):
            if "uses" not in entry:
                continue
            uses = entry["uses"]
            if not isinstance(uses, str):
                unpinned.append(repr(uses))
                continue
            if uses.startswith("./"):
                continue
            if uses.startswith("docker://"):
                if DOCKER_DIGEST.fullmatch(uses) is None:
                    unpinned.append(uses)
                continue
            _repository, _, ref = uses.partition("@")
            if FULL_SHA.fullmatch(ref) is None:
                unpinned.append(uses)
    return unpinned


def test_repository_actions_use_full_commit_shas(repo: Path):
    """원장 #332 — 유지(범위 확장: v2는 `actions/*`까지 모든 action·reusable workflow 참조를 40자리 commit SHA로 고정, packaging r1 §6.1).

    Each workflow under ``.github/workflows`` is checked; there must be at
    least the ``ci`` and ``release`` workflows.
    """
    workflows = sorted((repo / ".github" / "workflows").glob("*.y*ml"))
    assert {path.name for path in workflows} >= {"ci.yml", "release.yml"}
    for path in workflows:
        assert unpinned_refs(path.read_text(encoding="utf-8")) == [], path.name


@pytest.mark.parametrize(
    "reference",
    (
        "actions/checkout@v4",
        "pnpm/action-setup@v4",
        "vendor/tool@main",
        "vendor/tool@" + "a" * 39,
        "vendor/tool@" + "a" * 41,
        "vendor/tool@" + "a" * 39 + "g",
        "vendor/tool",
        "actions-evil/tool/subdir@v1",
        "docker://alpine:3.8",
        "docker://alpine:latest",
        "docker://alpine",
        "docker://alpine@sha256:" + "a" * 63,
    ),
)
def test_policy_rejects_mutable_action_refs(reference):
    """원장 #332 — 유지(tag·branch·길이·hex가 틀린 SHA·ref 없는 참조·유사 owner, digest 없는 `docker://` 이미지는 통과하지 않는다)."""
    text = yaml.safe_dump({"jobs": {"check": {"steps": [{"uses": reference}]}}})
    assert unpinned_refs(text) == [reference]


@pytest.mark.parametrize(
    "reference",
    (
        "vendor/tool@" + "a" * 40,
        "vendor/tool/subdir@" + "A" * 40,
        "actions/checkout@" + "0" * 40,
        "./.github/actions/local",
        "docker://alpine@sha256:" + "a" * 64,
    ),
)
def test_policy_accepts_pinned_and_local_refs(reference):
    """원장 #332 — 유지(고정된 참조·로컬 action은 통과하고 `with`·`run` 안의 문자열은 참조로 보지 않는다)."""
    text = yaml.safe_dump(
        {
            "jobs": {
                "check": {
                    "steps": [
                        {"uses": reference, "with": {"uses": "vendor/tool@main"}},
                        {"run": "echo 'uses: vendor/tool@main'"},
                    ]
                }
            }
        }
    )
    assert unpinned_refs(text) == []


@pytest.mark.parametrize(("ref", "expected_unpinned"), (("main", True), ("b" * 40, False)))
def test_policy_checks_reusable_workflow_refs(ref, expected_unpinned):
    """원장 #332 — 유지(job-level reusable workflow 참조도 같은 규칙)."""
    reference = f"vendor/tool/.github/workflows/check.yml@{ref}"
    text = yaml.safe_dump({"jobs": {"check": {"uses": reference}}})
    assert unpinned_refs(text) == ([reference] if expected_unpinned else [])
