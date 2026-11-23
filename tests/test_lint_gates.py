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


@pytest.mark.parametrize(
    ("filename", "source", "expected_line"),
    [
        (
            "struct_leak.rs",
            (
                "pub struct S {\n"
                "    #[cfg(test)]\n"
                "    a: u8\n"
                "}\n"
                "pub fn prod_after_struct(c: bool, x: Option<u8>) -> u8 {\n"
                "    if c { x.unwrap() } else { 0 }\n"
                "}\n"
            ),
            6,
        ),
        (
            "enum_leak.rs",
            (
                "#[cfg(test)]\n"
                "pub enum TestOnlyEnum<T, U> {\n"
                '    A = { panic!("test"); 0 },\n'
                "}\n"
                "pub enum E {\n"
                "    #[cfg(test)]\n"
                "    Var\n"
                "}\n"
                "pub fn prod_after_enum(c: bool, x: Option<u8>) -> u8 {\n"
                "    if c { x.unwrap() } else { 0 }\n"
                "}\n"
            ),
            10,
        ),
        (
            "arm_brace.rs",
            (
                "pub fn f(v: u8, x: Option<u8>) -> u8 {\n"
                "    match v {\n"
                "        #[cfg(test)]\n"
                "        0 => 1,\n"
                "        _ => {\n"
                "            x.unwrap()\n"
                "        }\n"
                "    }\n"
                "}\n"
            ),
            6,
        ),
        (
            "arm_next.rs",
            (
                "pub fn f(v: u8) -> u8 {\n"
                "    match v {\n"
                "        #[cfg(test)]\n"
                "        0 => 1\n"
                "    }\n"
                "}\n"
                "pub fn prod_after_match(c: bool, d: bool, x: Option<u8>) -> u8 {\n"
                "    if c {\n"
                "        if d {\n"
                "            x.unwrap()\n"
                "        } else {\n"
                "            0\n"
                "        }\n"
                "    } else {\n"
                "        0\n"
                "    }\n"
                "}\n"
            ),
            10,
        ),
        (
            "bracket_leak.rs",
            (
                "pub fn prod_after_bracket(x: Option<u8>) -> [u8; 1] {\n"
                "    let _arr = [#[cfg(test)] 1];\n"
                "    [{\n"
                "        x.unwrap()\n"
                "    }]\n"
                "}\n"
            ),
            4,
        ),
    ],
)
def test_r4_rust_cfg_test_struct_enum_and_match_arm_no_leak(
    tmp_path: Path, filename: str, source: str, expected_line: int
) -> None:
    rs_file = tmp_path / filename
    rs_file.write_text(source, encoding="utf-8")
    res = _run_tool("lint-rust-invariants.py", "--repo", str(tmp_path), "--files", str(rs_file))
    assert res.returncode != 0
    assert f"{filename}:{expected_line}: [R-INV-5]" in res.stderr
    assert sum(1 for ln in res.stderr.splitlines() if "[R-INV-" in ln) == 1


