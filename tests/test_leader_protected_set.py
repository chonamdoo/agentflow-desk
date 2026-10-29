"""INV-3 property guard: no v2 process writes the leader protected set (design §4.3 INV-3, §7.2).

The protected set is computed from disk exactly as §7.2 enumerates it — the
leader working tree minus the `.agent-flow/` runtime record paths, the
installation `<common>/agent-flow/kit/`, `<common>/{HEAD, index, config,
hooks/, info/ (minus info/exclude), logs/HEAD, logs/refs/**, refs/**}` minus
the run refs (`refs/heads/int-<run>`, `refs/heads/af/<run>/**` and their
logs) — plus the two observation axes the controller must not write either:
`packed-refs` (entries other than run refs) and `objects/info/**`.

A user action (a `git pack-refs`, a commit in the leader) re-takes the
baseline; every v2 invocation in between — controller verbs, hooks, the
verify checkout and the Landlock reviewers it launches, the worker's own
commit in its int ws — must leave the set byte-identical.
"""

from __future__ import annotations

import os
import random
import re
import stat
from pathlib import Path

import boundary_helpers as bh
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

RUN_ID = r"[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[0-9a-f]{4}-[0-9a-f]{12}"
RUN_REF = re.compile(rf"refs/heads/(?:int-{RUN_ID}|af/{RUN_ID}/.+)")
# `.agent-flow/` runtime record paths (§7.2 (a) exclusion: claims·meta, spool,
# skills-read.jsonl, tripwire stamp cache, bindings/).
RUNTIME_RECORDS = (".agent-flow/runs", ".agent-flow/bindings", ".agent-flow/cache",
                   ".agent-flow/skills-read.jsonl", ".agent-flow/spool", ".agent-flow-scratch")
COMMON_FILES = ("HEAD", "index", "config", "shallow", "logs/HEAD")
COMMON_TREES = ("hooks", "info", "refs", "logs/refs", "objects/info", "agent-flow/kit")


def _entry(path: Path):
    st = path.lstat()
    if stat.S_ISLNK(st.st_mode):
        return ("link", os.readlink(path))
    if stat.S_ISREG(st.st_mode):
        return ("file", stat.S_IMODE(st.st_mode), path.read_bytes())
    if stat.S_ISDIR(st.st_mode):
        return ("dir", stat.S_IMODE(st.st_mode))
    return ("other", st.st_mode)


def _run_ref(rel: str) -> bool:
    """A run ref (or its reflog) under `<common>/refs/` or `<common>/logs/refs/`."""
    for prefix in ("refs/", "logs/refs/"):
        if rel.startswith(prefix) and RUN_REF.fullmatch("refs/" + rel[len(prefix):]):
            return True
    return False


def protected_set(rp: bh.Repo) -> dict[str, tuple]:
    """The §7.2 protected set (+ the two observation axes), path → entry."""
    out: dict[str, tuple] = {}
    for path in sorted(rp.leader.rglob("*")):
        rel = path.relative_to(rp.leader).as_posix()
        if rel == ".git" or rel.startswith(".git/"):
            continue
        if any(rel == r or rel.startswith(r + "/") for r in RUNTIME_RECORDS):
            continue
        out[f"tree:{rel}"] = _entry(path)
    common = rp.common
    for rel in COMMON_FILES:
        if (common / rel).exists() or (common / rel).is_symlink():
            out[f"git:{rel}"] = _entry(common / rel)
    for top in COMMON_TREES:
        base = common / top
        if not base.exists():
            continue
        out[f"git:{top}"] = _entry(base)
        for path in sorted(base.rglob("*")):
            rel = path.relative_to(common).as_posix()
            if rel == "info/exclude" or _run_ref(rel):
                continue
            if path.is_dir() and not path.is_symlink() and rel.startswith(("refs/", "logs/refs/")):
                continue  # ref directories come and go with the run refs inside them
            out[f"git:{rel}"] = _entry(path)
    packed = common / "packed-refs"
    if packed.exists():
        lines = packed.read_text("utf-8").splitlines()
        kept = []
        for line in lines:
            if line.startswith("^"):
                if kept and kept[-1][1]:
                    continue  # the peeled line of a run ref
                kept.append((line, False))
                continue
            name = line.split(" ", 1)[1] if " " in line and not line.startswith("#") else ""
            run = bool(RUN_REF.fullmatch(name))
            kept.append((line, run))
        out["git:packed-refs (non-run entries)"] = tuple(line for line, run in kept if not run)
    return out


def _diff(before: dict, after: dict) -> list[str]:
    keys = sorted(set(before) | set(after))
    return [k for k in keys if before.get(k) != after.get(k)]


class Leader:
    """Tracks the protected set across a sequence of v2 invocations."""

    def __init__(self, rp: bh.Repo):
        self.rp = rp
        self.baseline = protected_set(rp)
        self.checked = 0

    def user(self, action) -> None:
        """A user action: allowed to change the leader; the baseline is re-taken."""
        action()
        self.baseline = protected_set(self.rp)

    def v2(self, label: str, action):
        result = action()
        changed = _diff(self.baseline, protected_set(self.rp))
        assert changed == [], f"{label} wrote the leader protected set: {changed}"
        self.checked += 1
        return result


