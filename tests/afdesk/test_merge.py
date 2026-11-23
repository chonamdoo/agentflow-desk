from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
import fcntl
import json
import os
from pathlib import Path
import shlex
import shutil
import signal
import subprocess
import sys
import uuid

import pytest

TESTS_ROOT = Path(__file__).resolve().parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

from afdesk import harness, session_driver


PR_URL = "https://github.com/example/repo/pull/42"
MOVED_SHA = "0123456789abcdef0123456789abcdef01234567"
RUN_ID = "0192f3a4-5b6c-7000-8000-000000000001"
OTHER_BRANCH = 'release/"candidate"'
REF_CURSOR = "fixture-ref-cursor-100"
FINAL_REF_CURSOR = "fixture-ref-cursor-101"
PAGINATED_QUEUE_MODES = (
    "multiple_batches", "later_required", "malformed_cursor", "duplicate_cursor",
    "changed_count", "changed_inventory",
)


def _board(repo, run_id: str, af: Path, state: Path, home: Path) -> dict:
    res = harness.run_af_env(
        ["status", "--board", "--run", run_id],
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res.returncode == 0, res.stdout + res.stderr
    return json.loads(res.stdout)


def _assert_pr_state(
    repo,
    run_id: str,
    done_sha: str,
    af: Path,
    state: Path,
    home: Path,
    *,
    merged: bool,
    url: str = PR_URL,
) -> dict:
    board = _board(repo, run_id, af, state, home)
    assert board["prs"] == [
        {
            "run": run_id,
            "sha": done_sha,
            "url": url,
            "number": 42,
            "merged": merged,
        }
    ]
    expected_card_state = "MERGED" if merged else "PR_OPEN"
    assert board["runs"][0]["card_state"] == expected_card_state
    return board


def _cgroup2_mount() -> Path:
    for line in Path("/proc/self/mountinfo").read_text(encoding="utf-8").splitlines():
        left, sep, right = line.partition(" - ")
        if not sep:
            continue
        if right.split()[0] != "cgroup2":
            continue
        fields = left.split()
        if len(fields) >= 5 and fields[3] == "/":
            return Path(fields[4])
    raise AssertionError("cgroup2 root mount not found in /proc/self/mountinfo")


def _find_systemd_run() -> str:
    for cand in (shutil.which("systemd-run"), "/usr/bin/systemd-run", "/bin/systemd-run"):
        if cand and os.access(cand, os.X_OK):
            return cand
    raise AssertionError("systemd-run is required to verify real PM role scope")


def _systemd_user_env() -> dict[str, str]:
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "LC_ALL": "C",
    }
    runtime_dir = os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}"
    if Path(runtime_dir).exists():
        env["XDG_RUNTIME_DIR"] = runtime_dir
    dbus = os.environ.get("DBUS_SESSION_BUS_ADDRESS")
    if dbus:
        env["DBUS_SESSION_BUS_ADDRESS"] = dbus
    return env


def _pm_scope_parent(systemd_run: str) -> Path:
    unit = f"role-pm-probe-{uuid.uuid4().hex[:8]}"
    probe = subprocess.run(
        [
            systemd_run,
            "--user",
            "--scope",
            "--quiet",
            f"--unit={unit}",
            "--",
            "cat",
            "/proc/self/cgroup",
        ],
        capture_output=True,
        text=True,
        env=_systemd_user_env(),
        timeout=15,
        check=False,
    )
    assert probe.returncode == 0, f"systemd-run --user unavailable: {probe.stderr}"
    rel = next(
        (line[3:].rstrip("\r\n") for line in probe.stdout.splitlines() if line.startswith("0::")),
        "",
    )
    assert rel.endswith(f"/{unit}.scope"), f"unexpected cgroup path for PM probe: {probe.stdout!r}"
    return (_cgroup2_mount() / rel.lstrip("/")).parent


def _run_in_pm_leaf(
    systemd_run: str,
    af: Path,
    args: list[str],
    *,
    cwd: Path,
    state_root: Path,
    home: Path,
    path_env: str,
) -> subprocess.CompletedProcess[str]:
    unit = f"role-pm-merge-{uuid.uuid4().hex[:8]}"
    return subprocess.run(
        [
            systemd_run,
            "--user",
            "--scope",
            "--quiet",
            f"--unit={unit}",
            f"--working-directory={cwd}",
            f"--setenv=HOME={home}",
            f"--setenv=AGENT_FLOW_STATE_ROOT={state_root}",
            f"--setenv=PATH={path_env}",
            "--setenv=LC_ALL=C",
            "--setenv=AF_HUMAN_SURFACE=1",
            "--",
            str(af),
            *args,
        ],
        capture_output=True,
        text=True,
        env=_systemd_user_env(),
        umask=0o022,
        timeout=30,
        check=False,
    )