def test_r4_rust_match_arrow_raii_guard_qualifiers_and_tokio(tmp_path: Path) -> None:
    clean_rs = tmp_path / "crates" / "af-cli" / "src" / "clean_r4.rs"
    clean_rs.parent.mkdir(parents=True)
    clean_rs.write_text(
        "fn handle(res: Result<(), ()>, dir: &Dir, wait: u64) {\n"
        "    match res {\n"
        "        Ok(_) => { ok(); }\n"
        "        _ => kill_scope(0),\n"
        "    }\n"
        "    let _guard = match dir.lock_timeout(wait) {\n"
        "        Ok(g) => g,\n"
        "        Err(_) => return,\n"
        "    };\n"
        "}\n"
        "#[cfg(test)]\n"
        "pub const unsafe fn generic_helper<T, U>(x: Option<T>, _u: U) -> T\n"
        "where\n"
        "    T: Clone,\n"
        "    U: Copy,\n"
        "{\n"
        "    x.unwrap()\n"
        "}\n"
        '#[tokio::test(flavor = "multi_thread")]\n'
        "async fn async_test(x: Option<u8>) {\n"
        "    x.unwrap();\n"
        "}\n",
        encoding="utf-8",
    )
    r_clean = _run_tool("lint-rust-invariants.py", "--repo", str(tmp_path), "--files", str(clean_rs))
    assert r_clean.returncode == 0, r_clean.stderr

    bad_rs = tmp_path / "crates" / "af-cli" / "src" / "bad_r4.rs"
    bad_rs.write_text(
        "fn bad(dir: &Dir, wait: u64) {\n"
        "    _ = kill_scope(0);\n"
        "    let _ = dir.lock_timeout(wait);\n"
        "    let _ = match dir.lock_timeout(wait) { Ok(g) => g, Err(_) => return };\n"
        "}\n",
        encoding="utf-8",
    )
    r_bad = _run_tool("lint-rust-invariants.py", "--repo", str(tmp_path), "--files", str(bad_rs))
    assert r_bad.returncode != 0
    assert "bad_r4.rs:2: [R-INV-2]" in r_bad.stderr
    assert "bad_r4.rs:3: [R-INV-2]" in r_bad.stderr
    assert "bad_r4.rs:4: [R-INV-2]" in r_bad.stderr


@pytest.mark.parametrize(
    "expect_attr",
    [
        '#[expect(unused, reason = "masking unused_must_use")]',
        '#[expect(warnings, reason = "masking all")]',
        '#[expect(clippy::correctness, reason = "masking correctness")]',
        '#[expect(clippy::suspicious, reason = "masking suspicious")]',
        '#[expect(clippy::restriction, reason = "masking unwrap")]',
        '#[expect(clippy::all, reason = "too broad")]',
        '#[expect(clippy::too_many_arguments, reason = "   ")]',
    ],
)
def test_r3_r_inv_4_bans_lint_groups_and_blank_reason(tmp_path: Path, expect_attr: str) -> None:
    target = tmp_path / "crates" / "af-cli" / "src" / "supp.rs"
    target.parent.mkdir(parents=True)
    target.write_text(f"{expect_attr}\nfn helper() {{}}\n", encoding="utf-8")
    res = _run_tool("lint-rust-invariants.py", "--repo", str(tmp_path), "--files", str(target))
    assert res.returncode != 0
    assert "[R-INV-4]" in res.stderr


@pytest.mark.parametrize(
    ("comment_line", "should_pass"),
    [
        ("// biome-ignore lint/suspicious/noDoubleEquals: legacy cmp", False),
        ("// biome-ignore lint: whole lint category", False),
        ("// biome-ignore lint/style: missing rule", False),
        ("// biome-ignore lint/style/useConst:    ", False),
        ("// biome-ignore lint/correctness/noUnusedVariables: unused", False),
        ("// biome-ignore lint/nursery/noFloatingPromises: async", False),
        ("// biome-ignore lint/style/useConst: loop reassignment requires let", True),
        ("// biome-ignore complexity/noForEach: imperative mutation clearer", True),
    ],
)
def test_r3_biome_ignore_strict_allowlist(
    tmp_path: Path, comment_line: str, should_pass: bool
) -> None:
    target = tmp_path / "app.ts"
    target.write_text(f"{comment_line}\nexport const x = 1;\n", encoding="utf-8")
    res = _run_tool("lint-no-comments.py", "--repo", str(tmp_path), "--files", str(target))
    if should_pass:
        assert res.returncode == 0, res.stderr
    else:
        assert res.returncode != 0
        assert "[NC-5]" in res.stderr


