"""Guards for `af uninstall`, v1 registration residue and `--purge-state`
(design §32.x `feat/1b-uninstall-v1`; packaging r1 §5.1 (6)·§5.4·§5.6·§6.5).

The v1 registrations are written by hand in the shapes the v1 guards
document (`references/v1@b421c977/tests/test_cli.py:2021-2025·2397-2407`,
`tests/test_hook_integrity.py:39-48`, `tests/test_custom_skill_install.py:
2792-2843·3000-3010`); v1 itself is never run (AGENTS.md).
"""

from __future__ import annotations

import fcntl
import hashlib
import json
import os
import shlex
import shutil
import subprocess
from pathlib import Path

import pytest

import install_helpers as ih
import ledger_fixture as lf

REPO = Path(__file__).resolve().parent.parent
SKILL = ".agent-flow/skills/agent-flow/SKILL.md"
GENERIC = ".agent-flow/profiles/generic.yaml"
SETTINGS = ".claude/settings.local.json"
BEGIN = "# >>> agent-flow (managed by `af install`; edit outside this block)"
CUSTOM = {"type": "command", "command": "./custom-hook.sh"}


@pytest.fixture
def home(tmp_path: Path) -> Path:
    path = tmp_path / "home"
    path.mkdir()
    return path


@pytest.fixture
def leader(tmp_path: Path) -> Path:
    return ih.make_repo(tmp_path / "leader")


def uninstall(af_bin: Path, leader: Path, home: Path, *args: str, cwd: Path | None = None,
              **kw) -> subprocess.CompletedProcess[str]:
    return ih.run(af_bin, "uninstall", *args, cwd=cwd or leader, home=home, **kw)


def ok_uninstall(af_bin: Path, leader: Path, home: Path, *args: str, **kw) -> subprocess.CompletedProcess[str]:
    result = uninstall(af_bin, leader, home, *args, **kw)
    assert result.returncode == 0, result.stdout + result.stderr
    return result


def state(leader: Path, *, lease: bool = False) -> dict:
    """The checkout and its git dir (objects and refs excluded); ``lease`` also skips the runtime
    root, which a refused install of a fresh clone creates for its lease (1a)."""
    skip = (".git/objects", ".git/logs", ".git/refs", ".git/index")
    return ih.tree_state(leader, skip=skip + ((".git/agent-flow",) if lease else ()))


def v1_command(leader: Path, name: str, host: str | None = None) -> str:
    """A v1 registration as v1 wrote it (shlex-quoted launcher + script, `--host` for recorders)."""
    root = leader.resolve()
    command = (f"{shlex.quote(str(root / '.agent-flow' / 'bin' / 'agent-flow-hook'))} "
               f"{shlex.quote(str(root / '.agent-flow' / 'scripts' / 'hooks' / name))}")
    if host:
        command += f" --host {shlex.quote(host)}"
    return command


def hook(command: str) -> dict:
    return {"type": "command", "command": command}


def v1_settings(leader: Path) -> dict:
    """`.claude/settings.json` of a v1 project whose `.agent-flow/` was removed by hand."""
    return {
        "hooks": {
            "PreToolUse": [{"matcher": "Bash", "hooks": [
                hook(v1_command(leader, "guard-protected-branch.sh")),
                hook(v1_command(leader, "guard-host-worktree.sh")),
                CUSTOM,
            ]}],
            "PostToolUse": [{"hooks": [
                hook(v1_command(leader, "record-command-run.py", "claude")),
                hook(v1_command(leader, "bind-host-worktree.py", "claude")),
                hook(v1_command(leader, "worktree-tripwire.py")),
            ]}],
            "Stop": [{"matcher": "", "hooks": [hook(v1_command(leader, "show-phase-status.sh"))]}],
        },
        "permissions": {"allow": ["Bash(ls)"]},
    }


def write_json(path: Path, value: dict) -> bytes:
    path.parent.mkdir(parents=True, exist_ok=True)
    data = (json.dumps(value, indent=2) + "\n").encode()
    path.write_bytes(data)
    return data


def assert_backup_precedes_write(leader: Path, live_rel: str, backup: Path, original: bytes) -> None:
    """The backup was taken from the ORIGINAL bytes, before the live file was rewritten.

    Evidence: (1) the backup file's bytes equal ``original`` captured before the run and the live
    file now differs, so a copy of the new content (or of nothing) cannot pass; (2) the install
    journal is write-ahead and ordered, so the backup step must come before the live-file step, and
    the live step's ``old_digest`` must be the digest of ``original``. Limit: stdout prints its
    ``backup:`` lines only after the writes, and the journal is the product's own intent record, not
    a syscall trace -- the order is proven as far as the product's write-ahead log is honest.
    """
    live = leader / live_rel
    digest = hashlib.sha256(original).hexdigest()
    assert backup.read_bytes() == original
    assert live.read_bytes() != original, "the live file must have been rewritten for this to prove anything"
    journal = json.loads((ih.kit_dir(leader) / "install.journal.json").read_text("utf-8"))
    assert journal["state"] == "committed", journal["state"]
    paths = [step["path"] for step in journal["steps"]]
    backup_rel = str(backup.relative_to(leader))
    assert paths.count(backup_rel) == 1 and paths.count(live_rel) == 1, paths
    backup_step = journal["steps"][paths.index(backup_rel)]
    live_step = journal["steps"][paths.index(live_rel)]
    assert paths.index(backup_rel) < paths.index(live_rel), f"the backup was not written before {live_rel}: {paths}"
    assert backup_step["old_digest"] is None and backup_step["new_digest"] == digest, backup_step
    assert live_step["old_digest"] == digest, live_step
    assert live_step["new_digest"] == hashlib.sha256(live.read_bytes()).hexdigest() != digest, live_step


