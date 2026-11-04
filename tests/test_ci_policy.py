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


WORKFLOW_DIR = Path(".github") / "workflows"
PUBLISHING = (
    re.compile(r"\bnpm\b[\s\"',\[\]]+(publish|login|adduser|dist-tag)\b"),
    re.compile(r"\bgh\s+release\b"),
    re.compile(r"\bgit\s+(push|tag)\b"),
    re.compile(r"NPM_TOKEN|NODE_AUTH_TOKEN|registry-url"),
    re.compile(r"action-gh-release|create-release|upload-release-asset"),
)


def _strings(value) -> list[str]:
    if isinstance(value, str):
        return [value]
    if isinstance(value, dict):
        return [s for k, v in value.items() for s in (*_strings(k), *_strings(v))]
    if isinstance(value, list):
        return [s for v in value for s in _strings(v)]
    return []


def _permissions(workflow: dict) -> list[object]:
    found = [workflow.get("permissions")]
    found += [job.get("permissions") for job in (workflow.get("jobs") or {}).values()]
    return [p for p in found if p is not None]


def test_workflows_never_publish(repo: Path):
    """원장 해당 없음 — §20.3 "외부에 공개되는 행동은 dry run까지"·§32.x `feat/1b-packaging`(§31 "게시는 사용자 확인 뒤"): 어떤 workflow·도구에도 npm publish·로그인·GitHub Release·태그 push·쓰기 권한이 없다."""
    workflows = sorted((repo / WORKFLOW_DIR).glob("*.y*ml"))
    for path in workflows:
        workflow = yaml.safe_load(path.read_text("utf-8")) or {}
        text = "\n".join(_strings(workflow))
        for pattern in PUBLISHING:
            assert pattern.search(text) is None, (path.name, pattern.pattern)
        for permissions in _permissions(workflow):
            assert permissions != "write-all", path.name
            if isinstance(permissions, dict):
                assert "write" not in permissions.values(), (path.name, permissions)
        triggers = workflow.get(True, workflow.get("on"))
        if path.name == "release.yml":
            assert triggers == {"workflow_dispatch": None}
    for path in sorted((repo / "tools").iterdir()) + sorted((repo / "npm").rglob("*.js*")):
        if path.suffix not in {".sh", ".py", ".js", ".json"}:
            continue
        code = "\n".join(line for line in path.read_text("utf-8").splitlines()
                         if not line.lstrip().startswith(("#", "//")))
        for pattern in PUBLISHING:
            assert pattern.search(code) is None, (path.name, pattern.pattern)


def _runs(job: dict) -> str:
    return "\n".join(str(step.get("run", "")) for step in job.get("steps") or [])


def test_workflows_define_the_1b_builds_and_npm_smoke(repo: Path):
    """원장 해당 없음 — packaging r1 §6.5 1b 잡(§32.x `feat/1b-packaging`): `build-linux-arm64`(교차·rust-lld)·`build-darwin-arm64`(macOS runner, 미서명)·`install-smoke-npm`, release dry run은 세 타깃 전부를 pack."""
    ci = yaml.safe_load((repo / WORKFLOW_DIR / "ci.yml").read_text("utf-8"))["jobs"]
    arm = ci["build-linux-arm64"]
    assert arm["runs-on"].startswith("ubuntu-")
    assert arm["env"]["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER"] == "rust-lld"
    assert "rustup target add" in _runs(arm) and "aarch64-unknown-linux-musl" in arm["env"].values()
    assert "--locked" in _runs(arm) and "check-release-binary.sh" in _runs(arm)
    darwin = ci["build-darwin-arm64"]
    assert darwin["runs-on"].startswith("macos-")
    assert "aarch64-apple-darwin" in darwin["env"].values() and "--locked" in _runs(darwin)
    assert "codesign -s" not in _runs(darwin) and "notarytool" not in _runs(darwin)
    smoke = ci["install-smoke-npm"]
    assert smoke["needs"] == ["build-linux-x64"]
    assert "tools/npm-pack-dry-run.py" in _runs(smoke) and "tools/install-smoke-npm.sh" in _runs(smoke)

    release = yaml.safe_load((repo / WORKFLOW_DIR / "release.yml").read_text("utf-8"))["jobs"]
    builds = {"build-linux-x64", "build-linux-arm64", "build-darwin-arm64"}
    assert builds <= set(release)
    assert {release[j]["env"]["TARGET"] for j in builds} == {
        "x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl", "aarch64-apple-darwin"}
    package = release["package"]
    assert set(package["needs"]) == builds
    assert "tools/release-dry-run.sh --all-targets" in _runs(package)
    assert "tools/npm-pack-dry-run.py" in _runs(package) and "--allow-partial" not in _runs(package)
    assert "tools/install-smoke-npm.sh" in _runs(package)