def test_r3_no_comments_sh_heredoc_and_rust_raw_bytes(tmp_path: Path) -> None:
    sh_herestr = tmp_path / "herestr.sh"
    sh_herestr.write_text(
        '#!/bin/sh\ncat <<< "$var"\n# ---- leaked after herestr ----\n',
        encoding="utf-8",
    )
    r_herestr = _run_tool("lint-no-comments.py", "--repo", str(tmp_path), "--files", str(sh_herestr))
    assert r_herestr.returncode != 0
    assert "herestr.sh:3: [NC-1]" in r_herestr.stderr

    sh_arith = tmp_path / "arith.sh"
    sh_arith.write_text(
        "#!/bin/sh\nval=$((a << b))\n# ---- leaked after arith ----\n",
        encoding="utf-8",
    )
    r_arith = _run_tool("lint-no-comments.py", "--repo", str(tmp_path), "--files", str(sh_arith))
    assert r_arith.returncode != 0
    assert "arith.sh:3: [NC-1]" in r_arith.stderr

    sh_heredoc = tmp_path / "heredoc.sh"
    sh_heredoc.write_text(
        "#!/bin/sh\n"
        "cat <<'EOF'\n"
        "# ---- allowed inside heredoc ----\n"
        "EOF\n"
        "# ---- leaked banner ----\n",
        encoding="utf-8",
    )
    sh_res = _run_tool("lint-no-comments.py", "--repo", str(tmp_path), "--files", str(sh_heredoc))
    assert sh_res.returncode != 0
    assert "heredoc.sh:5: [NC-1]" in sh_res.stderr
    assert "heredoc.sh:3:" not in sh_res.stderr

    rs_file = tmp_path / "raw.rs"
    rs_file.write_bytes(
        b'pub fn ok() -> (&[u8], &core::ffi::CStr) {\n'
        b'    (br#"// ---- byte raw ----"#, cr#"// ---- c raw ----"#)\n'
        b"}\n"
        b"/* ok\rstill\x0cinside */\n"
        b"// ---- real banner ----\n"
        b"fn prod() { x.unwrap(); }\n"
    )
    rs_res = _run_tool("lint-no-comments.py", "--repo", str(tmp_path), "--files", str(rs_file))
    assert rs_res.returncode != 0
    assert "raw.rs:5: [NC-1]" in rs_res.stderr
    r_inv_res = _run_tool("lint-rust-invariants.py", "--repo", str(tmp_path), "--files", str(rs_file))
    assert r_inv_res.returncode != 0
    assert "raw.rs:6: [R-INV-5]" in r_inv_res.stderr


def test_r3_py_guard_1_bypasses_and_py_guard_3_noqa_variants(tmp_path: Path) -> None:
    skip_test = tmp_path / "test_skiptest.py"
    skip_test.write_text(
        "from unittest import SkipTest\n\ndef test_a() -> None:\n    raise SkipTest\n",
        encoding="utf-8",
    )
    r1 = _run_tool("lint-python-guards.py", "--repo", str(tmp_path), "--files", str(skip_test))
    assert r1.returncode != 0 and "[PY-GUARD-1]" in r1.stderr

    mark_alias = tmp_path / "test_mark_alias.py"
    mark_alias.write_text(
        'from pytest import mark as m\n\n@m.skip("nope")\ndef test_b() -> None:\n    assert True\n',
        encoding="utf-8",
    )
    r2 = _run_tool("lint-python-guards.py", "--repo", str(tmp_path), "--files", str(mark_alias))
    assert r2.returncode != 0 and "[PY-GUARD-1]" in r2.stderr

    var_alias = tmp_path / "test_var_alias.py"
    var_alias.write_text(
        'import pytest\n\ndef test_c() -> None:\n    s = pytest.skip\n    s("bypass")\n',
        encoding="utf-8",
    )
    r3 = _run_tool("lint-python-guards.py", "--repo", str(tmp_path), "--files", str(var_alias))
    assert r3.returncode != 0 and "[PY-GUARD-1]" in r3.stderr

    noqa_bad = tmp_path / "bad_noqa.py"
    noqa_bad.write_text(
        "a = 1  # ruff: noqa\n"
        "b = 2  # ruff: noqa: F401\n"
        "c = 3  # note # noqa\n"
        "d = 4  # note # noqa: E501 -- late\n"
        "e = 5  # ruff: noqa: F401 -- explicit test export\n"
        "f = 6  # pragma no cover\n"
        "g = 7  # note # pragma: no cover\n"
        "h = 8  # note # pragma: no cover -- excuse\n"
        "j = 9  # pragma: no cover -- unreachable fallback\n",
        encoding="utf-8",
    )
    r4 = _run_tool("lint-python-guards.py", "--repo", str(tmp_path), "--files", str(noqa_bad))
    assert r4.returncode != 0
    for ln in (1, 2, 3, 4, 6, 7, 8):
        assert f"bad_noqa.py:{ln}: [PY-GUARD-3]" in r4.stderr
    assert "bad_noqa.py:5:" not in r4.stderr
    assert "bad_noqa.py:9:" not in r4.stderr