def _setup_repo_and_run(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo_dir = tmp_path / "repo"
    fixtures = harness.write_fixture_reviewers(tmp_path / "fixture-bin", {})
    files = {
        "gate.py": harness.PASS_GATE_SCRIPT,
        ".agent-flow/profiles/fixture.yaml": harness.FIXTURE_PROFILE_YAML,
    }
    install_args = (
        "--ci",
        "--toolchain",
        f"claude={fixtures['claude']}",
        "--toolchain",
        f"codex={fixtures['codex']}",
    )
    repo = harness.new_repo(
        repo_dir,
        files=files,
        binary=af,
        state_root=state,
        home=home,
        install_args=install_args,
    )
    spec = tmp_path / "spec.md"
    spec.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    run = harness.start_run(
        repo,
        profile="fixture",
        request_id=str(uuid.uuid4()),
        origin="card:merge-test",
        spec=spec,
        binary=af,
        state_root=state,
        home=home,
    )
    session_driver.drive_session(
        repo.path,
        run_id=run.run_id,
        af_bin=af,
        mode="done",
        state_root=state,
        home=home,
    )
    sum_res = harness.run_af_env(
        ["status", "--run", run.run_id, "--summary"],
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert sum_res.returncode == 0, sum_res.stdout + sum_res.stderr
    done_sha = json.loads(sum_res.stdout)["summary"]["sha"]
    return repo, run, done_sha, af, state, home


def _publish_pr(repo, run, done_sha, af, state, home, tmp_path, *, url=PR_URL):
    bare = tmp_path / "remote.git"
    subprocess.run(
        ["git", "init", "--bare", str(bare)], check=True, capture_output=True
    )
    for args in [("remote", "add", "origin", str(bare)), ("push", "origin", "main")]:
        git = harness.run_git(repo.path, *args)
        assert git.returncode == 0, git.stdout + git.stderr
    gh_bin = tmp_path / "pub-gh-bin"
    gh_bin.mkdir()
    fake_gh = gh_bin / "gh"
    fake_gh.write_text(
        "#!/bin/sh\n"
        'if [ "$1" = "auth" ] && [ "$2" = "status" ]; then exit 0; fi\n'
        f'echo "{url}"\n'
        "exit 0\n",
        encoding="utf-8",
    )
    fake_gh.chmod(0o755)
    env = {"PATH": f"{gh_bin}:{os.environ.get('PATH', '/usr/bin:/bin')}"}
    res = harness.run_af_env(
        ["publish", "--run", run.run_id, "--base", "main"],
        env=env,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res.returncode == 0, res.stdout + res.stderr
    assert json.loads(res.stdout)["url"] == url
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=False, url=url)


def _create_fake_gh(bin_dir: Path, head: str, *, repository: str = "repo") -> Path:
    bin_dir.mkdir(parents=True, exist_ok=True)
    fake_gh = bin_dir / "gh"
    state = bin_dir / "pr.json"
    state.write_text(json.dumps({"state": "OPEN", "headRefOid": head, "calls": []}), encoding="utf-8")
    fake_gh.write_text(
        "#!/bin/sh\n"
        f"exec {shlex.quote(sys.executable)} - {shlex.quote(str(state))} \"$@\" <<'PY'\n"
        f"OTHER_BRANCH = {OTHER_BRANCH!r}\n"
        f"REPOSITORY = {repository!r}\n"
        f"REF_CURSOR = {REF_CURSOR!r}\n"
        f"FINAL_REF_CURSOR = {FINAL_REF_CURSOR!r}\n"
        f"PAGINATED_QUEUE_MODES = {PAGINATED_QUEUE_MODES!r}\n"
        r"""import json
import os
from pathlib import Path
import re
import signal
import sys
import time

path = Path(sys.argv[1])
args = sys.argv[2:]
pr = json.loads(path.read_text(encoding="utf-8"))

if args[:1] == ["api"]:
    pr.setdefault("preflights", []).append(args)
    path.write_text(json.dumps(pr), encoding="utf-8")
    if args[1:5] != ["--hostname", "github.com", "graphql", "-f"] or args[6:10] != ["-f", "owner=example", "-f", f"repo={REPOSITORY}"]:
        sys.exit("unexpected merge queue preflight")
    mode = os.environ.get("GH_QUEUE_MODE")
    branches = ["main", "invalid branch" if mode == "invalid_branch" else OTHER_BRANCH]
    if mode in PAGINATED_QUEUE_MODES:
        branches += [f"topic/{i:02}" for i in range(99)]
    query = args[5]
    if 'refs(refPrefix:"refs/heads/",first:100' in query:
        if mode == "unavailable":
            sys.exit("queue status unavailable")
        first_page = 'first:100)' in query and len(args) == 10
        second_page = 'first:100,after:$cursor)' in query and args[10:] == ["-f", f"cursor={REF_CURSOR}"]
        if not first_page and not second_page:
            sys.exit("unexpected branch inventory cursor")
        nodes = branches[:100] if first_page else branches[100:]
        if mode == "changed_inventory" and second_page and any("mergeQueue(branch:" in call[5] for call in pr["preflights"]):
            nodes = ["topic/new"]
        has_next = first_page and len(branches) > 100
        end_cursor = REF_CURSOR if has_next or mode == "duplicate_cursor" else FINAL_REF_CURSOR
        if mode == "malformed_cursor" and second_page:
            end_cursor = 101
        page_info = {"hasNextPage": has_next, "endCursor": end_cursor}
        if mode == "truncated":
            page_info = {"hasNextPage": True}
        total_count = {"partial": 3, "truncated": 101}.get(mode, len(branches))
        if mode == "changed_count" and second_page:
            total_count += 1
        repo = {"refs": {
            "totalCount": total_count,
            "pageInfo": page_info,
            "nodes": [{"name": branch, "prefix": "refs/heads/"} for branch in nodes],
        }}
    elif "pullRequest(number:$number)" in query and args[10:] == ["-F", "number=42"]:
        if mode == "unavailable":
            sys.exit("queue status unavailable")
        repo = {"pullRequest": {
            "baseRefName": "new-base" if mode == "new_base" else "main",
            "mergeQueue": {"id": "test-queue"} if mode == "required" else None,
        }}
    elif "mergeQueue(branch:" in query and len(args) == 10:
        aliases = re.findall(r'(q\d+):mergeQueue\(branch:("(?:[^"\\]|\\.)*")\)\{id\}', query)
        if not aliases:
            sys.exit("missing merge queue aliases")
        repo = {}
        for alias, literal in aliases:
            branch = json.loads(literal)
            if branch not in branches:
                sys.exit("unexpected branch")
            requires_queue = (mode == "other_required" and branch == OTHER_BRANCH
                              or mode == "later_required" and branch == branches[-1])
            repo[alias] = {"id": "test-queue"} if requires_queue else None
        if mode == "timeout":
            time.sleep(45)
        if mode == "missing_alias":
            repo.pop(aliases[-1][0])
        if mode == "unexpected_alias":
            repo["q2"] = {"id": "test-queue"}
        if mode == "malformed":
            print('{"data":')
            sys.exit(0)
        if mode == "duplicate_alias":
            print('{"data":{"repository":{"q0":{"id":"test-queue"},"q0":null,"q1":null}}}')
            sys.exit(0)
        if mode == "oversize":
            print(" " * (2 * 1024 * 1024))
    else:
        sys.exit("unexpected preflight query")
    response = {"data": {"repository": repo}}
    if mode == "graphql_errors":
        response["errors"] = [{"message": "partial result"}]
    print(json.dumps(response))
    sys.exit(0)

pr["calls"].append(args)
path.write_text(json.dumps(pr), encoding="utf-8")

if args[:2] == ["pr", "merge"]:
    if args[3:5] != ["--merge", "--match-head-commit"] or len(args) != 6:
        sys.exit("expected --merge --match-head-commit <sha>")
    pr["headRefOid"] = os.environ.get("GH_HEAD_AT_MERGE", pr["headRefOid"])
    path.write_text(json.dumps(pr), encoding="utf-8")
    if args[5] != pr["headRefOid"]:
        sys.exit("head commit does not match")
    if pr["state"] != "OPEN":
        sys.exit("PR is already merged")
    mode = os.environ.get("GH_MERGE_MODE")
    if mode in ("interrupted_controller", "sustained_output", "held_refusal"):
        import fcntl
        import subprocess

        sent = path.with_suffix(".sent")
        release = path.with_suffix(".release")
        with path.with_suffix(".owned").open("w") as owned:
            fcntl.flock(owned, fcntl.LOCK_EX)
            if mode != "held_refusal":
                subprocess.Popen(
                    [sys.executable, "-c",
                     "from pathlib import Path; import sys, time\n"
                     "until = time.monotonic() + 30\n"
                     "while time.monotonic() < until and not Path(sys.argv[1]).exists():\n"
                     "    time.sleep(0.02)", str(release)],
                    pass_fds=(owned.fileno(),),
                )
            helper = os.getppid()
            ready = {
                "gh": os.getpid(), "helper": helper, "helper_pgid": os.getpgid(helper),
            }
            deadline = time.monotonic() + 30
            sent_tmp = sent.with_suffix(".tmp")
            sent_tmp.write_text(json.dumps(ready), encoding="utf-8")
            sent_tmp.replace(sent)
            while time.monotonic() < deadline and not release.exists():
                if mode == "sustained_output":
                    os.write(1, b"merge progress\n")
                    os.write(2, b"merge diagnostic\n")
                    path.with_suffix(".output").touch()
                time.sleep(0.02)
            if mode == "held_refusal":
                sys.exit("head commit does not match")
            sys.exit("fixture was not stopped")
    pr["state"] = "MERGED"
    path.write_text(json.dumps(pr), encoding="utf-8")
    mode = os.environ.get("GH_MERGE_MODE")
    if mode == "timeout":
        time.sleep(30)
    if mode == "signal":
        os.kill(os.getpid(), signal.SIGKILL)
    if mode == "eof":
        sys.exit("Post https://api.github.com/graphql: unexpected EOF")
    if mode == "invalid_json":
        sys.exit("invalid character '<' looking for beginning of value")
    if mode == "slow":
        path.with_suffix(".sent").touch()
        while not path.with_suffix(".release").exists():
            time.sleep(0.05)
elif args[:2] == ["pr", "view"]:
    mode = os.environ.get("GH_VIEW_MODE")
    if mode == "timeout":
        time.sleep(30)
    if mode == "fail":
        sys.exit("view failed")
    if mode == "invalid":
        print("invalid JSON")
        sys.exit(0)
    print(json.dumps({
        "state": "OPEN" if mode == "not_merged" else pr["state"],
        "headRefOid": "0" * 40 if mode == "mismatch" else pr["headRefOid"],
    }))
else:
    sys.exit(f"unexpected gh invocation: {args}")
PY
""",
        encoding="utf-8",
    )
    fake_gh.chmod(0o755)
    return state


def _read_pr(state: Path) -> dict:
    return json.loads(state.read_text(encoding="utf-8"))


def _merge_call(sha: str) -> list[str]:
    return ["pr", "merge", PR_URL, "--merge", "--match-head-commit", sha]


def _view_call() -> list[str]:
    return ["pr", "view", PR_URL, "--json", "state,headRefOid"]


def _graphql_call(selection: str, *, pr: bool = False, cursor: str | None = None) -> list[str]:
    variables = "$owner:String!,$repo:String!"
    if pr:
        variables += ",$number:Int!"
    if cursor is not None:
        variables += ",$cursor:String!"
    args = [
        "api", "--hostname", "github.com", "graphql", "-f",
        f"query=query({variables}){{repository(owner:$owner,name:$repo){{{selection}}}}}",
        "-f", "owner=example", "-f", "repo=repo",
    ]
    if pr:
        args += ["-F", "number=42"]
    if cursor is not None:
        args += ["-f", f"cursor={cursor}"]
    return args


def _inventory_call(cursor: str | None = None) -> list[str]:
    after = ",after:$cursor" if cursor is not None else ""
    return _graphql_call(
        f'refs(refPrefix:"refs/heads/",first:100{after})'
        '{totalCount pageInfo{hasNextPage endCursor} nodes{name prefix}}', cursor=cursor,
    )


def _branch_queues_call(*branches: str) -> list[str]:
    return _graphql_call(" ".join(
        f"q{i}:mergeQueue(branch:{json.dumps(branch)}){{id}}"
        for i, branch in enumerate(branches)
    ))


def _multi_page_preflights() -> list[list[str]]:
    branches = ["main", OTHER_BRANCH, *(f"topic/{i:02}" for i in range(99))]
    batches = [
        _branch_queues_call(*branches[start:start + 25]) for start in range(0, len(branches), 25)
    ]
    return [_inventory_call(), _inventory_call(REF_CURSOR), *batches]


def _queue_call() -> list[str]:
    return _graphql_call("pullRequest(number:$number){baseRefName mergeQueue{id}}", pr=True)


def test_merge_help(tmp_path: Path):
    for args in (["merge", "--help"], ["help", "merge"]):
        res = harness.run_af_env(
            args,
            cwd=tmp_path,
            binary=harness.default_af_bin(),
            home=tmp_path / "home",
        )
        assert res.returncode == 0, res.stdout + res.stderr
        assert "af merge --run <run> --expect <sha>" in res.stdout
        assert "af merge --run <run> --observed" in res.stdout


@pytest.mark.parametrize(("installed", "missing"), [(["afdesk/1"], "afdesk/3"), (["afdesk/3"], "afdesk/1")])
def test_merge_rejects_old_kit(tmp_path: Path, installed: list[str], missing: str):
    af = harness.default_af_bin()
    repo = harness.new_repo(tmp_path / "repo", binary=af)
    manifest = repo.common / "agent-flow" / "kit" / "kit.json"
    kit = json.loads(manifest.read_text(encoding="utf-8"))
    assert set(kit["kit"]["capabilities"]) >= {"afdesk/1", "afdesk/3"}
    kit["kit"]["capabilities"] = installed
    manifest.write_text(json.dumps(kit), encoding="utf-8")
    res = harness.run_af_env(
        ["merge", "--run", RUN_ID, "--observed"],
        cwd=repo.path,
        binary=af,
        state_root=repo.state_root,
        home=repo.home,
    )
    assert res.returncode == 78, res.stdout + res.stderr
    assert res.stderr.startswith("af: kit_too_old:")
    assert f'capability "{missing}"' in res.stderr


def test_merge_requires_recorded_pr(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    gh_dir = tmp_path / "gh-bin"
    pr = _create_fake_gh(gh_dir, done_sha)
    res = harness.run_af_env(
        ["merge", "--run", run.run_id, "--observed"],
        env={"PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}"},
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res.returncode == 2, res.stdout + res.stderr
    assert "pr.opened" in res.stderr
    assert _read_pr(pr)["calls"] == []
    board = _board(repo, run.run_id, af, state, home)
    assert board["prs"] == []
    assert board["runs"][0]["card_state"] == "READY_TO_MERGE"


def test_merge_requires_expected_sha(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    pr = _create_fake_gh(gh_dir, done_sha)
    env = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "AF_HUMAN_SURFACE": "1",
    }
    res = harness.run_af_env(
        ["merge", "--run", run.run_id],
        env=env,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res.returncode == 2, res.stdout + res.stderr
    assert "active merge requires --expect" in res.stderr
    assert _read_pr(pr)["calls"] == []
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=False)


@pytest.mark.parametrize("repository", ["_repo", "-repo"])
def test_merge_accepts_a_recorded_repository_name_with_leading_punctuation(tmp_path: Path, repository: str):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    url = f"https://github.com/example/{repository}/pull/42"
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path, url=url)
    gh_dir = tmp_path / "gh-bin"
    pr = _create_fake_gh(gh_dir, done_sha, repository=repository)
    result = harness.run_af_env(
        ["merge", "--run", run.run_id, "--expect", done_sha],
        env={"PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}", "AF_HUMAN_SURFACE": "1"},
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert result.returncode == 0, result.stdout + result.stderr
    assert _read_pr(pr)["calls"] == [
        ["pr", "merge", url, "--merge", "--match-head-commit", done_sha],
        ["pr", "view", url, "--json", "state,headRefOid"],
    ]
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=True, url=url)


def test_merge_passes_match_head_commit(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    git = harness.run_git(repo.path, "remote", "set-url", "--push", "origin", "https://github.com/other/repo.git")
    assert git.returncode == 0, git.stdout + git.stderr
    gh_dir = tmp_path / "gh-bin"
    pr = _create_fake_gh(gh_dir, done_sha)
    env = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "AF_HUMAN_SURFACE": "1",
        "GH_QUEUE_MODE": "multiple_batches",
    }
    res = harness.run_af_env(
        ["merge", "--run", run.run_id, "--expect", done_sha],
        env=env,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res.returncode == 0, res.stdout + res.stderr
    assert json.loads(res.stdout) == {
        "run": run.run_id,
        "sha": done_sha,
        "observed": False,
    }
    assert _read_pr(pr) == {
        "state": "MERGED",
        "headRefOid": done_sha,
        "calls": [_merge_call(done_sha), _view_call()],
        "preflights": [
            *_multi_page_preflights(),
            _inventory_call(),
            _inventory_call(REF_CURSOR),
            _queue_call(),
        ],
    }
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=True)
    again = harness.run_af_env(
        ["merge", "--run", run.run_id, "--observed"],
        env=env,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert again.returncode == 0, again.stdout + again.stderr
    assert json.loads(again.stdout) == {
        "run": run.run_id,
        "sha": done_sha,
        "observed": False,
        "already_merged": True,
    }
    assert _read_pr(pr)["calls"] == [_merge_call(done_sha), _view_call()]
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=True)


def test_parallel_active_merge_sends_one_request(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    pr = _create_fake_gh(gh_dir, done_sha)

    def merge():
        return harness.run_af_env(
            ["merge", "--run", run.run_id, "--expect", done_sha],
            env={
                "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
                "AF_HUMAN_SURFACE": "1",
                "GH_MERGE_MODE": "slow",
            },
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
        )

    with ThreadPoolExecutor(max_workers=2) as workers:
        first = workers.submit(merge)
        harness.wait_until(lambda: (pr.with_suffix(".sent").exists(), "merge request not sent"))
        try:
            second_result = workers.submit(merge).result(timeout=10)
        finally:
            pr.with_suffix(".release").touch()
        first_result = first.result()

    assert first_result.returncode == 0, first_result.stdout + first_result.stderr
    assert second_result.returncode == 3, second_result.stdout + second_result.stderr
    assert second_result.stderr.startswith("af: busy:")
    assert _read_pr(pr)["calls"] == [_merge_call(done_sha), _view_call()]
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=True)


@pytest.mark.parametrize(
    ("interrupt", "mode"),
    [
        (signal.SIGINT, "interrupted_controller"),
        (signal.SIGTERM, "interrupted_controller"),
        (signal.SIGKILL, "interrupted_controller"),
        (signal.SIGINT, "sustained_output"),
    ],
)
def test_interrupted_local_controller_reconciles_without_resending(
    tmp_path: Path, interrupt: int, mode: str
):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    pr = _create_fake_gh(gh_dir, done_sha)
    env = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "AF_HUMAN_SURFACE": "1",
    }
    options = dict(cwd=repo.path, binary=af, state_root=state, home=home)
    base = ["merge", "--run", run.run_id]
    expect = [*base, "--expect", done_sha]
    observe = [*base, "--observed"]

    def owned_children_stopped():
        with pr.with_suffix(".owned").open() as owned:
            try:
                fcntl.flock(owned, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                return False, "merge helper still owns a live fixture process"
        return True, ""

    with harness.popen_af_env(
        expect, env={**env, "GH_MERGE_MODE": mode}, start_new_session=True, **options
    ) as controller:
        try:
            harness.wait_until(lambda: (pr.with_suffix(".sent").exists(), "merge request not sent"))
            owned = _read_pr(pr.with_suffix(".sent"))
            if mode == "sustained_output":
                harness.wait_until(lambda: (pr.with_suffix(".output").exists(), "no fixture output"))
            receipt = repo.common / "agent-flow" / "runs" / run.run_id / "merge.request.json"
            assert json.loads(receipt.read_text(encoding="utf-8")) == {
                "run": run.run_id, "sha": done_sha, "url": PR_URL, "number": 42,
            }
            assert os.getpgid(controller.pid) == controller.pid != os.getpgrp()
            if interrupt == signal.SIGINT:
                os.killpg(controller.pid, interrupt)
            else:
                controller.send_signal(interrupt)
            assert controller.wait(timeout=5) == -interrupt
            retry = harness.run_af_env(expect, env=env, timeout=5, **options)
            assert retry.returncode in (3, 4), retry.stdout + retry.stderr
            assert _read_pr(pr)["calls"] == [_merge_call(done_sha)]
            controller.communicate(timeout=8)
            harness.wait_until(owned_children_stopped, timeout_s=8)
            assert owned["helper_pgid"] == owned["helper"] != controller.pid
        except BaseException:
            pr.with_suffix(".release").touch()
            raise
        finally:
            if controller.poll() is None:
                controller.kill()

    pending = None

    def observe_after_cleanup():
        nonlocal pending
        pending = harness.run_af_env(observe, env=env, timeout=5, **options)
        return pending.returncode != 3, pending.stderr

    harness.wait_until(observe_after_cleanup, timeout_s=8)
    assert pending is not None
    assert pending.returncode == 4, pending.stdout + pending.stderr
    assert "OPEN" in pending.stderr
    assert json.loads(pending.stdout)["recovery"] == [f"af merge --run {run.run_id} --observed"]
    retry = harness.run_af_env(expect, env=env, **options)
    assert retry.returncode == 4, retry.stdout + retry.stderr
    assert _read_pr(pr)["calls"] == [_merge_call(done_sha), _view_call()]
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=False)

    remote = _read_pr(pr)
    remote["state"] = "MERGED"
    pr.write_text(json.dumps(remote), encoding="utf-8")
    observed = harness.run_af_env(observe, env=env, **options)
    assert observed.returncode == 0, observed.stdout + observed.stderr
    assert json.loads(observed.stdout) == {"run": run.run_id, "sha": done_sha, "observed": True}
    result = harness.run_af_env(expect, env=env, **options)
    assert result.returncode == 0, result.stdout + result.stderr
    assert json.loads(result.stdout)["already_merged"]
    assert _read_pr(pr)["calls"] == [_merge_call(done_sha), _view_call(), _view_call()]
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=True)


def test_exited_controller_does_not_leave_confirmed_refusal_pending(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    pr = _create_fake_gh(gh_dir, done_sha)
    env = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "AF_HUMAN_SURFACE": "1",
    }
    options = dict(cwd=repo.path, binary=af, state_root=state, home=home)
    expect = ["merge", "--run", run.run_id, "--expect", done_sha]
    receipt = repo.common / "agent-flow" / "runs" / run.run_id / "merge.request.json"

    def process_state(pid: int) -> str:
        try:
            return Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[0]
        except FileNotFoundError:
            return ""

    with harness.popen_af_env(
        expect, env={**env, "GH_MERGE_MODE": "held_refusal"}, start_new_session=True, **options
    ) as controller:
        helper = None
        try:
            harness.wait_until(lambda: (pr.with_suffix(".sent").exists(), "merge request not sent"))
            owned = _read_pr(pr.with_suffix(".sent"))
            assert owned["helper_pgid"] == owned["helper"] != controller.pid
            assert receipt.is_file()
            helper = owned["helper"]
            os.kill(helper, signal.SIGSTOP)
            harness.wait_until(lambda: (process_state(helper) == "T", "helper not stopped"))
            pr.with_suffix(".release").touch()
            harness.wait_until(lambda: (process_state(owned["gh"]) == "Z", "gh did not exit"))
            assert os.getpgid(controller.pid) == controller.pid != os.getpgrp()
            os.killpg(controller.pid, signal.SIGINT)
            assert controller.wait(timeout=5) == -signal.SIGINT
        finally:
            if controller.poll() is None:
                controller.kill()
            pr.with_suffix(".release").touch()
            if helper is not None:
                os.kill(helper, signal.SIGCONT)

        controller.communicate(timeout=8)
    harness.wait_until(lambda: (not receipt.exists(), "confirmed refusal still pending"))
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=False)
    assert _read_pr(pr)["state"] == "OPEN"
    assert _read_pr(pr)["calls"] == [_merge_call(done_sha)]

    retry = None

    def retry_after_cleanup():
        nonlocal retry
        retry = harness.run_af_env(expect, env=env, timeout=5, **options)
        return retry.returncode != 3, retry.stderr

    harness.wait_until(retry_after_cleanup, timeout_s=8)
    assert retry is not None
    assert retry.returncode == 0, retry.stdout + retry.stderr
    assert _read_pr(pr)["calls"] == [_merge_call(done_sha), _merge_call(done_sha), _view_call()]
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=True)


