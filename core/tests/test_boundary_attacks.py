"""PR 5 review reproductions (design §32.9 v2.10.8): the judge's *inputs* must be exact.

Still two pre-block rules. These guards fix what each rule sees:
undecidable targets are a refusal (not a skip), expandable syntax is
expanded, glob/brace components that can match a protected path are
protected, paths resolve symlinks before `..` (kernel order), another run's
damage never changes this run's judgement (INV-8), bind publication is
serialized (INV-7(ii)), a missing payload cwd falls back to the hook
process cwd, the tripwire checks every reflog hop / index-flag-hidden
files / config includes / unobservable git, and the spool terminates and
leaves no secret.
"""

from __future__ import annotations

import concurrent.futures
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

import boundary_helpers as bh
import install_helpers as ih
import ledger_fixture as lf

REPO_ROOT = Path(__file__).resolve().parent.parent


@pytest.fixture
def rp(af_bin: Path, tmp_path: Path) -> bh.Repo:
    return bh.setup_repo(af_bin, tmp_path)


def _idle(rp: bh.Repo) -> Path:
    return ih.linked_worktree(rp.leader, rp.tmp / "idle", "idle")


# --- run isolation (INV-8) ------------------------------------------------------------


@pytest.mark.parametrize("damage", ("directory", "symlink", "fifo", "garbage-run"))
def test_foreign_run_damage_never_changes_this_runs_judgement(rp: bh.Repo, damage: str):
    """원장 해당 없음 — 설계 §4.3 INV-8·INV-9·§32.9: 다른 run의 ledger 손상(디렉터리·symlink·FIFO·쓰레기)은 그 run의 손상일 뿐 — 이 run의 bound 판정·tripwire는 그대로다."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    zz = rp.common / "agent-flow" / "runs" / "zz"
    zz.mkdir(parents=True)
    ledger = zz / "ledger.jsonl"
    if damage == "directory":
        ledger.mkdir()
    elif damage == "symlink":
        ledger.symlink_to(rp.tmp / "nowhere")
    elif damage == "fifo":
        os.mkfifo(ledger)
    else:
        ledger.write_bytes(b"\x00garbage\n")
    for _ in range(2):
        bh.blocked(rp, bh.pre_write(rp.leader / "README.md", a.path), "protected_path_literal")
        assert bh.allowed(rp, bh.pre_write(a.path / "ok.py", a.path))
    (rp.leader / "drift.txt").write_text("x\n")
    assert bh.tripwire(rp, "ls", a.path).returncode == 2


def _binding_log(rp: bh.Repo, run: bh.Run) -> Path:
    return rp.common / "agent-flow" / "runs" / run.run / "bindings.jsonl"


class _Host:
    """A process whose executable is named like the host and whose child is the hook."""

    LOOP = (
        "import json, subprocess, sys\n"
        "for line in sys.stdin:\n"
        "    call = json.loads(line)\n"
        "    ran = subprocess.run(call['argv'], input=call['input'], env=call['env'], capture_output=True, text=True)\n"
        "    print(json.dumps([ran.returncode, ran.stdout + ran.stderr]), flush=True)\n"
    )

    def __init__(self, rp: bh.Repo, name: str):
        self.rp = rp
        real = Path(sys.executable).resolve()
        exe = rp.tmp / name / "bin" / "claude"
        exe.parent.mkdir(parents=True)
        shutil.copy2(real, exe)
        (rp.tmp / name / "lib").symlink_to(real.parent.parent / "lib")
        env = {**ih.env(rp.home), "PYTHONHOME": sys.base_prefix}
        self.proc = subprocess.Popen([str(exe), "-S", "-c", self.LOOP], cwd=rp.leader, env=env,
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

    def hook(self, name: str, payload: dict) -> tuple[int, str]:
        argv = [str(self.rp.binary), "hook", name, *(["--host", "claude"] if name in bh.HOST_FLAG_HOOKS else [])]
        call = {"argv": argv, "input": json.dumps(payload), "env": ih.env(self.rp.home)}
        self.proc.stdin.write(json.dumps(call) + "\n")
        self.proc.stdin.flush()
        code, text = json.loads(self.proc.stdout.readline())
        return code, text

    def bind(self, run: bh.Run, session: str) -> tuple[int, str]:
        return self.hook("bind-host-worktree", bh.post_bash(f"af continue --worktree {run.ws}", run.path, session,
                                                            stdout=bh.lifecycle_stdout(run)))

    def end(self) -> None:
        self.proc.stdin.close()
        self.proc.stdout.close()
        self.proc.wait(timeout=10)


def test_a_session_succeeds_an_owner_only_after_its_host_process_ended(rp: bh.Repo):
    """원장 해당 없음 — 설계 §4.3 INV-7(2027-01-02 개정): 살아 있는 소유자는 계속 막고, 종료가 증명된 소유자만 같은 attempt에서 이어받는다; 끝난 세션은 소유를 되찾지 못한다."""
    run = bh.make_run(rp, 1)
    first, second, third = (_Host(rp, name) for name in ("first", "second", "third"))
    try:
        assert first.bind(run, "sess-A")[0] == 0
        code, text = second.bind(run, "sess-B")
        assert code == 2 and "bound to another session" in text, text
        first.end()
        assert second.bind(run, "sess-B")[0] == 0
        assert [b["session_id"] for b in bh.live_bindings(rp)] == ["sess-B"]
        code, text = third.bind(run, "sess-A")
        assert code == 2 and "bound to another session" in text, text
    finally:
        for host in (first, second, third):
            if host.proc.poll() is None:
                host.end()


def test_a_resumed_owner_session_is_judged_by_its_new_process(rp: bh.Repo):
    """원장 해당 없음 — 설계 §4.3 INV-7(2027-01-02 개정): 같은 세션이 새 프로세스로 돌아오면 첫 hook이 기록을 새로 쓰므로 다른 세션이 넘겨받지 못한다."""
    run = bh.make_run(rp, 1)
    first, resumed, other = (_Host(rp, name) for name in ("first", "resumed", "other"))
    try:
        assert first.bind(run, "sess-A")[0] == 0
        first.end()
        assert resumed.hook("guard-host-worktree", bh.pre_write(run.path / "ok.py", run.path, "sess-A"))[0] == 0
        code, text = other.bind(run, "sess-B")
        assert code == 2 and "bound to another session" in text, text
        assert [b["session_id"] for b in bh.live_bindings(rp)] == ["sess-A"]
    finally:
        for host in (first, resumed, other):
            if host.proc.poll() is None:
                host.end()


def test_corrupt_or_forged_binding_line_does_not_move_ownership(rp: bh.Repo):
    """원장 해당 없음 — 설계 §32.9 binding 무결성(H6): binding은 ledger 투영이고 controller 상태라, 손상 줄은 건너뛰고(원래 세션 소유 유지) 위조 줄은 소유를 넘기지 못한다(최초 binder가 소유)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a, "sess-A")
    log = _binding_log(rp, a)
    assert log.exists()
    owner = json.loads(log.read_text().splitlines()[0])

    # A damaged line is skipped: the valid first binding keeps ownership.
    with log.open("a") as handle:
        handle.write("{not json\n\n")
    assert [b["session_id"] for b in bh.live_bindings(rp)] == ["sess-A"]
    assert bh.allowed(rp, bh.pre_write(a.path / "f.py", a.path, "sess-A"))

    # A forged later line (another session, higher seq, same attempt) cannot
    # steal: the first binder of the attempt owns it.
    forged = {**owner, "session_id": "sess-U", "seq": owner["seq"] + 5}
    with log.open("a") as handle:
        handle.write(json.dumps(forged) + "\n")
    assert [b["session_id"] for b in bh.live_bindings(rp)] == ["sess-A"]
    bh.blocked(rp, bh.pre_write(a.path / "f.py", a.path, "sess-U"))
    assert bh.allowed(rp, bh.pre_write(a.path / "f.py", a.path, "sess-A"))