def commands(path: Path) -> list[str]:
    return [c for _, c in ih.managed_commands(json.loads(path.read_text("utf-8")))]


def _ended_run(common: Path, n: int, *, ws: Path | None = None) -> str:
    run = lf.run_id(n)
    records = lf.base_run()
    if ws is not None:
        records.append(lf.rec("ws.allocated", {"ws": f"int-{run}", "kind": "integration", "path": str(ws),
                                               "branch": f"int-{run}", "base_oid": lf.SHA_A,
                                               "host_registrations": None}))
    records.append(lf.rec("run.aborted", {"authorized_by": lf.AUTHORIZED, "recorded_by": lf.RECORDED}))
    lf.write_run(common, run, records)
    return run


def _claim(leader: Path, run: str) -> Path:
    claim = leader / ".agent-flow" / "runs" / run / "active"
    claim.parent.mkdir(parents=True, exist_ok=True)
    claim.write_text(json.dumps({"run": run}))
    return claim


def v1_reinstall_blockers(leader: Path) -> list[str]:
    """§32.x V1–V6 (independent of the implementation): what would stand in a v1 reinstall's way."""
    common = (leader / ".git").resolve()
    runtime = common / "agent-flow"
    binary = str(runtime / "kit" / "bin" / "af")
    out = []
    if (runtime / "kit").exists() or (runtime / "kit").is_symlink():
        out.append("V1: kit/ is still there")
    if (leader / ".agent-flow" / "kit.json").exists():
        out.append("V1: .agent-flow/kit.json")
    for path in [*(leader / ".agent-flow").rglob("*"), leader / ".claude" / "skills" / "agent-flow"]:
        if path.is_symlink():
            target = os.readlink(path)
            if target.startswith(str(runtime)) or target == "../../.agent-flow/skills/agent-flow":
                out.append(f"V2: {path.relative_to(leader)} -> {target}")
    for rel in (SETTINGS, ".claude/settings.json", ".codex/hooks.json", ".Codex/hooks.json"):
        path = leader / rel
        if path.is_file():
            for command in commands(path):
                words = shlex.split(command)
                if words and words[0] == binary:
                    out.append(f"V3: {rel}: {command}")
    exclude = common / "info" / "exclude"
    if exclude.is_file() and BEGIN in exclude.read_text("utf-8", "replace"):
        out.append("V4: info/exclude keeps the kit block")
    for claim in (leader / ".agent-flow" / "runs").glob("*/active"):
        out.append(f"V5: {claim.relative_to(leader)}")
    return out


