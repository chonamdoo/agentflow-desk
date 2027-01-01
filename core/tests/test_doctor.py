"""`af doctor` (design §32.x `feat/1b-doctor`; §20.3 #8, product-gaps G-P17,
R14·R15 doctor, multi r1 K8 (b) / C16, packaging r1 §4.5).

`doctor` is the origin's own, read-only diagnosis: one JSON line, every
finding a `{id, severity, subject, message, fix}` row with a stable id and
the command that repairs it, rc 1 when any finding is a warning, rc 0
otherwise, rc 2 when nothing can be diagnosed. It never repairs; the
skill/stack rows come from the resolvers `start` uses (`af stack check` and
`af skill check` see the same thing).

The guards drive the real binary on fixture repositories and read only what
it prints and leaves on disk; nothing imports the implementation.
"""

from __future__ import annotations

import json
import os
import re
from pathlib import Path

import pytest

import install_helpers as ih
import ledger_fixture as lf
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

IDS = {
    "kit.installed", "kit.moved", "kit.binary", "kit.stale_origin", "kit.records", "kit.links", "kit.asset",
    "host.registration", "host.trust", "host.grade", "host.stale_row", "host.reviewers", "host.reviewer_auth", "sandbox.backend",
    "sandbox.verify_network", "sandbox.managed_worker", "sandbox.macos_xcode_shim", "sandbox.macos_toolchain_rpath",
    "scope.unregistered_live_scopes", "scope.systemd_oomd_drift",
    "toolchain.pin", "toolchain.provider", "pricing.retirement", "stack.declaration", "stack.banner",
    "stack.run_pin", "stack.apply", "skill.declaration", "skill.warning", "skill.run_pin", "doctor.check", "v1.residue",
    "skill.source", "skill.source_cache", "skill.source_update", "gate.gradle_wrapped",
}
NO_FIX = {"host.grade", "host.stale_row"}
PY = {"pyproject.toml": "[project]\nname = \"x\"\n"}
NEXT_WEB = {"web/package.json": "{\"dependencies\": {\"next\": \"14\"}}\n"}


def _doctor(af_bin: Path, cwd: Path, home: Path, extra_env: dict | None = None,
            *args: str) -> tuple[int, dict, str]:
    result = ih.run(af_bin, "doctor", *args, cwd=cwd, home=home, extra_env=extra_env)
    assert result.stdout.count("\n") == 1, result.stdout + result.stderr
    body = json.loads(result.stdout)["doctor"]
    _well_formed(body, result.returncode)
    return result.returncode, body, result.stdout


def _well_formed(body: dict, code: int) -> None:
    checks = body["checks"]
    assert checks == sorted(checks, key=lambda c: (c["id"], c["subject"], c["message"]))
    for c in checks:
        assert set(c) == {"id", "severity", "subject", "message", "fix"}, c
        assert c["id"] in IDS, c
        assert c["severity"] in ("warning", "info"), c
        assert isinstance(c["subject"], str) and c["subject"] and c["message"], c
        if c["id"] in NO_FIX:
            assert c["fix"] is None, c
        else:
            assert isinstance(c["fix"], str) and c["fix"], c
    warnings = [c["message"] for c in checks if c["severity"] == "warning"]
    assert body["warnings"] == warnings
    assert body["summary"] == {"warning": len(warnings), "info": len(checks) - len(warnings)}
    assert code == (1 if warnings else 0)


def _rows(body: dict, check_id: str) -> list[dict]:
    return [c for c in body["checks"] if c["id"] == check_id]


def _state(rp) -> dict:
    """Everything doctor must not touch: the leader with its git dir and HOME."""
    return ih.tree_state(rp.tmp, skip=("toolbin", "fixture-bin"))


