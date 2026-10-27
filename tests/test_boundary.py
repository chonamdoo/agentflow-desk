from __future__ import annotations

from pathlib import Path

import pytest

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
    snapshot,
    symlink_op,
    truncate_op,
    write_op,
)

PROFILES = ("verify", "reviewer")


@pytest.fixture
def layout(tmp_path: Path) -> Layout:
    return Layout.create(tmp_path)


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


@pytest.mark.parametrize("target_exists", (True, False), ids=("existing", "dangling"))
@pytest.mark.parametrize("profile", PROFILES)
def test_provider_sandbox_protects_host_symlink_names_and_resolved_targets(
    af_bin: Path, layout: Layout, tmp_path: Path, profile: str, target_exists: bool
):
    """원장 #321 — 유지(host 설정 symlink 이름과 resolved target을 모두 보호; Landlock inode 기준, rename/unlink·symlink·미존재 경로를 실제 subprocess로 검증).

    Through a ``.claude`` symlink under HOME, the leader and the worktree
    (and, for the reviewer, the reviewed checkout) the sandboxed process can
    neither write the resolved target nor replace, rename or unlink the link
    name, nor create a missing target. A link planted in writable scratch
    that resolves to a protected target, a rename from scratch into a
    protected parent and a hard link out of a protected target are denied too.
    """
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

    verdicts = run_ops(af_bin, profile, layout, [*ops, write_op(layout.scratch / "fixture-control")])

    assert verdicts[-1] is True, "scratch must stay writable"
    allowed = [op for op, ok in zip(ops, verdicts[:-1]) if ok]
    assert allowed == []
    for path in watched:
        assert snapshot(path) == before[path], path
    for link, target in links:
        assert link.is_symlink() and link.readlink() == target
        assert target.exists() is target_exists
