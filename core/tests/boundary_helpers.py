"""Fixtures for the boundary-hook guards (design §6 `hook <name>`, §7.1–§7.2, §8.2; multi r1 §2–§3).

There is no `start` before PR 9, so a run is built the way `start` leaves
it (design §5·§7.1):

* the integration ws: a linked worktree registered with git
  (`git worktree add -b int-<run> <path>`),
* the ledger in the runtime root `<common>/agent-flow/runs/<run>/` with
  `ws.allocated{ws: int-<run>, kind: integration, path}` and
  `attempt.reserved` (binding = the projection of the latest attempt),
* the claim `<leader>/.agent-flow/runs/<run>/active`.

A host session binds the way Claude Code does: the PostToolUse payload of a
successful lifecycle command whose output carries `status_json:` /
`next_command:` lines (design §5 binding, R12 rule 8). Every hook is run as
the installed binary `<common>/agent-flow/kit/bin/af hook <name>` with the
payload on stdin, exactly as the registered command runs it.

Nothing here imports or calls the implementation.
"""

from __future__ import annotations

import json
import subprocess
from dataclasses import dataclass, field
from pathlib import Path

import install_helpers as ih
import ledger_fixture as lf

HOST_FLAG_HOOKS = {"bind-host-worktree", "spool-command-run", "session-render", "session-compacting",
                   "comment-checker", "stop-gate", "prompt-context"}
SESSION = "sess-A"


@dataclass
class Run:
    run: str
    ws: str
    path: Path
    records: list = field(default_factory=list)


@dataclass
class Repo:
    tmp: Path
    home: Path
    leader: Path
    af_bin: Path

    @property
    def common(self) -> Path:
        return self.leader / ".git"

    @property
    def binary(self) -> Path:
        return ih.installed_binary(self.leader)

    def git(self, *args: str, cwd: Path | None = None) -> str:
        return lf.git(cwd or self.leader, *args)

    def commit(self, cwd: Path, name: str, text: str, message: str = "c") -> str:
        (cwd / name).write_text(text, encoding="utf-8")
        self.git("add", name, cwd=cwd)
        self.git("-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", message, cwd=cwd)
        return self.git("rev-parse", "HEAD", cwd=cwd)


def setup_repo(af_bin: Path, tmp_path: Path) -> Repo:
    home = tmp_path / "home"
    home.mkdir()
    leader = lf.make_repo(tmp_path / "leader")
    repo = Repo(tmp=tmp_path, home=home, leader=leader, af_bin=af_bin)
    repo.commit(leader, "README.md", "base\n", "readme")
    ih.ok_install(af_bin, leader, home)
    return repo


def ws_allocated(ws: str, path: Path, base: str) -> dict:
    return lf.rec("ws.allocated", {"ws": ws, "kind": "integration", "path": str(path),
                                   "branch": f"refs/heads/{ws}", "base_oid": base,
                                   "host_registrations": None})


def run_records(run: Run, base: str, *, extra: list | None = None) -> list[dict]:
    return [
        lf.run_created(integration_base_oid=base),
        lf.policy_pinned(),
        lf.bundle_pinned(),
        ws_allocated(run.ws, run.path, base),
        *lf.to_work(),
        lf.attempt_reserved("t1", 1, nonce="nonce-1"),
        lf.worker_started("t1", 1),
        *(extra or []),
    ]


def make_run(repo: Repo, n: int, *, extra: list | None = None, claim: bool = True,
             where: Path | None = None) -> Run:
    """An active run with its int ws (a registered linked worktree) and claim."""
    run_id = lf.run_id(n)
    ws = f"int-{run_id}"
    path = (where or repo.tmp / "ws") / ws
    path.parent.mkdir(parents=True, exist_ok=True)
    repo.git("worktree", "add", "-q", "-b", ws, str(path))
    base = repo.git("rev-parse", "HEAD")
    run = Run(run=run_id, ws=ws, path=path)
    run.records = run_records(run, base, extra=extra)
    lf.write_run(repo.common, run_id, run.records)
    bundle = lf.run_dir(repo.common, run_id) / "bundle"  # the pin copy `start` keeps (§5 v2.10.10)
    bundle.mkdir(mode=0o700, exist_ok=True)
    (bundle / "composition.yaml").write_bytes(lf.FIXTURE_COMPOSITION)
    if claim:
        claim_dir = repo.leader / ".agent-flow" / "runs" / run_id
        claim_dir.mkdir(parents=True, exist_ok=True)
        gitdir_raw = (path / ".git").read_text(encoding="utf-8").strip().removeprefix("gitdir: ")
        gitdir = Path(gitdir_raw)
        if not gitdir.is_absolute():
            gitdir = (path / gitdir).resolve()
        st = gitdir.stat()
        claim_body = {
            "schema": 1,
            "run": run_id,
            "ws": ws,
            "checkout_identity": {
                "path": str(path),
                "entry": gitdir.name,
                "dev": st.st_dev,
                "ino": st.st_ino,
            },
            "ws_allocated_seq": 4,
        }
        (claim_dir / "active").write_text(json.dumps(claim_body) + "\n", encoding="utf-8")
    return run