def test_workflows_define_the_v1_roundtrip_smoke(repo: Path):
    """원장 해당 없음 — packaging r1 §6.5 `v1-roundtrip`(§32.x `feat/1b-uninstall-v1`): build 산출물로 `tools/v1-roundtrip.sh`를 돌리는 required 잡 — v1을 받거나 실행하는 단계가 없다."""
    ci = yaml.safe_load((repo / WORKFLOW_DIR / "ci.yml").read_text("utf-8"))["jobs"]
    job = ci["v1-roundtrip"]
    assert job["needs"] == ["build-linux-x64"]
    assert "sh tools/v1-roundtrip.sh" in _runs(job)
    assert "references/" not in _runs(job) and "pip install" not in _runs(job)


def test_darwin_probe_callers_keep_seatbelt_assertion_and_use_installed_fixture(repo: Path):
    """§32.x darwin-port: both callers install before ordinary origin relay."""
    ci = yaml.safe_load((repo / WORKFLOW_DIR / "ci.yml").read_text("utf-8"))["jobs"]
    darwin = _runs(ci["build-darwin-arm64"])
    local = (repo / "tools/local-ci.sh").read_text("utf-8")
    local_darwin = local.split("job_build_darwin_arm64() (", 1)[1].split("\n)", 1)[0]
    for caller in (darwin, local_darwin):
        assert "sh tools/sandbox-probe-fixture.sh" in caller
        assert '\'"backend": "seatbelt"\'' in caller
        assert '"$bin" sandbox probe' not in caller
        assert 'release/af" sandbox probe' not in caller


def test_probe_fixture_dispatches_real_binary_without_installing_the_caller(repo: Path, af_bin: Path, tmp_path: Path):
    """Actual Linux-compatible dispatch smoke; no backend availability claim."""
    import json
    import os
    import subprocess

    caller = tmp_path / "caller"
    caller.mkdir()
    home = tmp_path / "caller-home"
    home.mkdir()
    (home / "sentinel").write_bytes(b"preserve host home\n")
    temporary = tmp_path / "private-temp"
    temporary.mkdir()
    env = {**os.environ, "HOME": str(home), "TMPDIR": str(temporary)}
    # Ordinary origin relay really refuses an uninstalled caller. Installing
    # the disposable fixture must fix this without relaxing that boundary.
    refused = subprocess.run([str(af_bin), "sandbox", "probe"], cwd=caller,
                             env=env, capture_output=True, timeout=30)
    assert refused.returncode == 2
    result = subprocess.run(["sh", str(repo / "tools/sandbox-probe-fixture.sh"), str(af_bin)],
                            cwd=caller, env=env, capture_output=True, text=True, timeout=60)
    assert result.returncode == 0, result.stderr
    probe = json.loads(result.stdout)
    assert set(probe) == {"abi", "backend", "launchable_profiles", "required_abi", "scope"}
    assert probe["required_abi"] == 3
    assert probe["backend"] in (None, "landlock", "seatbelt")
    assert list(caller.iterdir()) == []
    assert {p.name for p in home.iterdir()} == {"sentinel"}
    assert (home / "sentinel").read_bytes() == b"preserve host home\n"
    assert list(temporary.iterdir()) == [], "the installed disposable fixture was removed"
