"""The skill application layer (design §32.x `feat/1b-skill-apply`, §6 `skill apply`/`remove`, §11 R14; skill-sources r1 §3.1·§4·§5·§7.4·§8).

`af skill apply [--drop <seq>]` and `af skill remove <name> [--detach]` are
install grade: the leader checkout only, never with an active run, never for
a CI principal, under the install lease. `apply` moves the staged entries
into the declaration files with line-level, byte-preserving edits (or
refuses), exports a prompt-only derived copy of every attached skill to each
registered host's machine-local skill root, records what it owns, and
journals the transaction. `af skill list --all` adds the host observation.

The guards drive the installed binary of a fixture repository and read only
what it leaves on disk; nothing imports the implementation.
"""

from __future__ import annotations

import fcntl
import hashlib
import json
import os
import subprocess
from pathlib import Path

import pytest

import boundary_helpers as bh
import install_helpers as ih
import ledger_fixture as lf
import start_helpers as sh

HOST = {"CLAUDECODE": "1"}  # a host session: the principal is the human at the chat
ALL_HOSTS = ("--hosts", "claude,codex,omp,pi")
BODY = "---\nname: house-rules\ndescription: house rules\n---\n# House rules\n\nAlways write the test first.\n"


def _skill(rp: bh.Repo, *args: str, cwd: Path | None = None, env: dict | None = None):
    return sh.af(rp, "skill", *args, cwd=cwd, extra_env=HOST if env is None else env)


def _json(result: subprocess.CompletedProcess[str], code: int = 0) -> dict:
    assert result.returncode == code, result.stdout + result.stderr
    lines = result.stdout.splitlines()
    assert len(lines) == 1, result.stdout
    return json.loads(lines[0])


def _place(rp: bh.Repo, name: str, body: str = BODY, *, tier: str = "local-skills",
           files: dict[str, str] | None = None) -> Path:
    directory = rp.leader / ".agent-flow" / tier / name
    directory.mkdir(parents=True, exist_ok=True)
    (directory / "SKILL.md").write_text(body, encoding="utf-8")
    for rel, text in (files or {}).items():
        sh.write(directory / rel, text)
    return directory


def _staging(rp: bh.Repo) -> list[dict]:
    path = rp.common / "agent-flow" / "skills-staging.json"
    return json.loads(path.read_text("utf-8"))["entries"] if path.exists() else []


def _journal(rp: bh.Repo) -> list[dict]:
    path = rp.common / "agent-flow" / "skills.journal.jsonl"
    return [json.loads(line) for line in path.read_text("utf-8").splitlines()] if path.exists() else []


def _team(rp: bh.Repo) -> Path:
    return rp.leader / ".agent-flow" / "team.yaml"


def _local_yaml(rp: bh.Repo) -> Path:
    return rp.leader / ".agent-flow" / "skills.local.yaml"


def _everything(rp: bh.Repo) -> dict:
    """The leader (with its git dir) and HOME — what a refused verb must leave as it was."""
    return ih.tree_state(rp.tmp, skip=("toolbin",))


def _bundle(rp: bh.Repo, run: str) -> dict:
    return sh.one(rp, run, "bundle.pinned")


def _abort(rp: bh.Repo, run: str) -> None:
    result = sh.af(rp, "abort", "--run", run)
    assert result.returncode == 0, result.stdout + result.stderr


def _codes(items: list[dict]) -> list[str]:
    return [i["code"] for i in items]


def _placed(pin: dict) -> dict:
    return {node: [p[:2] for p in placed] for node, placed in pin["skills_placements"].items()}


def _rows(change: dict, side: str) -> dict:
    return {node: [[r["name"], r["sha256"]] for r in rows] for node, rows in change["resolved"][side].items()}


# --- install grade ----------------------------------------------------------------------------


def test_apply_is_install_grade_and_refused_while_any_run_is_active(af_bin: Path, tmp_path: Path):
    """원장 #15 — 유지(linked worktree 안 설치 등급 동사는 rc 2) · #216 — 유지(활성 run이 하나라도 있으면 쓰기 0 거부) — 설계 §32.x `feat/1b-skill-apply`(설치 등급: leader cwd·lease·활성 run 0·CI 거부, `--dry-run`도 같은 거부·쓰기 0)·skill-sources r1 §5 적용 층."""
    rp = sh.setup(af_bin, tmp_path)
    _place(rp, "house-rules")
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    body, _ = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    during = _everything(rp)
    for args in (("apply",), ("apply", "--dry-run"), ("apply", "--drop", "1"), ("remove", "house-rules")):
        refused = _skill(rp, *args)
        assert refused.returncode == 2, args
        assert "active" in (refused.stdout + refused.stderr), refused.stdout + refused.stderr
    assert _everything(rp) == during
    # Never from a linked checkout (the run's int ws), not even as a preview.
    inside = _skill(rp, "apply", "--dry-run", cwd=ws)
    assert inside.returncode == 2 and "leader" in (inside.stdout + inside.stderr), inside.stdout + inside.stderr
    _abort(rp, run)

    # The install lease is the one install and run creation take.
    after_abort = _everything(rp)
    lock = rp.common / "agent-flow" / "install.lock"
    with open(lock, "a+") as held:
        fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
        leased = _skill(rp, "apply")
        assert leased.returncode == 2 and "lease" in (leased.stdout + leased.stderr), leased.stdout + leased.stderr
    assert _everything(rp) == after_abort

    preview = _json(_skill(rp, "apply", "--dry-run"))
    assert preview["verb"] == "apply" and preview["dry_run"] is True and preview["applies"] == "preview"
    assert [(o["op"], o["name"]) for o in preview["ops"]] == [("attach", "house-rules")]
    assert _everything(rp) == after_abort

    done = _json(_skill(rp, "apply"))
    assert done["applies"] == "now" and done["consumed"] == [1] and done["errors"] == []
    assert "house-rules" in _team(rp).read_text("utf-8")
    assert _staging(rp) == []