def test_a_worker_cannot_write_the_controller_binding_log(rp: bh.Repo):
    """원장 해당 없음 — 설계 §32.9 자기 runtime 쓰기(M2)·H6: binding 로그·ledger·lock은 controller 상태라 어느 세션도(bound·unbound) 쓸 수 없다 — cp·truncate·리다이렉션이 보호 경로 리터럴로 막힌다."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a, "sess-A")
    log = _binding_log(rp, a)
    ledger = rp.common / "agent-flow" / "runs" / a.run / "ledger.jsonl"
    idle = _idle(rp)
    for session, cwd in (("sess-A", a.path), ("sess-U", idle)):
        for command in (f"cp /dev/null {log}", f"truncate -s0 {log}", f"printf x >> {log}",
                        f"cp /dev/null {ledger}", f"sed -i '$d' {ledger}", f"tee -a {ledger} < /dev/null"):
            bh.blocked(rp, bh.pre_bash(command, cwd, session), "protected_path_literal")
        bh.blocked(rp, bh.pre_write(log, cwd, session), "protected_path_literal")


# --- bind serialization (INV-7(ii)) ---------------------------------------------------


def _writers(rp: bh.Repo, run: bh.Run, sessions: list[str]) -> list[str]:
    return [s for s in sessions if bh.guard(rp, bh.pre_write(run.path / "x.py", run.path, s)).returncode == 0]


def test_concurrent_binds_publish_one_live_binding(rp: bh.Repo):
    """원장 #65 — 유지(checkout당 live binding ≤1 — 동시 bind 8개도 run ledger lock 아래 직렬화되어 쓰기 허용 세션은 정확히 1개, INV-7(ii))."""
    for trial in range(3):
        run = bh.make_run(rp, 10 + trial)
        sessions = [f"s{trial}-{i}" for i in range(8)]
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            results = list(pool.map(lambda s: bh.bind(rp, run, s), sessions))
        assert sorted(r.returncode for r in results) == [0] + [2] * 7
        assert len(_writers(rp, run, sessions)) == 1


def test_a_takeover_reply_reused_by_another_session_is_refused(rp: bh.Repo):
    """원장 #65 — 유지(같은 attempt의 take-over 응답을 다른 세션이 재사용하면 거부; 최초 소유 세션의 재호출만 멱등, multi r1 U1)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a, "sess-A")
    bh.append(rp, a, lf.rec("attempt.reserved", {"task": "t1", "attempt": 2, "nonce": "nonce-2",
                                                 "cause": "takeover", "supersedes_attempt": 1},
                                  task="t1", attempt=2))
    token = f"2:{hashlib.sha256(b'nonce-2').hexdigest()}"
    command = f"af continue --worktree {a.ws} --take-over"
    bh.ok_bind(rp, a, "sess-B", command=command, takeover=token)
    reused = bh.bind(rp, a, "sess-C", command=command, takeover=token)
    assert reused.returncode == 2
    bh.ok_bind(rp, a, "sess-B", command=command, takeover=token)
    assert _writers(rp, a, ["sess-A", "sess-B", "sess-C"]) == ["sess-B"]


# --- undecidable = deny ---------------------------------------------------------------


def test_undecidable_targets_and_cwds_are_refused(rp: bh.Repo):
    """원장 #203 — 유지(판정 불가는 차단이 아니라 판정: 쓰기·파괴 명령의 대상·cwd를 정적으로 확정할 수 없으면 거부 — v1 `cd ""` 사례 포함; 확정 가능한 `~`는 확정, 설계 §32.9)."""
    a = bh.make_run(rp, 1)
    b = bh.make_run(rp, 2)
    bh.ok_bind(rp, a)
    sib = b.path.name
    for command in (
        "cd ~/../leader && rm -rf README.md",
        "cd ~/../leader && echo pwned > README.md",
        "cd - && rm -rf README.md",
        f'cd ""; cat ../{sib}/f',
        'cd "$X" && echo x > f',
        "eval 'rm -rf ../../leader/README.md'",
        "eval \"$CMD\"",
        "echo 'rm -rf ../../leader/README.md' | sh",
        "bash <<< 'rm -rf ../../leader/README.md'",
        "rm -rf $X",
        "printf x > $OUT",
        "echo \"x > ../../leader/README.md",
    ):
        bh.blocked(rp, bh.pre_bash(command, a.path))
    for command in ("cd build && make", "echo $(true)", "cat $ROOT/x", "rm -rf build/$name",
                    "eval 'echo hi'", "bash <<< 'echo hi'"):
        assert bh.allowed(rp, bh.pre_bash(command, a.path)), command
    idle = _idle(rp)
    for command in ("cd ~/../leader; rm -rf README.md", "cd -; git reset --hard", "rm -rf $X"):
        bh.blocked(rp, bh.pre_bash(command, idle, "sess-U"))
    assert bh.allowed(rp, bh.pre_bash("rm -rf build && cat $X", idle, "sess-U"))


def test_a_carriage_return_is_a_word_character_not_a_blank(rp: bh.Repo):
    """원장 #203 — 유지(판정기의 단어 경계는 bash와 같다: bash의 blank는 공백·탭뿐이라 `\\r`은 단어 문자다. `\\r`을 blank로 읽으면 `\\rcase`가 예약어 `case`가 되어 다음 줄의 파괴 명령이 case 본문으로 숨는다 — fuzz `boundary_judge`, 설계 §32.x feat/1a-fuzz-kani)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    for command in ("\rcase\nrm -rf ../../leader/README.md", "\rif\nrm -rf ../../leader/README.md",
                    "\rfor\necho x > ../../leader/README.md", "echo\r; rm -rf ../../leader/README.md"):
        bh.blocked(rp, bh.pre_bash(command, a.path))
    assert bh.allowed(rp, bh.pre_bash("echo hi\r", a.path))


# --- expandable syntax is expanded ----------------------------------------------------


def test_expandable_syntax_is_expanded_not_skipped(rp: bh.Repo):
    """원장 #203 — 유지(펼칠 수 있는 구문 — ANSI-C `$'…'` 정확 디코딩·`<(…)`·`>(…)`·`env -C`/`--chdir`·`nice`·`command`·중첩 wrapper — 은 펼쳐서 판정하고, 정상 구문이 판정 전체를 끄는 경로 0)."""
    a = bh.make_run(rp, 1)
    b = bh.make_run(rp, 2)
    bh.ok_bind(rp, a)
    leader = str(rp.leader)
    hexed = leader.replace("/", "\\x2f")
    octal = leader.replace("/", "\\057")
    for command in (
        f"rm -rf $'{hexed}'/README.md",
        f"echo x > $'{octal}'/README.md",
        "rm -rf ../../leader/README.md; cat <(true)",
        "cd ../../leader; echo x > README.md; cat <(true)",
        f"echo x >(cat) > ../{b.path.name}/f",
        "diff <(rm -rf ../../leader/README.md) x",
        "cat <(echo $(touch ../../leader/x))",
    ):
        bh.blocked(rp, bh.pre_bash(command, a.path))
    assert bh.allowed(rp, bh.pre_bash("diff <(sort a) <(sort b) > out.txt", a.path))
    assert bh.allowed(rp, bh.pre_bash("printf $'a\\tb\\n' > out.txt", a.path))
    idle = _idle(rp)
    for command in ("env -C ../leader rm -rf src", "env --chdir=../leader rm -rf src",
                    "env --chdir ../leader git clean -fdx", "nice -n 5 env -C ../leader rm -rf src",
                    "command env -C ../leader rm -rf src", "timeout 5 nohup env -C ../leader rm -rf src",
                    "sudo -u root env -C ../leader rm -rf src"):
        bh.blocked(rp, bh.pre_bash(command, idle, "sess-U"), "destructive_command_reach")
    assert bh.allowed(rp, bh.pre_bash("env -C . rm -rf build", idle, "sess-U"))
    branch = bh.hook(rp, "guard-protected-branch", bh.pre_bash("git commit -m x; cat <(:)", rp.leader),
                     cwd=rp.leader)
    assert branch.returncode == 2