@pytest.mark.parametrize(
    "broken_origin", ["missing", "multi_push", "duplicate_push", "missing_path", "empty_dir", "invalid_url"]
)
def test_merge_uses_recorded_pr_after_origin_changes(tmp_path: Path, broken_origin: str):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    if broken_origin == "missing":
        git = harness.run_git(repo.path, "remote", "remove", "origin")
        assert git.returncode == 0, git.stdout + git.stderr
    elif broken_origin in ("multi_push", "duplicate_push"):
        second_owner = "example" if broken_origin == "duplicate_push" else "other"
        for cmd in [
            ("remote", "set-url", "--push", "origin", "https://github.com/example/repo.git"),
            ("remote", "set-url", "--add", "--push", "origin", f"https://github.com/{second_owner}/repo.git"),
        ]:
            git = harness.run_git(repo.path, *cmd)
            assert git.returncode == 0, git.stdout + git.stderr
    else:
        if broken_origin == "empty_dir":
            empty_dir = tmp_path / "empty-origin"
            empty_dir.mkdir()
            bad_origin = str(empty_dir)
        elif broken_origin == "missing_path":
            bad_origin = str(tmp_path / "missing.git")
        else:
            bad_origin = "https://gitlab.example.com/org/repo.git"
        git = harness.run_git(
            repo.path,
            "remote",
            "set-url",
            "--push",
            "origin",
            bad_origin,
        )
        assert git.returncode == 0, git.stdout + git.stderr

    gh_dir = tmp_path / "gh-bin"
    pr = _create_fake_gh(gh_dir, done_sha)
    path_env = f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}"
    res = harness.run_af_env(
        ["merge", "--run", run.run_id, "--expect", done_sha],
        env={"PATH": path_env, "AF_HUMAN_SURFACE": "1"},
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res.returncode == 0, res.stdout + res.stderr
    assert json.loads(res.stdout) == {"run": run.run_id, "sha": done_sha, "observed": False}
    assert _read_pr(pr)["calls"] == [_merge_call(done_sha), _view_call()]
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=True)


