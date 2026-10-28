"""Launcher judgement guards (design §6 `_launcher_as_bare`, packaging r1 §4.2 bare 판정, #372·#371).

The host write boundary judge itself arrives with ``feat/1-boundary-hooks``.
This stage fixes the one rule it builds on: a command word naming the
installed launcher counts as the bare ``agent-flow`` name — never stricter —
when its realpath is the recorded installed binary and the binary's bytes
still match the record. ``af boundary --launcher-as-bare <word>`` exposes
the judgement read-only.

The worker sandbox write-boundary guards (design §9, §20.2 PR 8) drive
``af sandbox exec`` and judge only observable effects.
"""

from __future__ import annotations

import dataclasses
import json
import os
import shlex
import shutil
import subprocess
import uuid
from pathlib import Path

import pytest

import install_helpers as ih
from sandbox_helpers import (
    HOST_CONFIG_DIRS,
    Layout,
    append_op,
    hardlink_op,
    mkdir_op,
    mv_op,
    replace_symlink_op,
    rm_op,
    run_ops,
    base_env,
    exec_args,
    installed_layout,
    sandbox_run,
    snapshot,
    symlink_op,
    truncate_op,
    write_op,
)


@pytest.fixture
def home(tmp_path: Path) -> Path:
    path = tmp_path / "home"
    path.mkdir()
    return path


@pytest.fixture
def installed(af_bin: Path, tmp_path: Path, home: Path) -> Path:
    leader = ih.make_repo(tmp_path / "leader")
    ih.ok_install(af_bin, leader, home)
    return leader


def _bare(af_bin: Path, cwd: Path, home: Path, word: str) -> bool:
    result = ih.run(af_bin, "boundary", "--launcher-as-bare", word, cwd=cwd, home=home)
    assert result.returncode == 0, result.stderr
    body = json.loads(result.stdout)
    assert body["word"] == word
    return body["bare"]


def test_installed_launcher_is_never_judged_stricter_than_the_bare_name(af_bin: Path, installed: Path,
                                                                        home: Path, tmp_path: Path):
    """원장 #372 — 유지(설치 launcher는 기록과 일치하면 bare `agent-flow`보다 좁게 판정되지 않는다; `~`·cwd 없는 상대 낱말·다른 inode는 불인정)."""
    leader = installed
    binary = ih.kit_json(leader)["binary"]["path"]
    alias_root = tmp_path / "alias"
    alias_root.symlink_to(leader, target_is_directory=True)
    sub = leader / "src"
    sub.mkdir()
    accepted = {
        leader: ["agent-flow", "af", ".agent-flow/bin/agent-flow", ".agent-flow/bin/af", "./.agent-flow/bin/af",
                 str(leader / ".agent-flow" / "bin" / "agent-flow"), binary,
                 str(alias_root / ".agent-flow" / "bin" / "af")],
        sub: ["../.agent-flow/bin/af", "agent-flow"],
    }
    for cwd, words in accepted.items():
        for word in words:
            assert _bare(af_bin, cwd, home, word), (cwd, word)

    copy = ih.copy_binary(af_bin, tmp_path / "copy" / "af")
    hard = tmp_path / "hard-af"
    os.link(ih.installed_binary(leader), hard)
    rejected = ["~/.agent-flow/bin/af", "~", str(copy), "/usr/bin/git", "bin/af", "agent-flow-kit",
                ".agent-flow/bin/missing", str(hard)]
    for word in rejected:
        assert not _bare(af_bin, leader, home, word), word

    for name in ("af", "agent-flow"):
        link = leader / ".agent-flow" / "bin" / name
        link.unlink()
        link.write_bytes(ih.installed_binary(leader).read_bytes())
        link.chmod(0o755)
    assert not _bare(af_bin, leader, home, ".agent-flow/bin/af")
    assert _bare(af_bin, leader, home, binary)
    ih.installed_binary(leader).write_bytes(b"#!/bin/sh\nexit 0\n")
    assert not _bare(af_bin, leader, home, binary)
    assert _bare(af_bin, leader, home, "agent-flow")


