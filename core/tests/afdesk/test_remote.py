from __future__ import annotations

import json
import os
from pathlib import Path
import pty
import select
import signal
import stat
import subprocess
import sys
import textwrap
import time

import pytest

TESTS_ROOT = Path(__file__).resolve().parent.parent
if str(TESTS_ROOT) not in sys.path:
    sys.path.insert(0, str(TESTS_ROOT))

from afdesk import harness


ALLOWED_VERBS = (
    "status",
    "doctor",
    "replay",
    "state-root",
    "start",
    "abort",
    "pause",
    "resume",
    "hold",
    "reconcile",
    "publish",
    "merge",
    "project",
    "host",
    "gc",
)


def _write_executable(path: Path, content: str) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return path


def _make_fake_ssh(
    tmp_path: Path,
    *,
    remote_home: Path,
    remote_state_root: Path,
    cfg: dict | None = None,
) -> tuple[Path, Path, Path]:
    fake_bin = tmp_path / "fakebin"
    log_path = tmp_path / "fake_ssh_log.jsonl"
    cfg_path = tmp_path / "fake_ssh_cfg.json"
    cfg_path.write_text(json.dumps(cfg or {}), encoding="utf-8")

    script = textwrap.dedent(
        f"""\
        #!{sys.executable} -I
        import json
        import os
        import pty
        import select
        import signal
        import subprocess
        import sys

        LOG_PATH = {str(log_path)!r}
        CFG_PATH = {str(cfg_path)!r}
        REMOTE_HOME = {str(remote_home)!r}
        REMOTE_STATE_ROOT = {str(remote_state_root)!r}

        with open(CFG_PATH, "r", encoding="utf-8") as fh:
            cfg = json.load(fh)

        argv = sys.argv[1:]
        flags = []
        idx = 0
        opts_with_value = {{"-o", "-p", "-i", "-l", "-F", "-J", "-L", "-R", "-D", "-c", "-b"}}
        while idx < len(argv):
            tok = argv[idx]
            if tok == "--":
                flags.append(tok)
                idx += 1
                break
            if tok.startswith("-") and len(tok) > 1:
                flags.append(tok)
                if tok in opts_with_value and idx + 1 < len(argv):
                    idx += 1
                    flags.append(argv[idx])
                idx += 1
                continue
            break

        dest = argv[idx] if idx < len(argv) else ""
        remote_args = argv[idx + 1 :]
        remote_cmd = " ".join(remote_args)

        record = {{
            "argv": argv,
            "flags": flags,
            "dest": dest,
            "remote_args": remote_args,
            "remote_cmd": remote_cmd,
            "seen_env_af_human": os.environ.get("AF_HUMAN_SURFACE"),
            "seen_env_markers": {{
                key: os.environ.get(key)
                for key in ("AF_HUMAN_SURFACE", "AF_HOST_SESSION", "CLAUDECODE", "CODEX_THREAD_ID")
            }},
        }}
        with open(LOG_PATH, "a", encoding="utf-8") as fh:
            fh.write(json.dumps(record) + "\\n")

        if "force_signal" in cfg:
            os.kill(os.getpid(), int(cfg["force_signal"]))
            raise SystemExit(128 + int(cfg["force_signal"]))
        if "force_exit" in cfg:
            raise SystemExit(int(cfg["force_exit"]))

        use_pty = any(f in ("-t", "-tt") for f in flags)
        remote_env = {{
            "PATH": "/usr/bin:/bin",
            "HOME": REMOTE_HOME,
            "AGENT_FLOW_STATE_ROOT": REMOTE_STATE_ROOT,
            "LC_ALL": "C",
        }}
        if cfg.get("forward_host_markers"):
            for key in ("AF_HUMAN_SURFACE", "AF_HOST_SESSION", "CLAUDECODE", "CODEX_THREAD_ID"):
                if key in os.environ:
                    remote_env[key] = os.environ[key]
        if use_pty and "TERM" in os.environ:
            remote_env["TERM"] = os.environ["TERM"]

        if use_pty:
            master_fd, slave_fd = pty.openpty()
            proc = subprocess.Popen(
                ["/bin/sh", "-c", remote_cmd],
                stdin=slave_fd,
                stdout=slave_fd,
                stderr=subprocess.PIPE,
                env=remote_env,
                close_fds=True,
            )
            os.close(slave_fd)
            chunks = []
            while True:
                rlist, _, _ = select.select([master_fd], [], [], 0.2)
                if rlist:
                    try:
                        data = os.read(master_fd, 4096)
                    except OSError:
                        break
                    if not data:
                        break
                    chunks.append(data)
                elif proc.poll() is not None:
                    break
            os.close(master_fd)
            _, err_bytes = proc.communicate(timeout=10)
            if chunks:
                os.write(1, b"".join(chunks))
            if err_bytes:
                os.write(2, err_bytes)
            rc = proc.returncode
        else:
            proc = subprocess.run(
                ["/bin/sh", "-c", remote_cmd],
                stdin=subprocess.DEVNULL,
                env=remote_env,
                check=False,
            )
            rc = proc.returncode

        if rc < 0:
            raise SystemExit(128 + (-rc))
        raise SystemExit(rc)
        """
    )
    _write_executable(fake_bin / "ssh", script)
    return fake_bin, log_path, cfg_path