def test_merge_refuses_head_moved_between_query_and_merge(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    pr = _create_fake_gh(gh_dir, done_sha)
    before = subprocess.run(
        [str(gh_dir / "gh"), *_view_call()], check=True, capture_output=True, text=True
    )
    assert json.loads(before.stdout) == {"state": "OPEN", "headRefOid": done_sha}
    env = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "AF_HUMAN_SURFACE": "1",
        "GH_HEAD_AT_MERGE": MOVED_SHA,
    }
    res = harness.run_af_env(
        ["merge", "--run", run.run_id, "--expect", done_sha],
        env=env,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res.returncode == 2, res.stdout + res.stderr
    assert "sha_mismatch" in res.stderr
    assert "head commit does not match" in res.stderr
    assert _read_pr(pr) == {
        "state": "OPEN",
        "headRefOid": MOVED_SHA,
        "calls": [_view_call(), _merge_call(done_sha)],
        "preflights": [
            _inventory_call(), _branch_queues_call("main", OTHER_BRANCH), _inventory_call(), _queue_call(),
        ],
    }
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=False)


@pytest.mark.parametrize(("mode", "exit_code", "preflight_count"), [
    ("required", 2, 4),
    ("other_required", 2, 2),
    ("unavailable", 1, 1),
    ("partial", 1, 1),
    ("truncated", 1, 1),
    ("malformed_cursor", 1, 2),
    ("duplicate_cursor", 1, 2),
    ("changed_count", 1, 2),
    ("later_required", 2, 7),
    ("changed_inventory", 1, 9),
    ("invalid_branch", 1, 1),
    ("timeout", 1, 2),
    ("missing_alias", 1, 2),
    ("unexpected_alias", 1, 2),
    ("duplicate_alias", 1, 2),
    ("malformed", 1, 2),
    ("graphql_errors", 1, 1),
    ("oversize", 1, 2),
    ("new_base", 1, 4),
])
def test_merge_requires_verified_direct_branch(
    tmp_path: Path, mode: str, exit_code: int, preflight_count: int,
):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    pr = _create_fake_gh(gh_dir, done_sha)
    ledger = repo.path / ".git" / "agent-flow" / "control.jsonl"
    before = ledger.read_bytes()
    result = harness.run_af_env(
        ["merge", "--run", run.run_id, "--expect", done_sha],
        env={
            "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
            "AF_HUMAN_SURFACE": "1",
            "GH_QUEUE_MODE": mode,
        },
        cwd=repo.path, binary=af, state_root=state, home=home,
        timeout=30,
    )
    assert result.returncode == exit_code, result.stdout + result.stderr
    assert "merge queue" in result.stderr
    if mode in PAGINATED_QUEUE_MODES:
        preflights = [*_multi_page_preflights(), _inventory_call(), _inventory_call(REF_CURSOR)]
    else:
        preflights = [
            _inventory_call(), _branch_queues_call("main", OTHER_BRANCH), _inventory_call(), _queue_call(),
        ]
    assert _read_pr(pr) == {
        "state": "OPEN", "headRefOid": done_sha, "calls": [],
        "preflights": preflights[:preflight_count],
    }
    assert ledger.read_bytes() == before
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=False)


