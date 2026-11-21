from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parent.parent
TOOLS_DIR = REPO_ROOT / "tools"


def _run_tool(script: str, *args: str, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
    cmd = [sys.executable, str(TOOLS_DIR / script), *args]
    return subprocess.run(
        cmd,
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
    ("rule", "relpath", "source"),
    [
        ("NC-1", "a.rs", "fn f() {\n    // ---- Step 1 ----\n}\n"),
        ("NC-1", "a.py", "# ==== SECTION ====\nx = 1\n"),
        ("NC-1", "a.rs", "fn f() {\n    // Step 2: lock\n}\n"),
        ("NC-2", "a.rs", "/// helper docs\nfn helper() {}\n"),
        ("NC-2", "a.rs", "pub struct S {\n    /// priv\n    x: i32,\n}\n"),
        ("NC-3", "a.rs", "fn f() {\n    // let x = 1;\n}\n"),
        ("NC-3", "a.rs", "// fn old() {\n"),
        ("NC-3", "a.rs", "fn f(ok: bool) {\n    // if ok {\n}\n"),
        ("NC-3", "a.py", "# assert x == 1\n"),
        ("NC-3", "a.tsx", "export const C = () => <div>{/* <Old /> */}</div>;\n"),
        ("NC-4", "a.rs", "fn f() {\n    // IMPORTANT: must not call before lock\n}\n"),
        ("NC-4", "a.py", "# MUST NOT remove this guard\n"),
        ("NC-4", "a.sh", "#!/bin/sh\n# DO NOT REMOVE\n"),
        ("NC-4", "a.ts", "// too risky to change\n"),
        ("NC-4", "a.rs", "fn f() {\n    // fine for now\n}\n"),
        ("NC-4", "a.rs", "fn f() {\n    // CRITICAL: ordering\n}\n"),
        ("NC-5", "a.rs", "fn f() {\n    // workaround for #184\n}\n"),
        ("NC-5", "a.rs", "fn f() {\n    // fixed (#184 B7)\n}\n"),
        ("NC-5", "a.py", "# r2/3 cleanup\n"),
        ("NC-5", "a.ts", "// hack: temporary bypass\n"),
    ],
)
def test_nc_rejects_violations(tmp_path: Path, rule: str, relpath: str, source: str) -> None:
    target = tmp_path / relpath
    target.write_text(source, encoding="utf-8")
    res = _run_tool("lint-no-comments.py", "--files", str(target))
    assert res.returncode != 0, res.stderr
    assert f"[{rule}]" in res.stderr, res.stderr
    if rule == "NC-4":
        assert "promote" in res.stderr.lower(), res.stderr


@pytest.mark.parametrize(
    ("relpath", "source"),
    [
        ("a.py", "#!/usr/bin/env python3\n# SPDX-License-Identifier: MIT\nx = 1\n"),
        ("a.sh", "#!/bin/sh\nset -eu\n"),
        (
            "a.rs",
            "// SPDX-License-Identifier: MIT\n//! Module contract.\npub fn api() {}\n",
        ),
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
            "pub enum Kind {\n    /// Variant contract.\n    Alpha,\n}\n",
        ),
        (
            "a.rs",
            "// SPEC CONTRACTS.md §6.2: kernel kernfs returns ENODEV as well as ENOENT\nfn f() {}\n",
        ),
        (
            "a.rs",
            "// SPEC RFC 9110: trailer headers follow final chunk\nfn f() {}\n",
        ),
        (
            "a.py",
            "try:\n    x = 1\nexcept Exception:  # noqa: BLE001 — hook boundary must never emit raw traceback\n    pass\n",
        ),
        (
            "a.ts",
            "// biome-ignore style/useConst: conditional reassignment in loop\nlet x = 1;\n",
        ),
        (
            "a.rs",
            'fn f() {\n    let s = r#"// ---- Step 1 ----\n// workaround for #184"#;\n    let _ = s;\n}\n',
        ),
        (
            "a.py",
            'MSG = "# assert x == 1\\n# IMPORTANT: fake"\n',
        ),
        (
            "a.tsx",
            "const s = `// hack: ${1 + 2}`;\n",
        ),
        (
            "a.sh",
            "#!/bin/sh\necho '# ==== not a banner ===='\n",
        ),
    ],
)
def test_nc_allows_exemptions_and_string_literals(tmp_path: Path, relpath: str, source: str) -> None:
    target = tmp_path / relpath
    target.write_text(source, encoding="utf-8")
    res = _run_tool("lint-no-comments.py", "--files", str(target))
    assert res.returncode == 0, res.stderr