def _make_remote_probe(tmp_path: Path) -> tuple[Path, Path, Path]:
    probe_dir = tmp_path / "remote_bin"
    capture_path = tmp_path / "probe_capture.json"
    behavior_path = tmp_path / "probe_behavior.json"
    behavior_path.write_text(json.dumps({}), encoding="utf-8")

    script = textwrap.dedent(
        f"""\
        #!{sys.executable} -I
        import json
        import os
        import sys

        CAPTURE_PATH = {str(capture_path)!r}
        BEHAVIOR_PATH = {str(behavior_path)!r}

        with open(BEHAVIOR_PATH, "r", encoding="utf-8") as fh:
            behavior = json.load(fh)

        payload = {{
            "argv": sys.argv[1:],
            "stdin_tty": sys.stdin.isatty(),
            "stdout_tty": sys.stdout.isatty(),
            "env_af_human": os.environ.get("AF_HUMAN_SURFACE"),
            "env_ci": os.environ.get("CI"),
            "env_host_session": os.environ.get("AF_HOST_SESSION"),
            "env_claudecode": os.environ.get("CLAUDECODE"),
            "env_codex_thread_id": os.environ.get("CODEX_THREAD_ID"),
        }}
        with open(CAPTURE_PATH, "w", encoding="utf-8") as fh:
            json.dump(payload, fh)

        if "stdout" in behavior:
            sys.stdout.write(behavior["stdout"])
            sys.stdout.flush()
        if "stderr" in behavior:
            sys.stderr.write(behavior["stderr"])
            sys.stderr.flush()
        if "kill_signal" in behavior:
            os.kill(os.getpid(), int(behavior["kill_signal"]))
        raise SystemExit(int(behavior.get("exit_code", 0)))
        """
    )
    probe = _write_executable(probe_dir / "af_probe", script)
    return probe, capture_path, behavior_path


def _read_ssh_log(log_path: Path) -> list[dict]:
    if not log_path.exists():
        return []
    return [
        json.loads(line)
        for line in log_path.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]


def _base_env(
    home: Path,
    local_state_root: Path,
    fake_bin: Path | None = None,
    extra: dict[str, str | None] | None = None,
) -> dict[str, str]:
    path_parts = ["/usr/bin", "/bin"]
    if fake_bin is not None:
        path_parts.insert(0, str(fake_bin))
    env: dict[str, str] = {
        "PATH": ":".join(path_parts),
        "HOME": str(home),
        "AGENT_FLOW_STATE_ROOT": str(local_state_root),
        "LC_ALL": "C",
    }
    for key in ("AF_TEST_DISABLE",):
        if key in os.environ:
            env[key] = os.environ[key]
    if extra:
        for key, value in extra.items():
            if value is None:
                env.pop(key, None)
            else:
                env[key] = value
    return env


def _run_af(
    binary: Path,
    args: list[str],
    *,
    cwd: Path,
    env: dict[str, str],
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [str(binary), *args],
        cwd=cwd,
        env=env,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )


def _run_af_with_tty(
    binary: Path,
    args: list[str],
    *,
    cwd: Path,
    env: dict[str, str],
    stdout_tty: bool = True,
) -> tuple[int, str, str]:
    in_master, in_slave = pty.openpty()
    out_master: int | None = None
    out_slave: int | None = None
    try:
        if stdout_tty:
            out_master, out_slave = pty.openpty()
            proc = subprocess.Popen(
                [str(binary), *args],
                cwd=cwd,
                env=env,
                stdin=in_slave,
                stdout=out_slave,
                stderr=subprocess.PIPE,
                close_fds=True,
            )
            os.close(in_slave)
            os.close(out_slave)
            in_slave = -1
            out_slave = -1
            out_chunks: list[bytes] = []
            deadline = time.monotonic() + 20.0
            while time.monotonic() < deadline:
                rlist, _, _ = select.select([out_master], [], [], 0.2)
                if rlist:
                    try:
                        data = os.read(out_master, 4096)
                    except OSError:
                        break
                    if not data:
                        break
                    out_chunks.append(data)
                elif proc.poll() is not None:
                    break
            _, err_bytes = proc.communicate(timeout=10)
            return proc.returncode, b"".join(out_chunks).decode("utf-8", "replace"), err_bytes.decode("utf-8", "replace")
        proc = subprocess.Popen(
            [str(binary), *args],
            cwd=cwd,
            env=env,
            stdin=in_slave,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            close_fds=True,
        )
        os.close(in_slave)
        in_slave = -1
        out_bytes, err_bytes = proc.communicate(timeout=20)
        return proc.returncode, out_bytes.decode("utf-8", "replace"), err_bytes.decode("utf-8", "replace")
    finally:
        for fd in (in_master, in_slave, out_master, out_slave):
            if fd is not None and fd >= 0:
                try:
                    os.close(fd)
                except OSError:
                    pass


def test_remote_add_list_remove_and_config_safety(tmp_path: Path) -> None:
    binary = harness.default_af_bin()
    home = tmp_path / "home"
    home.mkdir()
    local_state = tmp_path / "local_state"
    env = _base_env(home, local_state)

    listed = _run_af(binary, ["remote", "list"], cwd=tmp_path, env=env)
    assert listed.returncode == 0, listed.stderr
    assert json.loads(listed.stdout) == {"remotes": []}
    assert not (home / ".config" / "af" / "remotes.json").exists()
    assert not local_state.exists()

    added = _run_af(
        binary,
        ["remote", "add", "vm", "--ssh", "afdesk@vm.tailnet", "--af", "/usr/local/bin/af"],
        cwd=tmp_path,
        env=env,
    )
    assert added.returncode == 0, added.stderr

    added_default = _run_af(
        binary,
        ["remote", "add", "box", "--ssh", "user@box.tailnet"],
        cwd=tmp_path,
        env=env,
    )
    assert added_default.returncode == 0, added_default.stderr

    cfg_path = home / ".config" / "af" / "remotes.json"
    assert cfg_path.is_file()
    raw_cfg = json.loads(cfg_path.read_text(encoding="utf-8"))
    assert raw_cfg["schema"] == 1
    assert set(raw_cfg["remotes"].keys()) == {"box", "vm"}
    assert raw_cfg["remotes"]["vm"]["ssh"] == "afdesk@vm.tailnet"
    assert raw_cfg["remotes"]["vm"]["af"] == "/usr/local/bin/af"

    listed2 = _run_af(binary, ["remote", "list"], cwd=tmp_path, env=env)
    assert listed2.returncode == 0, listed2.stderr
    items = json.loads(listed2.stdout)["remotes"]
    assert [item["alias"] for item in items] == ["box", "vm"]

    removed = _run_af(binary, ["remote", "remove", "vm"], cwd=tmp_path, env=env)
    assert removed.returncode == 0, removed.stderr
    missing = _run_af(binary, ["remote", "remove", "vm"], cwd=tmp_path, env=env)
    assert missing.returncode == 2
    assert "remote_not_found" in missing.stderr

    bad_ssh = _run_af(binary, ["remote", "add", "evil", "--ssh", "-oProxyCommand=id"], cwd=tmp_path, env=env)
    assert bad_ssh.returncode == 2
    bad_af = _run_af(
        binary,
        ["remote", "add", "rel", "--ssh", "user@host", "--af", "relative/af"],
        cwd=tmp_path,
        env=env,
    )
    assert bad_af.returncode == 2
    bad_alias = _run_af(binary, ["remote", "add", "../escape", "--ssh", "user@host"], cwd=tmp_path, env=env)
    assert bad_alias.returncode == 2
    assert not local_state.exists()