# --- glob / brace components ----------------------------------------------------------


def test_glob_and_brace_components_matching_a_protected_path_are_protected(rp: bh.Repo):
    """원장 #65 — 유지(파괴 명령·쓰기 대상의 경로 요소에 `* ? [ {`가 있으면 보호 경로(또는 그 조상)와 매칭될 수 있는지로 판정 — 매칭 가능이면 보호 경로 리터럴, 설계 §32.9)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    t = rp.tmp
    commands = (f"rm -rf {t}/leade?", f"rm -rf {t}/leade*/README.md", f"rm -rf {t}/{{leader,zz}}/README.md",
                f"rm -rf {t}/[l]eader", f"git -C {t}/leade? reset --hard", f"find {t}/leade? -delete",
                f"printf x > {t}/leade?/README.md", f"rm -rf {t}/*")
    idle = _idle(rp)
    for command in commands:
        bh.blocked(rp, bh.pre_bash(command, a.path))
        bh.blocked(rp, bh.pre_bash(command, idle, "sess-U"))
    for command in ("rm -rf build/*", "rm -rf build/{a,b}", f"rm -rf {t}/outside-*"):
        assert bh.allowed(rp, bh.pre_bash(command, a.path)), command


# --- kernel-order path resolution -----------------------------------------------------


def test_paths_resolve_symlinks_before_dotdot(rp: bh.Repo):
    """원장 #65 — 유지(경로 해석은 커널 순서 — 구성요소마다 symlink를 확장한 뒤 `..`; 어휘 정규화 선행 금지: `link/../README.md`(link → leader/subdir)는 leader의 README, 설계 §32.9)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    (rp.leader / "subdir").mkdir()
    (a.path / "link").symlink_to(rp.leader / "subdir", target_is_directory=True)
    bh.blocked(rp, bh.pre_bash("rm -f link/../README.md", a.path), "destructive_command_reach")
    for tool in ("Write", "Edit"):
        bh.blocked(rp, bh.pre_write(a.path / "link" / ".." / "README.md", a.path, tool=tool))
        bh.blocked(rp, bh.pre_write("link/../README.md", a.path, tool=tool))
    assert bh.allowed(rp, bh.pre_write(a.path / "sub" / ".." / "ok.py", a.path))


# --- unbound git targets --------------------------------------------------------------


def test_unbound_git_targets_include_equals_forms_and_env(rp: bh.Repo):
    """원장 #65 — 유지(unbound 파괴 명령 도달은 `--work-tree=`·`--git-dir=` 등호형과 `GIT_WORK_TREE`·`GIT_DIR` env를 해석한다)."""
    bh.make_run(rp, 1)
    idle = _idle(rp)
    for command in ("git --work-tree=../leader --git-dir=../leader/.git reset --hard",
                    "GIT_WORK_TREE=../leader GIT_DIR=../leader/.git git reset --hard",
                    "env GIT_DIR=../leader/.git git clean -fdx",
                    "GIT_DIR=../leader/.git git reset --hard"):
        bh.blocked(rp, bh.pre_bash(command, idle, "sess-U"), "destructive_command_reach")
    assert bh.allowed(rp, bh.pre_bash("git reset --hard && git clean -fdx", idle, "sess-U"))


# --- payload cwd fallback -------------------------------------------------------------


def test_missing_payload_cwd_falls_back_to_the_hook_process_cwd(rp: bh.Repo):
    """원장 #169 — 유지(payload에 cwd가 없으면 모든 host에서 hook 프로세스 cwd로 대체 — bound 판정·보호 브랜치 모두; wrapper·cd 해석은 judge와 같은 함수)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    for command in ("echo x > README.md", "rm -rf src"):
        result = bh.guard(rp, bh.pre_bash(command, None), cwd=rp.leader)
        assert result.returncode == 2, command
    assert bh.guard(rp, bh.pre_bash("echo x > f.txt", None), cwd=a.path).returncode == 0

    def branch(command: str, cwd: Path | None, run_in: Path):
        return bh.hook(rp, "guard-protected-branch", bh.pre_bash(command, cwd), cwd=run_in)

    assert branch("git commit -m x", None, rp.leader).returncode == 2
    assert branch("git commit -m x", None, a.path).returncode == 0
    for command in ("nice git commit -m x", "timeout 5 git commit -m x", "command nohup git push"):
        assert branch(command, rp.leader, a.path).returncode == 2, command
        assert branch(command, a.path, a.path).returncode == 0, command
    for command in (f"GIT_DIR={rp.common} git commit -m x", f"env -C {rp.leader} git commit -m x",
                    f"git --git-dir {rp.common} commit -m x", f"git --git-dir={rp.common} commit -m x"):
        assert branch(command, a.path, a.path).returncode == 2, command


# --- tripwire -------------------------------------------------------------------------


def test_tripwire_checks_every_reflog_hop(rp: bh.Repo):
    """원장 #165 — 유지(leader HEAD의 ref·OID가 기준선과 같으면 HEAD 축 불변 — branch 왕복·reset 뒤 같은 OID로 복원은 정지 사유 아님; 다르면 reflog 연속 hop 전부 검증 — `A→B(ff)→A(reset)→C(ff)`는 정지, 설계 §32.9)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    base = rp.git("rev-parse", "HEAD")
    bh.fast_forward_leader(rp, "b.txt")
    rp.git("reset", "-q", "--hard", base)
    bh.fast_forward_leader(rp, "c.txt")
    assert bh.tripwire(rp, "ls", a.path).returncode == 2

    c = bh.make_run(rp, 3)
    bh.ok_bind(rp, c, "sess-C")
    rp.git("checkout", "-q", "-b", "away")
    assert bh.tripwire(rp, "ls", c.path, "sess-C").returncode == 2
    rp.git("checkout", "-q", "main")
    assert bh.tripwire(rp, "ls", c.path, "sess-C").returncode == 0

    d = bh.make_run(rp, 4)
    bh.ok_bind(rp, d, "sess-D")
    tip = rp.git("rev-parse", "HEAD")
    rp.git("reset", "-q", "--hard", "HEAD~1")
    assert bh.tripwire(rp, "ls", d.path, "sess-D").returncode == 2
    rp.git("reset", "-q", "--hard", tip)
    assert bh.tripwire(rp, "ls", d.path, "sess-D").returncode == 0

    e = bh.make_run(rp, 5)
    bh.ok_bind(rp, e, "sess-E")
    bh.fast_forward_leader(rp, "e1.txt")
    bh.fast_forward_leader(rp, "e2.txt")
    assert bh.tripwire(rp, "ls", e.path, "sess-E").returncode == 0