def append(repo: Repo, run: Run, *records: dict) -> None:
    """Rewrite the ledger with more records (a fixture stands in for `continue`)."""
    run.records = [*run.records, *records]
    lf.write_run(repo.common, run.run, run.records)


def ledger_bytes(repo: Repo, run: Run) -> bytes:
    return (lf.run_dir(repo.common, run.run) / "ledger.jsonl").read_bytes()


# --- payloads (Claude Code shapes) -------------------------------------------------


def pre_bash(command: str, cwd: Path | None, session: str = SESSION, **extra) -> dict:
    payload = {"hook_event_name": "PreToolUse", "tool_name": "Bash", "session_id": session,
               "tool_use_id": "toolu_1", "tool_input": {"command": command}}
    if cwd is not None:
        payload["cwd"] = str(cwd)
    payload.update(extra)
    return payload


def pre_write(path: Path | str, cwd: Path | None, session: str = SESSION, tool: str = "Write") -> dict:
    payload = {"hook_event_name": "PreToolUse", "tool_name": tool, "session_id": session,
               "tool_use_id": "toolu_2", "tool_input": {"file_path": str(path), "content": "x\n"}}
    if cwd is not None:
        payload["cwd"] = str(cwd)
    return payload


def post_bash(command: str, cwd: Path, session: str = SESSION, *, stdout: str = "", success: bool = True,
              agent_id: str | None = None, tool_use_id: str | None = "toolu_3") -> dict:
    payload = {"session_id": session, "cwd": str(cwd), "tool_name": "Bash",
               "tool_input": {"command": command}}
    if tool_use_id is not None:
        payload["tool_use_id"] = tool_use_id
    if agent_id is not None:
        payload["agent_id"] = agent_id
    if success:
        payload["hook_event_name"] = "PostToolUse"
        payload["tool_response"] = {"stdout": stdout, "stderr": "", "interrupted": False, "isImage": False}
    else:
        payload["hook_event_name"] = "PostToolUseFailure"
        payload["error"] = "Exit code 1\n" + stdout
    return payload


def lifecycle_stdout(run: Run, *, takeover: str | None = None) -> str:
    next_command = f"af continue --worktree {run.ws}"
    body = {"status": "awaiting_host", "run": run.run, "task": "t1", "current_phase": "executing",
            "reason": None, "detail": None, "required_artifact": None, "report": None,
            "next_command": next_command, "approval_command": None}
    out = f"status_json: {json.dumps(body)}\nnext_command: {next_command}\n"
    if takeover is not None:
        out += f"binding_takeover: {takeover}\n"
    return out


def hook(repo: Repo, name: str, payload, *, cwd: Path | None = None, binary: Path | None = None,
         raw: bytes | None = None, timeout: int = 60) -> subprocess.CompletedProcess[str]:
    args = [str(binary or repo.binary), "hook", name]
    if name in HOST_FLAG_HOOKS:
        args += ["--host", "claude"]
    data = raw if raw is not None else json.dumps(payload).encode("utf-8")
    result = subprocess.run(args, cwd=cwd or repo.leader, env=ih.env(repo.home), input=data,
                            capture_output=True, timeout=timeout, check=False)
    return subprocess.CompletedProcess(result.args, result.returncode,
                                       result.stdout.decode("utf-8", "replace"),
                                       result.stderr.decode("utf-8", "replace"))


