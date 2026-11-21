from __future__ import annotations

import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parent.parent
TOOLS_DIR = REPO_ROOT / "tools"


def _run_tool(script: str, *args: str, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(TOOLS_DIR / script), *args],
        cwd=cwd or REPO_ROOT,
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )


def _run_lint_diff(*args: str, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["sh", str(TOOLS_DIR / "lint-diff.sh"), *args],
        cwd=cwd or REPO_ROOT,
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )


def _git(repo: Path, *args: str) -> str:
    proc = subprocess.run(
        [
            "git",
            "-C",
            str(repo),
            "-c",
            "user.name=lint-test",
            "-c",
            "user.email=lint-test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            *args,
        ],
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    assert proc.returncode == 0, f"git {' '.join(args)} failed:\n{proc.stdout}\n{proc.stderr}"
    return proc.stdout.strip()


def _init_git_repo(root: Path) -> Path:
    root.mkdir(parents=True, exist_ok=True)
    _git(root, "init", "-q", "-b", "main")
    (root / "README.md").write_text("base\n", encoding="utf-8")
    _git(root, "add", "README.md")
    _git(root, "commit", "-q", "-m", "base")
    return root


@pytest.mark.parametrize(
    ("rule", "relpath", "source", "expected_line"),
    [
        ("NC-1", "a.rs", "fn f() {\n    // ---- Step 1 ----\n}\n", 2),
        ("NC-1", "a.py", "# ==== SECTION ====\nx = 1\n", 1),
        ("NC-1", "a.rs", "fn f() {\n    // Step 2: lock\n}\n", 2),
        ("NC-2", "a.rs", "/// helper docs\nfn helper() {}\n", 1),
        ("NC-2", "a.rs", "/// crate-internal\npub(crate) fn internal() {}\n", 1),
        ("NC-2", "a.rs", "pub struct S {\n    /// priv\n    x: i32,\n}\n", 2),
        ("NC-3", "a.rs", "fn f() {\n    // let x = 1;\n}\n", 2),
        ("NC-3", "a.rs", "// fn old() {\n", 1),
        ("NC-3", "a.rs", "fn f(ok: bool) {\n    // if (ok) {\n}\n", 2),
        ("NC-3", "a.py", "# assert x == 1\n", 1),
        ("NC-3", "a.py", "# x = 1\n", 1),
        ("NC-3", "a.ts", "// const x = foo()\n", 1),
        ("NC-3", "a.tsx", "export const C = () => <div></div>;\nconst z = <div>{/* <Old /> */}</div>;\n", 2),
        ("NC-4", "a.rs", "fn f() {\n    // IMPORTANT: must not call before lock\n}\n", 2),
        ("NC-4", "a.py", "# MUST NOT remove this guard\n", 1),
        ("NC-4", "a.sh", "#!/bin/sh\n# DO NOT REMOVE\n", 2),
        ("NC-4", "a.ts", "// too risky to change\n", 1),
        ("NC-4", "a.rs", "fn f() {\n    // fine for now\n}\n", 2),
        ("NC-4", "a.rs", "fn f() {\n    // CRITICAL: ordering\n}\n", 2),
        ("NC-5", "a.rs", "fn f() {\n    // workaround for #184\n}\n", 2),
        ("NC-5", "a.rs", "fn f() {\n    // fixed (#184 B7)\n}\n", 2),
        ("NC-5", "a.py", "# r2/3 cleanup\n", 1),
        ("NC-5", "a.ts", "// hack: temporary bypass\n", 1),
        ("NC-5", "a.ts", "// biome-ignore lint/correctness/noUnusedVariables: temp\n", 1),
        ("NC-5", "a.ts", "// biome-ignore-all lint/style/useConst: temp\n", 1),
        ("NC-5", "a.rs", "fn f() {}\n// Copyright note — hack: bypass\n", 2),
    ],
)
def test_nc_rejects_violations(
    tmp_path: Path, rule: str, relpath: str, source: str, expected_line: int
) -> None:
    target = tmp_path / relpath
    target.write_text(source, encoding="utf-8")
    res = _run_tool("lint-no-comments.py", "--files", str(target))
    assert res.returncode != 0, res.stderr
    assert f":{expected_line}: [{rule}]" in res.stderr, res.stderr
    if rule == "NC-4":
        assert "promote" in res.stderr.lower(), res.stderr


@pytest.mark.parametrize(
    ("relpath", "source"),
    [
        ("a.py", "#!/usr/bin/env python3\n# SPDX-License-Identifier: MIT\nx = 1\n"),
        ("a.sh", "#!/bin/sh\nset -eu\n"),
        ("a.sh", "#!/bin/sh\ncat <<'EOF'\n# ---- not a banner ----\nO'Brien\nEOF\necho ok\n"),
        ("a.rs", "// SPDX-License-Identifier: MIT\n//! Module contract.\npub fn api() {}\n"),
        (
            "a.rs",
            "fn f(fd: i32) {\n    // SAFETY: fd is valid and owned by this stack frame.\n    unsafe { libc::close(fd); }\n}\n",
        ),
        (
            "a.rs",
            "/// Public API contract.\n/// ```rust\n/// let x = 1;\n/// ```\npub fn api() {}\n",
        ),
        (
            "a.rs",
            "pub enum Kind {\n    /// Variant contract.\n    Alpha,\n    StructVar {\n        /// Field contract.\n        a: i32,\n    },\n}\n",
        ),
        ("a.rs", "pub unsafe trait Raw {\n    /// Trait method contract.\n    fn call(&self);\n}\n"),
        ("a.rs", "impl Drop for S {\n    /// Trait impl contract.\n    fn drop(&mut self) {}\n}\n"),
        (
            "a.rs",
            "/// if the lock is held, callers retry.\n/// for each item: wait.\npub fn prose() {}\n",
        ),
        ("a.rs", "// impl Drop releases lock cleanly\nfn f() {}\n"),
        ("a.py", "# assert invariant holds\nx = 1\n"),
        ("a.rs", "// SPEC CONTRACTS.md §6.2: kernel kernfs returns ENODEV as well as ENOENT\nfn f() {}\n"),
        ("a.rs", "// SPEC RFC 9110: trailer headers follow final chunk\nfn f() {}\n"),
        (
            "a.py",
            "try:\n    x = 1\nexcept Exception:  # noqa: BLE001 — hook boundary must never emit raw traceback\n    pass\n",
        ),
        ("a.ts", "// biome-ignore style/useConst: conditional reassignment in loop\nlet x = 1;\n"),
        ("a.tsx", "export const C = () => <div></div>;\nconst y = 10 / 2;\n"),
        ("a.rs", 'fn f() {\n    let s = r#"// ---- Step 1 ----\n// workaround for #184"#;\n    let _ = s;\n}\n'),
        ("a.py", 'MSG = "# assert x == 1\\n# IMPORTANT: fake"\n'),
        ("a.tsx", "const s = `// hack: ${1 + 2}`;\n"),
        ("a.sh", "#!/bin/sh\necho '# ==== not a banner ===='\n"),
    ],
)
def test_nc_allows_exemptions_and_string_literals(tmp_path: Path, relpath: str, source: str) -> None:
    target = tmp_path / relpath
    target.write_text(source, encoding="utf-8")
    res = _run_tool("lint-no-comments.py", "--files", str(target))
    assert res.returncode == 0, res.stderr


def test_nc_python_syntax_error_fails_fast(tmp_path: Path) -> None:
    target = tmp_path / "broken.py"
    target.write_text('x = "unclosed\n', encoding="utf-8")
    res = _run_tool("lint-no-comments.py", "--files", str(target))
    assert res.returncode != 0
    assert "[NC-SYNTAX]" in res.stderr, res.stderr


@pytest.mark.parametrize(
    ("rule", "relpath", "source", "expected_line"),
    [
        (
            "R-INV-1",
            "crates/af-cli/src/sample.rs",
            'fn f(dir: &OwnedFd) {\n    let _x = openat(\n        dir,\n        "x",\n        OFlags::WRONLY | OFlags::CREATE,\n        Mode::empty(),\n    );\n}\n',
            2,
        ),
        (
            "R-INV-1",
            "crates/af-cli/src/sample.rs",
            "const DIR_FLAGS: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY);\n",
            1,
        ),
        (
            "R-INV-1",
            "crates/af-cli/src/sample.rs",
            "fn ok() {\n    let _x = OFlags::RDONLY | OFlags::CLOEXEC;\n}\nconst BAD: OFlags = OFlags::RDONLY;\n",
            4,
        ),
        ("R-INV-2", "crates/af-cli/src/sample.rs", 'fn f() {\n    let _ = seams::fault("guard.started");\n}\n', 2),
        ("R-INV-2", "crates/af-cli/src/sample.rs", "fn f(fd: BorrowedFd) {\n    let _ = fsync(fd);\n}\n", 2),
        ("R-INV-2", "crates/af-cli/src/sample.rs", "fn f(fd: BorrowedFd) {\n    _ = fsync(fd);\n}\n", 2),
        ("R-INV-2", "crates/af-cli/src/sample.rs", "fn f(fd: BorrowedFd) {\n    let _r = fsync_dir(fd);\n}\n", 2),
        ("R-INV-2", "crates/af-cli/src/sample.rs", "fn f(fd: BorrowedFd) {\n    let _ = sync_all(fd);\n}\n", 2),
        (
            "R-INV-2",
            "crates/af-cli/src/sample.rs",
            'fn f(fd: BorrowedFd) {\n    let _ = write_owner_atomic_in_dir(fd, "x", b"y");\n}\n',
            2,
        ),
        ("R-INV-2", "crates/af-cli/src/sample.rs", "fn f(fd: BorrowedFd) {\n    let _ = kill_scope(fd);\n}\n", 2),
        ("R-INV-2", "crates/af-cli/src/sample.rs", "fn f(fd: BorrowedFd) {\n    let _ = reconcile_one_run(fd);\n}\n", 2),
        ("R-INV-2", "crates/af-cli/src/sample.rs", "fn f(fd: BorrowedFd) {\n    let _ = confirm_durable(fd);\n}\n", 2),
        ("R-INV-2", "crates/af-cli/src/sample.rs", "fn f(dir: &Dir) {\n    let _lock = dir.lock_timeout(wait).ok();\n}\n", 2),
        ("R-INV-2", "crates/af-cli/src/sample.rs", "fn f(a: i32, b: i32) {\n    let _ = (a, b);\n}\n", 2),
        ("R-INV-3", "crates/af-cli/src/foo.rs", 'fn f() -> std::io::Result<String> {\n    std::fs::read_to_string("/proc/locks")\n}\n', 2),
        ("R-INV-3", "crates/af-cli/src/foo.rs", 'const P: &str = "/proc/locks";\n', 1),
        ("R-INV-3", "crates/af-cli/src/foo.rs", 'fn f() -> std::io::Result<Vec<u8>> {\n    std::fs::read("/proc/self/mountinfo")\n}\n', 2),
        ("R-INV-3", "crates/af-cli/src/foo.rs", 'fn f() -> std::io::Result<String> {\n    std::fs::read_to_string("/proc/self/cgroup")\n}\n', 2),
        ("R-INV-3", "crates/af-cli/src/foo.rs", 'fn f(pid: u32) -> std::io::Result<String> {\n    std::fs::read_to_string(format!("/proc/{pid}/stat"))\n}\n', 2),
        ("R-INV-3", "crates/af-cli/src/foo.rs", 'fn f() -> std::io::Result<String> {\n    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")\n}\n', 2),
        ("R-INV-4", "crates/af-cli/src/sample.rs", "#[allow(dead_code)]\nfn unused() {}\n", 1),
        ("R-INV-4", "crates/af-cli/src/sample.rs", "#[expect(clippy::too_many_arguments)]\nfn many() {}\n", 1),
        ("R-INV-4", "crates/af-cli/src/sample.rs", '#[expect(dead_code, reason = "kept for later")]\nfn unused() {}\n', 1),
        ("R-INV-4", "crates/af-cli/src/sample.rs", '#[expect(unsafe_op_in_unsafe_fn, reason = "skip")]\nunsafe fn u() {}\n', 1),
        ("R-INV-4", "crates/af-cli/src/sample.rs", '#[expect(clippy::unwrap_used, reason = "skip")]\nfn u() {}\n', 1),
        ("R-INV-5", "crates/af-cli/src/sample.rs", "fn f(x: Option<i32>) -> i32 {\n    x.unwrap()\n}\n", 2),
        ("R-INV-5", "crates/af-cli/src/sample.rs", 'fn f() {\n    panic!("never in prod");\n}\n', 2),
        ("R-INV-5", "crates/af-cli/src/sample.rs", "fn f(fd: i32) {\n    unsafe { libc::close(fd); }\n}\n", 2),
        ("R-INV-5", "crates/af-cli/src/sample.rs", "fn f(fd: i32) {\n    foo(); // SAFETY: unrelated\n    unsafe { libc::close(fd); }\n}\n", 3),
        ("R-INV-5", "crates/af-cli/src/sample.rs", "fn f(fd: i32) {\n    // SAFETY: stale\n\n\n    unsafe { libc::close(fd); }\n}\n", 5),
        ("R-INV-5", "crates/af-cli/src/sample.rs", "fn f(fd: i32) {\n    unsafe\n    {\n        libc::close(fd);\n    }\n}\n", 2),
        ("R-INV-5", "crates/af-cli/src/sample.rs", "unsafe impl Send for Foo {}\n", 1),
        ("R-INV-5", "crates/af-cli/src/sample.rs", "#[cfg(not(test))]\nfn f(x: Option<i32>) -> i32 {\n    x.unwrap()\n}\n", 3),
        ("R-INV-5", "crates/af-cli/src/sample.rs", '#[cfg(any(target_os = "linux", test))]\nfn f(x: Option<i32>) -> i32 {\n    x.unwrap()\n}\n', 3),
        ("R-INV-5", "crates/af-cli/src/sample.rs", '#[cfg(any(feature = "test-seams", test))]\nfn f(x: Option<i32>) -> i32 {\n    x.unwrap()\n}\n', 3),
        ("R-INV-5", "crates/af-cli/src/sample.rs", "#[cfg_attr(test, allow(dead_code))]\nfn f(x: Option<i32>) -> i32 {\n    x.unwrap()\n}\n", 3),
    ],
)
def test_r_inv_rejects_violations(
    tmp_path: Path, rule: str, relpath: str, source: str, expected_line: int
) -> None:
    target = tmp_path / relpath
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(source, encoding="utf-8")
    res = _run_tool("lint-rust-invariants.py", "--repo", str(tmp_path), "--files", relpath)
    assert res.returncode != 0, res.stderr
    assert f":{expected_line}: [{rule}]" in res.stderr, res.stderr


@pytest.mark.parametrize(
    ("relpath", "source"),
    [
        (
            "crates/af-cli/src/sample.rs",
            'fn f(dir: &OwnedFd) -> Result<(), Error> {\n    let _fd = openat(dir, "x", OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())?;\n    Ok(())\n}\n',
        ),
        (
            "crates/af-cli/src/sample.rs",
            "const F: OFlags = OFlags::CLOEXEC.union(OFlags::RDONLY | OFlags::DIRECTORY);\nconst G: OFlags = (OFlags::RDONLY | OFlags::NOFOLLOW) | OFlags::CLOEXEC;\n",
        ),
        (
            "crates/af-cli/src/sample.rs",
            'fn f() -> Result<(), (String, i32)> {\n    seams::fault("guard.started")?;\n    if c { sync_all(f)?; } foo().ok();\n    let _ = writeln!(io::stderr(), "err");\n    Ok(())\n}\n',
        ),
        (
            "crates/af-cli/src/control.rs",
            'fn f() -> std::io::Result<String> {\n    std::fs::read_to_string("/proc/locks")\n}\n',
        ),
        (
            "crates/af-cli/src/managed.rs",
            'fn f() -> std::io::Result<String> {\n    std::fs::read_to_string("/proc/self/stat")\n}\n',
        ),
        (
            "crates/af-cli/src/sample.rs",
            'fn err_msg() -> String {\n    format!("cannot read /proc/locks: permission denied")\n}\n',
        ),
        (
            "crates/af-cli/src/sample.rs",
            '#[expect(clippy::unnecessary_cast, reason = "Darwin st_dev is i32 while Linux is u64")]\nfn cast_dev(d: u64) -> u64 { d as u64 }\n',
        ),
        (
            "crates/af-cli/src/sample.rs",
            "fn f(fd: i32) {\n    let q = '\\'';\n    let _ = q;\n    // SAFETY: fd is valid and owned by this stack frame.\n    unsafe { libc::close(fd); }\n}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn ok() -> [u8; 4] {\n        let x = Some(1).unwrap();\n        if x == 0 { panic!(\"test\"); }\n        [0; 4]\n    }\n}\n",
        ),
        (
            "crates/af-cli/src/sample.rs",
            "#![cfg(test)]\nuse std::fs;\nfn helper() {\n    let _ = Some(1).unwrap();\n}\n",
        ),
        (
            "crates/af-cli/src/sample.rs",
            '#[cfg(all(test, target_os = "linux"))]\nfn linux_test() {\n    let _ = Some(1).unwrap();\n}\n',
        ),
    ],
)
def test_r_inv_allows_valid_code(tmp_path: Path, relpath: str, source: str) -> None:
    target = tmp_path / relpath
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(source, encoding="utf-8")
    res = _run_tool("lint-rust-invariants.py", "--repo", str(tmp_path), "--files", relpath)
    assert res.returncode == 0, res.stderr


def test_r_inv_crlf_offset_accuracy(tmp_path: Path) -> None:
    target = tmp_path / "crates" / "af-cli" / "src" / "crlf.rs"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes(b'fn ok() {}\r\n#[expect(clippy::unnecessary_cast, reason = "crlf")]\r\nfn c(x: u64) -> u64 { x as u64 }\r\n')
    res = _run_tool("lint-rust-invariants.py", "--repo", str(tmp_path), "--files", "crates/af-cli/src/crlf.rs")
    assert res.returncode == 0, res.stderr


@pytest.mark.parametrize(
    ("rule", "relpath", "source", "expected_line"),
    [
        ("PY-GUARD-1", "tests/test_sample.py", 'import pytest\n\n@pytest.mark.skip("flaky")\ndef test_x():\n    assert True\n', 3),
        ("PY-GUARD-1", "tests/test_sample.py", 'import pytest as pt\n\ndef test_x():\n    pt.skip("alias")\n', 4),
        ("PY-GUARD-1", "tests/test_sample.py", 'import pytest\n\ndef test_x():\n    raise pytest.skip.Exception("exc")\n', 4),
        ("PY-GUARD-1", "tests/test_sample.py", 'import unittest\n\ndef test_x():\n    raise unittest.SkipTest("exc")\n', 4),
        ("PY-GUARD-1", "tests/test_sample.py", 'import unittest\n\n@unittest.expectedFailure\ndef test_x():\n    assert False\n', 3),
        ("PY-GUARD-1", "tests/test_sample.py", 'from _pytest.outcomes import skip\n\ndef test_x():\n    skip("outcome")\n', 4),
        ("PY-GUARD-1", "tests/test_sample.py", 'import pytest\n\ndef test_x():\n    pytest.xfail("todo")\n', 4),
        ("PY-GUARD-1", "tests/test_sample.py", 'import pytest\n\ndef test_x():\n    pytest.importorskip("missing")\n', 4),
        (
            "PY-GUARD-2",
            "tests/afdesk/test_reconcile.py",
            'def test_leak(ctx, rid):\n    (ctx.common / "agent-flow" / "runs" / rid / "test.lock.owner").write_text("{}")\n',
            2,
        ),
        (
            "PY-GUARD-2",
            "tests/afdesk/test_try.py",
            'def test_try(ctx, rid):\n    try:\n        p = ctx.common / "agent-flow" / "runs" / rid / "ledger.jsonl"\n    finally:\n        p.write_text("x")\n',
            5,
        ),
        (
            "PY-GUARD-2",
            "tests/afdesk/test_if.py",
            'def test_if(ctx, rid):\n    if True:\n        p = ctx.common / "agent-flow" / "runs" / rid / "abort.intent"\n    p.write_text("x")\n',
            4,
        ),
        (
            "PY-GUARD-2",
            "tests/afdesk/test_inline.py",
            'import subprocess, sys\n\ndef test_inline(p):\n    subprocess.run([sys.executable, "-c", "open(p + \'/ledger.jsonl\', \'a\').write(\'x\')"])\n',
            4,
        ),
        (
            "PY-GUARD-2",
            "tests/afdesk/test_argv.py",
            'import subprocess, sys\n\ndef test_argv(run_dir):\n    subprocess.run([sys.executable, "-c", "import sys; open(sys.argv[1], \'w\').write(\'x\')", str(run_dir / "ledger.jsonl")])\n',
            4,
        ),
        (
            "PY-GUARD-2",
            "tests/afdesk/test_shell_true.py",
            'import subprocess\n\ndef test_sh(run_dir):\n    subprocess.run(f"rm -f {run_dir}/abort.intent", shell=True)\n',
            4,
        ),
        (
            "PY-GUARD-2",
            "tests/afdesk/test_os_system.py",
            'import os\n\ndef test_sys(run_dir):\n    os.system(f"echo x > {run_dir}/guard.pid")\n',
            4,
        ),
        (
            "PY-GUARD-2",
            "tests/afdesk/test_cli_rm.py",
            'import subprocess\n\ndef test_rm(run_dir):\n    subprocess.run(["rm", "-f", str(run_dir / "abort.intent")])\n',
            4,
        ),
        (
            "PY-GUARD-2",
            "tests/afdesk/test_bash_lc.py",
            'import subprocess\n\ndef test_bash():\n    subprocess.run(["bash", "-lc", "echo x >> ledger.jsonl"])\n',
            4,
        ),
        (
            "PY-GUARD-2",
            "tests/afdesk/test_builtins_open.py",
            'import builtins\n\ndef test_open(ctx):\n    builtins.open(ctx.common / ".agent-flow" / "state.json", "w")\n',
            4,
        ),
        (
            "PY-GUARD-2",
            "tests/afdesk/test_path_open.py",
            'from pathlib import Path\n\ndef test_open(ctx):\n    Path.open(ctx.common / "ledger.jsonl", "w")\n',
            4,
        ),
        ("PY-GUARD-3", "tests/test_sample.py", "def f():\n    try:\n        return 1\n    except:\n        return 0\n", 4),
        ("PY-GUARD-3", "tests/test_sample.py", "def f():\n    try:\n        return 1\n    except Exception:\n        pass\n", 4),
        ("PY-GUARD-3", "tests/test_sample.py", "def f():\n    try:\n        return 1\n    except Exception:\n        return None\n", 4),
        ("PY-GUARD-3", "tests/test_sample.py", "import sys  # noqa: E402\n", 1),
        ("PY-GUARD-3", "tests/test_sample.py", "x = 1  # noqa\n", 1),
        ("PY-GUARD-3", "tests/test_sample.py", "x: list[int] = [None]  # type: ignore[list-item]\n", 1),
    ],
)
def test_py_guard_rejects_violations(
    tmp_path: Path, rule: str, relpath: str, source: str, expected_line: int
) -> None:
    target = tmp_path / relpath
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(source, encoding="utf-8")
    res = _run_tool("lint-python-guards.py", "--repo", str(tmp_path), "--files", relpath)
    assert res.returncode != 0, res.stderr
    assert f":{expected_line}: [{rule}]" in res.stderr, res.stderr


@pytest.mark.parametrize(
    ("relpath", "source"),
    [
        (
            "tests/test_sample.py",
            'import pytest\n\n@pytest.mark.parametrize("line", ["12 passed, 1 xfailed in 3.21s", "@pytest.mark.skip"])\ndef test_msg(line):\n    assert line\n',
        ),
        (
            "tests/afdesk/test_clean.py",
            'import subprocess\n\ndef test_ok(tmp_path, harness, rid):\n    (tmp_path / "work" / "notes.txt").write_text("ok")\n    (tmp_path / ".agent-flow-scratch" / "handoff.json").write_text("{}")\n    (tmp_path / ".agent-flow" / "profiles" / "p.yaml").write_text("id: p")\n    s = "ledger.jsonl".replace("ledger.jsonl", "ok")\n    items = ["claims"]; items.remove("claims")\n    subprocess.run(["sh", "-c", "cat ledger.jsonl 2>/dev/null"])\n    harness.run_af(["abort", "--run", rid])\n    assert s == "ok"\n',
        ),
        (
            "tests/afdesk/test_reassign.py",
            'def test_reassign(ctx, rid, tmp_path):\n    p = ctx.common / "agent-flow" / "runs" / rid / "ledger.jsonl"\n    if True:\n        p = tmp_path / "safe.txt"\n        p.write_text("ok")\n',
        ),
        (
            "tests/test_sample.py",
            "def f():\n    try:\n        return 1\n    except ProcessLookupError:\n        pass\n    except Exception:  # noqa: BLE001 — hook boundary must never emit raw traceback\n        return 0\n",
        ),
        (
            "tests/test_sample.py",
            "x: int = 1  # noqa: ASYNC100 — async boundary rule\ny: dict[str, int] = {}  # type: ignore[assignment, arg-type] — fixed-width slot sentinel\n",
        ),
    ],
)
def test_py_guard_allows_valid_code(tmp_path: Path, relpath: str, source: str) -> None:
    target = tmp_path / relpath
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(source, encoding="utf-8")
    res = _run_tool("lint-python-guards.py", "--repo", str(tmp_path), "--files", relpath)
    assert res.returncode == 0, res.stderr


def test_lint_diff_staged_repo_spaces_and_hunk_headers(tmp_path: Path) -> None:
    repo = _init_git_repo(tmp_path / "repo")

    crates_dir = repo / "crates" / "af-cli" / "src"
    crates_dir.mkdir(parents=True)
    rust_file = crates_dir / "legacy.rs"
    rust_file.write_text(
        "// ---- Pre-existing legacy banner ----\n#[allow(dead_code)]\nfn pre_existing() {}\n",
        encoding="utf-8",
    )
    legacy_test = repo / "tests" / "test_legacy.py"
    legacy_test.parent.mkdir(parents=True)
    legacy_test.write_text('import pytest\n\n@pytest.mark.skip("legacy")\ndef test_old():\n    assert True\n', encoding="utf-8")
    afdesk_existing = repo / "tests" / "afdesk" / "test_existing_p6.py"
    afdesk_existing.parent.mkdir(parents=True)
    afdesk_existing.write_text(
        'def test_preexisting(ctx, rid):\n    (ctx.common / "agent-flow" / "runs" / rid / "test.lock.owner").write_text("{}")\n',
        encoding="utf-8",
    )
    _git(repo, "add", "crates/af-cli/src/legacy.rs", "tests/test_legacy.py", "tests/afdesk/test_existing_p6.py")
    _git(repo, "commit", "-q", "-m", "legacy baseline")
    base_sha = _git(repo, "rev-parse", "HEAD")

    spaced_dir = repo / "dir with space"
    spaced_dir.mkdir()
    (spaced_dir / "clean file.py").write_text("def ok() -> int:\n    return 1\n", encoding="utf-8")
    rust_file.write_text(
        "// ---- Pre-existing legacy banner ----\n#[allow(dead_code)]\nfn pre_existing() {}\n\npub fn clean_added() -> i32 {\n    42\n}\n",
        encoding="utf-8",
    )
    afdesk_existing.write_text(
        'def test_preexisting(ctx, rid):\n    (ctx.common / "agent-flow" / "runs" / rid / "test.lock.owner").write_text("{}")\n\ndef test_clean() -> None:\n    assert True\n',
        encoding="utf-8",
    )
    (repo / "README.md").write_text("base\n++ b/fake.py\n", encoding="utf-8")
    _git(repo, "add", "dir with space/clean file.py", "crates/af-cli/src/legacy.rs", "tests/afdesk/test_existing_p6.py", "README.md")

    staged_pass = _run_lint_diff("--repo", str(repo), "--staged")
    assert staged_pass.returncode == 0, staged_pass.stderr

    _git(repo, "commit", "-q", "-m", "clean change")
    clean_sha = _git(repo, "rev-parse", "HEAD")

    repo_pass = _run_lint_diff("--repo", str(repo), f"{base_sha}..{clean_sha}")
    assert repo_pass.returncode == 0, repo_pass.stderr

    bad_afdesk = repo / "tests" / "afdesk" / "test_bad_p6.py"
    bad_afdesk.write_text(
        'def test_bad(ctx, rid):\n    (ctx.common / "agent-flow" / "runs" / rid / "test.lock.owner").write_text("{}")\n',
        encoding="utf-8",
    )
    rust_bad = crates_dir / "bad.rs"
    rust_bad.write_text(
        '// ---- Step 1 ----\nfn f(d: &OwnedFd) {\n    let _ = openat(d, "x", OFlags::RDONLY, Mode::empty());\n}\n',
        encoding="utf-8",
    )
    legacy_test.write_text(
        'import pytest\n\n@pytest.mark.skip("legacy")\ndef test_old():\n    assert True\n\ndef test_new():\n    pytest.skip("new")\n',
        encoding="utf-8",
    )
    _git(repo, "add", "tests/afdesk/test_bad_p6.py", "crates/af-cli/src/bad.rs", "tests/test_legacy.py")

    staged_fail = _run_lint_diff("--repo", str(repo), "--staged")
    assert staged_fail.returncode != 0
    assert "tests/afdesk/test_bad_p6.py:2: [PY-GUARD-2]" in staged_fail.stderr, staged_fail.stderr
    assert "tests/test_legacy.py:8: [PY-GUARD-1]" in staged_fail.stderr, staged_fail.stderr
    assert "crates/af-cli/src/bad.rs:1: [NC-1]" in staged_fail.stderr, staged_fail.stderr
    assert "crates/af-cli/src/bad.rs:3: [R-INV-1]" in staged_fail.stderr, staged_fail.stderr

    _git(repo, "commit", "-q", "-m", "bad p6 rust and skip")
    bad_sha = _git(repo, "rev-parse", "HEAD")

    repo_fail = _run_lint_diff("--repo", str(repo), f"{clean_sha}..{bad_sha}")
    assert repo_fail.returncode != 0
    assert "[PY-GUARD-2]" in repo_fail.stderr, repo_fail.stderr
    assert "[PY-GUARD-1]" in repo_fail.stderr, repo_fail.stderr
    assert "[NC-1]" in repo_fail.stderr, repo_fail.stderr
    assert "[R-INV-1]" in repo_fail.stderr, repo_fail.stderr


def test_lint_diff_afdesk_skip_enforced_even_outside_diff_hunk(tmp_path: Path) -> None:
    repo = _init_git_repo(tmp_path / "repo")
    afdesk_file = repo / "tests" / "afdesk" / "test_existing.py"
    afdesk_file.parent.mkdir(parents=True)
    afdesk_file.write_text(
        'import pytest\n\n@pytest.mark.skip("preexisting")\ndef test_s():\n    assert True\n',
        encoding="utf-8",
    )
    _git(repo, "add", "tests/afdesk/test_existing.py")
    _git(repo, "commit", "-q", "-m", "add afdesk file")
    base_sha = _git(repo, "rev-parse", "HEAD")

    (repo / "README.md").write_text("unrelated touch\n", encoding="utf-8")
    _git(repo, "add", "README.md")
    _git(repo, "commit", "-q", "-m", "touch readme")
    head_sha = _git(repo, "rev-parse", "HEAD")

    res = _run_lint_diff("--repo", str(repo), f"{base_sha}..{head_sha}")
    assert res.returncode != 0
    assert "tests/afdesk/test_existing.py:3: [PY-GUARD-1]" in res.stderr, res.stderr


def test_local_ci_lint_static_merge_base_and_missing_ref_fail_closed(tmp_path: Path) -> None:
    repo = _init_git_repo(tmp_path / "repo")
    tools = repo / "tools"
    tools.mkdir()
    for name in (
        "local-ci.sh",
        "local-ci-lib.sh",
        "lint-diff.sh",
        "lint_diff_lib.py",
        "lint_rust_lex.py",
        "lint-no-comments.py",
        "lint-rust-invariants.py",
        "lint-python-guards.py",
    ):
        shutil.copy2(TOOLS_DIR / name, tools / name)
    tests_dir = repo / "tests"
    tests_dir.mkdir()
    shutil.copy2(REPO_ROOT / "tests" / "pyproject.toml", tests_dir / "pyproject.toml")
    shutil.copy2(REPO_ROOT / "tests" / "uv.lock", tests_dir / "uv.lock")
    (tests_dir / "test_lint_gates.py").write_text("def test_stub() -> None:\n    assert True\n", encoding="utf-8")
    _git(repo, "add", ".")
    _git(repo, "commit", "-q", "-m", "seed tools")
    _git(repo, "update-ref", "refs/remotes/origin/main", "HEAD")

    _git(repo, "checkout", "-q", "-b", "feat/clean")
    (repo / "notes.py").write_text("x = 1\n", encoding="utf-8")
    _git(repo, "add", "notes.py")
    _git(repo, "commit", "-q", "-m", "clean feature")

    _git(repo, "checkout", "-q", "main")
    (repo / "upstream.py").write_text("# ---- upstream banner ----\ny = 2\n", encoding="utf-8")
    _git(repo, "add", "upstream.py")
    _git(repo, "commit", "-q", "-m", "upstream advance")
    _git(repo, "update-ref", "refs/remotes/origin/main", "HEAD")
    _git(repo, "checkout", "-q", "feat/clean")

    venv_link = tests_dir / ".venv"
    if (REPO_ROOT / "tests" / ".venv").exists() and not venv_link.exists():
        venv_link.symlink_to(REPO_ROOT / "tests" / ".venv")

    ok = subprocess.run(
        ["sh", "tools/local-ci.sh", "lint-static"],
        cwd=repo,
        capture_output=True,
        text=True,
        timeout=60,
        check=False,
    )
    assert ok.returncode == 0, ok.stdout + ok.stderr
    assert "| lint-static | pass |" in ok.stdout, ok.stdout

    missing_ref = subprocess.run(
        ["sh", "tools/local-ci.sh", "lint-static"],
        cwd=repo,
        env={**os.environ, "LINT_BASE": "refs/heads/does-not-exist"},
        capture_output=True,
        text=True,
        timeout=60,
        check=False,
    )
    assert missing_ref.returncode == 0, missing_ref.stdout + missing_ref.stderr
    assert "| lint-static | partial |" in missing_ref.stdout, missing_ref.stdout
    assert "base ref refs/heads/does-not-exist not found" in missing_ref.stdout, missing_ref.stdout

    (repo / "bad.py").write_text("# ---- added banner ----\n", encoding="utf-8")
    _git(repo, "add", "bad.py")
    _git(repo, "commit", "-q", "-m", "violating commit")
    failing_ci = subprocess.run(
        ["sh", "tools/local-ci.sh", "lint-static"],
        cwd=repo,
        capture_output=True,
        text=True,
        timeout=60,
        check=False,
    )
    assert failing_ci.returncode != 0, failing_ci.stdout + failing_ci.stderr
    assert "| lint-static | fail |" in failing_ci.stdout, failing_ci.stdout


def test_lint_diff_lib_head_parsing_and_missing_blob_fail_closed(tmp_path: Path) -> None:
    import importlib.util

    spec = importlib.util.spec_from_file_location("lint_diff_lib", TOOLS_DIR / "lint_diff_lib.py")
    assert spec is not None and spec.loader is not None
    lint_diff_lib = importlib.util.module_from_spec(spec)
    sys.modules["lint_diff_lib"] = lint_diff_lib
    spec.loader.exec_module(lint_diff_lib)

    assert lint_diff_lib.parse_diff_head("origin/main..") == "HEAD"
    assert lint_diff_lib.parse_diff_head("origin/main...") == "HEAD"
    assert lint_diff_lib.parse_diff_head("a..b") == "b"
    assert lint_diff_lib.parse_diff_head("main") is None

    repo = _init_git_repo(tmp_path / "repo")
    with pytest.raises(RuntimeError, match="missing git blob"):
        lint_diff_lib.read_git_blobs(repo, [("nonexistent.py", "HEAD")])