def _pool(rp: bh.Repo, run: str, ws: Path) -> dict:
    """v2 invocations that may run at any point of the run (each must actually run: rc 0 or 2)."""
    def ok(result):
        assert result.returncode in (0, 2), (result.args, result.stdout, result.stderr)
        return result

    return {
        "status@leader": lambda: ok(sh.af(rp, "status")),
        "status@ws": lambda: ok(sh.af(rp, "status", "--worktree", f"int-{run}", cwd=ws)),
        "replay": lambda: ok(sh.af(rp, "replay", "--run", run)),
        "render without token": lambda: ok(sh.af(rp, "render", "--task", "t1", "--run", run, cwd=ws)),
        "guard read": lambda: ok(bh.guard(rp, bh.pre_bash("cat README.md", ws), cwd=ws)),
        "guard write in ws": lambda: ok(bh.guard(rp, bh.pre_write(ws / "notes.txt", ws), cwd=ws)),
        "guard write to leader": lambda: ok(bh.guard(rp, bh.pre_write(rp.leader / "README.md", ws), cwd=ws)),
        "guard redirect to leader": lambda: ok(bh.guard(
            rp, bh.pre_bash(f"echo x > {rp.leader}/README.md", ws), cwd=ws)),
        "tripwire": lambda: ok(bh.tripwire(rp, "ls", ws)),
        "spool": lambda: ok(bh.hook(rp, "spool-command-run", bh.post_bash("python3 gate.py", ws,
                                                                           stdout="ok\n"), cwd=ws)),
        "tripwire@leader": lambda: ok(bh.tripwire(rp, "ls", rp.leader)),
    }


def test_v2_processes_never_write_leader_protected_set(af_bin: Path, tmp_path: Path):
    """원장 #89 — 유지(INV-3′: v2 무쓰기 + 3축 귀속 — 정상 동작이 leader를 바꾸지 않는다) — 설계 §4.3 INV-3·§7.2 보호 집합(§18 기본 guard, N=16): run 두 개(M=2)가 수명 동안 부르는 모든 v2 프로세스 — `start`·`continue`·`plan submit`·`status`·`replay`·`render`·`abort`, PreToolUse guard·tripwire·spool·bind hook, verify 임시 checkout, Landlock fixture reviewer 2개, int ws의 worker commit — 와 그 사이에 seed 고정으로 끼운 v2 호출 16개가 §7.2 보호 집합(+ 관측 축 `packed-refs`의 run ref 외 항목·`objects/info/`)을 바이트 단위로 바꾸지 않는다; 사용자의 `git pack-refs`·leader commit은 기준선을 다시 잡는다.

    Run A goes start → spec → plan → work → verify → review (two Landlock
    fixture reviewers) → done; run B is started next to it and aborted after
    the user packed its run ref into `packed-refs`.
    """
    paths = rh.write_fixture(tmp_path)
    rp = sh.setup(af_bin, tmp_path, files={"gate.py": rh.PASS_GATE}, install_args=rh.install_args(paths))
    leader = Leader(rp)
    leader.user(lambda: (sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml",
                                  rh.profile_yaml()),
                         rp.git("tag", "user-tag"), rp.git("branch", "user-branch"),
                         rp.git("pack-refs", "--all"),
                         # An editor save that changes no byte: the index stat
                         # data is now stale, so any git that may refresh the
                         # index (optional locks) would rewrite `<common>/index`.
                         os.utime(rp.leader / "README.md", (2_000_000_000, 2_000_000_000))))
    spec = sh.write(tmp_path / "spec.md", rh.SPEC)
    body, started = leader.v2("start A", lambda: sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(spec)))
    run, ws = body["run"], sh.ws_of(body)
    pool = _pool(rp, run, ws)
    env = rh.config(tmp_path, {})

    def advancing(label, action, *, rc=0):
        def checked():
            result = action()
            assert result.returncode == rc, (label, result.stdout, result.stderr)
            return result
        return label, checked

    steps = [
        advancing("bind A", lambda: sh.bind_output(rp, started, "af start --composition core-stage1", rp.leader)),
        ("worker commits the spec", lambda: sh.commit_spec(rp, ws)),
        advancing("continue: spec → plan", lambda: sh.cont(rp, run)),
        advancing("plan submit", lambda: sh.submit_plan(rp, run, cwd=ws)),
        advancing("continue: plan → work", lambda: sh.cont(rp, run)),
        ("worker commits the change", lambda: vh.work(rp, body, {"flag.txt": "x\n"})),
        advancing("continue: verify + review → done", lambda: vh.cont(rp, body, extra_env=env)),
    ]
    rng = random.Random(20261029)
    names = sorted(pool)
    inserts: dict[int, list[str]] = {}
    for _ in range(16):
        inserts.setdefault(rng.randrange(len(steps) + 1), []).append(rng.choice(names))

    second: dict = {}

    def start_b():
        b, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(spec))
        second.update(b)

    for i, (label, action) in enumerate(steps):
        for name in inserts.get(i, []):
            leader.v2(name, pool[name])
        if i == 2:
            leader.v2("start B", start_b)
        leader.v2(label, action)
    for name in inserts.get(len(steps), []):
        leader.v2(name, pool[name])

    assert [r["type"] for r in sh.records(rp, run)][-1] == "run.done"
    assert len(rh.reviews(rp, body)) == 2
    assert second and second["run"] != run
    # The user packs every ref (run B's `int-<run>` included); `abort` ends B
    # and keeps its workspace (§6) — `packed-refs` is left alone.
    leader.user(lambda: rp.git("pack-refs", "--all"))
    assert f"refs/heads/int-{second['run']}" in (rp.common / "packed-refs").read_text("utf-8")
    aborted = leader.v2("abort B", lambda: sh.af(rp, "abort", "--run", second["run"]))
    assert aborted.returncode == 0, aborted.stdout + aborted.stderr
    for name in names:
        leader.v2(f"{name} after the end", pool[name])
    assert leader.checked == 1 + len(steps) + 16 + 1 + 1 + len(names)