def bind(repo: Repo, run: Run, session: str = SESSION, *, cwd: Path | None = None,
         command: str | None = None, takeover: str | None = None,
         agent_id: str | None = None) -> subprocess.CompletedProcess[str]:
    command = command or f"af continue --worktree {run.ws}"
    payload = post_bash(command, cwd or run.path, session, stdout=lifecycle_stdout(run, takeover=takeover),
                        agent_id=agent_id)
    return hook(repo, "bind-host-worktree", payload, cwd=cwd or run.path)


def ok_bind(repo: Repo, run: Run, session: str = SESSION, **kw) -> None:
    result = bind(repo, run, session, **kw)
    assert result.returncode == 0, result.stderr
    assert result.stdout == ""


def bindings(repo: Repo) -> list[dict]:
    """Every well-formed binding record in the controller runtime logs (any run).

    A damaged line is skipped, the same way the implementation skips it; the
    binding is a projection of the valid records, not of the file verbatim.
    """
    runs_dir = repo.common / "agent-flow" / "runs"
    out: list[dict] = []
    if runs_dir.exists():
        for log in sorted(runs_dir.glob("*/bindings.jsonl")):
            for line in log.read_text("utf-8").splitlines():
                if not line.strip():
                    continue
                try:
                    out.append(json.loads(line))
                except json.JSONDecodeError:
                    continue
    return out


def live_bindings(repo: Repo) -> list[dict]:
    """The live owner binding of each bound run (per `af status`)."""
    allb = bindings(repo)
    live: list[dict] = []
    for r in status(repo)["runs"]:
        s = r.get("bound_session")
        if not s:
            continue
        recs = [b for b in allb if b["run"] == r["run"] and b["session_id"] == s]
        if recs:
            live.append(max(recs, key=lambda b: b["seq"]))
    return live


def guard(repo: Repo, payload: dict, **kw) -> subprocess.CompletedProcess[str]:
    return hook(repo, "guard-host-worktree", payload, **kw)


def allowed(repo: Repo, payload: dict) -> bool:
    result = guard(repo, payload)
    assert result.returncode in (0, 2), result
    assert result.stdout == ""
    return result.returncode == 0


def blocked(repo: Repo, payload: dict, rule: str | None = None) -> str:
    result = guard(repo, payload)
    assert result.returncode == 2, (payload, result.stderr)
    assert result.stdout == ""
    if rule is not None:
        assert f"[{rule}]" in result.stderr, result.stderr
    return result.stderr


def tripwire(repo: Repo, command: str, cwd: Path, session: str = SESSION, **kw) -> subprocess.CompletedProcess[str]:
    return hook(repo, "worktree-tripwire", post_bash(command, cwd, session, **kw), cwd=cwd)


def spool_path(ws: Path) -> Path:
    return ws / ".agent-flow-scratch" / "commands.jsonl"


def spool_records(ws: Path) -> list[dict]:
    path = spool_path(ws)
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text("utf-8").splitlines() if line.strip()]


def status(repo: Repo, cwd: Path | None = None) -> dict:
    result = ih.run(repo.af_bin, "status", cwd=cwd or repo.leader, home=repo.home)
    assert result.returncode == 0, result.stderr
    # The first line is the report; v1 `status_json:`/`next_command:` lines may follow (§5).
    return json.loads(result.stdout.splitlines()[0])


def af(repo: Repo, *args: str, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
    return ih.run(repo.binary, *args, cwd=cwd or repo.leader, home=repo.home)


def fast_forward_leader(repo: Repo, name: str = "pulled.txt") -> tuple[str, str]:
    """A clean same-branch fast-forward of the leader — the shape of `git pull`."""
    old = repo.git("rev-parse", "HEAD")
    feeder = repo.tmp / f"feeder-{name}"
    repo.git("worktree", "add", "-q", "-b", f"feeder-{name}", str(feeder), "main")
    repo.commit(feeder, name, "pulled\n", "upstream commit")
    repo.git("merge", "-q", "--ff-only", f"feeder-{name}")
    repo.git("worktree", "remove", "--force", str(feeder))
    repo.git("branch", "-q", "-D", f"feeder-{name}")
    return old, repo.git("rev-parse", "HEAD")


def leader_state(repo: Repo) -> dict:
    """Leader working tree and git metadata, minus the runtime record paths hooks may write."""
    state = ih.tree_state(repo.leader, skip=(".agent-flow/bindings", ".agent-flow/cache", ".git/agent-flow",
                                             ".git/worktrees"))
    return state