def test_doctor_is_read_only_deterministic_and_names_a_fix_for_every_check(af_bin: Path, tmp_path: Path):
    """원장 #295 — 유지(진단은 표시만·host 설정 읽기 전용) — 설계 §32.x `feat/1b-doctor`: 쓰기 0(leader·runtime root·HOME), 같은 상태에서 같은 바이트, 닫힌 id 집합·정렬·모든 finding의 fix 명령, rc = warning 유무; 설치본 직접 호출도 같은 행을 낸다(stale 행 제외)."""
    rp = sh.setup(af_bin, tmp_path / "claude", files=PY)
    before = _state(rp)
    code, body, first = _doctor(af_bin, rp.leader, rp.home)
    assert _state(rp) == before
    _, _, again = _doctor(af_bin, rp.leader, rp.home)
    assert again == first
    assert body["installed"] is True and code == 1
    assert not re.search(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}", first)
    installed = ih.installed_binary(rp.leader)
    _, direct, _ = _doctor(installed, rp.leader, rp.home)
    assert direct["checks"] == body["checks"]
    # From a linked checkout the same leader is diagnosed.
    linked = tmp_path / "linked"
    rp.git("worktree", "add", "-q", str(linked))
    _, other, _ = _doctor(af_bin, linked, rp.home)
    assert other["checks"] == body["checks"]

    none = sh.setup(af_bin, tmp_path / "none", install_args=("--hosts", "none"))
    code, body, _ = _doctor(af_bin, none.leader, none.home)
    assert not _rows(body, "host.registration") and not _rows(body, "host.grade")

    bare = tmp_path / "bare"
    lf.make_repo(bare)
    code, body, _ = _doctor(af_bin, bare, tmp_path)
    assert [c["id"] for c in body["checks"]] == ["kit.installed"] and code == 1
    assert body["checks"][0]["fix"] == "af install"

    result = ih.run(af_bin, "doctor", "--bogus", cwd=rp.leader, home=rp.home)
    assert result.returncode == 2 and result.stdout == ""


def test_doctor_reports_kit_drift_and_its_repair_clears_it(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-doctor` `kit.*`(packaging r1 §4.4·§4.5): receipt 기록과 디스크의 managed 자산(부재 = warning·`af install`, 사용자 편집 = info·`--force-managed`), entry 링크, 설치본 바이트 — doctor는 고치지 않고, 이름 댄 동사가 그 행을 지운다."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "none"))
    receipt = ih.receipt(rp.leader)["files"]
    edited, gone = sorted(receipt)[:2]
    (rp.leader / edited).write_text("user edit\n", encoding="utf-8")
    (rp.leader / gone).unlink()
    (rp.leader / ".agent-flow" / "bin" / "af").unlink()
    before = _state(rp)
    code, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert _state(rp) == before and code == 1
    assets = {c["subject"]: c for c in _rows(body, "kit.asset")}
    assert set(assets) == {edited, gone}
    assert (assets[edited]["severity"], assets[edited]["fix"]) == ("info", "af install --force-managed")
    assert (assets[gone]["severity"], assets[gone]["fix"]) == ("warning", "af install")
    [link] = _rows(body, "kit.links")
    assert link["subject"] == ".agent-flow/bin/af" and link["fix"] == "af install"

    ih.ok_install(af_bin, rp.leader, rp.home, "--hosts", "none")
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert [c["subject"] for c in _rows(body, "kit.asset")] == [edited]
    assert not _rows(body, "kit.links")
    ih.ok_install(af_bin, rp.leader, rp.home, "--hosts", "none", "--force-managed")
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "kit.asset")

    binary = ih.installed_binary(rp.leader)
    with binary.open("ab") as handle:
        handle.write(b"\0tampered")
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    [row] = _rows(body, "kit.binary")
    assert row["severity"] == "warning" and row["fix"] == "af install --replace-managed-binary"
    ih.ok_install(af_bin, rp.leader, rp.home, "--hosts", "none", "--replace-managed-binary")
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "kit.binary")

    journal = ih.kit_dir(rp.leader) / "install.journal.json"
    journal.write_text("{not json", encoding="utf-8")
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert [(c["subject"], c["fix"]) for c in _rows(body, "kit.records")] == [("journal", "af install --recover")]


def test_doctor_reports_a_stale_origin(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-install-maint` stale 경고 (a)의 doctor 표시(§32.x `feat/1b-doctor` `kit.stale_origin`): origin 바이트 ≠ 설치본 `kit.artifact_digest`면 warning + `agent-flow-kit install`; 설치본 직접 호출은 stale이 아니다."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "none"))
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "kit.stale_origin")
    other = ih.copy_binary(af_bin, tmp_path / "other-origin" / "af")
    with other.open("ab") as handle:
        handle.write(b"\0stale")
    code, body, _ = _doctor(other, rp.leader, rp.home)
    [row] = _rows(body, "kit.stale_origin")
    installed = ih.kit_json(rp.leader)["kit"]["artifact_digest"]
    assert row["severity"] == "warning" and row["fix"] == "agent-flow-kit install" and code == 1
    assert installed[:12] in row["message"] and ih.sha256(other)[:12] in row["message"]
    _, direct, _ = _doctor(ih.installed_binary(rp.leader), rp.leader, rp.home)
    assert not _rows(direct, "kit.stale_origin")


