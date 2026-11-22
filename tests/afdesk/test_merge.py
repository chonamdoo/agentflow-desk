from __future__ import annotations

import json
import os
from pathlib import Path
import subprocess
import sys
import uuid

TESTS_ROOT = Path(__file__).resolve().parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

from afdesk import harness, session_driver


def _control_records(common: Path) -> list[dict]:
    path = common / "agent-flow" / "control.jsonl"
    if not path.is_file():
        return []
    return [
        json.loads(line)
        for line in path.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]


def _setup_repo_and_run(tmp_path: Path):
    af = Path(os.environ.get("AF_BIN", "/tmp/af-m46-cargo-target/debug/af"))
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


def _publish_pr(
    repo, run, done_sha, af, state, home, tmp_path, pr_number: int = 42
):
    bare = tmp_path / f"bare-{pr_number}.git"
    subprocess.run(
        ["git", "init", "--bare", str(bare)], check=True, capture_output=True
    )
    harness.run_git(repo.path, "remote", "add", "origin", str(bare))
    harness.run_git(repo.path, "push", "origin", "main")
    gh_bin = tmp_path / f"pub-gh-bin-{pr_number}"
    gh_bin.mkdir()
    fake_gh = gh_bin / "gh"
    fake_gh.write_text(
        "#!/bin/sh\n"
        'if [ "$1" = "auth" ] && [ "$2" = "status" ]; then exit 0; fi\n'
        f'echo "https://github.com/example/repo/pull/{pr_number}"\n'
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


def _create_fake_gh(bin_dir: Path) -> Path:
    bin_dir.mkdir(parents=True, exist_ok=True)
    fake_gh = bin_dir / "gh"
    fake_gh.write_text(
        "#!/bin/sh\n"
        'if [ -n "$GH_LOG" ]; then\n'
        '    echo "$*" >> "$GH_LOG"\n'
        "fi\n"
        'if [ "$1" = "auth" ] && [ "$2" = "status" ]; then\n'
        "    exit 0\n"
        "fi\n"
        'if [ "$1" = "pr" ] && [ "$2" = "merge" ]; then\n'
        '    if [ "$GH_MERGE_MODE" = "fail" ]; then\n'
        '        echo "head commit does not match" >&2\n'
        "        exit 1\n"
        "    fi\n"
        "    exit 0\n"
        "fi\n"
        'if [ "$1" = "pr" ] && [ "$2" = "view" ]; then\n'
        '    if [ "$GH_VIEW_MODE" = "fail" ]; then\n'
        '        echo "view failed" >&2\n'
        "        exit 1\n"
        '    elif [ "$GH_VIEW_MODE" = "not_merged" ]; then\n'
        '        echo \'{"state":"OPEN","headRefOid":"\'"$GH_VIEW_SHA"\'"}\'\n'
        "        exit 0\n"
        '    elif [ "$GH_VIEW_MODE" = "mismatch" ]; then\n'
        '        echo \'{"state":"MERGED","headRefOid":"0000000000000000000000000000000000000000"}\'\n'
        "        exit 0\n"
        "    else\n"
        '        echo \'{"state":"MERGED","headRefOid":"\'"$GH_VIEW_SHA"\'"}\'\n'
        "        exit 0\n"
        "    fi\n"
        "fi\n"
        "exit 0\n",
        encoding="utf-8",
    )
    fake_gh.chmod(0o755)
    return fake_gh


def test_merge_requires_expected_sha(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    _create_fake_gh(gh_dir)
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
    recs = [
        r for r in _control_records(repo.common) if r["type"] == "pr.merged"
    ]
    assert len(recs) == 0


def test_merge_passes_match_head_commit(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    _create_fake_gh(gh_dir)
    gh_log = tmp_path / "gh.log"
    env = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "AF_HUMAN_SURFACE": "1",
        "GH_LOG": str(gh_log),
        "GH_VIEW_SHA": done_sha,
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
    log_lines = gh_log.read_text(encoding="utf-8").splitlines()
    merge_lines = [line for line in log_lines if "pr merge" in line]
    assert len(merge_lines) == 1
    assert "--match-head-commit" in merge_lines[0]
    assert done_sha in merge_lines[0]
    recs = [
        r for r in _control_records(repo.common) if r["type"] == "pr.merged"
    ]
    assert len(recs) == 1
    assert recs[0]["payload"] == {
        "run": run.run_id,
        "sha": done_sha,
        "observed": False,
    }


def test_merge_refuses_head_moved_between_query_and_merge(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    _create_fake_gh(gh_dir)
    gh_log = tmp_path / "gh.log"
    env = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "AF_HUMAN_SURFACE": "1",
        "GH_LOG": str(gh_log),
        "GH_MERGE_MODE": "fail",
        "GH_VIEW_SHA": done_sha,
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
    recs = [
        r for r in _control_records(repo.common) if r["type"] == "pr.merged"
    ]
    assert len(recs) == 0


def test_merge_refuses_sha_not_done(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    _create_fake_gh(gh_dir)
    gh_log = tmp_path / "gh.log"
    bad_sha = "0123456789abcdef0123456789abcdef01234567"
    env = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "AF_HUMAN_SURFACE": "1",
        "GH_LOG": str(gh_log),
        "GH_VIEW_SHA": done_sha,
    }
    res = harness.run_af_env(
        ["merge", "--run", run.run_id, "--expect", bad_sha],
        env=env,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res.returncode == 2, res.stdout + res.stderr
    assert "sha_mismatch" in res.stderr
    if gh_log.exists():
        assert len(gh_log.read_text(encoding="utf-8").splitlines()) == 0
    recs = [
        r for r in _control_records(repo.common) if r["type"] == "pr.merged"
    ]
    assert len(recs) == 0


def test_merge_records_only_after_confirmed(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    _create_fake_gh(gh_dir)
    env_fail = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "AF_HUMAN_SURFACE": "1",
        "GH_VIEW_MODE": "fail",
        "GH_VIEW_SHA": done_sha,
    }
    res_fail = harness.run_af_env(
        ["merge", "--run", run.run_id, "--expect", done_sha],
        env=env_fail,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res_fail.returncode == 4, res_fail.stdout + res_fail.stderr
    assert "post-merge confirmation failed" in res_fail.stderr
    recs = [
        r for r in _control_records(repo.common) if r["type"] == "pr.merged"
    ]
    assert len(recs) == 0

    env_obs = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "GH_VIEW_MODE": "ok",
        "GH_VIEW_SHA": done_sha,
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
    recs = [
        r for r in _control_records(repo.common) if r["type"] == "pr.merged"
    ]
    assert len(recs) == 1
    assert recs[0]["payload"] == {
        "run": run.run_id,
        "sha": done_sha,
        "observed": True,
    }


def test_observed_records_only_matching_sha(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    _create_fake_gh(gh_dir)

    env_mismatch = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "GH_VIEW_MODE": "mismatch",
    }
    res_mismatch = harness.run_af_env(
        ["merge", "--run", run.run_id, "--observed"],
        env=env_mismatch,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res_mismatch.returncode == 2, (
        res_mismatch.stdout + res_mismatch.stderr
    )
    assert "sha_mismatch" in res_mismatch.stderr
    recs = [
        r for r in _control_records(repo.common) if r["type"] == "pr.merged"
    ]
    assert len(recs) == 0

    env_ok = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "GH_VIEW_MODE": "ok",
        "GH_VIEW_SHA": done_sha,
    }
    res_ok = harness.run_af_env(
        ["merge", "--run", run.run_id, "--observed"],
        env=env_ok,
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res_ok.returncode == 0, res_ok.stdout + res_ok.stderr
    recs = [
        r for r in _control_records(repo.common) if r["type"] == "pr.merged"
    ]
    assert len(recs) == 1
    assert recs[0]["payload"] == {
        "run": run.run_id,
        "sha": done_sha,
        "observed": True,
    }


def test_card_state_merged(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    _create_fake_gh(gh_dir)
    env = {
        "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "AF_HUMAN_SURFACE": "1",
        "GH_VIEW_SHA": done_sha,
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

    res_board = harness.run_af_env(
        ["status", "--board", "--run", run.run_id],
        cwd=repo.path,
        binary=af,
        state_root=state,
        home=home,
    )
    assert res_board.returncode == 0, res_board.stdout + res_board.stderr
    board = json.loads(res_board.stdout)
    assert board["runs"][0]["card_state"] == "MERGED"
    assert board["cards"][0]["card_state"] == "MERGED"
    assert any(
        pr["run"] == run.run_id and pr["merged"] is True for pr in board["prs"]
    )


def test_merge_requires_human(tmp_path: Path):
    repo, run, done_sha, af, state, home = _setup_repo_and_run(tmp_path)
    _publish_pr(repo, run, done_sha, af, state, home, tmp_path)
    gh_dir = tmp_path / "gh-bin"
    _create_fake_gh(gh_dir)

    res_ci = harness.run_af_env(
        ["merge", "--run", run.run_id, "--expect", done_sha],
        env={
            "PATH": f"{gh_dir}:{os.environ.get('PATH', '/usr/bin:/bin')}",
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

    try:
        with harness.scope_root_ctx(
            binary=af, state_root=state, home=home, repo=repo
        ):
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
                env={"AF_HUMAN_SURFACE": "1"},
            )
            assert res_leaf.returncode == 2, res_leaf.stdout + res_leaf.stderr
            assert "forbidden_in_leaf" in res_leaf.stderr
    except AssertionError as exc:
        if "no joinable delegated cgroup" not in str(exc):
            raise
    except RuntimeError as exc:
        if "no joinable delegated cgroup" not in str(exc):
            raise