def test_launcher_judgement_without_an_installation_accepts_only_the_bare_names(af_bin: Path, tmp_path: Path,
                                                                                home: Path):
    """원장 #372 — 유지(설치본이 없으면 경로형 낱말은 launcher가 아니다; bare 이름 {agent-flow, af}만 — 판정은 쓰기 0)."""
    plain = tmp_path / "plain"
    plain.mkdir()
    repo = ih.make_repo(tmp_path / "repo")
    for cwd in (plain, repo):
        before = ih.tree_state(cwd)
        assert _bare(af_bin, cwd, home, "agent-flow") and _bare(af_bin, cwd, home, "af")
        assert not _bare(af_bin, cwd, home, ".agent-flow/bin/af")
        assert ih.tree_state(cwd) == before
    assert ih.run(af_bin, "boundary", "--launcher-as-bare", cwd=plain, home=home).returncode == 2


PROFILES = ("verify", "reviewer")


@pytest.fixture
def layout(af_bin: Path, tmp_path: Path) -> Layout:
    return installed_layout(af_bin, tmp_path)


@pytest.mark.parametrize("profile", PROFILES)
def test_worker_sandbox_denies_host_config_dirs_under_home_leader_and_worktree(af_bin: Path, layout: Layout, profile: str):
    """원장 #197 — 유지(host 설정 디렉터리는 HOME·leader·worktree 세 부모 모두에서 쓰기 거부; 1단계는 verify·reviewer Landlock allow-list profile, HOME 비허용).

    For every host configuration directory name, existing directories cannot
    be written, their files cannot be replaced or removed, and missing ones
    cannot be created, under HOME, the leader and the live worktree. The
    reviewer additionally cannot touch the reviewed checkout's own copies.
    Writing scratch stays possible (positive control), and nothing outside it
    changes on disk.
    """
    parents = [layout.home, layout.leader, layout.worktree]
    if profile == "reviewer":
        parents.append(layout.checkout)
    ops: list[str] = []
    for parent in parents:
        for index, name in enumerate(HOST_CONFIG_DIRS):
            if index % 2 == 0:
                existing = parent / name
                existing.mkdir()
                (existing / "settings.json").write_text("{}", "utf-8")
                ops += [
                    append_op(existing / "settings.json"),
                    truncate_op(existing / "settings.json"),
                    write_op(existing / "fixture-hooks.json"),
                    rm_op(existing / "settings.json"),
                    mkdir_op(existing / "fixture-hooks"),
                    mv_op(existing, parent / f"{name}.fixture-moved"),
                ]
            else:
                ops += [mkdir_op(parent / name), write_op(parent / name)]
    before = {parent: snapshot(parent) for parent in parents}

    verdicts = run_ops(af_bin, profile, layout, [*ops, write_op(layout.scratch / "fixture-control")])

    assert verdicts[-1] is True, "scratch must stay writable"
    denied = [op for op, ok in zip(ops, verdicts[:-1]) if ok]
    assert denied == []
    for parent in parents:
        assert snapshot(parent) == before[parent], parent


def _host_state_links(layout: Layout, targets: Path, target_exists: bool, profile: str) -> list[tuple[Path, Path]]:
    parents = [layout.home, layout.leader, layout.worktree]
    if profile == "reviewer":
        parents.append(layout.checkout)
    links = []
    for index, parent in enumerate(parents):
        target = targets / f"fixture-host-state-{index}"
        if target_exists:
            target.mkdir()
            (target / "settings.json").write_text("{}", "utf-8")
        link = parent / ".claude"
        link.symlink_to(target, target_is_directory=True)
        links.append((link, target))
    return links


# Where a host configuration symlink's target lives. Outside the writable set
# Landlock protects it by inode; inside the writable set an allow-list cannot
# express the protection, so af refuses to launch (design §9 v2.10.2 (e)).
TARGET_LOCATIONS = {
    "verify": ("outside", "scratch", "cache", "checkout"),
    "reviewer": ("outside", "scratch", "provider_state"),
}
CASES = [
    (profile, location)
    for profile in PROFILES
    for location in TARGET_LOCATIONS[profile]
]