def test_doctor_checks_host_registration_integrity(af_bin: Path, tmp_path: Path):
    """원장 #295 — 유지(host 설정은 읽기 전용) — 설계 §32.x `feat/1b-doctor` `host.registration`: 등록 host마다 이 kit의 검증기로 managed 항목 투영 digest를 대조하고, 변조·부재는 warning + `af install`(re-merge), 재설치가 그 행을 지운다; custom 항목은 대조 밖이다."""
    rp = sh.setup(af_bin, tmp_path)
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "host.registration")
    settings = rp.leader / ".claude" / "settings.local.json"
    value = json.loads(settings.read_text("utf-8"))
    value.setdefault("permissions", {"allow": ["Bash(ls)"]})
    settings.write_text(json.dumps(value), encoding="utf-8")
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "host.registration")

    value["hooks"]["PreToolUse"] = []
    settings.write_text(json.dumps(value), encoding="utf-8")
    before = _state(rp)
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert _state(rp) == before
    [row] = _rows(body, "host.registration")
    assert (row["subject"], row["severity"], row["fix"]) == ("claude", "warning", "af install")
    settings.unlink()
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert [c["subject"] for c in _rows(body, "host.registration")] == ["claude"]
    ih.ok_install(af_bin, rp.leader, rp.home)
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "host.registration")


def test_doctor_reports_sandbox_backend_and_reviewer_availability(af_bin: Path, tmp_path: Path):
    """원장 #30 — 유지(done은 독립 reviewer 2+) — 설계 §32.x `feat/1b-doctor`·multi r1 §3.7: 가용 reviewer 수 < 2면 `host.reviewers` warning(`start` W-REVIEW와 같은 판정), backend가 없으면 `sandbox.backend`와 `af sandbox probe`, provider pin이 없으면 `--toolchain` 안내."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "none"))
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    [row] = _rows(body, "host.reviewers")
    assert "0 of 2" in row["message"] and "--toolchain claude=" in row["fix"]
    probe = json.loads(ih.run(af_bin, "sandbox", "probe", cwd=rp.leader, home=rp.home).stdout)
    assert bool(_rows(body, "sandbox.backend")) is (probe["backend"] is None)

    paths = rh.write_fixture(tmp_path)
    ih.ok_install(af_bin, rp.leader, rp.home, "--hosts", "none", *rh.install_args(paths))
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    if probe["backend"] is not None:
        assert not _rows(body, "host.reviewers")
        rows = {row["subject"]: row for row in _rows(body, "host.reviewer_auth")}
        assert set(rows) == {"claude", "codex"}
        assert {row["severity"] for row in rows.values()} == {"info"}
        assert "CLAUDE_CODE_OAUTH_TOKEN" in rows["claude"]["fix"] and "CODEX_API_KEY" in rows["codex"]["fix"]
        ready = {"ANTHROPIC_API_KEY": "fixture", "OPENAI_API_KEY": "fixture"}
        _, body, _ = _doctor(af_bin, rp.leader, rp.home, ready)
        assert not _rows(body, "host.reviewer_auth")
        codex_home = tmp_path / "codex-home"
        (codex_home / "auth.json").mkdir(parents=True)
        _, body, _ = _doctor(af_bin, rp.leader, rp.home, {"CODEX_HOME": str(codex_home)})
        assert "codex" in {row["subject"] for row in _rows(body, "host.reviewer_auth")}
    absent = {"AF_TEST_CONTINUE_FAULT": "sandbox_backend_absent"}
    _, body, _ = _doctor(af_bin, rp.leader, rp.home, absent)
    [backend] = _rows(body, "sandbox.backend")
    assert backend["severity"] == "warning" and backend["fix"] == "af sandbox probe"
    [row] = _rows(body, "host.reviewers")
    assert row["fix"] == "af sandbox probe"


def test_doctor_reports_toolchain_and_provider_pin_drift(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-doctor`·§13 (ii)(iv)·multi r1 K8 (b)·카탈로그 C16: pin한 provider CLI의 바이트가 바뀌면 `toolchain.provider` warning(C16 drift), 사라지면 warning; host toolchain의 digest 변화는 info(관측), 경로 부재는 warning — 모두 `af install`이 다시 pin한다."""
    paths = rh.write_fixture(tmp_path)
    git = ih.copy_binary(Path("/usr/bin/git"), tmp_path / "toolbin" / "git")
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "none", *rh.install_args(paths),
                                                  "--toolchain", f"git={git}"))
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "toolchain.provider") and not _rows(body, "toolchain.pin")
    with paths["codex"].open("a", encoding="utf-8") as handle:
        handle.write("# upgraded\n")
    paths["claude"].unlink()
    with git.open("ab") as handle:
        handle.write(b"\0")
    code, body, _ = _doctor(af_bin, rp.leader, rp.home)
    providers = {c["subject"]: c for c in _rows(body, "toolchain.provider")}
    assert set(providers) == {"claude", "codex"} and code == 1
    assert all(c["severity"] == "warning" and c["fix"] == "af install" for c in providers.values())
    assert "digest" in providers["codex"]["message"]
    [pin] = _rows(body, "toolchain.pin")
    assert (pin["subject"], pin["severity"]) == ("git", "info")
    os.truncate(paths["codex"], 257 * 1024 * 1024)
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    large = {c["subject"]: c for c in _rows(body, "toolchain.provider")}["codex"]
    assert "digest" in large["message"] and "unusable" not in large["message"], large
    git.unlink()
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    [pin] = _rows(body, "toolchain.pin")
    assert (pin["subject"], pin["severity"], pin["fix"]) == ("git", "warning", "af install")