@pytest.mark.parametrize(
    ("rule", "relpath", "source"),
    [
        (
            "R-INV-1",
            "crates/af-cli/src/sample.rs",
            'fn f(dir: &OwnedFd) {\n    let _x = openat(dir, "x", OFlags::RDONLY | OFlags::NOFOLLOW, Mode::empty());\n}\n',
        ),
        (
            "R-INV-1",
            "crates/af-cli/src/sample.rs",
            'fn f(dir: &OwnedFd) {\n    let _x = openat(\n        dir,\n        "x",\n        OFlags::WRONLY | OFlags::CREATE,\n        Mode::empty(),\n    );\n}\n',
        ),
        (
            "R-INV-1",
            "crates/af-cli/src/sample.rs",
            "const DIR_FLAGS: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY);\n",
        ),
        (
            "R-INV-2",
            "crates/af-cli/src/sample.rs",
            'fn f() {\n    let _ = seams::fault("guard.started");\n}\n',
        ),
        (
            "R-INV-2",
            "crates/af-cli/src/sample.rs",
            "fn f(fd: BorrowedFd) {\n    let _ = fsync(fd);\n}\n",
        ),
        (
            "R-INV-2",
            "crates/af-cli/src/sample.rs",
            'fn f(fd: BorrowedFd) {\n    let _ = sync_all(fd);\n    let _ = write_owner_atomic_in_dir(fd, "x", b"y");\n    let _ = kill_scope(fd);\n    let _ = reconcile_one_run(fd);\n    let _ = confirm_durable(fd);\n}\n',
        ),
        (
            "R-INV-2",
            "crates/af-cli/src/sample.rs",
            "fn f(dir: &Dir) {\n    let _lock = dir.lock_timeout(wait).ok();\n}\n",
        ),
        (
            "R-INV-2",
            "crates/af-cli/src/sample.rs",
            "fn f(a: i32, b: i32) {\n    let _ = (a, b);\n}\n",
        ),
        (
            "R-INV-3",
            "crates/af-cli/src/foo.rs",
            'fn f() -> std::io::Result<String> {\n    std::fs::read_to_string("/proc/locks")\n}\n',
        ),
        (
            "R-INV-3",
            "crates/af-cli/src/foo.rs",
            'fn f() -> std::io::Result<Vec<u8>> {\n    std::fs::read("/proc/self/mountinfo")\n}\n',
        ),
        (
            "R-INV-3",
            "crates/af-cli/src/foo.rs",
            'fn f() -> std::io::Result<String> {\n    std::fs::read_to_string("/proc/self/cgroup")\n}\n',
        ),
        (
            "R-INV-3",
            "crates/af-cli/src/foo.rs",
            'fn f(pid: u32) -> std::io::Result<String> {\n    std::fs::read_to_string(format!("/proc/{pid}/stat"))\n}\n',
        ),
        (
            "R-INV-3",
            "crates/af-cli/src/foo.rs",
            'fn f() -> std::io::Result<String> {\n    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")\n}\n',
        ),
        (
            "R-INV-4",
            "crates/af-cli/src/sample.rs",
            "#[allow(dead_code)]\nfn unused() {}\n",
        ),
        (
            "R-INV-4",
            "crates/af-cli/src/sample.rs",
            "#[expect(clippy::too_many_arguments)]\nfn many() {}\n",
        ),
        (
            "R-INV-4",
            "crates/af-cli/src/sample.rs",
            '#[expect(dead_code, reason = "kept for later")]\nfn unused() {}\n',
        ),
        (
            "R-INV-5",
            "crates/af-cli/src/sample.rs",
            "fn f(x: Option<i32>) -> i32 {\n    x.unwrap()\n}\n",
        ),
        (
            "R-INV-5",
            "crates/af-cli/src/sample.rs",
            'fn f() {\n    panic!("never in prod");\n}\n',
        ),
        (
            "R-INV-5",
            "crates/af-cli/src/sample.rs",
            "fn f(fd: i32) {\n    unsafe { libc::close(fd); }\n}\n",
        ),
    ],
)
def test_r_inv_rejects_violations(tmp_path: Path, rule: str, relpath: str, source: str) -> None:
    target = tmp_path / relpath
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(source, encoding="utf-8")
    res = _run_tool("lint-rust-invariants.py", "--repo", str(tmp_path), "--files", relpath)
    assert res.returncode != 0, res.stderr
    assert f"[{rule}]" in res.stderr, res.stderr