def test_merge_refuses_sha_not_done(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    pr = _create_fake_gh(gh_dir, done_sha)
    env = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "AF_HUMAN_SURFACE": "1",
    }
    res = harness.run_af_env(
        ["merge", "--run", run.run_id, "--expect", MOVED_SHA],
        env=env,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res.returncode == 2, res.stdout + res.stderr
    assert "sha_mismatch" in res.stderr
    assert _read_pr(pr) == {"state": "OPEN", "headRefOid": done_sha, "calls": []}
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=False)


@pytest.mark.parametrize(
    ("mode", "message"),
    [
        ("timeout", "timed out"),
        ("signal", "signal"),
        ("eof", "unexpected EOF"),
        ("invalid_json", "invalid character"),
    ],
)
def test_uncertain_merge_returns_exit_4_and_recovers_via_observed(
    tmp_path: Path, mode: str, message: str
):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    pr = _create_fake_gh(gh_dir, done_sha)
    path_env = f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}"
    res = harness.run_af_env(
        ["merge", "--run", run.run_id, "--expect", done_sha],
        env={
            "PATH": path_env,
            "AF_HUMAN_SURFACE": "1",
            "GH_MERGE_MODE": mode,
        },
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
        timeout=60.0,
    )
    assert res.returncode == 4, res.stdout + res.stderr
    assert "sha_mismatch" not in res.stderr
    assert message in res.stderr
    assert json.loads(res.stdout) == {
        "run": run.run_id,
        "sha": done_sha,
        "confirmed": False,
        "pending": ["confirm_pr_merged", "record_pr_merged"],
        "recovery": [f"af merge --run {run.run_id} --observed"],
    }
    assert _read_pr(pr)["calls"] == [_merge_call(done_sha)]
    assert _read_pr(pr)["state"] == "MERGED"
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=False)

    git = harness.run_git(repo.path, "remote", "remove", "origin")
    assert git.returncode == 0, git.stdout + git.stderr
    res_obs = harness.run_af_env(
        ["merge", "--run", run.run_id, "--observed"],
        env={"PATH": path_env},
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res_obs.returncode == 0, res_obs.stdout + res_obs.stderr
    assert json.loads(res_obs.stdout) == {
        "run": run.run_id,
        "sha": done_sha,
        "observed": True,
    }
    assert _read_pr(pr)["calls"] == [_merge_call(done_sha), _view_call()]
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=True)