def test_doctor_reports_stack_disagreement_with_the_start_resolver(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-doctor`·R15 W-P2("doctor 불일치")·K-P7: 다음 `start`의 배너를 `af stack check`와 같은 해석기로 내고 W-P2만 warning; 거부될 선언(다중 스택 verify 뒤에도 거부되는 `stack_conflict`)은 `af stack check`와 같은 행의 `stack.declaration` warning — 차단·쓰기 0."""
    rp = sh.setup(af_bin, tmp_path, files={**PY, **NEXT_WEB, "pass.py": "pass\n", "web/pass.py": "pass\n"},
                  install_args=("--hosts", "none"))
    sh.team(rp, "schema: 1\nprofile: python\n")
    check = json.loads(sh.af(rp, "stack", "check").stdout)
    before = _state(rp)
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert _state(rp) == before
    banners = {c["subject"]: c for c in _rows(body, "stack.banner")}
    assert set(banners) == {w["code"] for w in check["warnings"]}
    assert banners["W-P2"]["severity"] == "warning"
    assert banners["W-P2"]["fix"] == "af stack confirm --from-detect"
    assert all(c["severity"] == "info" for k, c in banners.items() if k != "W-P2")
    assert not _rows(body, "stack.declaration")

    # A declaration that is still refused under multi-stack verify (§32.x `feat/1b-stack-verify`):
    # two stacks whose resolved `branching` differs (`stack_conflict`). Doctor reports whatever the
    # single start resolver reports — the same rows as `af stack check`.
    gates = [vh.gate("test", ["python3", "pass.py"])]
    profiles = rp.leader / ".agent-flow" / "profiles"
    sh.write(profiles / "fa.yaml", vh.profile_yaml(gates, pid="fa", judge_inputs=["README.md"]))
    sh.write(profiles / "fb.yaml", vh.profile_yaml(gates, pid="fb", judge_inputs=["README.md"]).replace("  base: main", "  base: develop", 1))
    sh.team(rp, "schema: 1\nstacks:\n  - {id: api, profile: fa, root: .}\n  - {id: web, profile: fb, root: web}\n")
    check = sh.af(rp, "stack", "check")
    assert check.returncode == 2, check.stdout + check.stderr
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    rows = _rows(body, "stack.declaration")
    assert rows and all(c["severity"] == "warning" for c in rows)
    assert {c["subject"] for c in rows} == {e["code"] for e in json.loads(check.stdout)["errors"]}
    assert "stack_conflict" in {c["subject"] for c in rows}
    assert all(c["fix"] == "af stack check" for c in rows)


def test_doctor_names_a_gate_that_runs_gradle_through_a_wrapper(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 동결표 G2(v1 agent-flow #473 비교): verify의 JUnit 수집은 argv가 `gradlew`/`gradle`로 시작하는 gate에만 켜진다 — 다른 프로그램으로 감싼 Gradle gate는 `no_tests`로 끝나므로 doctor가 그 gate id를 `gate.gradle_wrapped` warning으로 말한다(문법을 늘려 인식하지 않는다); 직접 실행·Gradle 아닌 gate는 행이 없다. 쓰기 0."""
    rp = sh.setup(af_bin, tmp_path, files={**PY, "pass.py": "pass\n"}, install_args=("--hosts", "none"))
    gates = [vh.gate("wrapped", ["python3", "tools/gradle_run.py", "--", "./gradlew", "test"]),
             vh.gate("shell", ["sh", "-c", "cd app && gradle test"]),
             vh.gate("direct", ["./gradlew", ":app:test"]),
             vh.gate("py", ["python3", "pass.py"])]
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fa.yaml",
             vh.profile_yaml(gates, pid="fa", judge_inputs=["README.md"]))
    sh.team(rp, "schema: 1\nprofile: fa\n")
    before = _state(rp)
    code, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert _state(rp) == before
    rows = _rows(body, "gate.gradle_wrapped")
    assert sorted(c["subject"] for c in rows) == ["shell", "wrapped"], body["checks"]
    assert all(c["severity"] == "warning" and "no_tests" in c["message"] for c in rows) and code == 1


def test_doctor_reports_skill_declaration_errors_with_the_start_resolver(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-doctor`·R14 doctor: skill overlay 오류(V22 …)는 `af skill check`와 같은 해석기의 `skill.declaration` warning + `af skill check`, 고치면 사라진다."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "none"))
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "skill.declaration")
    local = sh.write(rp.leader / ".agent-flow" / "skills.local.yaml",
                     "attach:\n  core-stage1@1:\n    work: [no-such-skill]\n")
    check = sh.af(rp, "skill", "check")
    assert check.returncode == 2
    errors = {e["code"] for e in json.loads(check.stdout)["errors"]}
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    rows = _rows(body, "skill.declaration")
    assert {c["subject"] for c in rows} == errors and "V22" in errors
    assert all(c["severity"] == "warning" and c["fix"] == "af skill check" for c in rows)
    local.unlink()
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "skill.declaration")