def test_r3_p6_if_else_union_read_text_and_shell_redirs(tmp_path: Path) -> None:
    union_file = tmp_path / "union.py"
    union_file.write_text(
        "def f(cond, ctx, tmp_path):\n"
        "    if cond:\n"
        '        p = ctx.common / ".agent-flow/runs"\n'
        "    else:\n"
        '        p = tmp_path / "safe"\n'
        '    p.write_text("x")\n',
        encoding="utf-8",
    )
    r1 = _run_tool("lint-python-guards.py", "--repo", str(tmp_path), "--files", str(union_file))
    assert r1.returncode != 0 and "[PY-GUARD-2]" in r1.stderr

    clean_file = tmp_path / "clean_ops.py"
    clean_file.write_text(
        "import subprocess\n\n"
        "def f(run):\n"
        '    data = (run / "ledger.jsonl").read_text().replace("a", "b")\n'
        '    raw = (run / "ledger.jsonl").read_text()\n'
        '    fixed = raw.replace("a", "b")\n'
        '    subprocess.run(\n'
        '        "cat /tmp/.agent-flow/runs/r1/ledger.jsonl >/dev/null 2>&1 >&2 &>/dev/null 2>>/dev/null",\n'
        '        shell=True,\n'
        "    )\n"
        "    return data, fixed\n",
        encoding="utf-8",
    )
    r2 = _run_tool("lint-python-guards.py", "--repo", str(tmp_path), "--files", str(clean_file))
    assert r2.returncode == 0, r2.stderr

    bad_shell = tmp_path / "bad_shell.py"
    bad_shell.write_text(
        "import subprocess\n\n"
        "def f():\n"
        '    subprocess.run("echo x >> /tmp/.agent-flow/runs/r1/ledger.jsonl", shell=True)\n',
        encoding="utf-8",
    )
    r3 = _run_tool("lint-python-guards.py", "--repo", str(tmp_path), "--files", str(bad_shell))
    assert r3.returncode != 0 and "[PY-GUARD-2]" in r3.stderr