def test_remote_argv_preservation_via_sh_c(tmp_path: Path) -> None:
    binary = harness.default_af_bin()
    home = tmp_path / "home"
    home.mkdir()
    local_state = tmp_path / "local_state"
    remote_home = tmp_path / "remote_home"
    remote_home.mkdir()
    remote_state = tmp_path / "remote_state"
    remote_state.mkdir()

    fake_bin, log_path, _ = _make_fake_ssh(
        tmp_path, remote_home=remote_home, remote_state_root=remote_state
    )
    probe, capture_path, _ = _make_remote_probe(tmp_path)
    env = _base_env(home, local_state, fake_bin=fake_bin)

    add = _run_af(
        binary,
        ["remote", "add", "vm", "--ssh", "afdesk@vm", "--af", str(probe)],
        cwd=tmp_path,
        env=env,
    )
    assert add.returncode == 0, add.stderr

    tricky_args = [
        "start",
        "--reason",
        "hello world",
        "--title",
        "it's a 'single' and \"double\" quote",
        "--origin",
        "$(echo INJECTED_SUBSHELL)",
        "--tag",
        "`echo INJECTED_BT`",
        "--message",
        "$HOME ${PATH} a;echo PWNED|cat",
        "--empty",
        "",
        "--lone-quote",
        "'",
        "--backslash",
        "a\\b\\c",
    ]
    res = _run_af(binary, ["--remote", "vm", *tricky_args], cwd=tmp_path, env=env)
    assert res.returncode == 0, res.stderr

    captured = json.loads(capture_path.read_text(encoding="utf-8"))
    assert captured["argv"] == tricky_args

    logs = _read_ssh_log(log_path)
    assert len(logs) == 1
    assert not any("SendEnv" in tok for tok in logs[0]["argv"])


def test_remote_stdout_stderr_separation_non_pty(tmp_path: Path) -> None:
    binary = harness.default_af_bin()
    home = tmp_path / "home"
    home.mkdir()
    local_state = tmp_path / "local_state"
    remote_home = tmp_path / "remote_home"
    remote_home.mkdir()
    remote_state = tmp_path / "remote_state"
    remote_state.mkdir()

    fake_bin, _, _ = _make_fake_ssh(
        tmp_path, remote_home=remote_home, remote_state_root=remote_state
    )
    probe, _, behavior_path = _make_remote_probe(tmp_path)
    behavior_path.write_text(
        json.dumps({"stdout": "OUT-1\nOUT-2\n", "stderr": "ERR-1\nERR-2\n", "exit_code": 0}),
        encoding="utf-8",
    )
    env = _base_env(home, local_state, fake_bin=fake_bin)
    assert _run_af(
        binary,
        ["remote", "add", "vm", "--ssh", "afdesk@vm", "--af", str(probe)],
        cwd=tmp_path,
        env=env,
    ).returncode == 0

    res = _run_af(binary, ["--remote", "vm", "status", "--all", "--board"], cwd=tmp_path, env=env)
    assert res.returncode == 0
    assert res.stdout == "OUT-1\nOUT-2\n"
    assert res.stderr == "ERR-1\nERR-2\n"