def test_doctor_reports_runs_pinned_before_a_declaration_change(af_bin: Path, tmp_path: Path):
    """원장 #238 — 유지(run은 start가 pin한 profile만 쓴다) — 설계 §32.x `feat/1b-doctor` `stack.run_pin`: 선언이 바뀐 뒤의 활성 run은 info(그 run은 옛 pin을 유지, 새 run이 새 선언) + `af stack list --run <id>`; 종결된 run은 대상이 아니다."""
    rp = sh.setup(af_bin, tmp_path, files=PY, install_args=("--hosts", "none"))
    body, _ = sh.ok_start(rp)
    run = body["run"]
    _, doc, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(doc, "stack.run_pin")
    sh.team(rp, "schema: 1\nprofile: generic\n")
    before = _state(rp)
    _, doc, _ = _doctor(af_bin, rp.leader, rp.home)
    assert _state(rp) == before
    [row] = _rows(doc, "stack.run_pin")
    assert (row["subject"], row["severity"], row["fix"]) == (run, "info", f"af stack list --run {run}")
    assert sh.af(rp, "abort", "--run", run).returncode == 0
    _, doc, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(doc, "stack.run_pin")


def test_doctor_retirement_calendar_is_strict_and_empty_in_this_kit(af_bin: Path, tmp_path: Path, repo: Path):
    """원장 해당 없음 — product-gaps G-P17·설계 §16.2 schema 2: 모든 모델이 `retirement_date`(날짜|null) 키를 갖고, 이 kit의 내장 표에는 출처 있는 은퇴 날짜가 없어(전부 null) pin 모델이 있어도 `pricing.retirement`는 0이다."""
    table = json.loads((repo / "assets" / "pricing.json").read_text("utf-8"))
    assert table["version"] == 2
    for model, row in table["models"].items():
        assert "retirement_date" in row, model
        date = row["retirement_date"]
        assert date is None or re.fullmatch(r"\d{4}-\d{2}-\d{2}", date), model
    rp = sh.setup(af_bin, tmp_path, files=PY, install_args=("--hosts", "none"))
    model = sorted(table["models"])[0]
    sh.ok_start(rp, "--model", f"worker={model}")
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "pricing.retirement")