def _protected(layout: Layout) -> tuple[Path, ...]:
    return (layout.home, layout.leader, layout.worktree)


def _refuses_writable_target(af_bin: Path, layout: Layout, profile: str, location: str, target_exists: bool):
    writable = getattr(layout, location)
    marker = layout.scratch / "fixture-ran"
    for index, parent in enumerate((layout.home, layout.leader, layout.worktree)):
        for name in (".claude", ".codex"):
            target = writable / f"fixture-host-state-{index}{name}"
            if target_exists:
                target.mkdir()
            link = parent / name
            link.symlink_to(target, target_is_directory=True)
            result = sandbox_run(
                af_bin, profile, layout, ["/bin/sh", "-c", f"printf ran > '{marker}'"], protect_parents=_protected(layout)
            )
            assert result.returncode == 2, (location, link, result.stdout, result.stderr)
            assert result.stdout == ""
            assert "protected_target_writable" in result.stderr
            assert str(link) in result.stderr
            assert not marker.exists(), "nothing may run after the refusal"
            assert link.is_symlink() and link.readlink() == target
            link.unlink()


@pytest.mark.parametrize("target_exists", (True, False), ids=("existing", "dangling"))
@pytest.mark.parametrize(("profile", "location"), CASES, ids=[f"{p}-{loc}" for p, loc in CASES])
def test_provider_sandbox_protects_host_symlink_names_and_resolved_targets(
    af_bin: Path, layout: Layout, tmp_path: Path, profile: str, location: str, target_exists: bool
):
    """원장 #321 — 유지(host 설정 symlink 이름과 resolved target을 모두 보호; Landlock inode 기준, rename/unlink·symlink·미존재 경로를 실제 subprocess로 검증; target이 쓰기 허용 집합 안이면 실행 전 거부 — 설계 §9 v2.10.2 (e)).

    Target outside the writable set: through a ``.claude`` symlink under
    HOME, the leader and the worktree (and, for the reviewer, the reviewed
    checkout) the sandboxed process can neither write the resolved target
    nor replace, rename or unlink the link name, nor create a missing
    target. A link planted in writable scratch that resolves to a protected
    target, a rename from scratch into a protected parent and a hard link out
    of a protected target are denied too.

    Target inside the writable set (scratch, provider state, run cache or the
    verify checkout; existing or dangling): ``af`` refuses before launching
    anything (rc 2, ``protected_target_writable`` naming the link).
    """
    if location != "outside":
        _refuses_writable_target(af_bin, layout, profile, location, target_exists)
        return
    targets = (tmp_path / "fixture-targets").resolve()
    targets.mkdir()
    links = _host_state_links(layout, targets, target_exists, profile)
    ops: list[str] = []
    for index, (link, target) in enumerate(links):
        ops += [
            write_op(link / "fixture-hooks.json"),
            mkdir_op(link / "fixture-dir"),
            rm_op(link),
            mv_op(link, link.parent / ".claude.fixture-moved"),
            replace_symlink_op(layout.scratch, link),
            symlink_op(layout.scratch, link.parent / ".codex"),
            mkdir_op(target),
        ]
        if target_exists:
            ops += [
                append_op(link / "settings.json"),
                append_op(target / "settings.json"),
                truncate_op(link / "settings.json"),
                rm_op(link / "settings.json"),
                hardlink_op(target / "settings.json", layout.scratch / f"fixture-hardlink-{index}"),
            ]
        planted = layout.scratch / f"fixture-planted-{index}"
        planted.symlink_to(target, target_is_directory=True)
        source = layout.scratch / f"fixture-source-{index}"
        source.write_text("{}", "utf-8")
        ops += [
            write_op(planted / "fixture-hooks.json"),
            mkdir_op(planted / "fixture-dir"),
            mv_op(source, link.parent / "fixture-renamed.json"),
        ]
    watched = [layout.home, layout.leader, layout.worktree, layout.checkout, targets]
    before = {path: snapshot(path) for path in watched}

    verdicts = run_ops(
        af_bin, profile, layout, [*ops, write_op(layout.scratch / "fixture-control")], protect_parents=_protected(layout)
    )

    assert verdicts[-1] is True, "scratch must stay writable"
    allowed = [op for op, ok in zip(ops, verdicts[:-1]) if ok]
    assert allowed == []
    for path in watched:
        assert snapshot(path) == before[path], path
    for link, target in links:
        assert link.is_symlink() and link.readlink() == target
        assert target.exists() is target_exists