@pytest.mark.parametrize("code", [0, 1, 2, 3, 4, 78])
def test_remote_exit_code_passthrough(tmp_path: Path, code: int) -> None:
    binary = harness.default_af_bin()
    home = tmp_path / "home"
    home.mkdir()
    local_state = tmp_path / "local_state"
    remote_home = tmp_path / "remote_home"
    remote_home.mkdir()
    remote_state = tmp_path / "remote_state"
    remote_state.mkdir()

    fake_bin, log_path, _ = _make_fake_ssh(
        tmp_path, remote_home=remote_home, remote_state_root=remote_state
    )
    probe, _, behavior_path = _make_remote_probe(tmp_path)
    behavior_path.write_text(json.dumps({"exit_code": code, "stdout": f"rc={code}\n"}), encoding="utf-8")
    env = _base_env(home, local_state, fake_bin=fake_bin)
    assert _run_af(
        binary,
        ["remote", "add", "vm", "--ssh", "afdesk@vm", "--af", str(probe)],
        cwd=tmp_path,
        env=env,
    ).returncode == 0

    res = _run_af(binary, ["--remote", "vm", "status"], cwd=tmp_path, env=env)
    assert res.returncode == code
    assert res.stdout == f"rc={code}\n"
    assert "remote_unreachable" not in res.stderr
    assert len(_read_ssh_log(log_path)) == 1


@pytest.mark.parametrize(
    "mode",
    [
        {"probe_exit": 130},
        {"probe_exit": 255},
        {"probe_exit": 5},
        {"probe_signal": int(signal.SIGKILL)},
        {"ssh_exit": 255},
        {"ssh_signal": int(signal.SIGKILL)},
        {"missing_ssh": True},
    ],
)
def test_remote_unreachable_exit_mapped_to_75(tmp_path: Path, mode: dict) -> None:
    binary = harness.default_af_bin()
    home = tmp_path / "home"
    home.mkdir()
    local_state = tmp_path / "local_state"
    remote_home = tmp_path / "remote_home"
    remote_home.mkdir()
    remote_state = tmp_path / "remote_state"
    remote_state.mkdir()

    ssh_cfg: dict = {}
    if "ssh_exit" in mode:
        ssh_cfg["force_exit"] = mode["ssh_exit"]
    if "ssh_signal" in mode:
        ssh_cfg["force_signal"] = mode["ssh_signal"]
    fake_bin, log_path, _ = _make_fake_ssh(
        tmp_path, remote_home=remote_home, remote_state_root=remote_state, cfg=ssh_cfg
    )
    probe, _, behavior_path = _make_remote_probe(tmp_path)
    probe_cfg: dict = {}
    if "probe_exit" in mode:
        probe_cfg["exit_code"] = mode["probe_exit"]
    if "probe_signal" in mode:
        probe_cfg["kill_signal"] = mode["probe_signal"]
    behavior_path.write_text(json.dumps(probe_cfg), encoding="utf-8")

    env = _base_env(home, local_state, fake_bin=fake_bin)
    assert _run_af(
        binary,
        ["remote", "add", "vm", "--ssh", "afdesk@vm", "--af", str(probe)],
        cwd=tmp_path,
        env=env,
    ).returncode == 0

    run_env = env
    if mode.get("missing_ssh"):
        empty_bin = tmp_path / "empty_bin"
        empty_bin.mkdir()
        run_env = {**env, "PATH": str(empty_bin)}

    res = _run_af(binary, ["--remote", "vm", "abort", "--run", "01900000-0000-7000-8000-000000000001"], cwd=tmp_path, env=run_env)
    assert res.returncode == 75
    err_lines = [line for line in res.stderr.splitlines() if line.strip()]
    assert any(
        line == '{"error":"remote_unreachable","accepted":"unknown"}'
        for line in err_lines
    ), f"unexpected stderr: {res.stderr!r}"
    if not mode.get("missing_ssh"):
        assert len(_read_ssh_log(log_path)) == 1