@pytest.mark.parametrize(
    ("relpath", "source"),
    [
        (
            "crates/af-cli/src/sample.rs",
            'fn f(dir: &OwnedFd) -> Result<(), Error> {\n    let _fd = openat(dir, "x", OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())?;\n    Ok(())\n}\n',
        ),
        (
            "crates/af-cli/src/sample.rs",
            'fn f() -> Result<(), (String, i32)> {\n    seams::fault("guard.started")?;\n    let _ = writeln!(io::stderr(), "err");\n    Ok(())\n}\n',
        ),
        (
            "crates/af-cli/src/control.rs",
            'fn f() -> std::io::Result<String> {\n    std::fs::read_to_string("/proc/locks")\n}\n',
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
            "fn f(fd: i32) {\n    // SAFETY: fd is valid and owned by this stack frame.\n    unsafe { libc::close(fd); }\n}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn ok() {\n        let x = Some(1).unwrap();\n        if x == 0 { panic!(\"test\"); }\n    }\n}\n",
        ),
    ],
)
def test_r_inv_allows_valid_code(tmp_path: Path, relpath: str, source: str) -> None:
    target = tmp_path / relpath
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(source, encoding="utf-8")
    res = _run_tool("lint-rust-invariants.py", "--repo", str(tmp_path), "--files", relpath)
    assert res.returncode == 0, res.stderr


@pytest.mark.parametrize(
    ("rule", "relpath", "source"),
    [
        (
            "PY-GUARD-1",
            "tests/test_sample.py",
            'import pytest\n\n@pytest.mark.skip("flaky")\ndef test_x():\n    assert True\n',
        ),
        (
            "PY-GUARD-1",
            "tests/test_sample.py",
            'import pytest\n\ndef test_x():\n    pytest.xfail("todo")\n',
        ),
        (
            "PY-GUARD-1",
            "tests/test_sample.py",
            'import pytest\n\ndef test_x():\n    pytest.importorskip("missing")\n',
        ),
        (
            "PY-GUARD-1",
            "tests/test_sample.py",
            'import unittest\n\n@unittest.skip("later")\ndef test_x():\n    pass\n',
        ),
        (
            "PY-GUARD-2",
            "tests/afdesk/test_reconcile.py",
            'def test_leak(ctx, rid):\n    (ctx.common / "agent-flow" / "runs" / rid / "test.lock.owner").write_text("{}")\n',
        ),
        (
            "PY-GUARD-2",
            "tests/afdesk/test_inline.py",
            'import subprocess, sys\n\ndef test_inline(p):\n    subprocess.run([sys.executable, "-c", "open(p + \'/ledger.jsonl\', \'a\').write(\'x\')"])\n',
        ),
        (
            "PY-GUARD-2",
            "tests/afdesk/test_shell.py",
            'import subprocess\n\ndef test_sh():\n    subprocess.run(["sh", "-c", "echo x >> $R/guard.pid"])\n',
        ),
        (
            "PY-GUARD-2",
            "tests/afdesk/test_claims.py",
            'def test_claims(d):\n    (d / "claims" / "r1.json").write_text("{}")\n',
        ),
        (
            "PY-GUARD-3",
            "tests/test_sample.py",
            "def f():\n    try:\n        return 1\n    except:\n        return 0\n",
        ),
        (
            "PY-GUARD-3",
            "tests/test_sample.py",
            "def f():\n    try:\n        return 1\n    except Exception:\n        pass\n",
        ),
        (
            "PY-GUARD-3",
            "tests/test_sample.py",
            "import sys  # noqa: E402\n",
        ),
        (
            "PY-GUARD-3",
            "tests/test_sample.py",
            "x = 1  # noqa\n",
        ),
        (
            "PY-GUARD-3",
            "tests/test_sample.py",
            "x: list[int] = [None]  # type: ignore[list-item]\n",
        ),
    ],
)
def test_py_guard_rejects_violations(tmp_path: Path, rule: str, relpath: str, source: str) -> None:
    target = tmp_path / relpath
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(source, encoding="utf-8")
    res = _run_tool("lint-python-guards.py", "--repo", str(tmp_path), "--files", relpath)
    assert res.returncode != 0, res.stderr
    assert f"[{rule}]" in res.stderr, res.stderr