@pytest.mark.parametrize("host", ("codex", "omp", "pi"))
def test_doctor_checks_every_host_registration_with_one_rule(af_bin: Path, tmp_path: Path, host: str):
    """원장 #295 — 유지(세 host 등록 integrity 동형, host 설정 읽기 전용) — 설계 §32.x `feat/1b-codex-omp-adapters` `doctor` 배선: Codex·OMP·Pi 등록도 이 kit의 같은 검증기로 대조된다 — 그대로면 `host.registration` 행 0, managed 항목·생성 extension 변조·부재는 warning + `af install`, 재설치가 지운다; Codex는 trust 안내 info 행 1개(쓰기 0)."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", host))
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "host.registration")
    trust = _rows(body, "host.trust")
    assert [(c["subject"], c["severity"]) for c in trust] == ([("codex", "info")] if host == "codex" else [])
    file = rp.leader / {"codex": ".codex/hooks.json", "omp": ".omp/extensions/agent-flow-hooks.ts",
                        "pi": ".pi/extensions/agent-flow-hooks.ts"}[host]
    file.write_bytes(file.read_bytes().replace(b"spool-command-run", b"spool-command-ran"))
    before = _state(rp)
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert _state(rp) == before
    [row] = _rows(body, "host.registration")
    assert (row["subject"], row["severity"], row["fix"]) == (host, "warning", "af install")
    file.unlink()
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert [c["subject"] for c in _rows(body, "host.registration")] == [host]
    ih.ok_install(af_bin, rp.leader, rp.home, "--hosts", host)
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "host.registration")


def test_doctor_reports_v1_registration_residue_read_only(af_bin: Path, tmp_path: Path):
    """원장 #197 — 유지(v1 등록 파일 집합을 늘리지 않고 읽기만) — 설계 §32.x `feat/1b-uninstall-v1` `v1.residue`: `af_install::v1::scan`의 결과 — 정확 일치 v1 항목은 warning + `af install --remove-v1-registrations`(install이 거부하므로), 정확하지 않은 항목도 warning(사람이 지움), 파일 잔재는 info; v2가 생성한 `.omp` extension은 잔재가 아니다; doctor는 쓰지 않는다."""
    import shlex
    leader = ih.make_repo(tmp_path / "leader")
    home = tmp_path / "home"
    home.mkdir()
    root = leader.resolve()
    exact = (f"{shlex.quote(str(root / '.agent-flow/bin/agent-flow-hook'))} "
             f"{shlex.quote(str(root / '.agent-flow/scripts/hooks/guard-host-worktree.sh'))}")
    other = "/elsewhere/.agent-flow/bin/agent-flow-hook /elsewhere/.agent-flow/scripts/hooks/x.sh"
    settings = leader / ".claude" / "settings.json"
    settings.parent.mkdir()
    settings.write_text(json.dumps({"hooks": {"PreToolUse": [{"hooks": [
        {"type": "command", "command": exact}, {"type": "command", "command": other},
        {"type": "command", "command": "./custom.sh"}]}]}}))
    ext = leader / ".omp" / "extensions" / "agent-flow-hooks.ts"
    ext.parent.mkdir(parents=True)
    ext.write_text("export default function agentFlowHooks(pi) {}\n")
    before = ih.tree_state(tmp_path)
    code, body, _ = _doctor(af_bin, leader, home)
    assert ih.tree_state(tmp_path) == before
    rows = {(c["severity"], c["fix"]) for c in _rows(body, "v1.residue") if c["subject"] == ".claude/settings.json"}
    assert rows == {("warning", "af install --remove-v1-registrations"),
                    ("warning", "remove the entry from .claude/settings.json yourself")}, body["checks"]
    [omp] = [c for c in _rows(body, "v1.residue") if c["subject"] == ".omp/extensions/agent-flow-hooks.ts"]
    assert omp["severity"] == "info"
    assert code == 1
    settings.unlink()
    ext.unlink()
    ih.ok_install(af_bin, leader, home, "--hosts", "claude,omp")
    _, body, _ = _doctor(af_bin, leader, home)
    assert not _rows(body, "v1.residue"), "v2's own OMP extension read as v1 residue"
    again = ih.ok_install(af_bin, leader, home, "--hosts", "claude,omp")
    assert "v1 residue" not in again.stdout


# --- team skill sources (§32.x feat/1b-skill-sources) ------------------------------------------------


def _team_source(af_bin: Path, tmp_path: Path):
    upstream = lf.make_repo(tmp_path / "upstream")
    sh.write(upstream / "skills" / "sec-review" / "SKILL.md", "# security review\n")
    lf.git(upstream, "add", "-A")
    lf.git(upstream, "-c", "user.name=u", "-c", "user.email=u@e", "commit", "-q", "-m", "s")
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "none"))
    host = {"CLAUDECODE": "1"}
    for args in (("source", "add", "sec", "--kind", "git", "--url", f"file://{upstream}", "--ref", "main"),
                 ("add", "sec-review@sec", "--node", "work")):
        result = sh.af(rp, "skill", *args, extra_env=host)
        assert result.returncode == 0, result.stdout + result.stderr
    sh.commit_all(rp, "team skill")
    return rp, upstream