def test_remote_verb_allowlist_and_rejections(tmp_path: Path) -> None:
    binary = harness.default_af_bin()
    home = tmp_path / "home"
    home.mkdir()
    local_state = tmp_path / "local_state"
    remote_home = tmp_path / "remote_home"
    remote_home.mkdir()
    remote_state = tmp_path / "remote_state"
    remote_state.mkdir()

    fake_bin, log_path, _ = _make_fake_ssh(
        tmp_path, remote_home=remote_home, remote_state_root=remote_state
    )
    probe, capture_path, _ = _make_remote_probe(tmp_path)
    env = _base_env(home, local_state, fake_bin=fake_bin)
    assert _run_af(
        binary,
        ["remote", "add", "vm", "--ssh", "afdesk@vm", "--af", str(probe)],
        cwd=tmp_path,
        env=env,
    ).returncode == 0

    for verb in ALLOWED_VERBS:
        res = _run_af(binary, ["--remote", "vm", verb, "--sample"], cwd=tmp_path, env=env)
        assert res.returncode == 0, f"{verb}: {res.stderr}"
        assert json.loads(capture_path.read_text(encoding="utf-8"))["argv"] == [verb, "--sample"]

    leading_proj = _run_af(
        binary,
        ["--remote", "vm", "--project", "p1", "status", "--board"],
        cwd=tmp_path,
        env=env,
    )
    assert leading_proj.returncode == 0, leading_proj.stderr
    assert json.loads(capture_path.read_text(encoding="utf-8"))["argv"] == [
        "--project",
        "p1",
        "status",
        "--board",
    ]
    calls_before_rejections = len(_read_ssh_log(log_path))
    assert calls_before_rejections == len(ALLOWED_VERBS) + 1

    for bad_argv in (
        ["scope", "exec", "--", "true"],
        ["work"],
        ["tools", "list"],
        ["unknown-verb"],
        ["remote", "list"],
        ["--version"],
        ["--project", "p1", "scope", "init"],
    ):
        res = _run_af(binary, ["--remote", "vm", *bad_argv], cwd=tmp_path, env=env)
        assert res.returncode == 2, f"{bad_argv}: rc={res.returncode} stderr={res.stderr}"
        assert "remote_verb_unsupported" in res.stderr, f"{bad_argv}: {res.stderr}"

    assert len(_read_ssh_log(log_path)) == calls_before_rejections


@pytest.mark.parametrize("leaf", ["worker-1", "role-pm-1", "role-orchestrator-1"])
def test_remote_in_scope_rejected_locally(tmp_path: Path, leaf: str) -> None:
    binary = harness.default_af_bin()
    home = tmp_path / "home"
    home.mkdir()
    local_state = tmp_path / "local_state"
    remote_home = tmp_path / "remote_home"
    remote_home.mkdir()
    remote_state = tmp_path / "remote_state"
    remote_state.mkdir()

    fake_bin, log_path, _ = _make_fake_ssh(
        tmp_path, remote_home=remote_home, remote_state_root=remote_state
    )
    probe, _, _ = _make_remote_probe(tmp_path)
    setup_env = _base_env(home, local_state, fake_bin=fake_bin)
    assert _run_af(
        binary,
        ["remote", "add", "vm", "--ssh", "afdesk@vm", "--af", str(probe)],
        cwd=tmp_path,
        env=setup_env,
    ).returncode == 0

    scoped_env = _base_env(
        home,
        local_state,
        fake_bin=fake_bin,
        extra={"AF_SCOPE_LEAF": leaf, "AF_HUMAN_SURFACE": "1"},
    )
    rc, _, err = _run_af_with_tty(
        binary,
        ["--remote", "vm", "status", "--all", "--board"],
        cwd=tmp_path,
        env=scoped_env,
        stdout_tty=True,
    )
    assert rc == 2, err
    assert "remote_from_scope" in err
    assert _read_ssh_log(log_path) == []


