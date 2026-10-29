from __future__ import annotations

import shutil
from pathlib import Path

import pytest

import af_core_policy

NON_DISTRIBUTED_TREES = ("references", "docs", "maintainer", "tools", "evals", "tests")
NON_DISTRIBUTED_FILES = ("AGENTS.md",)


def test_af_core_has_no_io_access(repo: Path):
    """원장 해당 없음 — 설계 §4.3 INV-1·packaging r1 §6.2(H1-7): `af-core`는 IO API를 쓰지 않는다.

    af-core is ``#![no_std]`` + ``alloc`` so std IO is not in scope and the
    compiler rejects it; dependencies (including target-specific tables) are
    limited to pure crates without default features; no build script, no
    std path, no file-reading macros.
    """
    assert af_core_policy.violations(repo / "crates" / "af-core", repo / "Cargo.toml") == []


LIB_APPEND = "src/lib.rs"
MANIFEST_APPEND = "Cargo.toml"

# Each case reproduces a bypass that the policy must catch. The first four are
# the review's counter-examples against the previous clippy/grep guard.
BYPASSES = {
    "path_exists": (LIB_APPEND, 'use std::path::Path;\npub fn b() -> bool { Path::new("/etc").exists() }\n'),
    "read_dir": (LIB_APPEND, 'pub fn c() -> bool { std::path::Path::new("/etc").read_dir().is_ok() }\n'),
    "unix_epoch_elapsed": (
        LIB_APPEND,
        "use std::time::UNIX_EPOCH;\npub fn e() -> u64 { UNIX_EPOCH.elapsed().map(|d| d.as_secs()).unwrap_or(0) }\n",
    ),
    "metadata_ext": (
        LIB_APPEND,
        'pub fn f() -> Option<i64> { use std::os::unix::fs::MetadataExt; std::path::Path::new("/").metadata().ok().map(|m| m.mtime()) }\n',
    ),
    "target_dependency": (MANIFEST_APPEND, "\n[target.'cfg(unix)'.dependencies]\ninclude_dir = \"=0.7.4\"\n"),
    "allowed_dependency_with_std_defaults": (MANIFEST_APPEND, '\n[dependencies]\nserde = "1"\n'),
    "renamed_dependency": (
        MANIFEST_APPEND,
        '\n[dependencies]\nserde = { package = "libc", version = "0.2", default-features = false }\n',
    ),
    "build_dependencies": (MANIFEST_APPEND, '\n[build-dependencies]\nserde = { version = "1", default-features = false }\n'),
    "extern_crate_std": (LIB_APPEND, "extern crate std;\n"),
    "alloc_renamed_to_std": (LIB_APPEND, "extern crate alloc as std2;\n"),
    "leading_colons_std": (LIB_APPEND, 'pub fn g() -> bool { ::std::env::var_os("X").is_some() }\n'),
    "include_str": (LIB_APPEND, 'pub const P: &str = include_str!("/etc/hostname");\n'),
    "env_macro": (LIB_APPEND, 'pub const H: Option<&str> = option_env!("HOME");\n'),
    "path_attribute": (LIB_APPEND, '#[path = "../../af-cli/src/main.rs"]\nmod outside;\n'),
}


def _copy_af_core(repo: Path, tmp_path: Path) -> Path:
    crate = tmp_path / "af-core"
    shutil.copytree(repo / "crates" / "af-core", crate, ignore=shutil.ignore_patterns("target"))
    return crate


def _append(text: str, addition: str) -> str:
    """Append to a copied file; an added ``[dependencies]`` table replaces the existing one."""
    if "\n[dependencies]\n" in addition and "\n[dependencies]\n" in text:
        head, _, rest = text.partition("\n[dependencies]\n")
        _, sep, tail = rest.partition("\n[")
        text = head + ("\n" + sep.lstrip("\n") + tail if sep else "\n")
    return text + addition


@pytest.mark.parametrize("case", sorted(BYPASSES))
def test_af_core_policy_catches_known_bypasses(repo: Path, tmp_path: Path, case: str):
    """원장 해당 없음 — 설계 §4.3 INV-1: 우회 반례(리뷰 지적 포함)가 하나씩 다시 RED가 된다."""
    crate = _copy_af_core(repo, tmp_path)
    relative, addition = BYPASSES[case]
    target = crate / relative
    target.write_text(_append(target.read_text("utf-8"), addition), "utf-8")
    assert af_core_policy.violations(crate, repo / "Cargo.toml") != []


