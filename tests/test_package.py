from __future__ import annotations

import shutil
from pathlib import Path

import pytest

import af_core_policy
import boundary_policy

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


# --- structural boundaries (B1-B3, docs/research no-comments-review DEPS.md) -------------------------------------

AF_REVIEW_PURE = ("crates/af-review/src/prompt.rs", "crates/af-review/src/parse.rs")
COMMENT_CHECKER = "crates/af-boundary/src/comment.rs"


def test_internal_crate_graph_equals_the_fixed_table(repo: Path):
    """원장 해당 없음 — 설계 §4.3 INV-1·packaging r1 §6.2(경계는 구조로 집행): `af-*` crate 사이의 정상·build 의존 간선은 `tests/boundary_policy.py`의 고정 표와 같고, dev 의존도 따로 고정돼 있다(`af-git` dev → `af-sandbox`뿐). 새 간선은 그 표를 고치는 커밋으로만 생긴다.

    The edges come from ``cargo metadata --no-deps`` (renamed, ``workspace = true`` and target-specific entries
    included); a workspace crate missing from the table, or a table entry without a crate, also fails.
    """
    metadata = boundary_policy.workspace_metadata(repo)
    assert boundary_policy.graph_violations(metadata) == []


def _add_dependency(text: str, table: str, line: str) -> str:
    """Add ``line`` under ``[table]`` of a copied manifest (the table is created when it is absent)."""
    header = f"\n[{table}]\n"
    if header in text:
        return text.replace(header, header + line + "\n", 1)
    return text.rstrip("\n") + f"\n{header}{line}\n"


GRAPH_BYPASSES = {
    "normal_edge": ("af-decl", lambda t: _add_dependency(t, "dependencies", 'af-host = { path = "../af-host" }')),
    "workspace_edge": ("af-decl", lambda t: _add_dependency(t, "dependencies", "af-host.workspace = true")),
    "build_edge": ("af-decl", lambda t: _add_dependency(t, "build-dependencies", 'af-host = { path = "../af-host" }')),
    "dev_edge": ("af-decl", lambda t: _add_dependency(t, "dev-dependencies", 'af-host = { path = "../af-host" }')),
    "renamed_edge": (
        "af-decl",
        lambda t: _add_dependency(t, "dependencies", 'hostlike = { package = "af-host", path = "../af-host" }'),
    ),
    "target_edge": (
        "af-decl",
        lambda t: t.rstrip("\n") + "\n\n[target.'cfg(unix)'.dependencies]\naf-host = { path = \"../af-host\" }\n",
    ),
    "edge_into_a_leaf": ("af-sandbox", lambda t: _add_dependency(t, "dependencies", 'af-core = { path = "../af-core" }')),
    "second_dev_edge": ("af-git", lambda t: _add_dependency(t, "dev-dependencies", 'af-core = { path = "../af-core" }')),
    "dropped_edge": ("af-boundary", lambda t: t.replace("af-core.workspace = true\n", "", 1)),
}


@pytest.mark.parametrize("case", sorted(GRAPH_BYPASSES))
def test_internal_crate_graph_guard_catches_a_changed_edge(repo: Path, tmp_path: Path, case: str):
    """원장 해당 없음 — 설계 §4.3 INV-1: crate 그래프 고정 표의 우회 반례(정상·workspace·build·dev·이름 바꾼·target 한정 간선, 말단 crate의 새 간선, 사라진 간선)가 하나씩 RED가 된다.

    Each case edits one manifest of a scratch copy of the workspace and runs the real ``cargo metadata`` on it.
    """
    workspace = boundary_policy.copy_workspace(repo, tmp_path / "workspace")
    assert boundary_policy.graph_violations(boundary_policy.workspace_metadata(workspace)) == [], "control"
    crate, mutate = GRAPH_BYPASSES[case]
    manifest = workspace / "crates" / crate / "Cargo.toml"
    changed = mutate(manifest.read_text("utf-8"))
    assert changed != manifest.read_text("utf-8")
    manifest.write_text(changed, "utf-8")
    assert boundary_policy.graph_violations(boundary_policy.workspace_metadata(workspace)) != []