def test_uninstall_leaves_a_checkout_v1_can_be_installed_into(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — §32.x `feat/1b-uninstall-v1` 종료 조건 V1–V8(H4-3): kit/·v2 링크·managed 등록·exclude 블록·stale claim·kit 소유 자산이 사라지고 사용자 파일·백업·`install.lock`(같은 inode)·ledger는 남으며 v2 재설치가 된다."""
    team = leader / ".agent-flow" / "team.yaml"
    team.parent.mkdir()
    team.write_text("kit:\n  min_version: 2.0.0-alpha.0\n")
    ih.git(leader, "add", "-f", ".agent-flow/team.yaml")
    ih.git(leader, "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "team pin")
    ih.ok_install(af_bin, leader, home)
    assert ih.run(af_bin, "status", cwd=leader, home=home).returncode == 0
    common = ih.common(leader)
    ended = _ended_run(common, 1)
    claim = _claim(leader, ended)
    ledger = lf.run_dir(common, ended) / "ledger.jsonl"
    ledger_bytes = ledger.read_bytes()
    local = leader / ".agent-flow" / "profiles" / "generic.local.yaml"
    local.write_text("id: generic\n")
    lock = ih.runtime_root(leader) / "install.lock"
    lock_inode = lock.stat().st_ino
    generation = ih.kit_json(leader)["generation"]

    result = ok_uninstall(af_bin, leader, home)
    assert "uninstalled agent-flow" in result.stdout.splitlines()[0]
    assert f"(generation {generation + 1})" in result.stdout.splitlines()[0]
    assert f"removed stale claim: .agent-flow/runs/{ended}/active (the run has ended)" in result.stdout
    assert v1_reinstall_blockers(leader) == [], result.stdout
    assert not claim.exists()
    for rel in (SKILL, GENERIC, ".agent-flow/bin", ".agent-flow/skills/index.json"):
        assert not (leader / rel).exists() and not (leader / rel).is_symlink(), rel
    assert not (ih.runtime_root(leader) / "gitconfig").exists()
    assert not (leader / SETTINGS).exists(), "a settings file holding only agent-flow hooks stays"
    # V7: user files, backups, the lease inode and the ledger stay.
    assert team.read_text() == "kit:\n  min_version: 2.0.0-alpha.0\n"
    assert local.read_text() == "id: generic\n"
    assert (leader / ".agent-flow" / "backups").is_dir()
    assert lock.stat().st_ino == lock_inode
    assert ledger.read_bytes() == ledger_bytes
    assert (ih.runtime_root(leader) / "repo-id").is_file()
    assert ih.git(leader, "status", "--porcelain", "--untracked-files=no") == ""
    status = json.loads(ih.run(af_bin, "status", cwd=leader, home=home).stdout)
    assert status["install"]["state"] == "missing"
    # V8: reinstallable.
    ih.ok_install(af_bin, leader, home)
    assert ih.kit_json(leader)["generation"] == 1
    assert ih.run(af_bin, "status", cwd=leader, home=home).returncode == 0


def test_uninstall_keeps_custom_host_entries_and_exclude_user_lines(af_bin: Path, leader: Path, home: Path):
    """원장 #42 — 유지(uninstall은 managed 항목만 지우고 사용자 custom hook·다른 키를 보존한다; exclude는 kit 블록만 — 블록 밖 사용자 바이트 그대로)."""
    settings = leader / SETTINGS
    write_json(settings, {"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [CUSTOM]}]},
                                     "env": {"A": "1"}})
    exclude = ih.common(leader) / "info" / "exclude"
    user_exclude = exclude.read_bytes() + b"*.tmp\r\n\xff raw\n"
    exclude.write_bytes(user_exclude)
    ih.ok_install(af_bin, leader, home)
    assert len(commands(settings)) > 1
    gen = ih.kit_json(leader)["generation"] + 1

    result = ok_uninstall(af_bin, leader, home)
    after = json.loads(settings.read_text("utf-8"))
    assert after == {"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [CUSTOM]}]}, "env": {"A": "1"}}
    backup = leader / ".agent-flow" / "backups" / str(gen) / "host" / SETTINGS
    assert backup.is_file(), result.stdout
    assert json.loads(backup.read_text("utf-8"))["env"] == {"A": "1"}
    assert f"removed agent-flow hooks from {SETTINGS} (backup: {backup.relative_to(leader)})" in result.stdout
    assert exclude.read_bytes() == user_exclude.rstrip(b"\n") + b"\n"
    assert BEGIN.encode() not in exclude.read_bytes()
    assert "removed the agent-flow block from .git/info/exclude" in result.stdout


def test_uninstall_keeps_user_edits_tracked_and_unrecorded_files(af_bin: Path, leader: Path, home: Path):
    """원장 #157 — 유지(사용자 편집본은 지우지 않고 보고, 기록으로 세탁하지 않는다); #43·#266 — 유지(git 추적 자산은 지우지 않는다); #176 — 유지(기록 없는 파일·`.agent-flow` 밖은 미접촉)."""
    ih.ok_install(af_bin, leader, home, "--ci")
    edited = leader / SKILL
    edited.write_text("# our team rules\n")
    tracked = leader / GENERIC
    ih.git(leader, "add", "-f", GENERIC)
    ih.git(leader, "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "track")
    tracked_bytes = tracked.read_bytes()
    ours = leader / ".agent-flow" / "skills" / "our-own" / "SKILL.md"
    ours.parent.mkdir(parents=True)
    ours.write_text("# never recorded\n")
    project = leader / ".agent-flow" / "project.yaml"
    project.write_text("name: p\n")
    outside = leader / "docs" / "notes.md"
    outside.parent.mkdir()
    outside.write_text("mine\n")
    backups = leader / ".agent-flow" / "backups" / "7" / "x.md"
    backups.parent.mkdir(parents=True)
    backups.write_text("an old backup\n")

    result = ok_uninstall(af_bin, leader, home)
    lines = result.stdout.splitlines()
    assert f"kept (user-modified): {SKILL}" in lines, result.stdout
    assert f"kept (tracked by git): {GENERIC}" in lines
    assert edited.read_text() == "# our team rules\n"
    assert tracked.read_bytes() == tracked_bytes
    assert ours.read_text() == "# never recorded\n" and project.read_text() == "name: p\n"
    assert outside.read_text() == "mine\n" and backups.read_text() == "an old backup\n"
    assert v1_reinstall_blockers(leader) == []
    # A second uninstall has nothing to do and touches none of them.
    before = state(leader)
    again = ok_uninstall(af_bin, leader, home)
    assert "nothing to uninstall" in again.stdout
    assert state(leader) == before


def test_uninstall_removes_kit_assets_only_after_a_byte_exact_backup(af_bin: Path, leader: Path, home: Path):
    """원장 #181 — 변경(prune 부분 유지: 제거는 내구성 있는 바이트 정확 사본 뒤에만); #106 — 유지(같은 세대 동일 사본은 재사용·한 벌, 먼저 있던 다른 사본은 덮지 않는다)."""
    ih.ok_install(af_bin, leader, home, "--ci")
    gen = ih.kit_json(leader)["generation"] + 1
    kit_bytes = (leader / SKILL).read_bytes()
    slot = leader / ".agent-flow" / "backups" / str(gen) / "skills" / "agent-flow" / "SKILL.md"
    slot.parent.mkdir(parents=True)
    slot.write_bytes(b"an older, different copy\n")
    recorded = sorted(ih.receipt(leader)["files"])

    result = ok_uninstall(af_bin, leader, home)
    lines = result.stdout.splitlines()
    assert f"removed: {SKILL} (backup: {slot.relative_to(leader)}.1)" in lines, result.stdout
    assert slot.read_bytes() == b"an older, different copy\n", "an earlier backup was overwritten"
    assert Path(f"{slot}.1").read_bytes() == kit_bytes
    for rel in recorded:
        inner = rel.removeprefix(".agent-flow/")
        copy = leader / ".agent-flow" / "backups" / str(gen) / inner
        if rel != SKILL:
            assert copy.read_bytes() == (REPO / "assets" / inner).read_bytes(), rel
        assert not (leader / rel).exists(), rel
    assert not Path(f"{slot}.2").exists()


def test_uninstall_is_refused_while_a_run_is_active_and_clears_stale_claims(af_bin: Path, leader: Path,
                                                                             home: Path):
    """원장 #216 — 유지(활성 run이 있으면 uninstall은 쓰기 0 거부 — claim 소실은 비활성이 아니다; 종결 run의 stale claim은 지우되 ledger는 보존)."""
    ih.ok_install(af_bin, leader, home, "--ci")
    common = ih.common(leader)
    live = lf.run_id(2)
    lf.write_run(common, live, lf.base_run())
    before = state(leader)
    result = uninstall(af_bin, leader, home)
    assert result.returncode == 2 and f"active run {live}" in result.stderr, result.stderr
    assert result.stdout == "" and state(leader) == before

    orphan = lf.run_id(3)
    _claim(leader, orphan)
    lf.write_run(common, live, lf.base_run() + [lf.rec("run.done", {"sha": lf.SHA_A})])
    before = state(leader)
    result = uninstall(af_bin, leader, home)
    assert result.returncode == 2 and f"active run {orphan}" in result.stderr
    assert state(leader) == before
    assert ih.run(af_bin, "abort", "--run", orphan, cwd=leader, home=home).returncode == 0

    stale = _claim(leader, live)
    result = ok_uninstall(af_bin, leader, home)
    assert f"removed stale claim: .agent-flow/runs/{live}/active (the run has ended)" in result.stdout
    assert not stale.exists() and not stale.parent.exists()
    assert (lf.run_dir(common, live) / "ledger.jsonl").is_file()


def test_uninstall_runs_only_from_the_leader_under_the_install_lease(af_bin: Path, leader: Path, home: Path,
                                                                     tmp_path: Path):
    """원장 #140 — 유지(lease는 inode 결속 — uninstall도 `install.lock`을 지우지 않는다; 점유 중이면 쓰기 0); #187 — 유지(`--help`는 무기록, 모르는 인자 거부); linked worktree는 rc 2."""
    ih.ok_install(af_bin, leader, home, "--ci")
    linked = ih.linked_worktree(leader, tmp_path / "wt")
    (ih.runtime_root(leader) / "worktree-create.lock").touch()
    before = state(leader)
    result = uninstall(af_bin, leader, home, cwd=linked)
    assert result.returncode == 2 and "uninstall from the leader checkout" in result.stderr, result.stderr
    assert state(leader) == before
    for args in (("--help",), ("-h",), ("--purge-state", "--help")):
        helped = uninstall(af_bin, leader, home, *args)
        assert helped.returncode == 0 and helped.stdout.startswith("usage: af uninstall"), args
        assert state(leader) == before
    for args in (("--bogus",), ("--apply",), ("--root",), ("--purge-state", "--force"), ("extra",)):
        refused = uninstall(af_bin, leader, home, *args)
        assert refused.returncode == 2 and refused.stdout == "", args
        assert state(leader) == before, args
    for lock_name in ("install.lock", "worktree-create.lock"):
        lock = ih.runtime_root(leader) / lock_name
        with open(lock, "r+") as held:
            fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
            busy = uninstall(af_bin, leader, home)
        assert busy.returncode == 2, (lock_name, busy.stdout, busy.stderr)
        assert state(leader) == before, lock_name
    lock_inode = (ih.runtime_root(leader) / "install.lock").stat().st_ino
    ok_uninstall(af_bin, leader, home, "--root", str(leader), cwd=tmp_path)
    assert (ih.runtime_root(leader) / "install.lock").stat().st_ino == lock_inode


def test_uninstall_refuses_damaged_records_and_an_unfinished_install(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — §32.x `feat/1b-uninstall-v1` 3: 손상 기록은 빈 상태가 아니다 — rc 2·쓰기 0, `af install --recover` 안내; 미완료 install journal은 install로 마저 끝낸 뒤."""
    ih.ok_install(af_bin, leader, home, "--ci")
    kit = ih.kit_dir(leader)
    for name, damage in (("kit.json", b"{not json"), ("kit-assets.json", b"[]"),
                         ("install.journal.json", b"{\"generation\": 1}")):
        good = (kit / name).read_bytes()
        (kit / name).write_bytes(damage)
        before = state(leader)
        result = uninstall(af_bin, leader, home)
        assert result.returncode == 2 and "af install --recover" in result.stderr, (name, result.stderr)
        assert state(leader) == before, name
        (kit / name).write_bytes(good)
    journal = json.loads((kit / "install.journal.json").read_text("utf-8"))
    journal.update({"generation": 2, "state": "started", "steps": []})
    (kit / "install.journal.json").write_text(json.dumps(journal))
    before = state(leader)
    result = uninstall(af_bin, leader, home)
    assert result.returncode == 2 and "an install (generation 2) did not finish" in result.stderr
    assert state(leader) == before


def test_interrupted_uninstall_is_reported_and_resumed_by_uninstall_or_install(af_bin: Path, leader: Path,
                                                                               home: Path):
    """원장 해당 없음 — §32.x `feat/1b-uninstall-v1` 재개: 미완료 uninstall journal은 `status`의 recovery_pending이고, 다음 uninstall이 같은 세대로 끝내거나 install이 그 세대로 재설치한다."""
    for finish in ("uninstall", "install"):
        repo = ih.make_repo(leader.parent / f"interrupted-{finish}")
        ih.ok_install(af_bin, repo, home, "--ci")
        journal = ih.kit_dir(repo) / "install.journal.json"
        body = json.loads(journal.read_text("utf-8"))
        body.update({"generation": 2, "state": "started", "steps": [], "kind": "uninstall"})
        journal.write_text(json.dumps(body))
        (repo / ".agent-flow" / "bin" / "af").unlink()  # the uninstall got this far
        status = json.loads(ih.run(af_bin, "status", cwd=repo, home=home).stdout)
        assert status["install"]["state"] == "recovery_pending"
        if finish == "uninstall":
            result = ok_uninstall(af_bin, repo, home)
            assert "resuming uninstall generation 2" in result.stdout
            assert v1_reinstall_blockers(repo) == []
        else:
            result = ih.ok_install(af_bin, repo, home, "--ci")
            assert "resuming install generation 2" in result.stdout
            assert ih.kit_json(repo)["generation"] == 2
            assert os.readlink(repo / ".agent-flow" / "bin" / "af") == ih.kit_json(repo)["binary"]["path"]
            assert json.loads(journal.read_text("utf-8"))["state"] == "committed"


def test_uninstall_without_an_installation_record_removes_only_fixed_surfaces(af_bin: Path, leader: Path,
                                                                              home: Path):
    """원장 해당 없음 — §32.x `feat/1b-uninstall-v1` 3: 설치 기록이 사라진 저장소(`rm -rf .git/agent-flow/kit`)에서는 고정 경로·고정 대상(링크·managed 등록·exclude 블록·gitconfig)만 지우고 편집 자산은 소유 미증명으로 보존한다."""
    ih.ok_install(af_bin, leader, home)
    shutil.rmtree(ih.kit_dir(leader))
    skill_bytes = (leader / SKILL).read_bytes()
    result = ok_uninstall(af_bin, leader, home)
    assert "no install receipt proves their ownership" in result.stdout, result.stdout
    assert (leader / SKILL).read_bytes() == skill_bytes
    assert v1_reinstall_blockers(leader) == []
    assert not (ih.runtime_root(leader) / "gitconfig").exists()


def test_uninstall_backs_up_a_binary_that_differs_from_its_record(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — packaging r1 G10·§32.x `feat/1b-uninstall-v1` (i): 기록과 같은 설치본은 그냥 지우고, 다른 바이트는 지우기 전에 byte-exact 사본을 `backups/<G>/kit/bin/af`에 남긴다."""
    ih.ok_install(af_bin, leader, home, "--ci")
    gen = ih.kit_json(leader)["generation"] + 1
    binary = ih.installed_binary(leader)
    os.chmod(binary, 0o755)
    binary.write_bytes(b"#!/bin/sh\necho replaced\n")
    result = ok_uninstall(af_bin, leader, home)
    copy = leader / ".agent-flow" / "backups" / str(gen) / "kit" / "bin" / "af"
    assert copy.read_bytes() == b"#!/bin/sh\necho replaced\n"
    assert (f"backup: {copy.relative_to(leader)} (the installed binary differs from its record)"
            in result.stdout), result.stdout
    assert not ih.kit_dir(leader).exists()


def test_purge_state_without_apply_writes_nothing(af_bin: Path, leader: Path, home: Path, tmp_path: Path):
    """원장 해당 없음 — §32.x `feat/1b-uninstall-v1`·§31: `--purge-state`만이면 uninstall·purge 전체가 dry run(보고만, 쓰기 0, rc 0)."""
    state_root = tmp_path / "state"
    extra = {"AGENT_FLOW_STATE_ROOT": str(state_root)}
    ih.ok_install(af_bin, leader, home, "--ci", extra_env=extra)
    ended = _ended_run(ih.common(leader), 4)
    before = state(leader)
    result = ok_uninstall(af_bin, leader, home, "--purge-state", extra_env=extra)
    assert state(leader) == before, "the dry run wrote"
    assert not state_root.exists()
    assert f"would remove: {SKILL}" in result.stdout
    assert f"would purge: run {ended}" in result.stdout, result.stdout
    assert "dry run: nothing was written" in result.stdout.splitlines()[-1]


def test_purge_state_seals_and_removes_only_ended_runs_without_workspaces(af_bin: Path, leader: Path, home: Path,
                                                                          tmp_path: Path):
    """원장 #91·#293 — 유지(미증명 ws·run 상태는 보존, 지우기 전에 archive); packaging r1 G21: purge는 증명된 것만 — 이 릴리스는 ws를 지우지 않고, ws가 이미 없는 종결 run만 ledger를 상태 루트 archive에 봉인한 뒤 runtime root에서 제거한다."""
    state_root = tmp_path / "state"
    extra = {"AGENT_FLOW_STATE_ROOT": str(state_root)}
    ih.ok_install(af_bin, leader, home, "--ci", extra_env=extra)
    common = ih.common(leader)
    gone = _ended_run(common, 5, ws=tmp_path / "removed-ws")
    present_ws = tmp_path / "present-ws"
    present_ws.mkdir()
    (present_ws / "work.txt").write_text("uncommitted\n")
    kept = _ended_run(common, 6, ws=present_ws)
    damaged = lf.run_id(7)
    damaged_dir = lf.run_dir(common, damaged)
    damaged_dir.mkdir(mode=0o700)
    (damaged_dir / "ledger.jsonl").write_bytes(b"{not a ledger\n")
    (damaged_dir / "aborted.json").write_text("{}")
    gone_ledger = (lf.run_dir(common, gone) / "ledger.jsonl").read_bytes()
    repo_id = (ih.runtime_root(leader) / "repo-id").read_text().strip()
    old_archive = state_root / "archive" / repo_id / "older" / "ledger.jsonl"
    old_archive.parent.mkdir(parents=True)
    old_archive.write_text("kept\n")

    result = ok_uninstall(af_bin, leader, home, "--purge-state", "--apply", extra_env=extra)
    lines = result.stdout.splitlines()
    sealed = state_root / "archive" / repo_id / gone
    assert f"purged: run {gone} (ledger sealed in {sealed})" in lines, result.stdout
    assert (sealed / "ledger.jsonl").read_bytes() == gone_ledger
    seal = json.loads((sealed / "seal.json").read_text("utf-8"))
    assert seal["run"] == gone and seal["kind"] == "purged"
    assert seal["files"] == [{"path": "ledger.jsonl", "sha256": hashlib.sha256(gone_ledger).hexdigest(),
                              "bytes": len(gone_ledger)}]
    assert not lf.run_dir(common, gone).exists()
    assert any(line.startswith(f"kept: run {kept} (workspace {present_ws} is still there") for line in lines)
    assert (lf.run_dir(common, kept) / "ledger.jsonl").is_file()
    assert (present_ws / "work.txt").read_text() == "uncommitted\n"
    assert any(line.startswith(f"kept: run {damaged} (") for line in lines)
    assert (damaged_dir / "ledger.jsonl").is_file()
    assert old_archive.read_text() == "kept\n"
    assert (ih.runtime_root(leader) / "install.lock").is_file()
    assert (ih.runtime_root(leader) / "repo-id").is_file()
    assert not [p for p in (common / "agent-flow" / "runs").iterdir() if p.name.startswith(".")]
    again = ok_uninstall(af_bin, leader, home, "--purge-state", "--apply", extra_env=extra)
    assert "purged: run" not in again.stdout


def test_install_refuses_v1_registration_residue_by_default(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — packaging r1 §5.1 (6) H2-3: 등록 파일에 v1 hook 명령(`.agent-flow/bin/agent-flow-hook`·`.agent-flow/scripts/hooks/`)이 남아 있으면 install은 기본 거부 + 목록·안내, 쓰기 0."""
    write_json(leader / ".claude" / "settings.json", v1_settings(leader))
    write_json(leader / ".codex" / "hooks.json",
               {"hooks": {"PostToolUse": [{"hooks": [hook(".agent-flow/scripts/hooks/comment-checker.py")]}]}})
    before = state(leader)
    result = ih.install(af_bin, leader, home)
    assert result.returncode == 2, result.stdout + result.stderr
    assert state(leader) == before, "the residue refusal comes before the lease"
    assert f"v1 registration: .claude/settings.json PreToolUse: {v1_command(leader, 'guard-protected-branch.sh')}" \
        in result.stderr, result.stderr
    assert "v1 registration: .codex/hooks.json PostToolUse: .agent-flow/scripts/hooks/comment-checker.py" \
        in result.stderr
    assert "--remove-v1-registrations" in result.stderr and "nothing was written" in result.stderr
    assert "./custom-hook.sh" not in result.stderr


def test_remove_v1_registrations_removes_only_exact_entries_after_a_backup(af_bin: Path, leader: Path,
                                                                           home: Path):
    """원장 #42 — 유지(custom 항목·다른 키 보존); #197 — 유지(v1 등록 파일 집합을 늘리지 않고 읽기만); packaging r1 §5.1 (6): `--remove-v1-registrations`는 정확 일치 v1 항목만 byte-exact 백업 뒤 제거하고, 비게 된 블록·이벤트·파일도 정리한다."""
    settings = leader / ".claude" / "settings.json"
    original = write_json(settings, v1_settings(leader))
    codex = leader / ".codex" / "hooks.json"
    codex_bytes = write_json(codex, {"hooks": {"PostToolUse": [{"hooks": [
        hook(".agent-flow/scripts/hooks/comment-checker.py"),
        hook(v1_command(leader, "record-command-run.py", "codex"))]}]}})
    result = ih.ok_install(af_bin, leader, home, "--remove-v1-registrations")
    gen = ih.kit_json(leader)["generation"]
    assert json.loads(settings.read_text("utf-8")) == {
        "hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [CUSTOM]}]},
        "permissions": {"allow": ["Bash(ls)"]},
    }
    backups = leader / ".agent-flow" / "backups" / str(gen) / "host"
    assert_backup_precedes_write(leader, ".claude/settings.json", backups / ".claude" / "settings.json", original)
    assert (backups / ".codex" / "hooks.json").read_bytes() == codex_bytes
    assert not codex.exists(), "a file holding only v1 entries stays"
    lines = result.stdout.splitlines()
    assert (f"removed v1 registration: .claude/settings.json PostToolUse: "
            f"{v1_command(leader, 'bind-host-worktree.py', 'claude')}") in lines, result.stdout
    assert "removed: .codex/hooks.json (only v1 entries)" in lines
    assert ih.claude_settings(leader)["hooks"], "the v2 registration is missing"
    # The next install sees no residue and needs no flag.
    again = ih.ok_install(af_bin, leader, home)
    assert "v1 registration" not in again.stdout + again.stderr


def test_remove_v1_registrations_backs_up_a_local_settings_file_that_loses_v1_entries(
        af_bin: Path, leader: Path, home: Path):
    """원장 #42 — 유지(custom 항목·다른 키 보존, 원본 백업 먼저) — 설계 §32.x `feat/1b-uninstall-v1`: v1 항목을 잃는 machine-local `.claude/settings.local.json`도 쓰기 전에 byte-exact로 백업한다(공유 `.claude/settings.json`과 같은 규칙, 백업은 local 파일 경로에 붙는다)."""
    settings = leader / ".claude" / "settings.local.json"
    original = write_json(settings, v1_settings(leader))
    result = ih.ok_install(af_bin, leader, home, "--remove-v1-registrations")
    gen = ih.kit_json(leader)["generation"]
    backup = leader / ".agent-flow" / "backups" / str(gen) / "host" / ".claude" / "settings.local.json"
    assert_backup_precedes_write(leader, ".claude/settings.local.json", backup, original)
    assert not (leader / ".claude" / "settings.json").exists()
    assert f"backup: {backup.relative_to(leader)}" in result.stdout.splitlines(), result.stdout
    assert f"removed v1 registration: .claude/settings.local.json PreToolUse: " \
           f"{v1_command(leader, 'guard-protected-branch.sh')}" in result.stdout.splitlines(), result.stdout
    after = json.loads(settings.read_text("utf-8"))
    assert after["permissions"] == {"allow": ["Bash(ls)"]}
    assert CUSTOM in after["hooks"]["PreToolUse"][0]["hooks"]
    assert not [c for _, c in ih.managed_commands(after) if ".agent-flow/scripts/hooks/" in c], after


def test_remove_v1_registrations_refuses_inexact_residue_and_tracked_files(af_bin: Path, leader: Path,
                                                                           home: Path, tmp_path: Path):
    """원장 해당 없음 — packaging r1 §5.1 (6)·§32.x: 정확 일치가 아닌 잔재(다른 checkout 경로·트레일링 셸 문법)와 git 추적 파일의 v1 항목은 지우지 않는다 — rc 2·쓰기 0, 사람이 지운다."""
    other = tmp_path / "elsewhere"
    settings = leader / ".claude" / "settings.json"
    for command in (v1_command(other, "guard-host-worktree.sh"),
                    v1_command(leader, "worktree-tripwire.py") + "; true",
                    v1_command(leader, "not-a-v1-hook.sh")):
        write_json(settings, {"hooks": {"PreToolUse": [{"hooks": [hook(command), CUSTOM]}]}})
        before = state(leader, lease=True)
        result = ih.install(af_bin, leader, home, "--remove-v1-registrations")
        assert result.returncode == 2, command
        assert "not an exact v1 registration of this checkout" in result.stderr, result.stderr
        assert state(leader, lease=True) == before, command
    write_json(settings, v1_settings(leader))
    ih.git(leader, "add", "-f", ".claude/settings.json")
    ih.git(leader, "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "shared settings")
    before = state(leader, lease=True)
    result = ih.install(af_bin, leader, home, "--remove-v1-registrations")
    assert result.returncode == 2 and ".claude/settings.json is tracked by git" in result.stderr, result.stderr
    assert state(leader, lease=True) == before


def test_v1_file_residue_is_reported_and_never_removed(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — §32.x `feat/1b-uninstall-v1`: v1 OMP 확장·v1 실행 파일 잔재는 소유를 증명할 수 없어 install·uninstall이 보고만 한다(차단·제거 없음)."""
    extension = leader / ".omp" / "extensions" / "agent-flow-hooks.ts"
    extension.parent.mkdir(parents=True)
    extension.write_text("export default function agentFlowHooks(pi) {}\n")
    launcher = leader / ".agent-flow" / "bin" / "agent-flow-hook"
    launcher.parent.mkdir(parents=True)
    launcher.write_text("#!/bin/sh\n")
    result = ih.ok_install(af_bin, leader, home)
    assert "v1 residue: .omp/extensions/agent-flow-hooks.ts" in result.stdout, result.stdout
    assert "v1 residue: .agent-flow/bin/agent-flow-hook" in result.stdout
    removed = ok_uninstall(af_bin, leader, home)
    assert "v1 residue: .omp/extensions/agent-flow-hooks.ts" in removed.stdout
    assert extension.is_file() and launcher.is_file()


def test_v1_roundtrip_smoke(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — packaging r1 §5.6·§6.5 `v1-roundtrip`(§32.x): CI 잡과 같은 `tools/v1-roundtrip.sh` — v1 잔재 → install 거부 → `--remove-v1-registrations` → uninstall → V1–V7 판정 → v2 재설치(V8). v1은 실행하지 않는다."""
    result = subprocess.run(["sh", str(REPO / "tools" / "v1-roundtrip.sh"), str(af_bin), str(tmp_path / "work")],
                            env={"PATH": "/usr/bin:/bin", "HOME": str(tmp_path), "LC_ALL": "C"},
                            capture_output=True, text=True, timeout=300, check=False)
    assert result.returncode == 0, result.stdout + result.stderr
    assert result.stdout.splitlines()[-1] == "v1-roundtrip: ok"


def test_uninstall_removes_every_recorded_host_registration(af_bin: Path, leader: Path, home: Path):
    """원장 #42 — 유지(Codex 등록도 managed 항목만 지우고 custom 항목·다른 키 보존, 원본 백업 먼저) — 설계 §32.x `feat/1b-uninstall-v1`·`feat/1b-codex-omp-adapters`: 기록된 모든 host 등록을 지운다 — 생성 OMP·Pi extension은 기록 digest와 같을 때만 지우고, 바뀐 extension은 남기고 보고한다."""
    codex = leader / ".codex" / "hooks.json"
    write_json(codex, {"hooks": {"PreToolUse": [{"hooks": [CUSTOM]}]}, "model": "x"})
    ih.ok_install(af_bin, leader, home, "--hosts", "claude,codex,omp,pi")
    record = ih.kit_json(leader)["host_registrations"]
    assert set(record) == {"claude", "codex", "omp", "pi"}, record
    binary = str(ih.installed_binary(leader).resolve())
    assert any(shlex.split(c)[0] == binary for c in commands(codex))
    omp = leader / ".omp" / "extensions" / "agent-flow-hooks.ts"
    pi = leader / ".pi" / "extensions" / "agent-flow-hooks.ts"
    pi.write_bytes(pi.read_bytes() + b"// our tweak\n")
    gen = ih.kit_json(leader)["generation"] + 1

    result = ok_uninstall(af_bin, leader, home)
    assert json.loads(codex.read_text("utf-8")) == {"hooks": {"PreToolUse": [{"hooks": [CUSTOM]}]}, "model": "x"}
    backup = leader / ".agent-flow" / "backups" / str(gen) / "host" / ".codex" / "hooks.json"
    assert any(shlex.split(c)[0] == binary for c in commands(backup)), "no byte-exact copy first"
    assert f"removed agent-flow hooks from .codex/hooks.json (backup: {backup.relative_to(leader)})" in result.stdout
    assert not omp.exists() and not (leader / ".omp").exists()
    assert "removed: .omp/extensions/agent-flow-hooks.ts" in result.stdout.splitlines()
    assert pi.read_bytes().endswith(b"// our tweak\n")
    assert "kept (differs from the recorded extension): .pi/extensions/agent-flow-hooks.ts" in result.stdout
    assert v1_reinstall_blockers(leader) == []
    assert "v1 residue" not in result.stdout


def test_remove_v1_registrations_strips_codex_in_the_same_merge(af_bin: Path, leader: Path, home: Path):
    """원장 #42 — 유지 — 설계 §32.x `feat/1b-uninstall-v1`: Codex를 등록하는 install은 `.codex/hooks.json`의 정확 일치 v1 항목을 같은 merge에서 지운다(백업 뒤, 쓰기 한 번) — custom 항목은 남고 v2 항목이 들어간다."""
    codex = leader / ".codex" / "hooks.json"
    original = write_json(codex, {"hooks": {"PostToolUse": [{"hooks": [
        hook(v1_command(leader, "record-command-run.py", "codex")), CUSTOM]}]}})
    result = ih.ok_install(af_bin, leader, home, "--hosts", "claude,codex", "--remove-v1-registrations")
    gen = ih.kit_json(leader)["generation"]
    assert (leader / ".agent-flow" / "backups" / str(gen) / "host" / ".codex" / "hooks.json").read_bytes() == original
    cmds = commands(codex)
    assert CUSTOM["command"] in cmds and not any(".agent-flow/scripts/hooks/" in c for c in cmds)
    binary = str(ih.installed_binary(leader).resolve())
    assert any(shlex.split(c)[0] == binary for c in cmds)
    assert "removed v1 registration: .codex/hooks.json PostToolUse:" in result.stdout