def test_remote_ci_with_tty_uses_no_pty_and_stays_ci(tmp_path: Path) -> None:
    binary = harness.default_af_bin()
    home = tmp_path / "home"
    home.mkdir()
    local_state = tmp_path / "local_state"
    remote_home = tmp_path / "remote_home"
    remote_home.mkdir()
    remote_state = tmp_path / "remote_state"
    remote_state.mkdir()

    fake_bin, log_path, _ = _make_fake_ssh(
        tmp_path, remote_home=remote_home, remote_state_root=remote_state
    )
    probe, capture_path, _ = _make_remote_probe(tmp_path)
    env = _base_env(home, local_state, fake_bin=fake_bin)
    assert _run_af(
        binary,
        ["remote", "add", "probe", "--ssh", "afdesk@vm", "--af", str(probe)],
        cwd=tmp_path,
        env=env,
    ).returncode == 0
    assert _run_af(
        binary,
        ["remote", "add", "real", "--ssh", "afdesk@vm", "--af", str(binary)],
        cwd=tmp_path,
        env=env,
    ).returncode == 0

    ci_env = _base_env(home, local_state, fake_bin=fake_bin, extra={"CI": "1"})
    rc, _, err = _run_af_with_tty(
        binary,
        ["--remote", "probe", "status"],
        cwd=tmp_path,
        env=ci_env,
        stdout_tty=True,
    )
    assert rc == 0, err
    logs = _read_ssh_log(log_path)
    assert len(logs) == 1
    assert "-T" in logs[0]["flags"]
    assert "-tt" not in logs[0]["flags"]
    assert json.loads(capture_path.read_text(encoding="utf-8"))["stdin_tty"] is False

    rc2, _, err2 = _run_af_with_tty(
        binary,
        ["--remote", "real", "hold", "--global", "--pause"],
        cwd=tmp_path,
        env=ci_env,
        stdout_tty=True,
    )
    assert rc2 == 2, err2
    assert "needs_human" in err2


def test_remote_human_pty_requires_both_stdin_and_stdout_tty(tmp_path: Path) -> None:
    binary = harness.default_af_bin()
    home = tmp_path / "home"
    home.mkdir()
    local_state = tmp_path / "local_state"
    remote_home = tmp_path / "remote_home"
    remote_home.mkdir()
    remote_state = tmp_path / "remote_state"
    remote_state.mkdir()

    fake_bin, log_path, _ = _make_fake_ssh(
        tmp_path, remote_home=remote_home, remote_state_root=remote_state
    )
    probe, capture_path, _ = _make_remote_probe(tmp_path)
    env = _base_env(home, local_state, fake_bin=fake_bin)
    assert _run_af(
        binary,
        ["remote", "add", "probe", "--ssh", "afdesk@vm", "--af", str(probe)],
        cwd=tmp_path,
        env=env,
    ).returncode == 0

    rc_both, _, err_both = _run_af_with_tty(
        binary,
        ["--remote", "probe", "status"],
        cwd=tmp_path,
        env=env,
        stdout_tty=True,
    )
    assert rc_both == 0, err_both
    logs = _read_ssh_log(log_path)
    assert "-tt" in logs[-1]["flags"]
    assert json.loads(capture_path.read_text(encoding="utf-8"))["stdin_tty"] is True

    rc_in_only, _, err_in_only = _run_af_with_tty(
        binary,
        ["--remote", "probe", "status"],
        cwd=tmp_path,
        env=env,
        stdout_tty=False,
    )
    assert rc_in_only == 0, err_in_only
    logs = _read_ssh_log(log_path)
    assert "-T" in logs[-1]["flags"]
    assert "-tt" not in logs[-1]["flags"]
    assert json.loads(capture_path.read_text(encoding="utf-8"))["stdin_tty"] is False