@pytest.mark.parametrize("mode", ["fail", "mismatch", "not_merged", "invalid", "timeout"])
def test_merge_records_only_after_confirmed(tmp_path: Path, mode: str):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    pr = _create_fake_gh(gh_dir, done_sha)
    env_fail = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "AF_HUMAN_SURFACE": "1",
        "GH_VIEW_MODE": mode,
    }
    res_fail = harness.run_af_env(
        ["merge", "--run", run.run_id, "--expect", done_sha],
        env=env_fail,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
        timeout=60.0,
    )
    assert res_fail.returncode == 4, res_fail.stdout + res_fail.stderr
    assert "post-merge confirmation failed" in res_fail.stderr
    assert json.loads(res_fail.stdout) == {
        "run": run.run_id,
        "sha": done_sha,
        "confirmed": False,
        "pending": ["confirm_pr_merged", "record_pr_merged"],
        "recovery": [f"af merge --run {run.run_id} --observed"],
    }
    assert _read_pr(pr)["state"] == "MERGED"
    assert _read_pr(pr)["calls"] == [_merge_call(done_sha), _view_call()]
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=False)

    env_obs = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
    }
    res_obs = harness.run_af_env(
        ["merge", "--run", run.run_id, "--observed"],
        env=env_obs,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res_obs.returncode == 0, res_obs.stdout + res_obs.stderr
    assert json.loads(res_obs.stdout) == {
        "run": run.run_id,
        "sha": done_sha,
        "observed": True,
    }
    assert _read_pr(pr)["calls"] == [_merge_call(done_sha), _view_call(), _view_call()]
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=True)