def test_tripwire_watches_paths_git_was_told_to_ignore(rp: bh.Repo):
    """원장 #165 — 유지(`assume-unchanged`·`skip-worktree` tracked 파일은 status·diff를 침묵시키므로 별도 관측; 디스크에 없는 sparse 제외 파일은 대상 아님 — v1 `test_worktree_isolation.py:1865`)."""
    for name in ("assumed.txt", "skipped.txt", "sparse-excluded.txt"):
        (rp.leader / name).write_text("v1\n")
    rp.git("add", "assumed.txt", "skipped.txt", "sparse-excluded.txt")
    rp.git("-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "flags")
    rp.git("update-index", "--assume-unchanged", "assumed.txt")
    rp.git("update-index", "--skip-worktree", "skipped.txt")
    rp.git("update-index", "--skip-worktree", "sparse-excluded.txt")
    (rp.leader / "sparse-excluded.txt").unlink()
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    assert bh.tripwire(rp, "ls", a.path).returncode == 0
    (rp.leader / "assumed.txt").write_text("worker overwrote it\n")
    assert rp.git("status", "--porcelain") == ""
    assert bh.tripwire(rp, "ls", a.path).returncode == 2
    (rp.leader / "assumed.txt").write_text("v1\n")
    assert bh.tripwire(rp, "ls", a.path).returncode == 0
    (rp.leader / "skipped.txt").write_text("worker overwrote it\n")
    assert bh.tripwire(rp, "ls", a.path).returncode == 2


def test_security_digest_covers_config_include_targets(rp: bh.Repo):
    """원장 해당 없음 — 설계 §7.2 보안 digest 집합: repo `config`의 `include`·`includeIf` 실제 대상 내용이 바뀌면 보안 축 변화다(config 바이트가 같아도)."""
    extra = rp.tmp / "extra.gitconfig"
    extra.write_text("[core]\n\tautocrlf = false\n")
    cond = rp.tmp / "cond.gitconfig"
    cond.write_text("[user]\n\tname = x\n")
    with (rp.common / "config").open("a") as handle:
        handle.write(f"[include]\n\tpath = {extra}\n[includeIf \"gitdir:{rp.common}\"]\n\tpath = ../../cond.gitconfig\n")
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    assert bh.tripwire(rp, "ls", a.path).returncode == 0
    extra.write_text("[filter \"x\"]\n\tsmudge = /bin/evil\n")
    fired = bh.tripwire(rp, "ls", a.path)
    assert fired.returncode == 2 and "security" in fired.stderr
    extra.write_text("[core]\n\tautocrlf = false\n")
    assert bh.tripwire(rp, "ls", a.path).returncode == 0
    cond.write_text("[core]\n\tfsmonitor = /bin/evil\n")
    assert bh.tripwire(rp, "ls", a.path).returncode == 2


def test_tripwire_without_git_reports_unobserved_instead_of_going_quiet(rp: bh.Repo):
    """원장 해당 없음 — 설계 §32.9: git 부재·timeout은 '관측 불가 = 변화'로 정지 안내 — tripwire가 조용히 꺼지지 않는다."""
    kit = rp.common / "agent-flow" / "kit" / "kit.json"
    body = json.loads(kit.read_text())
    body["toolchain"]["git"] = {"path": str(rp.tmp / "no-git"), "sha256": "0" * 64, "version": "x"}
    kit.write_text(json.dumps(body))
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    result = bh.tripwire(rp, "ls", a.path)
    assert result.returncode == 2 and "unobserved" in result.stderr


def test_recovery_commands_with_redirections_are_not_exempt_from_the_tripwire(rp: bh.Repo):
    """원장 #87 — 유지(tripwire를 건너뛰는 복구 명령은 단순 lifecycle 명령뿐 — 리다이렉션·치환이 붙으면 일반 명령으로 관측)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    (rp.leader / "drift.txt").write_text("x\n")
    assert bh.tripwire(rp, "af status", a.path).returncode == 0
    assert bh.tripwire(rp, "af status > x", a.path).returncode == 2
    assert bh.tripwire(rp, "af status $(touch y)", a.path).returncode == 2


# --- spool ----------------------------------------------------------------------------


def test_spool_truncation_terminates_and_leaves_no_secret(rp: bh.Repo):
    """원장 해당 없음 — product-gaps G-P7·multi r1 K-M5: 큰 argv 절단은 생략 부호 포함 길이로 엄격 감소해 제한 시간 안에 끝나고, redaction은 반복 상한과 무관하게 비밀을 남기지 않는다."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    big = bh.post_bash("echo " + "a" * 5000 + " " + "b" * 5000, a.path)
    result = bh.hook(rp, "spool-command-run", big, cwd=a.path, timeout=20)
    assert result.returncode == 0
    token = "ghp_" + "a1B2c3D4e5" * 4
    multi = bh.post_bash(f"echo {token}:token=x {token}:token=y {token}:token=z", a.path)
    assert bh.hook(rp, "spool-command-run", multi, cwd=a.path).returncode == 0
    lines = bh.spool_path(a.path).read_bytes().splitlines()
    assert len(lines) == 2 and all(len(line) <= 4096 for line in lines)
    records = [json.loads(line) for line in lines]
    assert records[0]["argv_truncated"] is True
    assert b"ghp_" not in bh.spool_path(a.path).read_bytes()


def test_secret_words_behind_wrappers_and_common_envs_are_redacted(rp: bh.Repo):
    """원장 해당 없음 — product-gaps G-P7(v1 #381 사례 재사용)·설계 §32.9: mysql `-p<x>`는 wrapper·`sh -c` 뒤 실행 명령 기준, `PGPASSWORD`·`MYSQL_PWD`·`curl -u user:pass`·#381 원문 사례도 redaction — `ssh -p2222`는 그대로."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    commands = ["env mysql -phunter2 db", "bash -c 'mysql -uroot -phunter2'", "sudo -u root mysql -phunter2",
                "PGPASSWORD=hunter2 psql -h db", "MYSQL_PWD=hunter2 mysql", "curl -u admin:hunter2 https://x",
                "curl --user admin:hunter2 https://x",
                "echo key sk-ant-api03-abcdefghijkl token=ghp_" + "a" * 30]
    for command in [*commands, "ssh -p2222 host", "sudo -u root ls"]:
        assert bh.hook(rp, "spool-command-run", bh.post_bash(command, a.path), cwd=a.path).returncode == 0
    records = bh.spool_records(a.path)
    raw = bh.spool_path(a.path).read_bytes()
    for secret in (b"hunter2", b"sk-ant-", b"ghp_"):
        assert secret not in raw
    assert [r["argv_redacted"] for r in records] == [True] * len(commands) + [False, False]
    assert records[-2]["argv"] == ["ssh", "-p2222", "host"]


def test_unbound_sessions_are_never_spooled(rp: bh.Repo):
    """원장 해당 없음 — 설계 INV-7(iii)·multi r1 §2.3: spool 귀속은 binding 투영 — payload cwd가 int ws 안이어도 unbound 세션의 명령은 그 ws의 spool에 쓰지 않는다."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a, "sess-A")
    assert bh.hook(rp, "spool-command-run", bh.post_bash("pytest -q", a.path, "sess-B"), cwd=a.path).returncode == 0
    assert bh.spool_records(a.path) == []


# --- the common writer check covers the schema ----------------------------------------

# Every string-typed field of af-core's schema 1 structs: free text (checked
# by `secret_shaped()` before `seal_next`) or controlled (enum-like ids,
# digests, controller paths, host-reported identifiers).
FREE = {
    ("SpecItem", "requirement"), ("SpecDeltaItem", "requirement_before"), ("SpecDeltaItem", "requirement_after"),
    ("SchemaError", "got"), ("EvidenceCommand", "argv"), ("EvidenceVerify", "reason"),
    ("ObservedGateResult", "gate"),
    ("HandoffWritten", "reason"), ("ProfilePolicy", "require_gates_reason"),
    ("Verifier", "target"),  # v2.10.10 §5
    ("SpecItem", "spec_id"), ("SpecDeltaItem", "spec_id"),  # v2.10.11 §5
    ("StackPin", "id"), ("StackPin", "profile"), ("StackPin", "root"), ("StackPin", "provision_root"),
    ("StackPin", "depends_on"),  # v2.10.12 §5
    ("SchemaError", "expected"), ("SchemaError", "path"),  # v2.10.14 §32.14 (plan.rejected key names)
    ("SpecAssumption", "id"), ("SpecAssumption", "text"), ("SpecAssumption", "source"),
    ("SpecBaselined", "decision_sources"),  # 2026-10-29 §3·§5 entry-skill C0 trace
    # §35 5·6: a declared decision (from a secret-checked handoff) and its answer text.
    ("DecisionOpened", "id"), ("DecisionOpened", "question"), ("DecisionOpened", "options"),
    ("ApprovalUserDecision", "text"),
    # proposal work-type-router §3.4: the agent's reason for its composition choice (<= 512 B, advisory).
    ("RouteRecorded", "reason"),
}


# Controller-computed or enum-like values: digests, ids, controller paths,
# host-reported identifiers, schema/detector output.
CONTROLLED = {
    ("Actor", "agent_id"), ("Actor", "host"), ("Actor", "host_version"), ("Actor", "session_id"),
    ("ApprovalDecision", "display_digest"), ("ApprovalDecision", "node_invocation"),
    # §35: the opened id an answer names (refused unless opened), the bound sha, the receipt digest.
    ("ApprovalUserDecision", "decision_id"), ("HandoffWritten", "binding_sha"), ("ReceiptRef", "sha256"),
    ("ApprovalLeaderDriftAck", "report_digest"), ("ApprovalRevisionCapAck", "delta_digest"),
    ("ApprovalSpecItem", "item_digest"), ("ApprovalSpecItem", "spec_id"), ("AttachedTo", "cause"),
    ("AttachedTo", "path"), ("AttemptCancelled", "task"), ("AttemptReserved", "nonce"),
    ("AttemptReserved", "principal"), ("AttemptReserved", "task"), ("AuthorizedBy", "session_id"),
    ("AuthorizedBy", "turn_ref"), ("CommandActor", "agent_id"), ("CommandActor", "session"),
    ("CostCall", "call_id"), ("CostCall", "effort"), ("CostCall", "effort_observed"), ("CostCall", "ended"), ("CostCall", "kit_version"),
    ("CostCall", "model_observed"), ("CostCall", "model_requested"), ("CostCall", "node_invocation"),
    ("CostCall", "started"), ("CostCoverage", "coverage"), ("DiffRange", "base_oid"),
    ("DiffRange", "target_oid"), ("EdgeTaken", "collector"), ("EdgeTaken", "from_invocation"),
    ("EdgeTaken", "key"), ("EdgeTaken", "kit_version"), ("EdgeTaken", "to_invocation"),
    ("EdgeTaken", "to_path"), ("WsAllocated", "base_oid"), ("WsAllocated", "branch"),
    ("WsAllocated", "path"), ("WsAllocated", "ws"), ("Envelope", "hash"), ("Envelope", "kind"), ("Envelope", "prev_hash"),
    ("Envelope", "run"), ("Envelope", "task"), ("Envelope", "ts"), ("EvidenceCi", "check_id"),
    ("EvidenceCi", "conclusion"), ("EvidenceCi", "observed_by"), ("EvidenceCi", "repo"),
    ("EvidenceCi", "sha"), ("EvidenceCommand", "argv_sha256"), ("EvidenceCommand", "cwd"),
    ("EvidenceCommand", "ended"), ("EvidenceCommand", "started"), ("EvidenceExec", "node_type"),
    ("EvidenceExec", "node_type_digest"), ("EvidenceExec", "receipt_ref"), ("EvidenceExec", "sha"),
    ("EvidenceExec", "trust_set_digest"), ("EvidenceExec", "verdict"), ("EvidenceIntegrity", "sha"), ("EvidenceIntegrity", "tree_hash"),
    ("EvidenceReview", "angle"), ("EvidenceReview", "reviewer"), ("EvidenceReview", "sha"),
    ("EvidenceReview", "tree_hash"), ("EvidenceSpec", "sha"), ("EvidenceSpec", "spec_id"),
    ("EvidenceTestFirst", "closure_digest"), ("EvidenceTestFirst", "node_invocation"),
    ("EvidenceTestFirst", "task"), ("EvidenceTestFirst", "test_ids"), ("EvidenceTree", "changed_paths"),
    # proposal refactor-contract-graph §3.2: controller ids, digest and probed shas.
    ("EvidenceContract", "closure_digest"), ("EvidenceContract", "node_invocation"),
    ("EvidenceContract", "task"), ("ContractSide", "sha"),
    # proposal figure-out-graph §3.1·§4: controller ids, the probed sha, the report blob and digests
    # (the report text and outside paths never enter the ledger, only counts).
    ("EvidenceFindings", "node_invocation"), ("EvidenceFindings", "sha"),
    ("EvidenceFindings", "blob_oid"), ("EvidenceFindings", "sha256"),
    ("ApprovalFindings", "node_invocation"), ("ApprovalFindings", "display_sha256"),
    ("ApprovalFindings", "text_sha256"),
    # proposal parallel-fanout §3.1·§3.2: the validated task ids of an overlapping pair; the controller's
    # published branch candidate (invocation id, shas, the controller-built task ref, the controller's
    # base..candidate changed paths in the evidence.tree escape form and their digest).
    ("PlanRejected", "pair"), ("TaskPublished", "invocation"), ("TaskPublished", "candidate"),
    ("TaskPublished", "tree_hash"), ("TaskPublished", "base_oid"), ("TaskPublished", "task_ref"),
    ("TaskPublished", "changed_paths"), ("TaskPublished", "changed_paths_digest"),
    ("EvidenceTree", "changed_paths_digest"), ("EvidenceTree", "sha"), ("EvidenceTree", "tree_hash"), ("EvidenceVerify", "sha"),
    ("EvidenceVerify", "stack_id"), ("EvidenceVerify", "tree_hash"), ("FileRef", "path"),
    ("FileRef", "sha256"), ("GraphPin", "digest_expanded"), ("GraphPin", "digest_source"), ("GraphPin", "id"),
    ("GraphPin", "loader_format"), ("GraphPin", "node_types"), ("GraphPin", "prompts"),
    ("GraphPin", "subgraphs"), ("GraphPin", "treatment_digest"), ("GraphSource", "author"),
    ("GraphSource", "blob_oid"), ("GraphSource", "last_commit"), ("GraphSource", "path"),
    ("HandoffWritten", "path"), ("HandoffWritten", "sha256"), ("HeadMove", "branch"), ("HeadMove", "new"),
    ("HeadMove", "old"), ("HostCompat", "grade"), ("HostCompat", "host"),
    ("HostCompat", "last_verified_version"), ("HostCompat", "observed"), ("HostCompat", "placement"),
    ("HostCompat", "roles"), ("IntegrationConflict", "paths"), ("IntegrationMerged", "sha"),
    ("LeaderObserved", "report_digest"), ("LeaderObserved", "security_digest"),
    ("LeaderObserved", "status_paths"), ("NodeAdopted", "node_invocation"), ("NodeAdopted", "receipt_ref"),
    ("NodeAdopted", "sha"), ("NodeEntered", "invocation"), ("NodeEntered", "kind"), ("NodeEntered", "path"),
    ("NodeEntered", "task"), ("PathsFlag", "paths"), ("PlanProposed", "plan_digest"),
    ("PlanTask", "def_digest"), ("PlanTask", "task_id"), ("PolicyOverride", "key"),
    ("ProfilePin", "detect_rules_digest"), ("ProfilePin", "effective_digest"),
    ("ProfilePin", "stacks_declaration_digest"), ("PromptRef", "reference"), ("PromptRef", "sha256"),
    ("ProviderError", "call_id"), ("ProviderError", "observed_at"), ("ProviderError", "request_id"),
    ("ProviderPin", "effort"), ("ProviderPin", "model"), ("ProviderPin", "role"), ("RecordedBy", "host"), ("RecordedBy", "session_id"),
    ("RenderEmitted", "invocation"), ("RenderEmitted", "kit_version"), ("RenderEmitted", "prefix_digest"),
    # §33.1: a controller invocation id (matched against `render.emitted`) and a hex digest.
    ("RenderSubmitted", "invocation"), ("RenderSubmitted", "sha256"),
    ("SessionGeneration", "session_id"),  # §33.10: the host session id (like Actor.session_id)
    ("SessionCompacting", "session_id"),  # §33.11: a bound session id (checked like the generation one)
    ("RenderEmitted", "render_digest"), ("RenderEmitted", "suffix_digest"), ("RenderEmitted", "truncated"),
    ("RenderedSkill", "cause"), ("RenderedSkill", "name"), ("RenderedSkill", "sha256"),
    ("ReviewProvenance", "provider_digest"), ("ReviewProvenance", "provider_path"),
    ("ReviewProvenance", "provider_version"), ("ReviewProvenance", "render_format"),
    ("ReviewProvenance", "template_digest"),
    ("ReviewOutput", "sha256"),  # §34 r1 3: the digest of the bytes the verdict parser read
    ("RunCreated", "git_identity_observed"),
    ("RunCreated", "integration_base_oid"), ("RunCreated", "kit_version"), ("RunCreated", "pricing_digest"),
    ("RunCreated", "prompt_protocol_digest"), ("RunCreated", "render_format"), ("RunCreated", "security_digest"),
    ("RunCreated", "target_ref"), ("RunCreated", "repo_id"), ("RunDone", "sha"),
    # M0 K7 (CONTRACTS.md §2): bounded origin id, RFC 9562 request UUID, closed abort cause/via enums.
    ("RunCreated", "origin"), ("RunCreated", "request_id"),
    # §32.x feat/1b-network-gates: the controller-produced errno symbol of the start probe.
    ("NetworkProbe", "errno"),
    ("SkillPin", "available"),
    ("SkillPin", "host_delivery"), ("SkillPin", "sha256"), ("SkillPin", "shadows"),
    # §33.9: a manifest inject path (validated inside the skill dir, like FileRef.path) and its digest.
    ("InjectFile", "path"), ("InjectFile", "sha256"),
    # §32.x feat/1b-skill-index: the index-node form (`index`), a rendered skill's form, a
    # skipped companion's path inside the skill dir (secret-shaped ones are dropped at start)
    # and closed reason, and `skill.read` fields matched against the pin before append.
    ("BundlePinned", "skills_form"), ("RenderedSkill", "form"),
    ("SkippedFile", "path"), ("SkippedFile", "reason"),
    ("SkillRead", "file"), ("SkillRead", "invocation"), ("SkillRead", "sha256"), ("SkillRead", "skill"),
    ("SkillPin", "tier"), ("SpecBaselined", "artifact_digest"), ("SpecBaselined", "artifact_path"),
    ("SpecChecked", "missing"), ("SpecDeltaConfirmed", "artifact_digest"),
    ("SpecDeltaConfirmed", "delta_digest"),
    ("SpecObserved", "artifact_digest"), ("SpecObserved", "delta_digest"), 
    # §32.x feat/1a-gradle-home-provision: a schema-checked path (secret-checked at start), its basename, a digest.
    ("GradleInitPin", "name"), ("GradleInitPin", "sha256"), ("GradleInitPin", "source"),
    ("StackPin", "digest"), ("StackPin", "ignored_overrides"),
    ("StackPin", "local_override_digest"), 
    ("StackPin", "signals"), ("TaskEvidenced", "sha"), ("TeamPin", "blob_oid"),
    ("TeamPin", "digest"), ("TeamPin", "final_policy_digest"), ("TeamPin", "kit_version_observed"),
    ("TeamPin", "override_sources"), ("TeamPin", "path"), ("TeamPin", "profile_digest"),
    ("TestFirstBaseline", "sha"), ("TestFirstGreen", "sha"), ("TestFirstRed", "closure_blobs"),
    ("TestFirstRed", "sha"), ("ToolchainObserved", "digest"), ("ToolchainObserved", "path"),
    ("ToolchainObserved", "tool"), ("ToolchainObserved", "version"), ("User", "login"),
    ("BundleObserved", "digest"), ("WsIdentity", "entry"), ("WorkerExited", "result_subtype"), ("WorkerTurn", "tree_hash"),
    ("WsLockCleared", "path"), ("WsLockCleared", "ws"), ("WsObserved", "identity"), ("WsObserved", "ws"),
    # §7.1a: controller-selected allocation paths, ids, object digests and
    # provenance from install/model pins (secret checked before recording).
    ("ManagedAllocated", "invocation"), ("ManagedAllocated", "path"),
    ("ManagedAllocated", "base_oid"), ("ManagedAllocated", "task_ref"),
    ("ManagedAllocated", "expected_integration"), ("ManagedAllocated", "manifest_digest"),
    ("ManagedStarted", "invocation"), ("ManagedStarted", "provider"),
    ("ManagedStarted", "model_requested"), ("ManagedStarted", "provider_path"),
    ("ManagedStarted", "provider_version"), ("ManagedStarted", "provider_digest"),
    ("ManagedStarted", "argv_digest"), ("ManagedStarted", "boot_epoch"),
    ("ManagedStopped", "invocation"), ("ManagedCollected", "invocation"),
    ("ManagedCollected", "candidate"), ("ManagedCollected", "handoff_digest"),
    ("ManagedApplied", "invocation"), ("ManagedApplied", "candidate"),
    ("WsReleased", "ws"),
    # §32.x feat/1b-multi 2: the carried registration file (adapter constant) and its digest.
    ("WsHostRegistration", "file"), ("WsHostRegistration", "digest"),
    # proposal work-type-router §3.4: routing-table ids (`<id>@<v>`, checked against the kit table at
    # `start`) and the UUIDv7 of an aborted run of the same repository.
    ("RouteRecorded", "choice"), ("RouteRecorded", "considered"), ("RouteRecorded", "supersedes"),
    # §21 #74 command receipts (`continue --command`): the request's UUIDv7 `command_id` and its `ActionRef`,
    # which must equal the controller's current reference (run, tail hash, `i<N>` invocation, digest), plus the
    # controller's sha256 of the request and the derived closed principal (human|harness|ci).
    ("ActionRef", "run"), ("ActionRef", "head"), ("ActionRef", "invocation"), ("ActionRef", "input_digest"),
    ("CommandApplied", "command_id"), ("CommandApplied", "payload_digest"), ("CommandApplied", "principal"),
    ("EvidenceReview", "angles"), ("EvidenceReview", "review_limit_reason"),
    ("RenderEmitted", "rule_config_sha256"),
    ("SkippedSkill", "name"), ("SkippedSkill", "reason"),
}


def _string_fields(source: str) -> set[tuple[str, str]]:
    out = set()
    for struct, body in re.findall(r"pub struct (\w+) \{\n(.*?)\n\}", source, re.S):
        for name, ty in re.findall(r"pub (\w+): ([^,\n]+),", body):
            if re.search(r"\bString\b", ty):
                out.add((struct, name))
    return out


def test_every_free_string_field_of_the_schema_is_checked(run_af):
    """원장 해당 없음 — 설계 §5·§13(d) v2.10.8: 스키마의 String 필드는 전부 자유 문자열(공통 검사 대상)이나 통제 값으로 분류되고, 자유 문자열 목록은 실행 kit의 `secret_shaped()` 검사 대상과 같다 — 새 필드는 분류 전까지 RED.

    The writer refusal itself is the af-core guard
    `test_ledger_writer_refuses_secret_shaped_free_strings_in_every_enumerated_field`.
    """
    source = (REPO_ROOT / "crates" / "af-core" / "src" / "record.rs").read_text("utf-8")
    fields = _string_fields(source)
    assert FREE <= fields
    assert ("LeaderFfSkipped", "reason") not in fields, "leader_ff.skipped.reason must be a closed enum"
    constants = json.loads(run_af("boundary", "--dump-constants").stdout)
    assert {tuple(x) for x in constants["free_string_fields"]} == FREE
    assert fields == FREE | CONTROLLED, (
        f"classify new schema string fields as free text or controlled: {sorted(fields ^ (FREE | CONTROLLED))}")


def test_route_recorded_strings_are_classified_and_its_reason_is_secret_checked(run_af):
    """원장 해당 없음 — 제안 work-type-router §3.4·설계 §5·§13(d): `route.recorded`의 String 필드는 모두 분류된다 — `reason`은
    자유 문자열(실행 kit의 `secret_shaped()` 검사 대상), `choice`·`considered`·`supersedes`는 통제 값(표 id·aborted run의
    UUIDv7, `start`가 모양을 검사). 기존 미분류 필드(`ActionRef`·`CommandApplied`)와 무관하게 이 레코드만 본다."""
    constants = json.loads(run_af("boundary", "--dump-constants").stdout)
    assert ("RouteRecorded", "reason") in {tuple(x) for x in constants["free_string_fields"]}, (
        "the running kit's common secret check does not cover route.recorded.reason")
    source = (REPO_ROOT / "crates" / "af-core" / "src" / "record.rs").read_text("utf-8")
    fields = {f for f in _string_fields(source) if f[0] == "RouteRecorded"}
    assert fields == {("RouteRecorded", n) for n in ("choice", "considered", "reason", "supersedes")}, fields
    assert fields <= FREE | CONTROLLED and not (fields & FREE & CONTROLLED)
    assert fields & FREE == {("RouteRecorded", "reason")}


def test_observed_gate_result_classifies_only_the_gate_as_free_text(run_af):
    field = ("ObservedGateResult", "gate")
    source = (REPO_ROOT / "crates" / "af-core" / "src" / "record.rs").read_text("utf-8")
    assert {f for f in _string_fields(source) if f[0] == field[0]} == {field}
    assert field in FREE and field not in CONTROLLED
    constants = json.loads(run_af("boundary", "--dump-constants").stdout)
    assert {tuple(f) for f in constants["free_string_fields"] if f[0] == field[0]} == {field}


# --- cd recognition and semantics (H1·H2·H3) -----------------------------------------


def test_cd_is_recognised_through_quotes_and_builtins(rp: bh.Repo):
    """원장 #65 — 유지(cd는 예약어가 아니라 명령: `"cd"`·`\\cd`·`builtin cd`·`command cd`도 cwd를 바꾼다 — 그 뒤 상대 경로 쓰기·파괴 명령은 바뀐 cwd로 판정, 설계 §32.9 H1)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    leader = rp.leader
    for cd in ('"cd"', "\\cd", "builtin cd", "command cd"):
        bh.blocked(rp, bh.pre_bash(f"{cd} {leader} && echo pwned > README.md", a.path))
        bh.blocked(rp, bh.pre_bash(f"{cd} {leader} && rm -rf src", a.path), "destructive_command_reach")

        def branch(command, cwd=a.path):
            return bh.hook(rp, "guard-protected-branch", bh.pre_bash(command, cwd), cwd=cwd)

        assert branch(f"{cd} {leader} && git commit -m x").returncode == 2, cd
    # a normal relative cd inside the ws stays allowed
    (a.path / "sub").mkdir()
    assert bh.allowed(rp, bh.pre_bash('"cd" sub && make', a.path))


def test_cd_cdpath_relative_targets_are_undecidable(rp: bh.Repo):
    """원장 해당 없음 — 설계 §32.9 H2a: 같은 명령이 CDPATH를 설정·export하면 상대 경로 cd의 실제 자리가 판정 불가 → 거부."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    for command in ("export CDPATH=../..; cd leader; echo x > README.md",
                    "CDPATH=.. cd leader && rm -rf src",
                    "export CDPATH=..; cd leader; git reset --hard"):
        bh.blocked(rp, bh.pre_bash(command, a.path))
    # absolute / dotted targets are not CDPATH-relative, and stay judged exactly
    assert bh.allowed(rp, bh.pre_bash("export CDPATH=..; cd ./sub; make", a.path))


