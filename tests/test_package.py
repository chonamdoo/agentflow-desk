from __future__ import annotations

import re
import tomllib
from pathlib import Path

NON_DISTRIBUTED_TREES = ("references", "docs", "maintainer", "tools", "evals", "tests")
NON_DISTRIBUTED_FILES = ("AGENTS.md",)

AF_CORE_ALLOWED_DEPENDENCIES = {"serde", "serde_json", "sha2", "hex", "hmac"}

# Paths the clippy configuration of af-core must disallow (packaging r1 §6.2).
AF_CORE_DISALLOWED_METHODS = {
    "std::env::var",
    "std::env::var_os",
    "std::env::vars",
    "std::env::vars_os",
    "std::env::args",
    "std::env::args_os",
    "std::env::current_dir",
    "std::env::current_exe",
    "std::env::home_dir",
    "std::env::temp_dir",
    "std::env::set_var",
    "std::env::remove_var",
    "std::env::set_current_dir",
    "std::fs::read",
    "std::fs::read_to_string",
    "std::fs::read_dir",
    "std::fs::write",
    "std::fs::metadata",
    "std::fs::symlink_metadata",
    "std::fs::canonicalize",
    "std::fs::create_dir",
    "std::fs::create_dir_all",
    "std::fs::remove_file",
    "std::fs::remove_dir",
    "std::fs::remove_dir_all",
    "std::fs::rename",
    "std::fs::copy",
    "std::fs::hard_link",
    "std::fs::read_link",
    "std::fs::set_permissions",
    "std::time::SystemTime::now",
    "std::time::Instant::now",
    "std::process::exit",
    "std::process::abort",
    "std::process::id",
    "std::io::stdin",
    "std::io::stdout",
    "std::io::stderr",
}
AF_CORE_DISALLOWED_TYPES = {
    "std::fs::File",
    "std::fs::OpenOptions",
    "std::fs::DirBuilder",
    "std::process::Command",
    "std::process::Child",
    "std::time::SystemTime",
    "std::time::Instant",
    "std::net::TcpStream",
    "std::net::TcpListener",
    "std::net::UdpSocket",
    "std::thread::Builder",
}
AF_CORE_FORBIDDEN_SOURCE = re.compile(
    r"\bstd\s*::\s*(fs|env|process|net|thread)\b"
    r"|\bstd\s*::\s*time\s*::\s*(SystemTime|Instant)\b"
    r"|\bstd\s*::\s*io\s*::\s*(stdin|stdout|stderr)\b"
    r"|\bextern\s+crate\b"
    r"|\binclude(_str|_bytes)?\s*!"
    r"|\b(option_)?env\s*!"
)


def _clippy_paths(entries: list) -> set[str]:
    paths = set()
    for entry in entries:
        paths.add(entry if isinstance(entry, str) else entry["path"])
    return paths


def test_af_core_has_no_io_access(repo: Path):
    """원장 해당 없음 — 설계 §4.3 INV-1·packaging r1 §6.2(H1-7): `af-core`는 IO API를 쓰지 않는다.

    Three layers: (1) af-core's clippy configuration disallows the IO entry
    points and CI runs clippy with ``-D warnings``; (2) af-core may depend only
    on the pure crates listed in §6.2 and has no build script; (3) a source
    scan as a backstop.
    """
    crate = repo / "crates" / "af-core"
    clippy = tomllib.loads((crate / "clippy.toml").read_text("utf-8"))
    assert AF_CORE_DISALLOWED_METHODS <= _clippy_paths(clippy.get("disallowed-methods", []))
    assert AF_CORE_DISALLOWED_TYPES <= _clippy_paths(clippy.get("disallowed-types", []))

    manifest = tomllib.loads((crate / "Cargo.toml").read_text("utf-8"))
    dependencies = set(manifest.get("dependencies", {}))
    assert dependencies <= AF_CORE_ALLOWED_DEPENDENCIES, dependencies
    assert "build-dependencies" not in manifest
    assert "build" not in manifest.get("package", {})
    assert not (crate / "build.rs").exists()

    lib = (crate / "src" / "lib.rs").read_text("utf-8")
    assert "#![forbid(unsafe_code)]" in lib
    sources = sorted((crate / "src").rglob("*.rs"))
    assert sources
    for source in sources:
        text = source.read_text("utf-8")
        match = AF_CORE_FORBIDDEN_SOURCE.search(text)
        assert match is None, f"{source.relative_to(repo)}: {match.group(0) if match else ''}"


def _assets_tree(repo: Path) -> list[str]:
    root = repo / "assets"
    return sorted(
        path.relative_to(root).as_posix() for path in root.rglob("*") if path.is_file()
    )


def test_embedded_asset_list_equals_assets_tree(repo: Path, run_af):
    """원장 해당 없음 — 설계 §10.6·packaging r1 §6.4: `af kit assets --list` ⊆⊇ `assets/**`.

    The binary embeds the whole ``assets/`` tree and nothing else; the list
    is one relative POSIX path per line, sorted.
    """
    result = run_af("kit", "assets", "--list")
    assert result.returncode == 0, result.stderr
    assert result.stderr == ""
    listed = result.stdout.splitlines()
    assert listed == sorted(listed)
    tree = _assets_tree(repo)
    assert tree, "assets/ must not be empty"
    assert listed == tree
    required = {
        "compositions/core-stage1/1.yaml",
        "compositions/enabled.json",
        "compositions/eval_status.json",
        "compositions/registry.json",
        "pricing.json",
    }
    assert required <= set(listed)
    for top in ("profiles/", "skills/", "templates/", "host-templates/"):
        assert any(path.startswith(top) for path in listed), top


def _needles(path: Path) -> list[bytes]:
    data = path.read_bytes()
    if len(data) < 64:
        return []
    width = 96
    starts = {0, max(0, len(data) // 2 - width // 2), max(0, len(data) - width)}
    return [data[start : start + width] for start in sorted(starts)]


def test_harness_references_and_docs_are_not_embedded(repo: Path, af_bin: Path, run_af):
    """원장 #317 — 유지(원장·개발 정책은 배포 대상이 아니다; #230·#339도 같은 경계: maintainer·references·raw research 비배포).

    No byte window of any file in the non-distributed trees (or the project
    rule file) appears in the binary, and the embedded asset list names none
    of them.
    """
    listed = run_af("kit", "assets", "--list").stdout.splitlines()
    for path in listed:
        assert path.split("/", 1)[0] not in NON_DISTRIBUTED_TREES, path

    binary = af_bin.read_bytes()
    files = [repo / name for name in NON_DISTRIBUTED_FILES]
    for tree in NON_DISTRIBUTED_TREES:
        root = repo / tree
        if root.is_dir():
            files.extend(p for p in root.rglob("*") if p.is_file() and ".venv" not in p.parts)
    checked = 0
    for path in files:
        if "__pycache__" in path.parts or path.name == "uv.lock":
            continue
        for needle in _needles(path):
            checked += 1
            assert needle not in binary, path.relative_to(repo).as_posix()
    assert checked > 100