def test_observed_records_only_matching_sha(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    pr = _create_fake_gh(gh_dir, done_sha)
    env = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
    }
    res_open = harness.run_af_env(
        ["merge", "--run", run.run_id, "--observed"],
        env=env,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res_open.returncode == 2, res_open.stdout + res_open.stderr
    assert "PR is not merged" in res_open.stderr
    assert _read_pr(pr)["state"] == "OPEN"
    assert _read_pr(pr)["headRefOid"] == done_sha
    assert _read_pr(pr)["calls"] == [_view_call()]
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=False)

    merged = _read_pr(pr)
    merged.update(state="MERGED", headRefOid=MOVED_SHA)
    pr.write_text(json.dumps(merged), encoding="utf-8")
    res_mismatch = harness.run_af_env(
        ["merge", "--run", run.run_id, "--observed"],
        env=env,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res_mismatch.returncode == 2, (
        res_mismatch.stdout + res_mismatch.stderr
    )
    assert "sha_mismatch" in res_mismatch.stderr
    assert _read_pr(pr)["calls"] == [_view_call()] * 2
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=False)

    merged = _read_pr(pr)
    merged["headRefOid"] = done_sha
    pr.write_text(json.dumps(merged), encoding="utf-8")
    res_ok = harness.run_af_env(
        ["merge", "--run", run.run_id, "--observed"],
        env=env,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res_ok.returncode == 0, res_ok.stdout + res_ok.stderr
    assert json.loads(res_ok.stdout) == {
        "run": run.run_id,
        "sha": done_sha,
        "observed": True,
    }
    assert _read_pr(pr) == {
        "state": "MERGED", "headRefOid": done_sha, "calls": [_view_call()] * 3,
    }
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=True)