def test_cd_uses_the_logical_path(rp: bh.Repo):
    """원장 해당 없음 — 설계 §32.9 H2b: `cd`는 bash 기본 `-L`로 `..`를 symlink 확장 전에 어휘 처리한다 (`cd D/../../leader`는 leader로 간다)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    (a.path / "D").symlink_to(a.path / "x" / "y" / "z")
    bh.blocked(rp, bh.pre_bash("cd D/../../.. ; echo x > README.md", a.path))
    idle = _idle(rp)
    rel = os.path.relpath(rp.leader, idle)
    bh.blocked(rp, bh.pre_bash(f"cd {rel} && rm -rf README.md", idle, "sess-U"), "destructive_command_reach")


def test_shell_options_before_c_still_expand_the_script(rp: bh.Repo):
    """원장 #203 — 유지(`bash -o X -c`·`-O X -c` 등 값을 받는 옵션이 `-c` 앞에 와도 스크립트 본문을 펼쳐 판정, 설계 §32.9 H3)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    for command in ("bash -o pipefail -c 'rm -rf ../../leader/README.md'",
                    "bash -O extglob -c 'echo x > ../../leader/README.md'",
                    "sh -o errexit -c 'cd ../../leader && rm -rf src'"):
        bh.blocked(rp, bh.pre_bash(command, a.path))
    branch = bh.hook(rp, "guard-protected-branch",
                     bh.pre_bash(f"bash -o pipefail -c 'cd {rp.leader} && git commit -m x'", a.path), cwd=a.path)
    assert branch.returncode == 2
    assert bh.allowed(rp, bh.pre_bash("bash -o pipefail -c 'pytest -q'", a.path))