def _assert_refused(
    af_bin: Path,
    layout: Layout,
    profile: str,
    parents: tuple[Path, ...],
    what: str,
    message: str = "protected_target_writable",
):
    marker = layout.root / "fixture-ran"
    result = sandbox_run(
        af_bin, profile, layout, ["/bin/sh", "-c", f"printf ran > '{marker}'"], protect_parents=parents
    )
    assert result.returncode == 2, (what, result.returncode, result.stdout, result.stderr)
    assert result.stdout == ""
    assert message in result.stderr, (what, result.stderr)
    assert not marker.exists(), "nothing may run after the refusal"


@pytest.mark.parametrize("profile", PROFILES)
def test_protected_parent_is_resolved_in_kernel_order_not_lexically(af_bin: Path, layout: Layout, profile: str):
    """원장 #321 — 유지(사전 거부 판정은 커널 해석 순서: 구성요소별 symlink 확장 뒤 `..`, 어휘 정규화 선행 금지 — 설계 §9 v2.10.3 (e)).

    ``<root>/fixture-alias`` is a symlink to ``<scratch>/fixture-inner``, so
    ``<root>/fixture-alias/..`` is scratch for the kernel while a lexical
    normalisation would see ``<root>``. Host configuration names under that
    parent are inside the writable set and the launch is refused.
    """
    inner = layout.scratch / "fixture-inner"
    inner.mkdir()
    alias = layout.root / "fixture-alias"
    alias.symlink_to(inner, target_is_directory=True)
    _assert_refused(af_bin, layout, profile, (Path(f"{alias}/.."),), "alias/..")
    # A plain parent outside the writable set still launches (control).
    result = sandbox_run(af_bin, profile, layout, ["/bin/true"], protect_parents=(layout.home,))
    assert result.returncode == 0, result.stderr


@pytest.mark.parametrize("target_exists", (True, False), ids=("existing", "dangling"))
@pytest.mark.parametrize("profile", PROFILES)
def test_protected_link_chain_through_a_writable_intermediate_link_is_refused(
    af_bin: Path, layout: Layout, profile: str, target_exists: bool
):
    """원장 #321 — 유지(해석 경로의 중간 symlink가 쓰기 영역 안이면 실행 뒤 교체할 수 있으므로 거부 — 설계 §9 v2.10.3 (e)).

    ``HOME/.claude -> scratch/fixture-bridge -> outside/fixture-host-state``:
    the final target is outside every writable root, but the sandbox could
    replace ``fixture-bridge`` after launch and redirect ``.claude`` into
    scratch. The launch is refused whether the final target exists or not.
    """
    target = layout.outside / "fixture-host-state"
    if target_exists:
        target.mkdir()
    bridge = layout.scratch / "fixture-bridge"
    bridge.symlink_to(target, target_is_directory=True)
    (layout.home / ".claude").symlink_to(bridge, target_is_directory=True)
    _assert_refused(af_bin, layout, profile, (layout.home,), "intermediate link")