@pytest.mark.parametrize(
    ("case", "mutate"),
    (
        ("no_std_removed", lambda text: text.replace("#![no_std]\n", "")),
        ("no_std_conditional", lambda text: text.replace("#![no_std]", "#![cfg_attr(not(test), no_std)]")),
        ("unsafe_allowed", lambda text: text.replace("#![forbid(unsafe_code)]\n", "")),
    ),
)
def test_af_core_policy_requires_no_std_and_forbid_unsafe(repo: Path, tmp_path: Path, case, mutate):
    """원장 해당 없음 — 설계 §4.3 INV-1: 무조건 `#![no_std]`·`#![forbid(unsafe_code)]`가 빠지면 RED."""
    crate = _copy_af_core(repo, tmp_path)
    lib = crate / "src" / "lib.rs"
    lib.write_text(mutate(lib.read_text("utf-8")), "utf-8")
    assert af_core_policy.violations(crate, repo / "Cargo.toml") != []


def test_af_core_policy_accepts_a_pure_dependency_without_defaults(repo: Path, tmp_path: Path):
    """원장 해당 없음 — packaging r1 §6.2: 허용 목록의 crate를 default features 없이 쓰는 것은 통과(대조군)."""
    crate = _copy_af_core(repo, tmp_path)
    manifest = crate / "Cargo.toml"
    manifest.write_text(
        _append(
            manifest.read_text("utf-8"),
            '\n[dependencies]\nserde = { version = "1", default-features = false, features = ["alloc"] }\n',
        ),
        "utf-8",
    )
    assert af_core_policy.violations(crate, repo / "Cargo.toml") == []


@pytest.fixture
def run_af(af_bin: Path, tmp_path: Path):
    """``af`` run inside an installed repository (design §14.1 v2.10.4: the
    asset listing is not a self-handled command; fixture prep only)."""
    import install_helpers as ih

    installed = ih.install_repo(af_bin, tmp_path / "installed")

    def run(*args: str):
        return ih.run(af_bin, *args, cwd=installed, home=tmp_path)

    return run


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


def test_embedded_assets_include_the_entry_skill(repo: Path, af_bin: Path, tmp_path: Path):
    """원장 #377 — 유지(packaging r1: "wheel에 진입 스킬" → 바이너리 내장 `assets/skills/`에 진입 스킬): 저장소 밖으로 복사한 `af` 하나가 진입 스킬 `agent-flow`(`SKILL.md`·`manifest.yaml`)를 내장 목록에 갖고, 그 바이너리로 설치한 checkout의 진입 스킬은 저장소 `assets/` 정본과 바이트 동일하며 host skill 링크로 노출된다(디스크의 `assets/` 트리를 읽지 않는다)."""
    import install_helpers as ih

    lone = tmp_path / "bin" / "af"
    lone.parent.mkdir()
    shutil.copy2(af_bin, lone)
    leader = ih.make_repo(tmp_path / "leader")
    home = tmp_path / "home"
    home.mkdir()
    ih.ok_install(lone, leader, home)
    listed = ih.run(lone, "kit", "assets", "--list", cwd=leader, home=home)
    assert listed.returncode == 0, listed.stderr
    entry = ("skills/agent-flow/SKILL.md", "skills/agent-flow/manifest.yaml")
    assert set(entry) <= set(listed.stdout.splitlines())
    for rel in entry:
        assert (leader / ".agent-flow" / rel).read_bytes() == (repo / "assets" / rel).read_bytes(), rel
    link = leader / ".claude" / "skills" / "agent-flow"
    assert link.is_symlink() and link.resolve() == (leader / ".agent-flow" / "skills" / "agent-flow").resolve()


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
        # The golden render corpus is the binary's own output (it quotes the
        # embedded node prompt by construction, design §19 G-P4).
        if path.is_relative_to(repo / "tests" / "golden" / "render"):
            continue
        for needle in _needles(path):
            checked += 1
            assert needle not in binary, path.relative_to(repo).as_posix()
    assert checked > 100