# --- NUL and brace obfuscation (H4·H5) and extglob (M4) ------------------------------


def test_nul_in_ansi_c_quote_is_undecidable(rp: bh.Repo):
    """원장 해당 없음 — 설계 §32.9 H4: `$'…\\0…'`의 NUL은 bash가 낱말을 자르므로 재현하지 않고 판정 불가 = 거부."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    leader = str(rp.leader)
    for esc in ("\\0", "\\x00", "\\u0000", "\\c@"):
        bh.blocked(rp, bh.pre_bash(f"rm -rf $'{leader}{esc}x'/README.md", a.path))
        bh.blocked(rp, bh.pre_bash(f"echo x > $'{leader}{esc}'/README.md", a.path))


def test_quoted_brace_expansion_matches_protected_paths(rp: bh.Repo):
    """원장 #65 — 유지(인용이 섞인 brace `{"leader",zz}`도 bash가 확장하므로 보호 경로로 판정, 설계 §32.9 H5)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    t = rp.tmp
    for command in (f'rm -rf {t}/{{"leader",zz}}/README.md', f"cp x {t}/{{'leader',zz}}/f",
                    f'rm -rf {t}/{{leader,"zz"}}'):
        bh.blocked(rp, bh.pre_bash(command, a.path))


def test_extglob_makes_risky_commands_undecidable(rp: bh.Repo):
    """원장 해당 없음 — 설계 §32.9 M4: `shopt -s extglob`이 있으면 `@(…)` 패턴을 재현하지 않고 위험 명령은 판정 불가 = 거부."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    t = rp.tmp
    bh.blocked(rp, bh.pre_bash(f"shopt -s extglob\nrm -rf {t}/@(leader)/README.md", a.path))
    bh.blocked(rp, bh.pre_bash(f"shopt -s extglob\necho x > {t}/@(leader)/f", a.path))
    # extglob without a risky command is still allowed
    assert bh.allowed(rp, bh.pre_bash("shopt -s extglob\nls @(a|b)", a.path))


# --- internal commands behind wrappers (M1) ------------------------------------------


def test_internal_commands_of_wrappers_are_judged(rp: bh.Repo):
    """원장 #65 — 유지(xargs·find -exec·su -c·script -c·flock·env -S·exec -a·busybox·git -c alias 안의 내부 명령을 펼쳐 판정하고, stdin에서 대상이 오는 xargs 파괴 명령은 판정 불가 = 거부, 설계 §32.9 M1)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    idle = _idle(rp)
    L = rp.leader
    rel = os.path.relpath(L, idle)
    for command, cwd, session in (
        (f"echo {rel}/README.md | xargs rm -f", idle, "sess-U"),
        (f"printf '%s\\0' {rel} | xargs -0 rm -rf", idle, "sess-U"),
        ("echo x | xargs rm -rf", a.path, bh.SESSION),
        (f"find {rel} -name README.md -exec env rm {{}} +", idle, "sess-U"),
        (f"find {rel} -name x -exec sh -c 'rm \"$1\"' _ {{}} +", idle, "sess-U"),
        (f"su -c 'rm -rf {L}/README.md' root", a.path, bh.SESSION),
        (f"script -qc 'rm -rf {L}/README.md' /dev/null", a.path, bh.SESSION),
        (f"flock /tmp/l rm -rf {L}/README.md", a.path, bh.SESSION),
        (f"flock -x /tmp/l -c 'rm -rf {L}/README.md'", a.path, bh.SESSION),
        (f"env -S 'rm -rf {L}/README.md'", a.path, bh.SESSION),
        (f"exec -a x rm -rf {L}/README.md", a.path, bh.SESSION),
        (f"busybox rm -rf {L}/README.md", a.path, bh.SESSION),
        (f"git -c alias.z='!rm -rf {L}/README.md' z", a.path, bh.SESSION),
    ):
        bh.blocked(rp, bh.pre_bash(command, cwd, session), None)
    # the same wrappers around a harmless command stay allowed
    assert bh.allowed(rp, bh.pre_bash("find . -name '*.py' | xargs grep -l x", a.path))
    assert bh.allowed(rp, bh.pre_bash("flock /tmp/l make", a.path))
    assert bh.allowed(rp, bh.pre_bash("busybox ls -la", a.path))