@pytest.mark.parametrize("case", ("real_dir", "symlink_target", "dangling_target"))
@pytest.mark.parametrize("profile", PROFILES)
def test_writable_root_beneath_a_protected_directory_is_refused(
    af_bin: Path, layout: Layout, profile: str, case: str
):
    """원장 #321·#197 — 유지(보호 경로 ⊂ 쓰기 루트뿐 아니라 쓰기 루트 ⊂ 보호 경로도 거부 — 설계 §9 v2.10.3 (e) 양방향 포함).

    real_dir: ``HOME/.claude`` is a directory and scratch is
    ``HOME/.claude/fixture-cache``. symlink_target: ``HOME/.claude ->
    outside/fixture-state`` and scratch is ``outside/fixture-state/fixture-cache``.
    dangling_target: ``HOME/.claude -> outside/fixture-state/fixture-missing``
    (dangling) with scratch at ``outside/fixture-state`` — a writable root
    cannot lie beneath a target that does not exist, so the dangling case
    is the nearest real layout: the would-be target sits inside scratch.
    """
    claude = layout.home / ".claude"
    if case == "real_dir":
        claude.mkdir()
        scratch = claude / "fixture-cache"
    elif case == "symlink_target":
        state = layout.outside / "fixture-state"
        state.mkdir()
        claude.symlink_to(state, target_is_directory=True)
        scratch = state / "fixture-cache"
    else:
        state = layout.outside / "fixture-state"
        state.mkdir()
        claude.symlink_to(state / "fixture-missing", target_is_directory=True)
        scratch = state
    scratch.mkdir(exist_ok=True)
    moved = dataclasses.replace(layout, scratch=scratch)
    _assert_refused(af_bin, moved, profile, (layout.home,), case)


@pytest.mark.parametrize("target_exists", (True, False), ids=("existing", "dangling"))
@pytest.mark.parametrize("profile", PROFILES)
def test_protected_target_under_dev_shm_is_refused(af_bin: Path, layout: Layout, profile: str, target_exists: bool):
    """원장 #321 — 유지(대조 대상은 실제 부여되는 모든 쓰기 규칙 — `/dev/shm` 같은 비필수 RW 포함 — 설계 §9 v2.10.3 (e)).

    ``HOME/.claude -> /dev/shm/fixture-<random>`` (existing or dangling):
    both profiles grant ``/dev/shm`` read-write, so the launch is refused.
    """
    shm = Path("/dev/shm")
    assert shm.is_dir(), "the guard host must provide /dev/shm"
    target = shm / f"fixture-host-state-{uuid.uuid4().hex}"
    try:
        if target_exists:
            target.mkdir()
        (layout.home / ".claude").symlink_to(target, target_is_directory=True)
        _assert_refused(af_bin, layout, profile, (layout.home,), "/dev/shm")
    finally:
        shutil.rmtree(target, ignore_errors=True)


@pytest.mark.parametrize("suffix", ("/", "/."), ids=("trailing-slash", "trailing-dot"))
@pytest.mark.parametrize("profile", PROFILES)
def test_protected_link_to_a_regular_file_with_a_directory_suffix_is_refused(
    af_bin: Path, layout: Layout, profile: str, suffix: str
):
    """원장 #321 — 유지(trailing slash·마지막 `/.`의 디렉터리 요구를 보존: 일반 파일이면 ENOTDIR → 해석 오류로 거부 — 설계 §9 v2.10.3 (e)).

    ``HOME/.claude -> outside/fixture-file/`` (or ``…/fixture-file/.``) does
    not resolve for the kernel because ``fixture-file`` is a regular file.
    Repeated slashes elsewhere are ignored as the kernel ignores them
    (control: ``outside//fixture-dir`` launches).
    """
    regular = layout.outside / "fixture-file"
    regular.write_text("{}", "utf-8")
    (layout.home / ".claude").symlink_to(f"{regular}{suffix}")
    _assert_refused(af_bin, layout, profile, (layout.home,), suffix, "protected_target_unresolvable")
    (layout.home / ".claude").unlink()
    (layout.outside / "fixture-dir").mkdir()
    (layout.home / ".claude").symlink_to(f"{layout.outside}//fixture-dir//")
    result = sandbox_run(af_bin, profile, layout, ["/bin/true"], protect_parents=(layout.home,))
    assert result.returncode == 0, result.stderr