def test_internal_crate_graph_guard_catches_a_new_workspace_crate(repo: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §4.3 INV-1: 표에 없는 새 `af-*` crate도 RED(새 crate는 표를 고치는 커밋으로만 생긴다)."""
    workspace = boundary_policy.copy_workspace(repo, tmp_path / "workspace")
    extra = workspace / "crates" / "af-extra"
    (extra / "src").mkdir(parents=True)
    (extra / "src" / "lib.rs").write_text("", "utf-8")
    (extra / "Cargo.toml").write_text('[package]\nname = "af-extra"\nversion.workspace = true\nedition.workspace = true\n', "utf-8")
    violations = boundary_policy.graph_violations(boundary_policy.workspace_metadata(workspace))
    assert any("af-extra" in line for line in violations), violations


def _before_test_module(text: str, addition: str) -> str:
    """``addition`` inserted just before the trailing ``#[cfg(test)]`` module (or appended when there is none)."""
    marker = "\n#[cfg(test)]\nmod "
    index = text.rfind(marker)
    return text + addition if index < 0 else text[: index + 1] + addition + text[index + 1 :]


# Each case is a form that reaches IO (or hides code from a plain grep) and must be caught in both kinds of file.
IO_BYPASSES = {
    "use_fs": "use std::fs;\n",
    "use_io": "use std::io;\n",
    "use_process": "use std::process;\n",
    "use_env": "use std::env;\n",
    "use_net": "use std::net;\n",
    "use_fs_item": "use std::fs::File;\n",
    "group_with_fs": "use std::{collections::BTreeMap, fs};\n",
    "group_with_io_item": "use std::{fmt, io::Read};\n",
    "group_nested": "use std::{collections::{BTreeMap, HashMap}, process::{Command, Stdio}};\n",
    "group_multiline": "use std::{\n    collections::BTreeMap,\n    env::var,\n};\n",
    "group_self": "use std::{self as s};\n",
    "glob_std": "use std::*;\n",
    "inline_path": 'pub fn x() -> bool { std::fs::metadata("/").is_ok() }\n',
    "inline_process_path": "pub fn x() -> u32 { std::process::id() }\n",
    "println_macro": 'pub fn x() { println!("hi"); }\n',
    "eprintln_macro": 'pub fn x() { eprintln!("hi"); }\n',
    "print_macro": 'pub fn x() { print!("hi"); }\n',
    "eprint_macro": 'pub fn x() { eprint!("hi"); }\n',
    "dbg_macro": "pub fn x(v: u8) -> u8 { dbg!(v) }\n",
    "println_spaced": 'pub fn x() { println !("hi"); }\n',
    "path_exists_method": "pub fn x(p: &std::path::Path) -> bool { p.exists() }\n",
    "path_exists_chained": 'pub fn x() -> bool { std::path::Path::new("/").exists() }\n',
    "path_exists_split_lines": "pub fn x(p: &std::path::Path) -> bool {\n    p\n        .exists()\n}\n",
    "path_try_exists_method": "pub fn x(p: &std::path::Path) -> bool { p.try_exists().is_ok() }\n",
    "path_metadata_method": "pub fn x(p: &std::path::Path) -> bool { p.metadata().is_ok() }\n",
    "path_symlink_metadata_method": "pub fn x(p: &std::path::Path) -> bool { p.symlink_metadata().is_ok() }\n",
    "path_read_dir_method": "pub fn x(p: &std::path::Path) -> bool { p.read_dir().is_ok() }\n",
    "path_canonicalize_method": "pub fn x(p: &std::path::Path) -> bool { p.canonicalize().is_ok() }\n",
    "path_is_file_method": "pub fn x(p: &std::path::Path) -> bool { p.is_file() }\n",
    "path_exists_call_form": "pub fn x(p: &std::path::Path) -> bool { std::path::Path::exists(p) }\n",
    "path_alias_call_form": "use std::path::Path as P;\npub fn x(p: &P) -> bool { P::exists(p) }\n",
    "path_alias_in_group_call_form": "use std::path::{Path as P, PathBuf};\npub fn x(p: &P) -> bool { P::exists(p) }\n",
    "pathbuf_alias_metadata_call_form": "use std::path::PathBuf as B;\npub fn x(p: &B) -> bool { B::metadata(p).is_ok() }\n",
    "path_alias_of_alias_call_form": "use std::path::Path as P;\nuse self::P as Q;\npub fn x(p: &Q) -> bool { Q::exists(p) }\n",
    "path_type_alias_call_form": "type P = std::path::Path;\npub fn x(p: &P) -> bool { P::exists(p) }\n",
    "path_alias_raw_ident_call_form": "use std::path::Path as r#P;\npub fn x(p: &r#P) -> bool { r#P::exists(p) }\n",
    "path_alias_raw_ident_plain_call": "use std::path::Path as r#P;\npub fn x(p: &P) -> bool { P::exists(p) }\n",
    "path_alias_raw_ident_in_group": "use std::path::{Path as r#P, PathBuf};\npub fn x(p: &P) -> bool { r#P::exists(p) }\n",
    "path_type_alias_raw_ident": "type r#P = std::path::Path;\npub fn x(p: &r#P) -> bool { r#P::exists(p) }\n",
    "path_type_alias_raw_ident_plain_call": "type r#P = std::path::PathBuf;\npub fn x(p: &P) -> bool { P::metadata(p).is_ok() }\n",
    "path_type_alias_bare_name": "use std::path::Path;\ntype P = Path;\npub fn x(p: &P) -> bool { P::exists(p) }\n",
    "std_raw_ident_module": "use std::r#fs;\n",
    "path_ufcs_full_path": "pub fn x(p: &std::path::Path) -> bool { <std::path::Path>::exists(p) }\n",
    "path_ufcs_imported": "use std::path::Path;\npub fn x(p: &Path) -> bool { <Path>::exists(p) }\n",
    "path_ufcs_alias": "use std::path::Path as P;\npub fn x(p: &P) -> bool { <P>::exists(p) }\n",
    "path_ufcs_spaced": "use std::path::Path;\npub fn x(p: &Path) -> bool { < Path > :: exists(p) }\n",
    "path_ufcs_as_trait": "use std::path::Path;\npub fn x(p: &Path) -> bool { <Path as AsRef<Path>>::as_ref(p).is_file() && <Path as Tr>::is_dir(p) }\n",
    "os_unix_fs_inline": 'pub fn x() { let _ = std::os::unix::fs::symlink("a", "b"); }\n',
    "os_unix_fs_use": "use std::os::unix::fs::symlink;\n",
    "os_fd_use": "use std::os::fd::AsRawFd;\n",
    "os_unix_net_use": "use std::os::unix::net::UnixStream;\n",
    "os_in_std_group": "use std::{fmt, os::unix::fs::symlink};\n",
    "os_in_inner_group": "use std::os::unix::{fs::symlink};\n",
    "os_in_middle_group": "use std::os::{unix::fs::symlink};\n",
    "pathbuf_exists_call_form": "use std::path::PathBuf;\npub fn x(p: &PathBuf) -> bool { PathBuf::exists(p) }\n",
    "spaced_path": 'pub fn x() { let _ = std :: fs :: read("/x"); }\n',
    "newline_path": 'pub fn x() { let _ = std\n    ::\n    process::id(); }\n',
    "leading_colons": 'pub fn x() { let _ = ::std::env::var_os("X"); }\n',
    "leading_colons_use": "use ::std::collections::BTreeMap;\n",
    "use_std_alias": "use std as s;\n",
    "use_leading_colons_std_alias": "use ::std as s;\n",
    "use_std_bare": "use std;\n",
    "extern_crate_std": "extern crate std;\n",
    "extern_crate_std_alias": "extern crate std as s;\n",
    "include_str": 'pub const P: &str = include_str!("/etc/hostname");\n',
    "include_bytes": 'pub const P: &[u8] = include_bytes!("/etc/hostname");\n',
    "include": 'include!("/tmp/x.rs");\n',
    "include_spaced": 'pub const P: &str = include_str !("/etc/hostname");\n',
    "env_macro": 'pub const H: &str = env!("HOME");\n',
    "option_env_macro": 'pub const H: Option<&str> = option_env!("HOME");\n',
    "path_attribute": '#[path = "../../af-cli/src/main.rs"]\nmod outside;\n',
    "syscall_crate": "use rustix::fs::stat;\n",
    "after_slashes_in_a_string": 'pub fn x() { let _s = "//"; let _ = std::fs::read("/x"); }\n',
    "after_a_quote_char": "pub fn x() { let _c = '\"'; let _ = std::fs::read(\"/x\"); }\n",
    "after_a_raw_string": 'pub fn x() { let _s = r#"a " b"#; let _ = std::fs::read("/x"); }\n',
    "after_a_block_comment": '/* note */ use std::fs;\n',
    "after_an_escaped_quote": 'pub fn x() { let _s = "\\""; let _ = std::fs::read("/x"); }\n',
}

# Forms that only B3 forbids (comment.rs promises no binding and no ledger).
COMMENT_BYPASSES = {
    "ledger_use": "use af_core::ledger;\n",
    "ledger_group": "use af_core::{record, ledger};\n",
    "ledger_item_spaced": "pub fn x() { let _ = af_core :: ledger :: sha256_hex(b\"\"); }\n",
    "binding_crate": "use crate::binding;\n",
    "binding_group": "use crate::{binding, other};\n",
    "binding_super": "use super::binding::Binding;\n",
    "binding_crate_name": "use af_boundary::binding::Binding;\n",
    "binding_word": "pub fn x() { let binding = 1; let _ = binding; }\n",
    "binding_module_decl": "mod binding;\n",
    "crate_alias": "use af_core as core2;\n",
    "crate_alias_then_ledger": 'use af_core as c;\npub fn x() { let _ = c::ledger::sha256_hex(b""); }\n',
    "crate_group_self_alias": "use af_core::{self as c};\n",
    "crate_group_self_alias_then_ledger": 'use af_core::{self as c};\npub fn x() { let _ = c::ledger::sha256_hex(b""); }\n',
    "crate_braced_alias": "use {af_core as c};\n",
    "boundary_group_self_alias": "use af_boundary::{self as b};\n",
    "crate_group_self": "use crate::{self as c};\n",
}

# Pure code the guard must not flag: the control for every table above.
PURE_FORMS = {
    "collections_use": "use std::collections::BTreeMap;\n",
    "collections_group": "use std::{collections::BTreeMap, fmt};\n",
    "comment_mentions": "// std::fs::read and env!(\"X\") and use std::io;\n/* use std::process; /* nested */ */\n",
    "doc_comment_mentions": "/// Never `std::fs::read`, `include_str!` or `binding`.\npub fn x() {}\n",
    "string_mentions": 'pub const NOTE: &str = "std::fs::read // not code /* env!(\\"x\\") */";\n',
    "raw_string_mentions": 'pub const NOTE: &str = r#"use std::fs; "quoted""#;\n',
    "char_and_lifetime": "pub fn x<'a>(s: &'a str) -> char { let _c = '{'; s.chars().next().unwrap_or('x') }\n",
    "identifier_env": "pub fn x(env: u8, environment: u8) -> bool { env != environment }\n",
    "af_core_pure_use": "use af_core::render::{Render, inject_block};\n",
    "inline_pure_std_path": 'pub fn x() -> bool { std::path::Path::new("/").is_absolute() }\n',
    "struct_field_named_exists": "pub struct S { pub exists: bool }\npub fn x(s: &S) -> bool { s.exists }\n",
    "struct_literal_named_exists": "pub struct S { pub exists: bool }\npub fn x() -> S { S { exists: true } }\n",
    "local_named_metadata": "pub fn x(metadata: u8, read_dir: u8) -> u8 { metadata + read_dir }\n",
    "free_fn_named_metadata": "fn metadata(v: u8) -> u8 { v }\npub fn x() -> u8 { metadata(1) }\n",
    "ident_named_print": "pub fn x(print: u8, println: u8, dbg: u8) -> bool { print != println && println != dbg }\n",
    "pure_macros": 'pub fn x() -> String { assert!(true); debug_assert_eq!(1, 1); format!("{}", 1) }\n',
    "path_alias_pure_call_form": "use std::path::Path as P;\npub fn x(p: &P) -> bool { P::is_absolute(p) }\n",
    "path_alias_pure_method": 'use std::path::Path as P;\npub fn x() -> bool { P::new("/").is_absolute() }\n',
    "non_path_alias_named_exists": "use other::Thing as T;\npub fn x() -> bool { T::exists() }\n",
    "type_alias_of_non_path": "type N = u8;\npub fn x() -> u8 { N::max_value() }\n",
    "type_alias_wrapping_pathbuf": "type P = Wrapper<std::path::PathBuf>;\npub fn x() -> bool { P::exists() }\n",
    "type_alias_of_vec_of_path": "use std::path::Path;\ntype P = Vec<Path>;\npub fn x() -> bool { P::exists() }\n",
    "type_alias_of_ref_path": "use std::path::Path;\ntype P<'a> = &'a Path;\npub fn x() -> bool { P::exists() }\n",
    "path_alias_raw_ident_pure_call_form": "use std::path::Path as r#P;\npub fn x(p: &r#P) -> bool { r#P::is_absolute(p) }\n",
    "raw_ident_named_exists": "pub fn x(r#type: u8, r#fn: u8) -> u8 { r#type + r#fn }\n",
    "ufcs_trait_item_not_io_named": "pub fn x<T: Tr>() -> u8 { <T as Tr>::name() }\n",
    "ufcs_pure_path_item": "use std::path::Path;\npub fn x(p: &Path) -> bool { <Path>::is_absolute(p) }\n",
    "ident_named_os": "pub fn x(os: u8, os_fd: u8) -> u8 { os + os_fd }\n",
    "os_mentions_in_comments_and_strings": '// use std::os::unix::fs::symlink;\npub const N: &str = "std::os::fd <Path>::exists";\n',
    "print_mentions_in_comments_and_strings": '// println!("x"); p.exists()\npub const N: &str = "dbg!(v) .metadata()";\n',
}


def _read(repo: Path, relative: str) -> str:
    return (repo / relative).read_text("utf-8")


@pytest.mark.parametrize("relative", AF_REVIEW_PURE)
def test_af_review_prompt_and_parse_do_no_io(repo: Path, relative: str):
    """원장 #25 — 유지(리뷰어 독립성: 리뷰어 입력은 host·install 상태를 읽지 못한다); 설계 G-P6·`af-review` `lib.rs` "Pure: no IO": `prompt.rs`·`parse.rs`는 `std::fs`·`io`·`process`·`env`·`net`·`os`(`use std::{..}` 묶음·앞 `::`·별칭·`extern crate std` 포함)과 `include*!`·`env!`를 쓰지 않는다.

    This is a token guard, not a proof: it lexes out comments and literals, drops the trailing ``#[cfg(test)]``
    module (which must be the last item) and looks for IO paths and aliasing forms. Someone who controls the
    whole file and wants to evade a lexical check still can; its job is to catch accidental IO. ``launch.rs``
    (an argv constant) is not covered.
    """
    assert boundary_policy.source_violations(_read(repo, relative)) == []


def test_comment_checker_reads_no_file_system_binding_or_ledger(repo: Path):
    """원장 #39·#146 — 유지(comment checker는 순수 판정); `comment.rs:11-12`("nothing here reads the file system, a binding or a ledger"): `af-boundary/src/comment.rs`는 IO 토큰과 함께 `af_core::ledger`·`binding`(`crate::binding`·`af_boundary::binding` 포함)도 쓰지 않는다.

    The same token guard as ``prompt.rs``/``parse.rs`` (``tests/boundary_policy.py``), with the binding and ledger
    tokens added; the trailing ``#[cfg(test)]`` module is excluded and must be the last item.
    """
    assert boundary_policy.source_violations(_read(repo, COMMENT_CHECKER), comment_rules=True) == []


@pytest.mark.parametrize("comment_rules", (False, True), ids=("af-review", "comment"))
@pytest.mark.parametrize("case", sorted(IO_BYPASSES))
def test_boundary_io_guard_catches_known_bypasses(repo: Path, case: str, comment_rules: bool):
    """원장 해당 없음 — 설계 §4.3 INV-1(구조 경계): IO 우회 반례(모듈별 `use`, `use std::{..}` 묶음, 공백·줄바꿈 낀 경로, 앞 `::std::`, `use std as`·`extern crate std`, `std::os`(`unix::fs`·`fd`·`unix::net`), `use .. Path as P`·`type P = Path;`(우변이 정확히 `Path`/`PathBuf`; `r#P` 원시 식별자 포함) 별칭 뒤의 `P::exists(p)`, UFCS `<Path>::exists(p)`, `include*!`·`env!`, `#[path]`, 문자열·주석을 가장한 위장)가 하나씩 RED가 된다. 토큰 검사이므로 모든 우회를 막는다는 증명은 아니다: 파일 안에서 `use .. as`·`type ..=`로 드러나지 않는 경로 타입 별칭(형제 모듈 재수출·제네릭 인자), 코드를 생성하는 매크로, 목록 밖 이름의 메서드는 덮지 않는다(자세한 범위는 `boundary_policy` 모듈 docstring)."""
    relative = COMMENT_CHECKER if comment_rules else AF_REVIEW_PURE[0]
    text = _before_test_module(_read(repo, relative), IO_BYPASSES[case])
    assert boundary_policy.source_violations(text, comment_rules=comment_rules) != []


@pytest.mark.parametrize("case", sorted(COMMENT_BYPASSES))
def test_comment_checker_guard_catches_binding_and_ledger_bypasses(repo: Path, case: str):
    """원장 해당 없음 — `comment.rs:11-12`: `af_core::ledger`·`binding`을 끌어오는 형태(경로·묶음·공백 낀 경로·모듈 선언·crate 별칭)가 하나씩 RED가 된다."""
    text = _before_test_module(_read(repo, COMMENT_CHECKER), COMMENT_BYPASSES[case])
    assert boundary_policy.source_violations(text, comment_rules=True) != []


@pytest.mark.parametrize("comment_rules", (False, True), ids=("af-review", "comment"))
@pytest.mark.parametrize("case", sorted(PURE_FORMS))
def test_boundary_io_guard_accepts_pure_code(repo: Path, case: str, comment_rules: bool):
    """원장 해당 없음 — 설계 §4.3 INV-1(구조 경계): 대조군. 주석·문자열·원시 문자열·문자 리터럴·`env` 식별자·허용 `use`는 통과한다(위 우회 표가 "무엇이든 RED"가 아님을 보인다)."""
    relative = COMMENT_CHECKER if comment_rules else AF_REVIEW_PURE[0]
    text = _before_test_module(_read(repo, relative), PURE_FORMS[case])
    assert boundary_policy.source_violations(text, comment_rules=comment_rules) == []


@pytest.mark.parametrize("relative", AF_REVIEW_PURE)
def test_boundary_io_guard_checks_everything_but_the_trailing_test_module(repo: Path, relative: str):
    """원장 해당 없음 — 설계 §4.3 INV-1(구조 경계): 끝의 `#[cfg(test)]` 모듈만 제외한다 — 그 안의 `std::fs`는 통과하고, 모듈이 파일 끝이 아니면(뒤에 코드가 있거나 중간으로 옮겨지면) RED다."""
    text = _read(repo, relative)
    assert "\n#[cfg(test)]\nmod " in text
    head, _, module = text.rpartition("\n#[cfg(test)]\nmod ")
    test_module = "#[cfg(test)]\nmod " + module
    inside = text.replace("mod tests {\n", "mod tests {\n    use std::fs;\n    use std::process::Command;\n", 1)
    assert inside != text
    assert boundary_policy.source_violations(inside) == []
    for tail in ("\nuse std::fs;\n", "\npub fn after() {}\n"):
        moved = head + "\n" + test_module.rstrip("\n") + "\n" + tail
        assert boundary_policy.source_violations(moved) != [], tail
    unclosed = head + "\n#[cfg(test)]\nmod tests {\n    fn t() {}\n"
    assert boundary_policy.source_violations(unclosed) != []
    assert boundary_policy.source_violations(head + "\n/* unterminated\n") != []


@pytest.mark.parametrize("relative", AF_REVIEW_PURE)
def test_boundary_io_guard_ends_the_test_module_by_brace_depth_not_by_column_zero(repo: Path, relative: str):
    """원장 해당 없음 — 설계 §4.3 INV-1(구조 경계): 끝의 `#[cfg(test)]` 모듈의 끝은 0번 열 `}`가 아니라 리터럴을 지운 텍스트의 중괄호 깊이다 — 원시 문자열 안의 0번 열 `}`가 모듈을 일찍 닫거나(오탐) 모듈 밖 원시 문자열이 판정을 바꾸지 못하고, 모듈 뒤의 진짜 `use std::fs`는 여전히 RED다."""
    text = _read(repo, relative)
    raw_close = 'const RAW: &str = r#"\n}\n"#;\n'
    inside = text.replace("mod tests {\n", "mod tests {\n    " + raw_close, 1)
    assert inside != text
    assert boundary_policy.source_violations(inside) == [], "a column-0 `}` in a raw string inside the module"
    outside = _before_test_module(text, "pub " + raw_close)
    assert outside != text
    assert boundary_policy.source_violations(outside) == [], "a column-0 `}` in a raw string outside the module"
    after = boundary_policy.source_violations(inside.rstrip("\n") + "\nuse std::fs;\n")
    assert any("not the last item" in line for line in after) and any("std IO module" in line for line in after), after
    unclosed = text.replace("mod tests {\n", "mod tests {\n    " + raw_close, 1).rstrip("\n").removesuffix("}")
    assert boundary_policy.source_violations(unclosed) != [], "the raw-string `}` must not stand in for the closing brace"