# --- hook input cap (M3) -------------------------------------------------------------


def test_a_huge_foreign_ledger_does_not_change_this_runs_judgement(rp: bh.Repo):
    """원장 해당 없음 — 설계 §4.3 INV-8·§32.9 M3: 다른 run의 거대한 ledger는 상한 안에서만 읽혀 그 run의 손상으로 처리되고, 이 run의 판정은 바뀌지 않는다(느려지거나 fail-open 되지 않음)."""
    import time

    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    zz = rp.common / "agent-flow" / "runs" / "zz"
    zz.mkdir(parents=True)
    with (zz / "ledger.jsonl").open("wb") as handle:
        handle.truncate(2 * 1024 * 1024 * 1024)  # 2 GiB sparse
    start = time.monotonic()
    bh.blocked(rp, bh.pre_write(rp.leader / "README.md", a.path), "protected_path_literal")
    assert time.monotonic() - start < 10
    assert bh.allowed(rp, bh.pre_write(a.path / "ok.py", a.path))


# --- M2 render read exception ---------------------------------------------------------


def test_bound_session_may_read_render_but_not_the_rest_of_its_runtime(rp: bh.Repo):
    """원장 해당 없음 — 설계 §32.9 M2: bound 세션의 controller 상태 읽기 예외는 `render/`뿐 — ledger·lock·binding은 읽기·쓰기 모두 보호 경로 리터럴."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    render = rp.common / "agent-flow" / "runs" / a.run / "render"
    render.mkdir(parents=True)
    (render / "i3-1.md").write_text("render\n")
    assert bh.allowed(rp, bh.pre_bash(f"cat {render}/i3-1.md", a.path))
    ledger = rp.common / "agent-flow" / "runs" / a.run / "ledger.jsonl"
    bh.blocked(rp, bh.pre_bash(f"cat {ledger}", a.path), "protected_path_literal")


# --- item 7: attached secret forms ---------------------------------------------------


def test_attached_curl_and_docker_passwords_are_redacted(rp: bh.Repo):
    """원장 해당 없음 — product-gaps G-P7·설계 §32.9 item7: `curl -uuser:pass`(붙인 형태)와 `docker login -p`가 redaction되고, `ssh -p2222`는 유지된다."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    commands = ["curl -uadmin:hunter2 https://x", "docker login -phunter2 registry.example.com",
                "docker login -p hunter2 -u admin reg", "docker login --password=hunter2 reg"]
    for command in [*commands, "ssh -p2222 host", "docker run -p 8080:80 img"]:
        assert bh.hook(rp, "spool-command-run", bh.post_bash(command, a.path), cwd=a.path).returncode == 0
    records = bh.spool_records(a.path)
    raw = bh.spool_path(a.path).read_bytes()
    assert b"hunter2" not in raw
    assert [r["argv_redacted"] for r in records] == [True] * len(commands) + [False, False]
    assert records[-2]["argv"] == ["ssh", "-p2222", "host"]
    assert records[-1]["argv"] == ["docker", "run", "-p", "8080:80", "img"]