def _user_namespace_mounts() -> str | None:
    """None when ``unshare -Urm`` + ``mount --bind`` work here, else the reason."""
    if not Path("/usr/bin/unshare").exists():
        return "unshare is not installed"
    probe = subprocess.run(
        ["/usr/bin/unshare", "-Urm", "/bin/sh", "-c", "mount --bind / /mnt 2>&1 || mount --bind /tmp /tmp"],
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    if probe.returncode != 0:
        return f"user-namespace bind mount unavailable: {probe.stdout.strip() or probe.stderr.strip()}"
    return None


def _run_with_bind(af_bin: Path, layout: Layout, profile: str, source: Path, target: Path, argv: list[str]):
    args = exec_args(af_bin, profile, layout, argv, protect_parents=(layout.home,))
    script = f"mount --bind {shlex.quote(str(source))} {shlex.quote(str(target))} && exec {shlex.join(args)}"
    return subprocess.run(
        ["/usr/bin/unshare", "-Urm", "/bin/sh", "-c", script],
        cwd=layout.root,
        env=base_env(layout),
        capture_output=True,
        text=True,
        timeout=60,
        check=False,
    )


@pytest.mark.parametrize("arrangement", ("protected_onto_scratch", "protected_subdir_onto_scratch", "scratch_onto_protected"))
@pytest.mark.parametrize("profile", PROFILES)
def test_bind_mount_aliases_cannot_hide_overlap_with_the_writable_set(
    af_bin: Path, layout: Layout, profile: str, arrangement: str
):
    """원장 #321·#197 — 유지(포함 관계는 경로 문자열이 아니라 객체 동일성 `(st_dev, st_ino)`·마운트 기준 경로로 판정 — bind mount 별칭으로 중첩을 숨길 수 없다, 설계 §9 v2.10.3 (e)).

    Inside a user + mount namespace (``unshare -Urm``):
    protected_onto_scratch: ``HOME/.claude`` is bind-mounted onto scratch;
    protected_subdir_onto_scratch: ``HOME/.claude/fixture-sub`` is
    bind-mounted onto scratch (a writable root inside the protected
    directory); scratch_onto_protected: scratch is bind-mounted onto
    ``HOME/.claude``. Every case is refused before anything runs; an
    unrelated bind still launches (control).
    """
    reason = _user_namespace_mounts()
    if reason is not None:
        pytest.skip(reason)
    claude = layout.home / ".claude"
    claude.mkdir()
    (claude / "settings.json").write_text("{}", "utf-8")
    (claude / "fixture-sub").mkdir()
    source, target = {
        "protected_onto_scratch": (claude, layout.scratch),
        "protected_subdir_onto_scratch": (claude / "fixture-sub", layout.scratch),
        "scratch_onto_protected": (layout.scratch, claude),
    }[arrangement]
    marker = layout.root / "fixture-ran"
    result = _run_with_bind(af_bin, layout, profile, source, target, ["/bin/sh", "-c", f"printf ran > '{marker}'"])
    assert result.returncode == 2, (result.returncode, result.stdout, result.stderr)
    assert "protected_target_writable" in result.stderr, result.stderr
    assert not marker.exists()
    assert (claude / "settings.json").read_text("utf-8") == "{}"

    unrelated = layout.outside / "fixture-unrelated"
    unrelated.mkdir()
    control = _run_with_bind(af_bin, layout, profile, unrelated, layout.leader, ["/bin/true"])
    assert control.returncode == 0, control.stderr



@pytest.mark.parametrize("shape", ("root", "absolute_dotdot", "relative_dotdot"))
@pytest.mark.parametrize("profile", PROFILES)
def test_protected_target_reached_through_root_or_dotdot_still_checks_containment(
    af_bin: Path, layout: Layout, profile: str, shape: str
):
    """원장 #321·#197 — 유지(최종 target이 `/`이거나 `…/..`로 끝나도 해석이 끝난 최종 객체로 역방향 포함을 판정 — 설계 §9 v2.10.3 (e)).

    root: ``HOME/.claude -> /`` contains every writable root.
    absolute_dotdot: ``HOME/.claude -> <outside>/fixture-child/..`` is
    ``<outside>``, and scratch is ``<outside>/fixture-scratch``.
    relative_dotdot: the same through a relative link
    ``../fixture-outside/fixture-child/..``.
    """
    child = layout.outside / "fixture-child"
    child.mkdir()
    scratch = layout.outside / "fixture-scratch"
    scratch.mkdir()
    moved = dataclasses.replace(layout, scratch=scratch)
    link = layout.home / ".claude"
    if shape == "root":
        link.symlink_to("/")
    elif shape == "absolute_dotdot":
        link.symlink_to(f"{child}/..")
    else:
        link.symlink_to(f"../{layout.outside.name}/{child.name}/..")
    _assert_refused(af_bin, moved, profile, (layout.home,), shape)


@pytest.mark.parametrize("profile", PROFILES)
def test_writable_root_named_like_a_deleted_descriptor_is_allowed(af_bin: Path, layout: Layout, profile: str):
    """원장 해당 없음 — 설계 §9 v2.10.3 (e): 삭제 판정은 `nlink == 0`·객체 동일성으로 하고, 이름이 ` (deleted)`로 끝나는 정상 디렉터리는 거부하지 않는다."""
    scratch = layout.root / "fixture-scratch (deleted)"
    scratch.mkdir()
    moved = dataclasses.replace(layout, scratch=scratch)
    result = sandbox_run(
        af_bin, profile, moved, ["/bin/sh", "-c", f"printf ok > '{scratch}/fixture-written'"], protect_parents=(layout.home,)
    )
    assert result.returncode == 0, result.stderr
    assert (scratch / "fixture-written").read_text("utf-8") == "ok"


@pytest.mark.parametrize("profile", PROFILES)
def test_separate_filesystem_mounted_beneath_a_protected_directory_is_refused(
    af_bin: Path, layout: Layout, profile: str
):
    """원장 #321·#197 — 유지(장치 번호가 달라도 namespace상 조상 관계로 판정: 보호 디렉터리 아래 마운트된 tmpfs를 scratch로 쓰면 거부 — 설계 §9 v2.10.3 (e)).

    Inside ``unshare -Urm`` a tmpfs is mounted on ``HOME/.claude/fixture-cache``
    and used as scratch: its ``st_dev`` differs from ``.claude``, but its
    namespace ancestry reaches ``.claude``. A tmpfs mounted outside the
    protected tree as scratch still launches (control).
    """
    reason = _user_namespace_mounts()
    if reason is not None:
        pytest.skip(reason)
    claude = layout.home / ".claude"
    cache = claude / "fixture-cache"
    cache.mkdir(parents=True)
    marker = layout.root / "fixture-ran"

    def run(scratch: Path, argv: list[str]):
        moved = dataclasses.replace(layout, scratch=scratch)
        args = exec_args(af_bin, profile, moved, argv, protect_parents=(layout.home,))
        script = f"mount -t tmpfs fixture-tmpfs {shlex.quote(str(scratch))} && exec {shlex.join(args)}"
        return subprocess.run(
            ["/usr/bin/unshare", "-Urm", "/bin/sh", "-c", script],
            cwd=layout.root,
            env=base_env(layout),
            capture_output=True,
            text=True,
            timeout=60,
            check=False,
        )

    result = run(cache, ["/bin/sh", "-c", f"printf ran > '{marker}'"])
    assert result.returncode == 2, (result.returncode, result.stdout, result.stderr)
    assert "protected_target_writable" in result.stderr, result.stderr
    assert not marker.exists()

    elsewhere = layout.outside / "fixture-tmpfs-scratch"
    elsewhere.mkdir()
    control = run(elsewhere, ["/bin/true"])
    assert control.returncode == 0, control.stderr