def test_card_state_merged(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    _create_fake_gh(gh_dir, done_sha)
    env = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "AF_HUMAN_SURFACE": "1",
    }
    res_m = harness.run_af_env(
        ["merge", "--run", run.run_id, "--expect", done_sha],
        env=env,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res_m.returncode == 0, res_m.stdout + res_m.stderr

    board = _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=True)
    assert board["cards"][0]["card_state"] == "MERGED"


def test_merge_requires_human(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    pr = _create_fake_gh(gh_dir, done_sha)
    path_env = f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}"

    res_ci = harness.run_af_env(
        ["merge", "--run", run.run_id, "--expect", done_sha],
        env={
            "PATH": path_env,
            "CI": "1",
            "AF_HUMAN_SURFACE": "",
        },
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res_ci.returncode == 2, res_ci.stdout + res_ci.stderr
    assert "human principal" in res_ci.stderr
    assert _read_pr(pr)["calls"] == []

    systemd_run = _find_systemd_run()
    pm_parent = _pm_scope_parent(systemd_run)
    pm_state = tmp_path / "pm-state"
    pm_init = harness.run_af_env(
        ["scope", "init", "--root", str(pm_parent)],
        cwd=repo.path,
        binary=af,
        state_root=pm_state,
        home=home,
    )
    assert pm_init.returncode == 0, pm_init.stdout + pm_init.stderr
    for pm_args in [
        ["merge", "--run", run.run_id, "--expect", done_sha],
        ["merge", "--run", run.run_id, "--observed"],
    ]:
        res_pm = _run_in_pm_leaf(
            systemd_run,
            af,
            pm_args,
            cwd=repo.path,
            state_root=pm_state,
            home=home,
            path_env=path_env,
        )
        assert res_pm.returncode == 2, res_pm.stdout + res_pm.stderr
        assert "forbidden_role" in res_pm.stderr
    assert _read_pr(pr)["calls"] == []
    _assert_pr_state(repo, run.run_id, done_sha, af, state, home, merged=False)

    with harness.scope_root_ctx(binary=af, state_root=state, home=home, repo=repo):
        live_run = harness.start_run(
            repo,
            profile="fixture",
            request_id=str(uuid.uuid4()),
            origin="card:merge-leaf-test",
            spec=tmp_path / "spec.md",
            binary=af,
            state_root=state,
            home=home,
        )
        res_leaf = harness.run_af_env(
            [
                "scope",
                "exec",
                "--run",
                live_run.run_id,
                "--role",
                "worker",
                "--task",
                "t1",
                "--attempt",
                "1",
                "--stdio",
                "pipe",
                "--",
                str(af),
                "merge",
                "--run",
                run.run_id,
                "--expect",
                done_sha,
            ],
            cwd=repo.path,
            binary=af,
            state_root=state,
            home=home,
            env={"AF_HUMAN_SURFACE": "1", "PATH": path_env},
        )
        assert res_leaf.returncode == 2, res_leaf.stdout + res_leaf.stderr
        assert "forbidden_in_leaf" in res_leaf.stderr
    assert _read_pr(pr)["calls"] == []