def test_doctor_reports_skill_drift_between_team_pin_and_materialized_copies(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-skill-sources`·`feat/1b-doctor`(R14 doctor drift): 자료화 사본이 없거나 pin과 다르면 `skill.source` warning + `af skill sync`, pin 객체가 캐시에 없으면 `skill.source_cache` info; `af skill sync`가 고치면 사라진다; doctor는 쓰지 않는다."""
    rp, _ = _team_source(af_bin, tmp_path)
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "skill.source") and not _rows(body, "skill.source_cache")
    copy = rp.leader / ".agent-flow" / "team-skills" / "sec-review" / "SKILL.md"
    copy.write_text("# tampered\n", encoding="utf-8")
    before = _state(rp)
    code, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert _state(rp) == before and code == 1
    [row] = _rows(body, "skill.source")
    assert row["severity"] == "warning" and row["subject"] == "sec-review" and row["fix"] == "af skill sync"
    assert "pins" in row["message"]
    import shutil
    shutil.rmtree(sh.state_root(rp) / "skill-cache")
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    [cached] = _rows(body, "skill.source_cache")
    assert cached["severity"] == "info" and cached["fix"] == "af skill sync"
    synced = sh.af(rp, "skill", "sync", extra_env={"CLAUDECODE": "1"})
    assert synced.returncode == 0, synced.stdout + synced.stderr
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "skill.source") and not _rows(body, "skill.source_cache")


def test_doctor_refresh_is_opt_in_and_writes_nothing(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-skill-sources`·`feat/1b-doctor`(W-S5는 `doctor --refresh`만 — opt-in 네트워크, `ls-remote`라 캐시 포함 어디에도 쓰지 않음; 닿지 못하면 `doctor.check`)."""
    rp, upstream = _team_source(af_bin, tmp_path)
    sh.write(upstream / "skills" / "sec-review" / "SKILL.md", "# security review v2\n")
    lf.git(upstream, "-c", "user.name=u", "-c", "user.email=u@e", "commit", "-q", "-am", "v2")
    head = lf.git(upstream, "rev-parse", "HEAD").strip()
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "skill.source_update")
    before = _state(rp)
    cache = ih.tree_state(sh.state_root(rp) / "skill-cache")
    _, body, _ = _doctor(af_bin, rp.leader, rp.home, None, "--refresh")
    [row] = _rows(body, "skill.source_update")
    assert row["severity"] == "info" and head[:12] in row["message"] and row["fix"] == "af skill update --all"
    assert _state(rp) == before and ih.tree_state(sh.state_root(rp) / "skill-cache") == cache
    upstream.rename(tmp_path / "gone")
    _, body, _ = _doctor(af_bin, rp.leader, rp.home, None, "--refresh")
    assert any("refresh" in c["subject"] for c in _rows(body, "doctor.check"))


def test_doctor_reports_an_unfinished_or_outdated_stack_apply(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-stack-apply` `doctor` 불일치(`stack.apply`): 죽은 `af stack apply`의 미종결 journal intent는 warning(+ `af stack apply` — 재개), 마지막 apply가 보고한 `effective_digest`와 다음 `start`의 것이 다르면 info(+ `af stack list`); 읽기 전용, 다시 apply하면 사라진다."""
    rp = sh.setup(af_bin, tmp_path, files={**PY, "services/api/pyproject.toml": "[project]\nname = \"s\"\n"},
                  install_args=("--hosts", "none"))
    host = {"CLAUDECODE": "1"}
    assert sh.af(rp, "stack", "set", "api", "--profile", "python", "--root", ".", extra_env=host).returncode == 0
    applied = sh.af(rp, "stack", "apply", extra_env=host)
    assert applied.returncode == 0, applied.stdout + applied.stderr
    sh.commit_all(rp, "apply")
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "stack.apply")

    # A hand edit after the apply: the next start pins something else than the apply reported.
    sh.team(rp, "schema: 1\nstacks:\n  - {id: api, profile: python, root: .}\n"
                "  - {id: svc, profile: python, root: services/api}\n")
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    [row] = _rows(body, "stack.apply")
    assert (row["subject"], row["severity"], row["fix"]) == ("txn 1", "info", "af stack list")

    # A dead apply leaves its intent open: a warning that names the verb that resumes it.
    journal = rp.common / "agent-flow" / "stacks.journal.jsonl"
    with journal.open("a", encoding="utf-8") as f:
        f.write(json.dumps({"txn": 2, "state": "intent", "ts": "2026-10-30T00:00:00Z", "op": "stack.apply",
                            "by": {"principal": "human", "channel": "cli", "run": None, "session_id": None},
                            "steps": [], "resumes": None, "consumed": [], "warnings": [],
                            "effective_digest": None}) + "\n")
    before = _state(rp)
    code, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert _state(rp) == before and code == 1
    rows = {r["subject"]: r for r in _rows(body, "stack.apply")}
    assert (rows["journal"]["severity"], rows["journal"]["fix"]) == ("warning", "af stack apply")
    resumed = sh.af(rp, "stack", "apply", extra_env=host)
    assert resumed.returncode == 0 and json.loads(resumed.stdout)["journal"]["resumed"] == 2
    _, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert not _rows(body, "stack.apply")