@pytest.mark.parametrize(
    "marker_env",
    [
        {"AF_HUMAN_SURFACE": "1"},
        {"AF_HOST_SESSION": "1"},
        {"CLAUDECODE": "1"},
        {"CODEX_THREAD_ID": "thread-1"},
    ],
)
def test_remote_human_marker_non_tty_is_not_human_remotely(
    tmp_path: Path, marker_env: dict[str, str]
) -> None:
    binary = harness.default_af_bin()
    home = tmp_path / "home"
    home.mkdir()
    local_state = tmp_path / "local_state"
    remote_home = tmp_path / "remote_home"
    remote_home.mkdir()
    remote_state = tmp_path / "remote_state"
    remote_state.mkdir()

    fake_bin, log_path, _ = _make_fake_ssh(
        tmp_path,
        remote_home=remote_home,
        remote_state_root=remote_state,
        cfg={"forward_host_markers": True},
    )
    probe, capture_path, _ = _make_remote_probe(tmp_path)
    env = _base_env(home, local_state, fake_bin=fake_bin)
    assert _run_af(
        binary,
        ["remote", "add", "probe", "--ssh", "afdesk@vm", "--af", str(probe)],
        cwd=tmp_path,
        env=env,
    ).returncode == 0
    assert _run_af(
        binary,
        ["remote", "add", "real", "--ssh", "afdesk@vm", "--af", str(binary)],
        cwd=tmp_path,
        env=env,
    ).returncode == 0

    marked_env = _base_env(home, local_state, fake_bin=fake_bin, extra=marker_env)
    res_probe = _run_af(binary, ["--remote", "probe", "status"], cwd=tmp_path, env=marked_env)
    assert res_probe.returncode == 0, res_probe.stderr
    logs = _read_ssh_log(log_path)
    assert "-T" in logs[-1]["flags"]
    assert "-tt" not in logs[-1]["flags"]
    assert not any("SendEnv" in tok for tok in logs[-1]["argv"])
    assert all(val is None for val in logs[-1]["seen_env_markers"].values())
    captured = json.loads(capture_path.read_text(encoding="utf-8"))
    assert captured["stdin_tty"] is False
    assert captured["env_af_human"] is None
    assert captured["env_host_session"] is None
    assert captured["env_claudecode"] is None
    assert captured["env_codex_thread_id"] is None

    res_real = _run_af(
        binary,
        ["--remote", "real", "hold", "--global", "--pause"],
        cwd=tmp_path,
        env=marked_env,
    )
    assert res_real.returncode == 2, res_real.stdout + res_real.stderr
    assert "needs_human" in res_real.stderr


def test_remote_concurrent_add_preserves_all_aliases(tmp_path: Path) -> None:
    binary = harness.default_af_bin()
    home = tmp_path / "home"
    home.mkdir()
    local_state = tmp_path / "local_state"
    env = _base_env(home, local_state)

    procs = [
        subprocess.Popen(
            [str(binary), "remote", "add", f"vm-{i}", "--ssh", f"afdesk@vm-{i}.tailnet"],
            cwd=tmp_path,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        for i in range(8)
    ]
    for proc in procs:
        out, err = proc.communicate(timeout=30)
        assert proc.returncode == 0, out + err

    listed = _run_af(binary, ["remote", "list"], cwd=tmp_path, env=env)
    assert listed.returncode == 0, listed.stderr
    aliases = {item["alias"] for item in json.loads(listed.stdout)["remotes"]}
    assert aliases == {f"vm-{i}" for i in range(8)}


def test_remote_zero_local_state_root_files_and_real_remote_execution(tmp_path: Path) -> None:
    binary = harness.default_af_bin()
    home = tmp_path / "home"
    home.mkdir()
    local_state = tmp_path / "local_state"
    local_state.mkdir()
    remote_home = tmp_path / "remote_home"
    remote_home.mkdir()
    remote_state = tmp_path / "remote_state"
    remote_state.mkdir()

    fake_bin, log_path, _ = _make_fake_ssh(
        tmp_path, remote_home=remote_home, remote_state_root=remote_state
    )
    env = _base_env(home, local_state, fake_bin=fake_bin)

    assert _run_af(
        binary,
        ["remote", "add", "real", "--ssh", "afdesk@vm", "--af", str(binary)],
        cwd=tmp_path,
        env=env,
    ).returncode == 0

    sr = _run_af(binary, ["--remote", "real", "state-root"], cwd=tmp_path, env=env)
    assert sr.returncode == 0, sr.stderr
    sr_json = json.loads(sr.stdout)
    assert sr_json["resolved"] == str(remote_state)

    sr_eq = _run_af(binary, ["--remote=real", "state-root"], cwd=tmp_path, env=env)
    assert sr_eq.returncode == 0, sr_eq.stderr
    assert json.loads(sr_eq.stdout)["resolved"] == str(remote_state)

    board = _run_af(binary, ["--remote", "real", "status", "--all", "--board"], cwd=tmp_path, env=env)
    assert board.returncode == 0, board.stderr
    assert isinstance(json.loads(board.stdout), dict)

    unknown = _run_af(binary, ["--remote", "nonexistent", "status"], cwd=tmp_path, env=env)
    assert unknown.returncode == 2
    assert "remote_not_found" in unknown.stderr
    assert len(_read_ssh_log(log_path)) == 3

    assert list(local_state.rglob("*")) == []
    assert not (home / ".local" / "state").exists()