def test_skill_write_verbs_record_observed_principal_and_refuse_ci(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §3.2 K-S11(journal `by`는 관측값만, CI principal 거부)·§32.x `feat/1b-skill-apply`(journal `<common>/agent-flow/skills.journal.jsonl` intent·committed 두 줄)."""
    rp = sh.setup(af_bin, tmp_path)
    _place(rp, "house-rules")
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    before = _everything(rp)
    for env in ({}, {"CI": "true"}):
        refused = _skill(rp, "apply", env=env)
        assert refused.returncode == 2 and "CI" in (refused.stdout + refused.stderr), refused.stdout + refused.stderr
    assert _everything(rp) == before and _journal(rp) == []

    done = _json(_skill(rp, "apply"))
    intent, committed = _journal(rp)
    assert intent["state"] == "intent" and committed["state"] == "committed"
    assert intent["txn"] == committed["txn"] == done["journal"]["txn"] == 1
    assert intent["op"] == "apply" and intent["consumed"] == [1]
    assert intent["by"] == {"principal": "human", "channel": "cli", "run": None, "session_id": None}
    team = next(s for s in intent["steps"] if s["path"] == ".agent-flow/team.yaml")
    assert team["before_digest"] is None
    assert team["after_digest"] == hashlib.sha256(_team(rp).read_bytes()).hexdigest()


# --- byte-preserving edits --------------------------------------------------------------------

TEAM_COMMENTED = """# team pin — reviewed in PRs
schema: 1
composition: {id: core-stage1, version: 1}   # pinned
skills:
  - {name: house-rules, source: repo, path: .agent-flow/project-skills/house-rules}
  # tdd-core is ours
  - {name: tdd-core, source: repo, path: ".agent-flow/project-skills/tdd-core"}
attach:
  core-stage1@1:
    work: [house-rules]  # first
    review:
      - tdd-core   # reviewer rule

policy_envelope:
  skills: {local_detach: allow}  # personal detach is fine
"""

LOCAL_COMMENTED = """# my overlay
schema: 1
attach:
  core-stage1@1:
    work:
      - mine  # keep
"""


def test_skill_cli_edits_preserve_unrelated_team_yaml_bytes_and_comments(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §3.4(B M-4: CLI 편집은 관리 블록만 줄 단위, 나머지 바이트·주석 보존)·§32.x `feat/1b-skill-apply`(`attach|detach.<comp>.<node>`의 이름 하나·`skills[]` 항목 하나만 바꾼다; 빈 목록은 그 키 줄째 지운다)."""
    rp = sh.setup(af_bin, tmp_path)
    for name in ("house-rules", "tdd-core", "third"):
        _place(rp, name, f"# {name}\n", tier="project-skills")
    _place(rp, "mine", "# mine\n")
    _place(rp, "fourth", "# fourth\n")
    sh.write(rp.leader / "docs" / "skills" / "extra" / "SKILL.md", "# extra\n")
    sh.team(rp, TEAM_COMMENTED)
    _local_yaml(rp).write_text(LOCAL_COMMENTED, encoding="utf-8")
    _json(_skill(rp, "attach", "third", "--node", "work"))
    _json(_skill(rp, "detach", "tdd-core", "--node", "review"))
    _json(_skill(rp, "attach", "fourth", "--node", "work", "--local"))
    _json(_skill(rp, "add", "docs/skills/extra", "--node", "review"))
    done = _json(_skill(rp, "apply"))
    assert done["errors"] == [] and done["consumed"] == [1, 2, 3, 4]
    assert _team(rp).read_text("utf-8") == TEAM_COMMENTED.replace(
        "work: [house-rules]  # first", "work: [house-rules, third]  # first").replace(
        "    review:\n      - tdd-core   # reviewer rule\n", "")
    assert _local_yaml(rp).read_text("utf-8") == (
        "# my overlay\n"
        "schema: 1\n"
        "attach:\n"
        "  core-stage1@1:\n"
        "    work:\n"
        "      - mine  # keep\n"
        "      - fourth\n"
        "    review: [extra]\n"
        "skills:\n"
        "  - {name: extra, source: path, path: docs/skills/extra}\n"
    )
    checked = _json(_skill(rp, "check"))
    assert [(r["name"], r["cause"]) for r in checked["nodes"]["work"]] == [
        ("house-rules", "attached:team"), ("third", "attached:team"), ("mine", "attached:local"),
        ("fourth", "attached:local")]
    assert [r["name"] for r in checked["nodes"]["review"]] == ["extra"]


def test_apply_refuses_a_declaration_file_it_cannot_edit_safely(af_bin: Path, tmp_path: Path):
    """원장 #300 — 유지(선언 파일은 strict, 조용한 재서식 없음) — 설계 §32.x `feat/1b-skill-apply`(대상 경로의 flow mapping·여러 줄 flow 목록·CRLF는 편집하지 않고 rc 2 `declaration_edit`, 쓰기 0 — staging도 그대로)."""
    rp = sh.setup(af_bin, tmp_path)
    for name in ("house-rules", "third"):
        _place(rp, name, f"# {name}\n", tier="project-skills")
    unsafe = {
        "flow mapping": "schema: 1\nattach: {core-stage1@1: {work: [house-rules]}}\n",
        "multi-line flow list": "schema: 1\nattach:\n  core-stage1@1:\n    work: [house-rules,\n      tdd]\n",
        "crlf": "schema: 1\r\nattach:\r\n  core-stage1@1:\r\n    work: [house-rules]\r\n",
    }
    for why, text in unsafe.items():
        if why == "multi-line flow list":
            _place(rp, "tdd", "# tdd\n", tier="project-skills")
        sh.team(rp, text)
        staged = _skill(rp, "attach", "third", "--node", "work")
        assert staged.returncode == 0, (why, staged.stdout + staged.stderr)
        before = _everything(rp)
        refused = _json(_skill(rp, "apply"), 2)
        assert _codes(refused["errors"]) == ["declaration_edit"], (why, refused)
        assert "team.yaml" in refused["errors"][0]["message"], why
        assert _everything(rp) == before, why
        assert _json(_skill(rp, "apply", "--drop", "1"))["consumed"] == []
        assert _staging(rp) == []


def test_apply_publishes_atomically_and_leaves_previous_generation_on_failure(af_bin: Path, tmp_path: Path):
    """원장 #157 — 유지(기록과 다른 내용을 덮지 않는다) — 설계 skill-sources r1 §3.1(apply 트랜잭션: 실패 시 선언·소유 기록 전부 이전 세대)·§32.x `feat/1b-skill-apply`(journal intent를 쓸 수 없으면 아무것도 바꾸지 않는다; 선언 파일이 symlink면 거부)."""
    rp = sh.setup(af_bin, tmp_path)
    _place(rp, "house-rules")
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    journal = rp.common / "agent-flow" / "skills.journal.jsonl"
    journal.mkdir()
    before = _everything(rp)
    failed = _skill(rp, "apply")
    assert failed.returncode != 0 and "skills.journal.jsonl" in failed.stdout + failed.stderr, failed.stdout
    assert _everything(rp) == before
    journal.rmdir()

    elsewhere = rp.tmp / "elsewhere.yaml"
    elsewhere.write_text("schema: 1\n", encoding="utf-8")
    _local_yaml(rp).symlink_to(elsewhere)
    before = _everything(rp)
    refused = _skill(rp, "apply")
    assert refused.returncode == 2 and "skills.local.yaml" in refused.stdout + refused.stderr, refused.stdout
    assert _everything(rp) == before and elsewhere.read_text("utf-8") == "schema: 1\n"


# --- convergence ------------------------------------------------------------------------------


def test_apply_converges_and_the_next_start_pins_what_it_reported(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-skill-apply` 수렴 guard(노드별 `(name, sha256)` 집합은 apply 전후 같고, 순서가 바뀌면 `W-SKILL-ORDER`; apply 두 번 = 둘째는 쓰기 0; 다음 `start`의 pin = apply의 `resolved.after`·`treatment.after`, staging 소비)."""
    rp = sh.setup(af_bin, tmp_path)
    _place(rp, "mine", "# mine\n")
    _place(rp, "shared", "# shared\n", tier="project-skills")
    _local_yaml(rp).write_text("schema: 1\nattach:\n  core-stage1@1:\n    work: [mine]\n", encoding="utf-8")
    sh.commit_all(rp, "project skill")
    _json(_skill(rp, "attach", "shared", "--node", "work"))
    done = _json(_skill(rp, "apply"))
    assert {n: sorted(map(tuple, v)) for n, v in _rows(done, "before").items()} == {
        n: sorted(map(tuple, v)) for n, v in _rows(done, "after").items()}
    assert [r[0] for r in _rows(done, "before")["work"]] == ["mine", "shared"]
    assert [r[0] for r in _rows(done, "after")["work"]] == ["shared", "mine"]
    assert "W-SKILL-ORDER" in _codes(done["warnings"])
    assert done["treatment"]["before"] != done["treatment"]["after"]
    sh.commit_all(rp, "apply")

    settled = _everything(rp)
    lines = _journal(rp)
    again = _json(_skill(rp, "apply"))
    assert again["ops"] == [] and again["consumed"] == [] and again["files"] == []
    assert _everything(rp) == settled and _journal(rp) == lines

    body, _ = sh.ok_start(rp)
    pin = _bundle(rp, body["run"])
    assert _placed(pin) == _rows(done, "after")
    assert pin["graph"]["treatment_digest"] == done["treatment"]["after"]
    assert pin["graph"]["eval_status"]["custom"]["overlay"]["staging"] is None
    assert not any(b["code"] == "W-SKILL-STAGED" for b in body["banners"])


def test_staged_applied_and_hand_edited_declarations_resolve_to_the_same_pin(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §11 R14(사용자 경로는 같은 `SkillChange` → 같은 validator → 같은 해석 결과로 수렴, 의미 동등)·skill-sources r1 §3.4 `test_four_entry_paths_resolve_to_the_same_node_skill_sets_and_pin`의 1b 몫(staging·apply·손 편집; TTY 선택기 경로는 PR 10)."""
    pins = []
    for path in ("staged", "applied", "hand"):
        rp = sh.setup(af_bin, tmp_path / path)
        _place(rp, "house-rules", tier="project-skills")
        _place(rp, "tdd-core", "# tdd\n", tier="project-skills")
        sh.commit_all(rp, "skills")
        if path == "hand":
            sh.team(rp, "schema: 1\nattach:\n  core-stage1@1:\n    work: [house-rules]\n    review: [tdd-core]\n")
        else:
            _json(_skill(rp, "attach", "house-rules", "--node", "work"))
            _json(_skill(rp, "attach", "tdd-core", "--node", "review"))
        if path == "applied":
            _json(_skill(rp, "apply"))
            sh.commit_all(rp, "apply")
        body, _ = sh.ok_start(rp)
        pin = _bundle(rp, body["run"])
        pins.append((pin["skills_placements"], pin["graph"]["treatment_digest"]))
    assert pins[0] == pins[1] == pins[2]


def test_apply_drop_removes_one_staged_entry_without_applying_it(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x PR 16("`apply --drop`은 1b")·§32.x `feat/1b-skill-apply`(`--drop <seq>`: 그 entry만 적용 없이 지우고 뒤 `seq`를 당긴다; 없는 seq는 rc 2; runtime root를 사람이 고칠 일 0 — INV-9)."""
    rp = sh.setup(af_bin, tmp_path)
    for name in ("a", "b", "c"):
        _place(rp, name, f"# {name}\n")
        _json(_skill(rp, "attach", name, "--node", "work"))
    entries = _staging(rp)
    dropped = _json(_skill(rp, "apply", "--drop", "2"))
    assert dropped["verb"] == "drop" and dropped["consumed"] == []
    left = _staging(rp)
    assert [(e["seq"], e["name"]) for e in left] == [(1, "a"), (2, "c")]
    assert left[1]["expected_declaration_digest"] == entries[2]["expected_declaration_digest"]
    assert not _team(rp).exists() and not _local_yaml(rp).exists()
    assert [r["name"] for r in _json(_skill(rp, "check"))["nodes"]["work"]] == ["a", "c"]
    before = _everything(rp)
    assert _skill(rp, "apply", "--drop", "7").returncode == 2
    assert _everything(rp) == before


def test_staging_entries_carry_their_composition(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x PR 16("composition별 staging은 1b")·§32.x `feat/1b-skill-apply`(entry `composition` 선택 키; `start`·`check`는 키가 없거나 pin하는 composition과 같은 entry만 적용)."""
    rp = sh.setup(af_bin, tmp_path)
    _place(rp, "house-rules")
    _place(rp, "other", "# other\n")
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    [entry] = _staging(rp)
    assert entry["composition"] == "core-stage1@1"
    foreign = dict(entry, seq=2, name="other", composition="elsewhere@1")
    path = rp.common / "agent-flow" / "skills-staging.json"
    path.write_bytes(lf.canonical({"schema": 1, "entries": [entry, foreign]}) + b"\n")
    checked = _json(_skill(rp, "check"))
    assert [r["name"] for r in checked["nodes"]["work"]] == ["house-rules"]
    body, _ = sh.ok_start(rp)
    assert [p[0] for p in _bundle(rp, body["run"])["skills_placements"]["work"]] == ["house-rules"]


# --- host export ------------------------------------------------------------------------------

EXECUTABLE = (
    "---\n"
    "name: house-rules\n"
    "description: house rules\n"
    "allowed-tools: Bash(git *)\n"
    "context: fork\n"
    "hooks:\n"
    "  PreToolUse: []\n"
    "user-invocable: true\n"
    "disable-model-invocation: false\n"
    "---\n"
    "# House rules\n\nRun !`git status` first.\n"
)
EXPORTED = (
    "---\n"
    "name: house-rules\n"
    "description: \"house rules\"\n"
    "disable-model-invocation: true\n"
    "user-invocable: true\n"
    "---\n"
    "# House rules\n\nRun `git status` first.\n"
)


def _export(rp: bh.Repo, root: str, name: str = "house-rules") -> Path:
    return rp.leader / root / name / "SKILL.md"


def test_host_export_strips_executable_frontmatter_and_shell_substitution(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §11 R14 host 사본(프롬프트 전용 정규화: allowlist `name`·`description`·명시 호출 플래그·`user-invocable`, `hooks`·`allowed-tools`·`context` 제거 → `stripped[]`, `` !`cmd` `` 평문화)·§32.x `feat/1b-skill-apply`(사본은 기계 로컬·untracked — apply 소유 exclude 블록)."""
    rp = sh.setup(af_bin, tmp_path)
    _place(rp, "house-rules", EXECUTABLE)
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    done = _json(_skill(rp, "apply"))
    copy = _export(rp, ".claude/skills")
    assert copy.read_text("utf-8") == EXPORTED
    [row] = [e for e in done["exports"] if e["path"] == ".claude/skills/house-rules/SKILL.md"]
    assert row["status"] == "written" and row["hosts"] == ["claude"]
    assert row["stripped"] == ["!`…` shell substitution", "allowed-tools", "context", "hooks"]
    assert rp.git("status", "--porcelain", "--untracked-files=all", "--", ".claude") == ""
    assert rp.git("check-ignore", ".claude/skills/house-rules/SKILL.md").strip() == ".claude/skills/house-rules/SKILL.md"
    shown = _json(_skill(rp, "show", "house-rules"))
    assert [(e["path"], e["hosts"]) for e in shown["exported"]] == [(".claude/skills/house-rules/SKILL.md", ["claude"])]
    # The canonical bytes, the render and the pin are untouched by the derivation.
    sh.commit_all(rp, "apply")
    body, _ = sh.ok_start(rp)
    assert _bundle(rp, body["run"])["skills"]["house-rules"]["sha256"] == hashlib.sha256(EXECUTABLE.encode()).hexdigest()


def test_host_export_is_a_deterministic_derivation_of_the_canonical_bytes(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §4.1(파생 사본 = 정본 바이트의 결정적 함수 — 다른 clone도 같은 바이트, 정본이 바뀌면 apply가 사본을 다시 쓴다)."""
    copies = []
    for clone in ("one", "two"):
        rp = sh.setup(af_bin, tmp_path / clone, install_args=ALL_HOSTS)
        _place(rp, "house-rules", EXECUTABLE)
        _json(_skill(rp, "attach", "house-rules", "--node", "work"))
        _json(_skill(rp, "apply"))
        copies.append({root: _export(rp, root).read_bytes() for root in (".claude/skills", ".agents/skills",
                                                                           ".omp/skills")})
    assert copies[0] == copies[1]
    _place(rp, "house-rules", EXECUTABLE.replace("first.", "first, always."))
    refreshed = _json(_skill(rp, "apply"))
    assert [e["status"] for e in refreshed["exports"] if e["path"].endswith("SKILL.md")] == ["written"] * 3
    assert b"first, always." in _export(rp, ".claude/skills").read_bytes()


def test_omp_export_bytes_equal_claude_export_bytes_modulo_frontmatter_key(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §4.1·§8.4(OMP 사본은 명시 호출 키가 `disableModelInvocation`인 것만 다르다; Codex·Pi는 `.agents/skills` 한 사본을 공유하고 AF 기본 정책 파일 `allow_implicit_invocation: false`, D-S10)."""
    rp = sh.setup(af_bin, tmp_path, install_args=ALL_HOSTS)
    _place(rp, "house-rules", EXECUTABLE)
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    done = _json(_skill(rp, "apply"))
    claude = _export(rp, ".claude/skills").read_bytes()
    omp = _export(rp, ".omp/skills").read_bytes()
    assert omp == claude.replace(b"disable-model-invocation: true", b"disableModelInvocation: true")
    assert _export(rp, ".agents/skills").read_bytes() == claude
    policy = rp.leader / ".agents" / "skills" / "house-rules" / "agents" / "openai.yaml"
    assert policy.read_bytes() == b"policy:\n  allow_implicit_invocation: false\n"
    hosts = {e["path"]: e["hosts"] for e in done["exports"]}
    assert hosts[".agents/skills/house-rules/SKILL.md"] == ["codex", "pi"]
    assert hosts[".omp/skills/house-rules/SKILL.md"] == ["omp"]
    assert rp.git("status", "--porcelain", "--untracked-files=all", "--", ".claude", ".agents", ".omp") == ""


def test_host_export_never_overwrites_user_or_team_payload(af_bin: Path, tmp_path: Path):
    """원장 #4 — 유지(host 공용 경로의 receipt 없는 항목은 덮지 않고 symlink 밖으로 쓰지 않는다) · #354 — 유지(팀이 둔 host 사본 보존) — 설계 §32.x `feat/1b-skill-apply`(소유 기록 digest와 다른 파일은 `skipped` + W-S3; 고친 소유 사본은 남기고 기록에서 놓는다 #157)."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "claude,codex"))
    _place(rp, "house-rules")
    _place(rp, "tdd-core", "# tdd\n")
    mine = sh.write(rp.leader / ".claude" / "skills" / "house-rules" / "SKILL.md", "# my own copy\n")
    team_copy = sh.write(rp.leader / ".agents" / "skills" / "tdd-core" / "SKILL.md", "# team copy\n")
    sh.commit_all(rp, "team host copy")
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    _json(_skill(rp, "attach", "tdd-core", "--node", "work"))
    done = _json(_skill(rp, "apply"))
    assert mine.read_text("utf-8") == "# my own copy\n" and team_copy.read_text("utf-8") == "# team copy\n"
    status = {e["path"]: e["status"] for e in done["exports"]}
    assert status[".claude/skills/house-rules/SKILL.md"] == "skipped"
    assert status[".agents/skills/tdd-core/SKILL.md"] == "skipped"
    assert status[".claude/skills/tdd-core/SKILL.md"] == "written"
    assert "W-S3" in _codes(done["warnings"])
    # An owned copy the user edited is kept and released, never laundered into the record.
    edited = _export(rp, ".claude/skills", "tdd-core")
    edited.write_text("# edited\n", encoding="utf-8")
    again = _json(_skill(rp, "apply"))
    assert edited.read_text("utf-8") == "# edited\n"
    assert {e["path"]: e["status"] for e in again["exports"]}[".claude/skills/tdd-core/SKILL.md"] == "skipped"
    record = rp.common / "agent-flow" / "skill-exports.json"
    owned = json.loads(record.read_text("utf-8"))
    assert ".claude/skills/tdd-core/SKILL.md" not in owned["files"]
    # An ownership record that does not read is kept aside: nothing is owned
    # any more, so every copy is kept (never deleted, never hand-fixed).
    copies = {p: p.read_bytes() for p in (rp.leader / ".claude" / "skills").rglob("SKILL.md")}
    record.write_text("{damaged", encoding="utf-8")
    damaged = _json(_skill(rp, "apply"))
    assert (rp.common / "agent-flow" / "skill-exports.json.corrupt-1").read_text("utf-8") == "{damaged"
    assert {p: p.read_bytes() for p in (rp.leader / ".claude" / "skills").rglob("SKILL.md")} == copies
    assert "W-S3" in _codes(damaged["warnings"])


def test_codex_team_implicit_policy_skips_af_export_and_warns(af_bin: Path, tmp_path: Path):
    """원장 #354 — 유지(팀 정책 `allow_implicit_invocation: true`는 보존하되 AF 소유 export 생략 + W-S4; `false` 정책은 사본에 바이트 그대로) — 설계 §11 R14·§32.x `feat/1b-skill-apply`."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "claude,codex"))
    implicit = b"policy:\n  allow_implicit_invocation: true\n"
    explicit = b"policy:\n  allow_implicit_invocation: false\ninterface:\n  display_name: Tdd\n"
    _place(rp, "house-rules", files={"agents/openai.yaml": implicit.decode()})
    _place(rp, "tdd-core", "# tdd\n", files={"agents/openai.yaml": explicit.decode()})
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    _json(_skill(rp, "attach", "tdd-core", "--node", "work"))
    done = _json(_skill(rp, "apply"))
    assert not (rp.leader / ".agents" / "skills" / "house-rules").exists()
    assert _export(rp, ".claude/skills").exists()
    assert (rp.leader / ".agents/skills/tdd-core/agents/openai.yaml").read_bytes() == explicit
    w = [f for f in done["warnings"] if f["code"] == "W-S4"]
    assert len(w) == 1 and "house-rules" in w[0]["message"]
    assert (rp.leader / ".agent-flow/local-skills/house-rules/agents/openai.yaml").read_bytes() == implicit


def test_unremovable_execution_semantics_skip_the_export_with_w_s6(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §11 R14(실행 의미를 제거할 수 없으면 export 생략 + W-S6, 주입은 동일)·§32.x `feat/1b-skill-apply`(여러 줄 `` ```! `` 블록·읽을 수 없는 frontmatter)."""
    rp = sh.setup(af_bin, tmp_path)
    block = "---\nname: house-rules\ndescription: x\n---\n# Rules\n\n```!\ngit status\n```\n"
    _place(rp, "house-rules", block)
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    done = _json(_skill(rp, "apply"))
    assert not (rp.leader / ".claude" / "skills" / "house-rules").exists()
    assert "W-S6" in _codes(done["warnings"])
    sh.commit_all(rp, "apply")
    body, _ = sh.ok_start(rp)
    assert _bundle(rp, body["run"])["skills"]["house-rules"]["sha256"] == hashlib.sha256(block.encode()).hexdigest()


# --- remove -----------------------------------------------------------------------------------


def test_skill_remove_deletes_only_receipt_owned_copies_with_byte_exact_backup(af_bin: Path, tmp_path: Path):
    """원장 #106 — 유지(삭제는 동일 백업이 디스크에 있은 뒤에만) · #157 — 유지(고친 사본은 남긴다) · #4 — 유지(receipt 없는 항목 미삭제) — 설계 skill-sources r1 §7.4·§32.x `feat/1b-skill-apply`(백업 `<common>/agent-flow/skill-backups/<txn>/<path>`; 배치 디렉터리는 사용자 것)."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "claude,omp"))
    sh.write(rp.leader / "docs" / "skills" / "house-rules" / "SKILL.md", BODY)
    _json(_skill(rp, "add", "docs/skills/house-rules", "--node", "work"))
    _json(_skill(rp, "apply"))
    claude, omp = _export(rp, ".claude/skills"), _export(rp, ".omp/skills")
    exported = claude.read_bytes()
    omp.write_text("# my edit\n", encoding="utf-8")
    refused = _json(_skill(rp, "remove", "house-rules"), 2)
    assert "attach" in refused["errors"][0]["message"]
    removed = _json(_skill(rp, "remove", "house-rules", "--detach"))
    assert removed["verb"] == "remove" and removed["errors"] == []
    assert not claude.exists() and not claude.parent.exists()
    assert omp.read_text("utf-8") == "# my edit\n"
    txn = removed["journal"]["txn"]
    backup = rp.common / "agent-flow" / "skill-backups" / str(txn) / ".claude/skills/house-rules/SKILL.md"
    assert backup.read_bytes() == exported
    local = _local_yaml(rp).read_text("utf-8")
    assert "house-rules" not in local
    assert (rp.leader / "docs/skills/house-rules/SKILL.md").read_text("utf-8") == BODY
    assert _json(_skill(rp, "check"))["nodes"] == {}
    assert _skill(rp, "remove", "house-rules").returncode == 2  # nothing left to remove


def test_remove_refuses_a_still_attached_or_pending_skill_unless_detach(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §3.1(`remove`는 attach 참조가 남으면 거부, `--detach`로 함께)·§32.x `feat/1b-skill-apply`(미소비 staged entry가 그 이름을 가리키면 거부; 남은 스킬이 요구하는 이름은 V22로 거부)."""
    rp = sh.setup(af_bin, tmp_path)
    sh.write(rp.leader / "docs/skills/base/SKILL.md", "# base\n")
    sh.write(rp.leader / "docs/skills/top/SKILL.md", "# top\n")
    sh.write(rp.leader / "docs/skills/top/manifest.yaml", "requires_skills: [base]\n")
    _json(_skill(rp, "add", "docs/skills/base"))
    pending = _json(_skill(rp, "remove", "base"), 2)
    assert "--drop" in pending["errors"][0]["message"]
    _json(_skill(rp, "apply"))
    _json(_skill(rp, "add", "docs/skills/top", "--node", "work"))
    _json(_skill(rp, "apply"))
    before = _everything(rp)
    needed = _json(_skill(rp, "remove", "base", "--detach"), 2)
    assert _codes(needed["errors"]) == ["V22"] and "base" in needed["errors"][0]["message"]
    assert _everything(rp) == before


@pytest.mark.parametrize("declared", [True, False])
@pytest.mark.parametrize("name", ["grilling", "solid-architecture-review"])
def test_a_retired_kit_skill_refusal_names_the_remove_command_that_recovers(
    af_bin: Path, tmp_path: Path, name: str, declared: bool
):
    """원장 해당 없음 — 설계 §11 R14(V22)·§32.x `feat/1b-skill-apply`(`remove --detach`): kit에서 퇴역한 이름이 팀 선언에 남으면 거부문이 안내한 명령만으로 복구된다."""
    rp = sh.setup(af_bin, tmp_path)
    skills = f"skills:\n  - {{name: {name}, source: kit}}\n" if declared else ""
    sh.team(rp, f"schema: 1\n{skills}attach:\n  core-stage1@1:\n    work: [{name}]\n")
    command = f"af skill remove {name} --detach"
    assert sh.refused(sh.start(rp))["refused"] == "unknown_skill"
    [error] = _json(_skill(rp, "check"), 2)["errors"]
    assert error["code"] == "V22" and "retired" in error["message"] and command in error["message"]
    _json(_skill(rp, *command.split()[2:]))
    sh.commit_all(rp, "recover")
    assert _json(_skill(rp, "check"))["errors"] == []
    sh.ok_start(rp)


# --- user tier ------------------------------------------------------------------------------


def test_user_tier_skill_resolves_between_local_and_project(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §11 R14 tier `user`(상태 루트 `skills/<name>/`, 배치 = 등록)·§32.x `feat/1b-skill-apply`(팀 미선언 이름 `local > user > project > kit`; pin `source{kind: user, path: skills/<name>}` — 절대 경로 없음; symlink는 따라가지 않는다)."""
    rp = sh.setup(af_bin, tmp_path)
    user = sh.state_root(rp) / "skills" / "personal"
    sh.write(user / "SKILL.md", "# personal\n")
    _place(rp, "personal", "# project copy\n", tier="project-skills")
    sh.commit_all(rp, "project copy")
    _json(_skill(rp, "attach", "personal", "--node", "work"))
    [row] = _json(_skill(rp, "check"))["nodes"]["work"]
    assert row["tier"] == "user" and row["sha256"] == hashlib.sha256(b"# personal\n").hexdigest()
    body, _ = sh.ok_start(rp)
    pinned = _bundle(rp, body["run"])["skills"]["personal"]
    assert pinned["tier"] == "user" and pinned["source"]["kind"] == "user"
    assert pinned["source"]["path"] == "skills/personal" and str(rp.home) not in json.dumps(pinned)
    assert pinned["shadows"] == [".agent-flow/project-skills/personal"]
    _abort(rp, body["run"])
    _place(rp, "personal", "# local copy\n")
    [row] = _json(_skill(rp, "check"))["nodes"]["work"]
    assert row["tier"] == "local"
    (rp.leader / ".agent-flow/local-skills/personal/SKILL.md").unlink()
    (rp.leader / ".agent-flow/local-skills/personal").rmdir()
    os.unlink(user / "SKILL.md")
    (user / "SKILL.md").symlink_to(rp.tmp / "nowhere.md")
    checked = _json(_skill(rp, "check"), 2)
    assert _codes(checked["errors"]) == ["V22"]


# --- host observation -------------------------------------------------------------------------


def test_host_observation_is_best_effort_and_home_failure_does_not_stop_the_command(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §2.1 `host` tier(B M-10: 관측만 — 이름·경로·digest, best-effort·읽기 전용·일반 파일만, HOME 불가면 `unavailable(reason)`로 명령 계속)·§32.x `feat/1b-skill-apply`(`list --all`; 소유 사본·entry 링크 제외; 붙은 이름과 같으면 W-S3)."""
    rp = sh.setup(af_bin, tmp_path)
    _place(rp, "house-rules")
    sh.write(rp.leader / ".agents" / "skills" / "ext" / "SKILL.md", "# ext\n")
    sh.write(rp.home / ".claude" / "skills" / "house-rules" / "SKILL.md", "# personal\n")
    (rp.leader / ".agents" / "skills" / "linked").symlink_to(rp.tmp)
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    _json(_skill(rp, "apply"))
    before = _everything(rp)
    listed = _json(_skill(rp, "list", "--all", "--json"))
    seen = {(o["scope"], o["path"]): o for o in listed["host_observed"]}
    assert seen[("repo", ".agents/skills/ext")]["sha256"] == hashlib.sha256(b"# ext\n").hexdigest()
    assert seen[("repo", ".agents/skills/linked")]["reason"] == "symlink"
    assert seen[("home", "~/.claude/skills/house-rules")]["name"] == "house-rules"
    assert ("repo", ".claude/skills/house-rules") not in seen  # our own export
    assert ("repo", ".claude/skills/agent-flow") not in seen  # the install entry link
    assert "W-S3" in _codes(listed["warnings"])
    assert _everything(rp) == before
    plain = _json(_skill(rp, "list", "--json"))
    assert "host_observed" not in plain
    no_home = _json(_skill(rp, "list", "--all", "--json", env={**HOST, "HOME": "relative"}))
    assert "unavailable" in no_home["host_observed_home"]
    assert ("repo", ".agents/skills/ext") in {(o["scope"], o["path"]) for o in no_home["host_observed"]}


# --- W-S1 --------------------------------------------------------------------------------------


def test_registered_but_unattached_skill_is_w_s1_once_at_apply(af_bin: Path, tmp_path: Path):
    """원장 #109 — 변경(배치·등록은 활성이 아니다 — 미부착은 수치·안내) — 설계 skill-sources r1 §8.1 W-S1(등록 시점 journal 1회, `check`는 수치만)·§32.x `feat/1b-skill-apply`."""
    rp = sh.setup(af_bin, tmp_path)
    sh.write(rp.leader / "docs" / "skills" / "extra" / "SKILL.md", "# extra\n")
    _json(_skill(rp, "add", "docs/skills/extra"))
    done = _json(_skill(rp, "apply"))
    [w] = [f for f in done["warnings"] if f["code"] == "W-S1"]
    assert "extra" in w["message"]
    intent = next(line for line in _journal(rp) if line["state"] == "intent")
    assert "W-S1" in intent["warnings"]
    checked = _json(_skill(rp, "check"))
    assert checked["unattached"] == 1 and "W-S1" not in _codes(checked["warnings"])


# --- uninstall ------------------------------------------------------------------------------------


def _uninstall(rp: bh.Repo, *args: str) -> subprocess.CompletedProcess[str]:
    return ih.run(rp.af_bin, "uninstall", *args, cwd=rp.leader, home=rp.home)


def test_uninstall_removes_only_apply_owned_copies_and_keeps_its_journal_and_backups(af_bin: Path,
                                                                                    tmp_path: Path):
    """원장 #106 — 유지(삭제는 동일 백업 뒤) · #157 — 유지(고친 사본은 남기고 알린다) · #4 — 유지(receipt 없는 항목 미삭제) — 설계 §32.x `feat/1b-skill-apply`·`feat/1b-uninstall-v1`(uninstall은 `skill-exports.json`이 기록한 digest를 아직 가진 사본만 `.agent-flow/backups/<generation>/` 사본 뒤 지우고, 그 기록과 apply의 exclude 블록도 지운다; apply의 journal·`skill-backups/`는 남는다)."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "claude,omp"))
    _place(rp, "house-rules", EXECUTABLE)
    _place(rp, "tdd-core", "# tdd\n")
    mine = sh.write(rp.leader / ".agents" / "skills" / "ext" / "SKILL.md", "# not ours\n")
    _json(_skill(rp, "attach", "house-rules", "--node", "work", "--local"))
    _json(_skill(rp, "attach", "tdd-core", "--node", "work", "--local"))
    _json(_skill(rp, "apply"))
    _json(_skill(rp, "remove", "tdd-core", "--detach"))  # leaves a skill-backups/ copy
    owned = _export(rp, ".claude/skills").read_bytes()
    edited = _export(rp, ".omp/skills")
    edited.write_text("# my edit\n", encoding="utf-8")
    journal = (rp.common / "agent-flow" / "skills.journal.jsonl").read_bytes()
    backups = ih.tree_state(rp.common / "agent-flow" / "skill-backups")
    assert backups

    done = _uninstall(rp)
    assert done.returncode == 0, done.stdout + done.stderr
    assert not _export(rp, ".claude/skills").exists()
    copies = list((rp.leader / ".agent-flow" / "backups").rglob(".claude/skills/house-rules/SKILL.md"))
    assert [c.read_bytes() for c in copies] == [owned]
    assert edited.read_text("utf-8") == "# my edit\n"
    assert "kept (user-modified skill copy): .omp/skills/house-rules/SKILL.md" in done.stdout
    assert mine.read_text("utf-8") == "# not ours\n"
    assert not (rp.common / "agent-flow" / "skill-exports.json").exists()
    assert (rp.common / "agent-flow" / "skills.journal.jsonl").read_bytes() == journal
    assert ih.tree_state(rp.common / "agent-flow" / "skill-backups") == backups
    exclude = (rp.common / "info" / "exclude").read_text("utf-8")
    assert "agent-flow skill exports" not in exclude and "/.claude/skills/house-rules/" not in exclude
    again = _uninstall(rp)
    assert again.returncode == 0 and edited.exists(), again.stdout + again.stderr


def test_v1_residue_scan_never_reads_apply_exports_as_v1(af_bin: Path, tmp_path: Path):
    """원장 #197 — 유지(v1 잔재 검사는 v1 등록 파일 집합만 읽는다) — 설계 §32.x `feat/1b-uninstall-v1`·`feat/1b-skill-apply`(apply의 host 사본·소유 기록·exclude 블록은 v1 잔재가 아니다 — 본문이 v1 hook 경로를 말해도)."""
    rp = sh.setup(af_bin, tmp_path, install_args=ALL_HOSTS)
    body = ("---\nname: house-rules\ndescription: x\n---\n# Rules\n\n"
            "v1 ran .agent-flow/bin/agent-flow-hook .agent-flow/scripts/hooks/guard-worktree.sh\n")
    _place(rp, "house-rules", body)
    _json(_skill(rp, "attach", "house-rules", "--node", "work", "--local"))
    _json(_skill(rp, "apply"))
    assert _export(rp, ".omp/skills").exists() and _export(rp, ".agents/skills").exists()
    reinstall = ih.install(af_bin, rp.leader, rp.home, *ALL_HOSTS)
    assert reinstall.returncode == 0, reinstall.stdout + reinstall.stderr
    assert "v1 residue" not in reinstall.stdout + reinstall.stderr
    assert _export(rp, ".claude/skills").exists()  # reinstall keeps apply's copies (#95)
    dry = _uninstall(rp, "--purge-state")
    assert dry.returncode == 0, dry.stdout + dry.stderr
    assert "v1 residue" not in dry.stdout + dry.stderr
    assert "would remove: .omp/skills/house-rules/SKILL.md (a byte-exact copy first)" in dry.stdout
    done = _uninstall(rp)
    assert done.returncode == 0 and "v1 residue" not in done.stdout + done.stderr, done.stdout
    assert not (rp.leader / ".omp" / "skills").exists() and not (rp.leader / ".agents").exists()


def test_start_carries_apply_owned_copies_of_cwd_scope_hosts_into_the_int_ws(af_bin: Path, tmp_path: Path):
    """원장 #142 — 유지(carry는 같은 함수·journal, 사용자 바이트는 옮기지 않는다) — 설계 §32.x `feat/1b-multi` 2(§32.x `feat/1b-skill-apply` "int ws export carry(PR 15)"): 등록을 int ws로 복사한 `cwd` scope host(Codex)의 apply 소유 사본은 같은 바이트로 int ws에 따라가고 `ws.allocated.skill_exports[{path, sha256}]`에 기록된다; `repo_root` host(Claude) 사본과 사용자가 고친 사본은 따라가지 않는다."""
    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "claude,codex"))
    _place(rp, "house-rules", EXECUTABLE)
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    done = _json(_skill(rp, "apply"))
    sh.commit_all(rp, "apply")
    codex_paths = sorted(e["path"] for e in done["exports"] if "codex" in e["hosts"] and e["status"] == "written")
    assert codex_paths and all(p.startswith(".agents/skills/") for p in codex_paths)
    body, _ = sh.ok_start(rp)
    ws = sh.ws_of(body)
    allocated = sh.one(rp, body["run"], "ws.allocated")
    carried = {e["path"]: e["sha256"] for e in allocated["skill_exports"]}
    assert sorted(carried) == codex_paths
    for path in codex_paths:
        assert (ws / path).read_bytes() == (rp.leader / path).read_bytes()
        assert carried[path] == hashlib.sha256((rp.leader / path).read_bytes()).hexdigest()
    assert not (ws / ".claude" / "skills" / "house-rules").exists()
    assert rp.git("status", "--porcelain", "--untracked-files=all", "--", ".agents", cwd=ws) == ""
    # A copy the user edited is the user's: it stays behind.
    edited = rp.leader / codex_paths[0]
    edited.write_text(edited.read_text("utf-8") + "\nmy note\n", encoding="utf-8")
    body2, _ = sh.ok_start(rp)
    allocated2 = sh.one(rp, body2["run"], "ws.allocated")
    assert codex_paths[0] not in {e["path"] for e in allocated2.get("skill_exports") or []}
    assert not (sh.ws_of(body2) / codex_paths[0]).exists()