def test_doctor_reports_macos_verify_and_seatbelt_limits(af_bin: Path, tmp_path: Path):
    import os
    import subprocess
    import sys

    rp = sh.setup(af_bin, tmp_path / "base", install_args=("--hosts", "none"))
    before = _state(rp)
    _, body, first = _doctor(af_bin, rp.leader, rp.home)
    assert _state(rp) == before
    _, _, again = _doctor(af_bin, rp.leader, rp.home)
    assert again == first

    if sys.platform != "darwin":
        for cid in ("sandbox.verify_network", "sandbox.managed_worker",
                    "sandbox.macos_xcode_shim", "sandbox.macos_toolchain_rpath"):
            assert not _rows(body, cid), body["checks"]
        return

    [net] = _rows(body, "sandbox.verify_network")
    assert net["severity"] == "info" and "network: none" in net["message"] and "W-NET" in net["message"]
    [mw] = _rows(body, "sandbox.managed_worker")
    assert mw["severity"] == "info" and "managed_worker" in mw["message"] and "scope: false" in mw["message"]

    clean_env = {k: v for k, v in os.environ.items() if k != "DEVELOPER_DIR"}
    dev_dir = subprocess.run(
        ["/usr/bin/xcode-select", "-p"],
        capture_output=True,
        text=True,
        env=clean_env,
        check=False,
    ).stdout.strip()
    outside_clt = bool(dev_dir) and not dev_dir.startswith("/Library/Developer/CommandLineTools")
    clt_py = Path("/Library/Developer/CommandLineTools/usr/bin/python3")
    clt_git = Path("/Library/Developer/CommandLineTools/usr/bin/git")

    if outside_clt:
        shims = {c["subject"]: c for c in _rows(body, "sandbox.macos_xcode_shim")}
        assert "git" in shims and shims["git"]["severity"] == "warning"
        assert "python" in shims and shims["python"]["severity"] == "warning"

        if clt_py.is_file() and clt_git.is_file():
            paths = rh.write_fixture(tmp_path / "rev")
            ih.ok_install(
                af_bin,
                rp.leader,
                rp.home,
                "--hosts",
                "none",
                "--toolchain",
                f"git={clt_git}",
                "--toolchain",
                f"python={clt_py}",
                *rh.install_args(paths),
            )
            _, body_rev, _ = _doctor(af_bin, rp.leader, rp.home)
            rev_shims = {c["subject"]: c for c in _rows(body_rev, "sandbox.macos_xcode_shim")}
            assert set(rev_shims) == {"claude", "codex"}, rev_shims
            assert all(c["severity"] == "warning" for c in rev_shims.values())

            for name in ("claude", "codex"):
                lines = paths[name].read_text(encoding="utf-8").splitlines()
                lines[0] = f"#!{clt_py}"
                paths[name].write_text("\n".join(lines) + "\n", encoding="utf-8")
            ih.ok_install(
                af_bin,
                rp.leader,
                rp.home,
                "--hosts",
                "none",
                "--toolchain",
                f"git={clt_git}",
                "--toolchain",
                f"python={clt_py}",
                *rh.install_args(paths),
            )
            _, body_clt, _ = _doctor(af_bin, rp.leader, rp.home)
            [note] = _rows(body_clt, "sandbox.macos_xcode_shim")
            assert note["subject"] == "xcode-select" and note["severity"] == "info"

    reloc_root = tmp_path / "reloc-py"
    (reloc_root / "bin").mkdir(parents=True)
    (reloc_root / "lib").mkdir(parents=True)
    reloc_py = reloc_root / "bin" / "python3"
    reloc_py.write_text("#!/bin/sh\necho Python 3.14.0\n", encoding="utf-8")
    reloc_py.chmod(0o755)
    (reloc_root / "lib" / "libpython3.14.dylib").write_bytes(b"dylib")
    ih.ok_install(af_bin, rp.leader, rp.home, "--hosts", "none", "--toolchain", f"python={reloc_py}")
    _, body_rpath, _ = _doctor(af_bin, rp.leader, rp.home)
    [rpath] = _rows(body_rpath, "sandbox.macos_toolchain_rpath")
    assert rpath["subject"] == "python" and rpath["severity"] == "warning" and "@rpath" in rpath["message"]

    if clt_py.is_file():
        ih.ok_install(af_bin, rp.leader, rp.home, "--hosts", "none", "--toolchain", f"python={clt_py}")
        _, body_clear, _ = _doctor(af_bin, rp.leader, rp.home)
        assert not _rows(body_clear, "sandbox.macos_toolchain_rpath")

    absent = {"AF_TEST_CONTINUE_FAULT": "sandbox_backend_absent"}
    _, body_absent, _ = _doctor(af_bin, rp.leader, rp.home, absent)
    assert _rows(body_absent, "sandbox.backend")
    for cid in ("sandbox.verify_network", "sandbox.managed_worker",
                "sandbox.macos_xcode_shim", "sandbox.macos_toolchain_rpath"):
        assert not _rows(body_absent, cid), body_absent["checks"]