@pytest.mark.parametrize(
    ("relpath", "source"),
    [
        (
            "tests/test_sample.py",
            'import pytest\n\n@pytest.mark.parametrize("line", ["12 passed, 1 xfailed in 3.21s", "@pytest.mark.skip"])\ndef test_msg(line):\n    assert line\n',
        ),
        (
            "tests/afdesk/test_clean.py",
            'def test_ok(tmp_path, harness, rid):\n    (tmp_path / "work" / "notes.txt").write_text("ok")\n    (tmp_path / ".agent-flow-scratch" / "handoff.json").write_text("{}")\n    harness.run_af(["abort", "--run", rid])\n',
        ),
        (
            "tests/test_sample.py",
            "def f():\n    try:\n        return 1\n    except ProcessLookupError:\n        pass\n    except Exception:  # noqa: BLE001 — hook boundary must never emit raw traceback\n        return 0\n",
        ),
        (
            "tests/test_sample.py",
            "x: list[int] = [None]  # type: ignore[list-item] — fixed-width slot sentinel\n",
        ),
    ],
)
def test_py_guard_allows_valid_code(tmp_path: Path, relpath: str, source: str) -> None:
    target = tmp_path / relpath
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(source, encoding="utf-8")
    res = _run_tool("lint-python-guards.py", "--repo", str(tmp_path), "--files", relpath)
    assert res.returncode == 0, res.stderr


def test_lint_diff_staged_and_repo_integration(tmp_path: Path) -> None:
    repo = _init_git_repo(tmp_path / "repo")

    crates_dir = repo / "crates" / "af-cli" / "src"
    crates_dir.mkdir(parents=True)
    rust_file = crates_dir / "legacy.rs"
    rust_file.write_text(
        "// ---- Pre-existing legacy banner ----\n#[allow(dead_code)]\nfn pre_existing() {}\n",
        encoding="utf-8",
    )
    _git(repo, "add", "crates/af-cli/src/legacy.rs")
    _git(root := repo, "commit", "-q", "-m", "legacy baseline")
    base_sha = _git(root, "rev-parse", "HEAD")

    clean_py = root / "tests" / "test_clean.py"
    clean_py.parent.mkdir(parents=True)
    clean_py.write_text("def test_clean() -> None:\n    assert 1 + 1 == 2\n", encoding="utf-8")
    rust_file.write_text(
        "// ---- Pre-existing legacy banner ----\n#[allow(dead_code)]\nfn pre_existing() {}\n\npub fn clean_added() -> i32 {\n    42\n}\n",
        encoding="utf-8",
    )
    _git(root, "add", "tests/test_clean.py", "crates/af-cli/src/legacy.rs")

    staged_pass = _run_lint_diff("--repo", str(root), "--staged")
    assert staged_pass.returncode == 0, staged_pass.stderr

    _git(root, "commit", "-q", "-m", "clean change")
    clean_sha = _git(root, "rev-parse", "HEAD")

    repo_pass = _run_lint_diff("--repo", str(root), f"{base_sha}..{clean_sha}")
    assert repo_pass.returncode == 0, repo_pass.stderr

    bad_afdesk = root / "tests" / "afdesk" / "test_bad_p6.py"
    bad_afdesk.parent.mkdir(parents=True)
    bad_afdesk.write_text(
        'def test_bad(ctx, rid):\n    (ctx.common / "agent-flow" / "runs" / rid / "test.lock.owner").write_text("{}")\n',
        encoding="utf-8",
    )
    rust_bad = root / "crates" / "af-cli" / "src" / "bad.rs"
    rust_bad.write_text(
        '// ---- Step 1 ----\nfn f(d: &OwnedFd) {\n    let _ = openat(d, "x", OFlags::RDONLY, Mode::empty());\n}\n',
        encoding="utf-8",
    )
    _git(root, "add", "tests/afdesk/test_bad_p6.py", "crates/af-cli/src/bad.rs")

    staged_fail = _run_lint_diff("--repo", str(root), "--staged")
    assert staged_fail.returncode != 0
    assert "[PY-GUARD-2]" in staged_fail.stderr, staged_fail.stderr
    assert "[NC-1]" in staged_fail.stderr, staged_fail.stderr
    assert "[R-INV-1]" in staged_fail.stderr, staged_fail.stderr

    _git(root, "commit", "-q", "-m", "bad p6 and rust")
    bad_sha = _git(root, "rev-parse", "HEAD")

    repo_fail = _run_lint_diff("--repo", str(root), f"{clean_sha}..{bad_sha}")
    assert repo_fail.returncode != 0
    assert "[PY-GUARD-2]" in repo_fail.stderr, repo_fail.stderr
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
    assert "[PY-GUARD-1]" in res.stderr, res.stderr


def test_local_ci_lint_static_job_configured() -> None:
    assert (TOOLS_DIR / "local-ci.sh").is_file()
    local_ci_text = (TOOLS_DIR / "local-ci.sh").read_text(encoding="utf-8")
    assert "lint-static)" in local_ci_text
    assert "job_lint_static" in local_ci_text
    assert os.access(TOOLS_DIR / "lint-diff.sh", os.X_OK)