def test_r3_p6_diff_mode_multiline_and_binding_attribution(tmp_path: Path) -> None:
    repo = _init_git_repo(tmp_path / "repo")
    target = repo / "tests" / "afdesk" / "test_p6_diff.py"
    target.parent.mkdir(parents=True)
    target.write_text(
        "import shutil\n\n"
        "def test_cases(ctx, tmp_path):\n"
        '    p = tmp_path / "safe_file"\n'
        '    p.write_text("ok")\n'
        "    shutil.rmtree(\n"
        '        tmp_path / "safe_dir",\n'
        "    )\n"
        '    q = tmp_path / "other"\n'
        "    return q\n",
        encoding="utf-8",
    )
    _git(repo, "add", "tests/afdesk/test_p6_diff.py")
    _git(repo, "commit", "-q", "-m", "clean base")
    base_sha = _git(repo, "rev-parse", "HEAD")

    target.write_text(
        "import shutil\n\n"
        "def test_cases(ctx, tmp_path):\n"
        '    p = ctx.common / ".agent-flow/runs/r1"\n'
        '    p.write_text("ok")\n'
        "    shutil.rmtree(\n"
        '        tmp_path / "safe_dir",\n'
        "    )\n"
        '    q = tmp_path / "other"\n'
        "    return q\n",
        encoding="utf-8",
    )
    _git(repo, "add", "tests/afdesk/test_p6_diff.py")
    _git(repo, "commit", "-q", "-m", "taint binding above untouched write")
    bind_sha = _git(repo, "rev-parse", "HEAD")

    r_bind = _run_lint_diff("--repo", str(repo), f"{base_sha}..{bind_sha}")
    assert r_bind.returncode != 0
    assert "test_p6_diff.py:5: [PY-GUARD-2]" in r_bind.stderr

    target.write_text(
        "import shutil\n\n"
        "def test_cases(ctx, tmp_path):\n"
        '    p = tmp_path / "safe_file"\n'
        '    p.write_text("ok")\n'
        "    shutil.rmtree(\n"
        '        ctx.common / ".agent-flow/runs",\n'
        "    )\n"
        '    q = tmp_path / "other"\n'
        "    return q\n",
        encoding="utf-8",
    )
    _git(repo, "add", "tests/afdesk/test_p6_diff.py")
    _git(repo, "commit", "-q", "-m", "edit inner arg of multiline call")
    multi_sha = _git(repo, "rev-parse", "HEAD")

    r_multi = _run_lint_diff("--repo", str(repo), f"{bind_sha}..{multi_sha}")
    assert r_multi.returncode != 0
    assert "test_p6_diff.py:6: [PY-GUARD-2]" in r_multi.stderr


def test_r4_p6_diff_mode_inline_python_c_multiline(tmp_path: Path) -> None:
    repo = _init_git_repo(tmp_path / "repo")
    target = repo / "tests" / "afdesk" / "test_inline_diff.py"
    target.parent.mkdir(parents=True)
    target.write_text(
        "import subprocess, sys\n\n"
        "def test_inline():\n"
        "    subprocess.run([\n"
        "        sys.executable,\n"
        '        "-c",\n'
        "        (\n"
        '            "import pathlib; "\n'
        '            "print(1)"\n'
        "        ),\n"
        "    ])\n",
        encoding="utf-8",
    )
    _git(repo, "add", "tests/afdesk/test_inline_diff.py")
    _git(repo, "commit", "-q", "-m", "clean inline")
    base_sha = _git(repo, "rev-parse", "HEAD")

    target.write_text(
        "import subprocess, sys\n\n"
        "def test_inline():\n"
        "    subprocess.run([\n"
        "        sys.executable,\n"
        '        "-c",\n'
        "        (\n"
        '            "import pathlib; "\n'
        """            "pathlib.Path('.agent-flow/runs/r1/x').write_text('bad')"\n"""
        "        ),\n"
        "    ])\n",
        encoding="utf-8",
    )
    _git(repo, "add", "tests/afdesk/test_inline_diff.py")
    _git(repo, "commit", "-q", "-m", "edit inner concatenated line of python -c")
    inline_sha = _git(repo, "rev-parse", "HEAD")

    r_inline = _run_lint_diff("--repo", str(repo), f"{base_sha}..{inline_sha}")
    assert r_inline.returncode != 0
    assert "[PY-GUARD-2]" in r_inline.stderr


def test_r3_lint_diff_lib_hunk_old_plus_new_count() -> None:
    import importlib.util

    spec = importlib.util.spec_from_file_location("lint_diff_lib", TOOLS_DIR / "lint_diff_lib.py")
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules["lint_diff_lib"] = mod
    spec.loader.exec_module(mod)

    diff = (
        "diff --git a/real.py b/real.py\n"
        "--- a/real.py\n"
        "+++ b/real.py\n"
        "@@ -1,3 +1 @@\n"
        "-+++ b/hijack.py\n"
        "-old2\n"
        "-old3\n"
        "+new1\n"
        "@@ -10,0 +9,2 @@\n"
        "+new9\n"
        "+new10\n"
    )
    parsed = mod._parse_diff_added_lines(diff)
    assert list(parsed.keys()) == ["real.py"]
    assert parsed["real.py"] == {1, 9, 10}
