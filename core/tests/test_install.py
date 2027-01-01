from __future__ import annotations

import hashlib
import json
import os
import pwd
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
from pathlib import Path

import pytest
import yaml

import install_helpers as ih
import ledger_fixture as lf
from release_helpers import build_release, read_sums, sha256, tarball_name, workspace_version


def test_package_excludes_maintainer_and_references(repo: Path, af_bin: Path, tmp_path: Path):
    """원장 #230 — 유지(개발 정책·maintainer·references는 배포·설치 산출물에 들어가지 않는다; #317·#339 같은 경계).

    The release dry-run produces exactly the tarball, ``SHA256SUMS`` and
    ``install.sh``. The tarball carries only the binary and LICENSE, the
    binary is the one that was built, and every asset is covered by the sums.
    """
    out = tmp_path / "dist"
    result = build_release(repo, af_bin, out)
    assert result.returncode == 0, result.stderr

    version = workspace_version(repo)
    tarball = out / tarball_name(version)
    assert sorted(p.name for p in out.iterdir()) == sorted(
        [tarball.name, "SHA256SUMS", "install.sh"]
    )

    with tarfile.open(tarball, "r:gz") as archive:
        members = archive.getmembers()
        assert sorted(m.name for m in members) == ["LICENSE", "af"]
        assert all(m.isfile() for m in members)
        binary = archive.extractfile("af").read()
        license_text = archive.extractfile("LICENSE").read()
        mode = archive.getmember("af").mode
    assert binary == af_bin.read_bytes()
    assert license_text == (repo / "LICENSE").read_bytes()
    assert mode & 0o777 == 0o755

    sums = read_sums(out / "SHA256SUMS")
    assert sums == {
        tarball.name: sha256(tarball),
        "install.sh": sha256(out / "install.sh"),
    }
    assert (out / "install.sh").read_bytes() == (repo / "installer" / "install.sh").read_bytes()


def test_release_dry_run_is_reproducible(repo: Path, af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — packaging r1 §3.4: 같은 바이너리 → 같은 tarball·SHA256SUMS(게시 없음)."""
    first = build_release(repo, af_bin, tmp_path / "a")
    second = build_release(repo, af_bin, tmp_path / "b")
    assert first.returncode == 0 and second.returncode == 0, first.stderr + second.stderr
    assert (tmp_path / "a" / "SHA256SUMS").read_bytes() == (tmp_path / "b" / "SHA256SUMS").read_bytes()


def test_release_dry_run_refuses_a_binary_of_another_version(repo: Path, tmp_path: Path):
    """원장 해당 없음 — packaging r1 §3.4: Cargo 정본 버전과 다른 바이너리는 묶지 않는다(쓰기 0)."""
    fake = tmp_path / "af"
    fake.write_text("#!/bin/sh\necho 'af 0.0.1'\n")
    fake.chmod(0o755)
    out = tmp_path / "dist"
    result = build_release(repo, fake, out)
    assert result.returncode != 0
    assert f"binary reports 'af 0.0.1', Cargo.toml says {workspace_version(repo)}" in result.stderr
    assert not out.exists() or list(out.iterdir()) == []


@pytest.mark.parametrize("tool", ("tar", "gzip", "sha256sum", "cp"))
def test_release_dry_run_fails_closed_when_a_packaging_step_fails(
    repo: Path, af_bin: Path, tmp_path: Path, tool: str
):
    """원장 해당 없음 — packaging r1 §3.4: 묶기 단계(tar·gzip·sums·복사)가 실패하면 rc≠0이고 산출물을 공개하지 않는다.

    The failing tool still writes partial output first, the way a tar that
    hits an I/O error mid-stream does.
    """
    fake_bin = tmp_path / "fakebin"
    fake_bin.mkdir()
    real = shutil.which(tool, path="/usr/bin:/bin")
    assert real is not None
    shim = fake_bin / tool
    shim.write_text(
        "#!/bin/sh\n"
        f'"{real}" "$@" 2>/dev/null | head -c 64 2>/dev/null\n'
        f'echo "{tool}: injected failure" >&2\n'
        "exit 2\n"
    )
    shim.chmod(0o755)
    out = tmp_path / "dist"
    result = build_release(repo, af_bin, out, path_prefix=fake_bin)
    assert result.returncode != 0, result.stdout
    assert "release dry run:" not in result.stdout
    assert not out.exists() or list(out.iterdir()) == []
    assert [p.name for p in tmp_path.iterdir() if p.name.startswith(".")] == []


# --- project installation (packaging r1 §4–§5, design §6·§15; §20.2 PR 4) ------

SKILL_MD = ".agent-flow/skills/agent-flow/SKILL.md"
GENERIC = ".agent-flow/profiles/generic.yaml"
TEMPLATE = ".agent-flow/templates/_shared/review/correctness.md"
HOOK_NAMES = ("bind-host-worktree", "comment-checker", "guard-host-worktree", "guard-protected-branch",
              "session-compacting", "session-render", "spool-command-run", "stop-gate",
              "worktree-tripwire")  # + 1b §33.10·§33.11·§32.x feat/1b-hooks-3


@pytest.fixture
def home(tmp_path: Path) -> Path:
    path = tmp_path / "home"
    path.mkdir()
    return path


@pytest.fixture
def leader(tmp_path: Path) -> Path:
    return ih.make_repo(tmp_path / "leader")


def _write_receipt(leader: Path, record: dict) -> None:
    (ih.kit_dir(leader) / "kit-assets.json").write_text(json.dumps(record), "utf-8")


def test_install_writes_kit_json_schema_2_with_the_binary_copy_links_and_pins(
        af_bin: Path, leader: Path, home: Path, repo: Path):
    """원장 #164 — 유지(설치본은 repo-local `<common>/agent-flow/kit/`; packaging r1 §4.3 kit.json schema 2 필수 필드)."""
    result = ih.ok_install(af_bin, leader, home)
    common = (leader / ".git").resolve()
    kit = ih.kit_json(leader)
    assert kit["schema"] == 2 and kit["generation"] == 1
    assert kit["kit"]["name"] == "agent-flow"
    assert kit["kit"]["version"] == workspace_version(repo)
    assert kit["kit"]["target"] == "x86_64-unknown-linux-musl"
    assert kit["kit"]["artifact_digest"] == sha256(af_bin)
    assert kit["kit_origin"] == {"kind": "path", "path": str(af_bin.resolve()), "sha256": sha256(af_bin),
                                 "version": workspace_version(repo)}
    assert set(kit["kit"]["build"]) == {"commit", "rustc"}
    assert kit["root"] == {"leader": str(leader.resolve()), "common_dir": str(common)}
    binary = ih.installed_binary(leader)
    assert kit["binary"]["path"] == str(common / "agent-flow" / "kit" / "bin" / "af")
    assert kit["binary"]["sha256"] == sha256(af_bin) == ih.sha256(binary)
    assert kit["binary"]["size"] == binary.stat().st_size
    assert binary.read_bytes() == af_bin.read_bytes()
    assert binary.stat().st_mode & 0o777 == 0o755
    links = [str(leader.resolve() / ".agent-flow" / "bin" / name) for name in ("af", "agent-flow")]
    assert kit["binary"]["links"] == links
    for link in links:
        assert os.readlink(link) == kit["binary"]["path"]
    assert kit["hooks"] == {"enabled": True, "hosts": ["claude"]}
    assert sorted(kit["managed_hooks"]) == sorted(HOOK_NAMES)
    assert kit["host_registrations"]["claude"]["file"] == ".claude/settings.local.json"
    assert len(kit["host_registrations"]["claude"]["digest"]) == 64
    gitconfig = common / "agent-flow" / "gitconfig"
    assert kit["git_config_global_digest"] == ih.sha256(gitconfig)
    assert kit["installed_at"] and kit["updated_at"] == kit["installed_at"]
    assert kit["profile"] == {"selected": "generic", "selected_by": "fallback", "installed": ["generic"]}
    toolchain = {"git", "uv", "python", "node"}
    if sys.platform == "linux":
        toolchain.add("systemd-run")
        pin = kit["toolchain"]["systemd-run"]
        if pin is not None:
            path = Path(pin["path"])
            assert path in {Path("/usr/bin/systemd-run"), Path("/bin/systemd-run")}
            assert pin["sha256"] == ih.sha256(path)
            assert pin["version"].startswith("systemd ")
    assert set(kit["toolchain"]) == toolchain
    assert set(kit["providers"]) == {"claude", "codex", "omp"}
    first = result.stdout.splitlines()[0]
    assert "(generation 1)" in first and str(leader.resolve()) in first
    journal = json.loads((ih.kit_dir(leader) / "install.journal.json").read_text("utf-8"))
    assert journal["generation"] == 1 and journal["state"] == "committed"
    assert ih.receipt(leader)["version"] == 1 and ih.receipt(leader)["generation"] == 1


def test_install_pins_the_embedded_pricing_table_and_schema_digests(af_bin: Path, leader: Path, home: Path,
                                                                      repo: Path):
    """원장 해당 없음 — 설계 §16.2·product-gaps G-P5·G-P13: `pricing.json`·`schemas/*`는 내장 자산이고 install이 digest를 pin한다."""
    ih.ok_install(af_bin, leader, home)
    pins = ih.kit_json(leader)["asset_pins"]
    expected = {"pricing.json"} | {
        p.relative_to(repo / "assets").as_posix() for p in (repo / "assets" / "schemas").glob("*.json")
    }
    assert expected == {
        "pricing.json", "schemas/plan-submit.schema.json", "schemas/handoff.schema.json",
        "schemas/review-verdict.schema.json", "schemas/command-request.schema.json",
    }
    assert set(pins) == expected
    for rel, digest in pins.items():
        assert digest == sha256(repo / "assets" / rel), rel


@pytest.mark.parametrize("kind", ("plan", "handoff"))
def test_plan_submit_schema_is_an_embedded_pinned_asset(repo: Path, af_bin: Path, tmp_path: Path, kind: str):
    """원장 해당 없음 — product-gaps G-P5: `af plan|handoff schema`는 내장 schema와 digest를 출력하고 아무것도 쓰지 않는다(설치본 없으면 rc 2, §14.1 v2.10.4)."""
    name = {"plan": "plan-submit", "handoff": "handoff"}[kind]
    path = repo / "assets" / "schemas" / f"{name}.schema.json"
    bare = ih.make_repo(tmp_path / "bare")
    missing = ih.run(af_bin, kind, "schema", cwd=bare, home=tmp_path)
    assert missing.returncode == 2 and missing.stdout == ""
    assert "installation could not be found" in missing.stderr
    installed = ih.install_repo(af_bin, tmp_path / "installed")
    before = ih.tree_state(tmp_path)
    result = ih.run(af_bin, kind, "schema", cwd=installed, home=tmp_path)
    assert result.returncode == 0, result.stderr
    body = json.loads(result.stdout)
    assert body == {"name": name, "path": f"schemas/{name}.schema.json", "sha256": sha256(path),
                    "schema": json.loads(path.read_text("utf-8"))}
    schema = body["schema"]
    assert schema["type"] == "object" and schema["additionalProperties"] is False
    assert ih.tree_state(tmp_path) == before
    assert (repo / "assets" / "schemas" / "review-verdict.schema.json").is_file()
    for extra in (["schema", "x"], ["schemas"]):
        assert ih.run(af_bin, kind, *extra, cwd=installed, home=tmp_path).returncode == 2


def test_reinstall_updates_unedited_managed_files(af_bin: Path, leader: Path, home: Path):
    """원장 #1 — 유지(재설치는 사용자가 편집하지 않은 kit 관리 파일을 최신으로 갱신한다; 판정 = receipt digest)."""
    ih.ok_install(af_bin, leader, home)
    for rel in (SKILL_MD, GENERIC, TEMPLATE):
        target = leader / rel
        shipped = target.read_bytes()
        old = b"# what an older kit shipped\n"
        target.write_bytes(old)
        record = ih.receipt(leader)
        record["files"][rel] = hashlib.sha256(old).hexdigest()
        _write_receipt(leader, record)
        result = ih.ok_install(af_bin, leader, home)
        assert target.read_bytes() == shipped, rel
        assert f"upgraded: {rel}" in result.stdout
        assert "backup: " not in result.stdout
        assert ih.receipt(leader)["files"][rel] == hashlib.sha256(shipped).hexdigest()


def test_reinstall_upgrades_untouched_skill_and_keeps_user_edit(af_bin: Path, leader: Path, home: Path):
    """원장 #156 — 유지(hash가 다른 사용자 편집 skill은 덮지 않고, 기록과 같은 파일만 갱신·보고한다)."""
    ih.ok_install(af_bin, leader, home)
    skill = leader / SKILL_MD
    edited = b"---\nname: agent-flow\n---\n# our team rules\n"
    skill.write_bytes(edited)
    template = leader / TEMPLATE
    shipped_template = template.read_bytes()
    result = ih.ok_install(af_bin, leader, home)
    assert skill.read_bytes() == edited
    assert result.stdout.count(f"skipped (user-modified): {SKILL_MD}") == 1
    assert template.read_bytes() == shipped_template
    assert f"user-modified): {TEMPLATE}" not in result.stdout


def test_reinstall_never_launders_a_user_edit_into_the_record(af_bin: Path, leader: Path, home: Path):
    """원장 #157 — 유지(기록과 다른 내용을 기록으로 승격하지 않고, 편집은 매 재설치 보존·같은 편집은 1회만 알림(receipt 기록), 백업은 미러 트리 밖)."""
    ih.ok_install(af_bin, leader, home)
    target = leader / GENERIC
    recorded = ih.receipt(leader)["files"][GENERIC]
    target.write_bytes(b"id: generic\n# ours\n")
    for attempt in range(3):
        result = ih.ok_install(af_bin, leader, home)
        assert target.read_bytes() == b"id: generic\n# ours\n"
        assert result.stdout.count(f"skipped (user-modified): {GENERIC}") == (1 if attempt == 0 else 0)
        assert ih.receipt(leader)["files"][GENERIC] == recorded
    target.write_bytes(b"id: generic\n# ours, again\n")
    again = ih.ok_install(af_bin, leader, home)
    assert again.stdout.count(f"skipped (user-modified): {GENERIC}") == 1
    assert ih.receipt(leader)["files"][GENERIC] == recorded
    assert not list((leader / ".agent-flow" / "profiles").glob("*.bak*"))
    assert not (leader / ".agent-flow" / "backups").exists()


def test_unrecorded_assets_upgrade_once_inside_and_untouched_outside(af_bin: Path, leader: Path, home: Path):
    """원장 #176 — 유지(`.agent-flow` 안 무기록 자산은 백업 뒤 1회 갱신, 밖은 미변경, symlink 경유 쓰기 금지)."""
    ih.ok_install(af_bin, leader, home)
    target = leader / TEMPLATE
    shipped = target.read_bytes()
    target.write_bytes(b"# stale copy\n")
    (ih.kit_dir(leader) / "kit-assets.json").unlink()
    result = ih.ok_install(af_bin, leader, home)
    assert target.read_bytes() == shipped
    assert f"upgraded: {TEMPLATE}" in result.stdout
    backups = [p for p in (leader / ".agent-flow" / "backups").rglob("*") if p.is_file()]
    assert [p.read_bytes() for p in backups] == [b"# stale copy\n"]
    assert f"backup: {backups[0].relative_to(leader).as_posix()}" in result.stdout
    assert not list(target.parent.glob("*.bak*"))
    again = ih.ok_install(af_bin, leader, home)
    assert f"upgraded: {TEMPLATE}" not in again.stdout

    outside = home.parent / "shared-templates"
    outside.mkdir()
    (outside / "correctness.md").write_bytes(b"# shared\n")
    review = leader / ".agent-flow" / "templates" / "_shared" / "review"
    shutil.rmtree(review)
    review.symlink_to(outside, target_is_directory=True)
    result = ih.ok_install(af_bin, leader, home)
    assert (outside / "correctness.md").read_bytes() == b"# shared\n"
    assert f"skipped (symlinked path): {TEMPLATE}" in result.stdout


def test_unrecorded_assets_outside_agent_flow_are_left_alone(af_bin: Path, leader: Path, home: Path):
    """원장 #231 — 유지(경로·이름만으로 소유를 추정해 지우거나 덮지 않는다; 기록 없는 host 경로의 사용자 사본은 보존·무기록)."""
    entry = leader / ".claude" / "skills" / "agent-flow"
    entry.mkdir(parents=True)
    (entry / "SKILL.md").write_bytes(b"# our own agent-flow notes\n")
    result = ih.ok_install(af_bin, leader, home)
    assert not entry.is_symlink()
    assert (entry / "SKILL.md").read_bytes() == b"# our own agent-flow notes\n"
    assert "skipped (not managed): .claude/skills/agent-flow" in result.stdout
    assert not any(k.startswith(".claude/") for k in ih.receipt(leader)["files"])
    again = ih.ok_install(af_bin, leader, home)
    assert (entry / "SKILL.md").read_bytes() == b"# our own agent-flow notes\n"
    assert "skipped (not managed): .claude/skills/agent-flow" in again.stdout


def test_symlinked_host_skill_root_is_skipped_not_written_through(af_bin: Path, leader: Path, home: Path,
                                                                    tmp_path: Path):
    """원장 #4 — 유지(symlink된 host skill root 밖에 쓰지 않고 사용자 native skill을 묵시적으로 덮지 않는다)."""
    shared = tmp_path / "shared-skills"
    (shared / "other").mkdir(parents=True)
    (leader / ".claude").mkdir()
    (leader / ".claude" / "skills").symlink_to(shared, target_is_directory=True)
    before = ih.tree_state(shared)
    result = ih.ok_install(af_bin, leader, home)
    assert ih.tree_state(shared) == before
    assert "skipped (symlinked path): .claude/skills/agent-flow" in result.stdout


def test_reinstall_keeps_installed_at_and_bumps_updated_at(af_bin: Path, leader: Path, home: Path):
    """원장 #107 — 유지(재설치는 `installed_at` 보존, `updated_at`만 갱신; packaging r1 generation은 install마다 증가)."""
    ih.ok_install(af_bin, leader, home)
    first = ih.kit_json(leader)
    ih.ok_install(af_bin, leader, home, "--no-hooks")
    second = ih.kit_json(leader)
    assert second["installed_at"] == first["installed_at"]
    assert second["updated_at"] >= first["updated_at"]
    assert second["generation"] == first["generation"] + 1
    assert ih.receipt(leader)["generation"] == second["generation"]
    assert second["hooks"]["enabled"] is False
    assert ih.managed_commands(ih.claude_settings(leader)) == []


def test_install_keeps_full_runtime_profile_catalog_and_custom_profiles(af_bin: Path, leader: Path, home: Path,
                                                                         run_af, repo: Path):
    """원장 #147 — 유지(내장 profile 카탈로그는 좁히지 않고 `generic`은 항상 깔린다; custom·local은 보존, 수정본 무백업 삭제 없음)."""
    catalog = sorted(p.stem for p in (repo / "assets" / "profiles").glob("*.yaml"))
    other = ih.install_repo(af_bin, leader.parent / "other")
    listed = ih.run(af_bin, "kit", "assets", "--list", cwd=other, home=home).stdout.splitlines()
    assert sorted(p[len("profiles/"):-len(".yaml")] for p in listed if p.startswith("profiles/")) == catalog
    assert {"generic", "python", "node", "typescript"} <= set(catalog)

    profiles = leader / ".agent-flow" / "profiles"
    profiles.mkdir(parents=True)
    (profiles / "house.yaml").write_bytes(b"id: house\n")
    (profiles / "python.local.yaml").write_bytes(b"gates: []\n")
    ih.ok_install(af_bin, leader, home, "--profile", "python")
    assert ih.kit_json(leader)["profile"] == {"selected": "python", "selected_by": "explicit",
                                              "installed": ["generic", "python"]}
    for pid in ("generic", "python"):
        assert (profiles / f"{pid}.yaml").read_bytes() == (repo / "assets" / "profiles" / f"{pid}.yaml").read_bytes()
    ih.ok_install(af_bin, leader, home, "--profile", "node")
    assert (profiles / "house.yaml").read_bytes() == b"id: house\n"
    assert (profiles / "python.local.yaml").read_bytes() == b"gates: []\n"
    assert (profiles / "python.yaml").is_file() and (profiles / "generic.yaml").is_file()
    assert ih.kit_json(leader)["profile"]["installed"] == ["generic", "node", "python"]
    bad = ih.install(af_bin, leader, home, "--profile", "cobol")
    assert bad.returncode == 2 and "cobol" in bad.stderr


def test_every_profile_declares_branching_contract_and_ignore_rules_once(af_bin: Path, leader: Path, home: Path,
                                                                          repo: Path):
    """원장 #20 — 유지(각 profile은 branching·PR target을 선언하고, install은 ignore 규칙을 중복 추가하지 않는다)."""
    for path in sorted((repo / "assets" / "profiles").glob("*.yaml")):
        profile = yaml.safe_load(path.read_text("utf-8"))
        assert profile["id"] == path.stem
        assert {"strategy", "base", "integration"} <= set(profile["branching"]), path.name
        assert profile["pr"]["target_branch"], path.name
        assert all(gate["id"] != "architecture-lint" for gate in profile.get("gates", [])), path.name
        assert isinstance(profile.get("test_paths"), list), path.name
        assert not {"reviewer", "model", "effort"} & set(profile), path.name
    for _ in range(3):
        ih.ok_install(af_bin, leader, home)
    lines = [line for line in ih.exclude_lines(leader) if line and not line.startswith("#")]
    assert lines and len(lines) == len(set(lines))


def test_reinstall_preserves_local_reviewer_policy_without_shipped_pin(af_bin: Path, leader: Path, home: Path,
                                                                        repo: Path):
    """원장 #282 — 유지(배포 profile은 reviewer model·effort를 고정하지 않고, 고정은 local override로만 — 재설치에 보존)."""
    for path in (repo / "assets" / "profiles").glob("*.yaml"):
        text = path.read_text("utf-8")
        assert not re.search(r"^\s*(model|effort|reviewer_model)\s*:", text, re.M), path.name
    local = leader / ".agent-flow" / "profiles" / "python.local.yaml"
    ih.ok_install(af_bin, leader, home, "--profile", "python")
    local.write_bytes(b"review:\n  model: claude-opus-x\n  effort: high\n")
    for _ in range(2):
        ih.ok_install(af_bin, leader, home, "--profile", "python")
        assert local.read_bytes() == b"review:\n  model: claude-opus-x\n  effort: high\n"
    assert ".agent-flow/profiles/python.local.yaml" not in ih.receipt(leader)["files"]


def test_generated_ignore_patterns_are_root_anchored(af_bin: Path, leader: Path, home: Path):
    """원장 #22 — 유지(install이 쓰는 ignore 패턴은 루트 고정; 저장소의 다른 `skills/*/agents/` 같은 source를 숨기지 않는다)."""
    ih.ok_install(af_bin, leader, home)
    managed = [line for line in ih.exclude_lines(leader) if line and not line.startswith("#")]
    assert managed and all(line.startswith(("/", "!/")) for line in managed)
    for rel in ("skills/x/agents/a.md", "pkg/.agent-flow/notes.md", "pkg/.claude/settings.local.json"):
        (leader / rel).parent.mkdir(parents=True, exist_ok=True)
        (leader / rel).write_text("x\n")
    status = ih.git(leader, "status", "--porcelain", "--untracked-files=all")
    for rel in ("skills/x/agents/a.md", "pkg/.agent-flow/notes.md", "pkg/.claude/settings.local.json"):
        assert rel in status, rel


def test_exclude_keeps_team_pin_spec_compositions_and_project_skills_trackable(af_bin: Path, leader: Path,
                                                                                home: Path):
    """원장 #270 — 유지(tracked `.gitignore`는 고치지 않고 `info/exclude` 6패턴만 관리; team.yaml·spec.md·compositions·node-types·project-skills는 추적 가능)."""
    (leader / ".gitignore").write_bytes(b"*.log\n")
    ih.git(leader, "add", ".gitignore")
    ih.git(leader, "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "ignore")
    exclude = leader / ".git" / "info" / "exclude"
    exclude.parent.mkdir(exist_ok=True)
    exclude.write_text("# user rule\n*.tmp\n")
    ih.ok_install(af_bin, leader, home)
    assert (leader / ".gitignore").read_bytes() == b"*.log\n"
    lines = ih.exclude_lines(leader)
    assert lines[:2] == ["# user rule", "*.tmp"]
    for pattern in ("/.agent-flow/*", "!/.agent-flow/team.yaml", "!/.agent-flow/spec.md",
                    "!/.agent-flow/compositions/", "!/.agent-flow/node-types/", "!/.agent-flow/project-skills/"):
        assert lines.count(pattern) == 1, pattern
    tracked = [".agent-flow/team.yaml", ".agent-flow/spec.md", ".agent-flow/compositions/x/1.yaml",
               ".agent-flow/node-types/n.yaml", ".agent-flow/project-skills/house/SKILL.md"]
    for rel in tracked:
        (leader / rel).parent.mkdir(parents=True, exist_ok=True)
        (leader / rel).write_text("x\n")
    status = ih.git(leader, "status", "--porcelain", "--untracked-files=all").splitlines()
    assert sorted(line[3:] for line in status) == sorted(tracked)
    ih.ok_install(af_bin, leader, home)
    assert ih.exclude_lines(leader) == lines


def test_install_does_not_warn_for_negated_ignore_matches(af_bin: Path, leader: Path, home: Path):
    for _ in range(2):
        result = ih.ok_install(af_bin, leader, home)
        assert "exclude hides a team-tracked path" not in result.stdout + result.stderr


def test_install_warns_only_for_a_path_git_actually_ignores(af_bin: Path, leader: Path, home: Path):
    ih.ok_install(af_bin, leader, home)
    # A tracked ignore file outranks info/exclude's negations.
    ignore = b"/.agent-flow/spec.md\n"
    (leader / ".gitignore").write_bytes(ignore)
    ih.git(leader, "add", ".gitignore")
    ih.git(leader, "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "ignore spec")
    for _ in range(2):
        result = ih.ok_install(af_bin, leader, home)
        warnings = [line for line in (result.stdout + result.stderr).splitlines()
                    if "exclude hides a team-tracked path" in line]
        assert len(warnings) == 1, warnings
        assert ".gitignore:1:/.agent-flow/spec.md\t.agent-flow/spec.md" in warnings[0]
        assert ih.git(leader, "check-ignore", "--no-index", ".agent-flow/spec.md") == ".agent-flow/spec.md"
        assert (leader / ".gitignore").read_bytes() == ignore


def test_reinstall_leaves_tracked_tree_clean(af_bin: Path, leader: Path, home: Path):
    """원장 #83 — 유지(install이 다시 쓰는 관리 파일은 추적되지 않고 재설치가 tracked tree를 더럽히지 않는다)."""
    ih.ok_install(af_bin, leader, home)
    assert ih.git(leader, "status", "--porcelain", "--untracked-files=all") == ""
    ih.ok_install(af_bin, leader, home, "--profile", "python")
    assert ih.git(leader, "status", "--porcelain", "--untracked-files=all") == ""
    assert not (leader / "AGENTS.md").exists() and not (leader / "CLAUDE.md").exists()


def test_install_leaves_project_workflows_untouched(af_bin: Path, leader: Path, home: Path):
    """원장 #242 — 유지(install은 `.agent-flow/workflows/`를 만들지 않고 기존 사본은 바이트 그대로 둔다)."""
    ih.ok_install(af_bin, leader, home)
    workflows = leader / ".agent-flow" / "workflows"
    assert not workflows.exists()
    workflows.mkdir()
    (workflows / "default.yaml").write_bytes(b"name: default\n# ours\n")
    ih.ok_install(af_bin, leader, home)
    assert (workflows / "default.yaml").read_bytes() == b"name: default\n# ours\n"
    assert [p.name for p in workflows.iterdir()] == ["default.yaml"]


def test_install_never_creates_memory_dir_and_preserves_legacy_memory(af_bin: Path, leader: Path, home: Path):
    """원장 #188 — 유지(install은 memory 디렉터리를 만들지 않고 미등록 lore·memory 명령을 안내하지 않는다)."""
    ih.ok_install(af_bin, leader, home)
    assert not (leader / ".agent-flow" / "memory").exists()
    for path in (leader / ".agent-flow").rglob("*"):
        if path.is_file() and not path.is_symlink():
            text = path.read_text("utf-8", errors="replace")
            assert not re.search(r"\b(af|agent-flow) (memory|lore)\b", text), path


def test_install_leaves_legacy_memory_untouched(af_bin: Path, leader: Path, home: Path):
    """원장 #342 — 유지(은퇴 memory reader·빈 memory 생성 부활 금지; legacy memory·사용자 bytes는 설치·재설치에 보존)."""
    memory = leader / ".agent-flow" / "memory"
    memory.mkdir(parents=True)
    (memory / "entities.jsonl").write_bytes(b'{"k": 1}\n')
    for _ in range(2):
        ih.ok_install(af_bin, leader, home)
        assert [p.name for p in memory.iterdir()] == ["entities.jsonl"]
        assert (memory / "entities.jsonl").read_bytes() == b'{"k": 1}\n'


def test_install_never_installs_or_registers_graphify(af_bin: Path, leader: Path, home: Path):
    """원장 #11 — 유지(기본 Graphify 설치·host 등록·초기 graph 생성은 retired, 복원 금지)."""
    ih.ok_install(af_bin, leader, home)
    assert not [p for p in leader.rglob("*") if "graphify" in p.name.lower()]
    for path in [leader / ".claude" / "settings.local.json", *(leader / ".agent-flow").rglob("*")]:
        if path.is_file() and not path.is_symlink():
            assert b"graphify" not in path.read_bytes().lower(), path


def test_install_removes_broad_codex_project_trust(af_bin: Path, leader: Path, home: Path):
    """원장 #62 — 유지(reverted 설계 복원 금지: host 설정은 읽기 전용, Codex broad trust 자동 등록 없음 — HOME 아래 쓰기 0)."""
    codex = home / ".codex"
    codex.mkdir()
    (codex / "config.toml").write_bytes(b'[projects."/"]\ntrust_level = "untrusted"\n')
    before = ih.tree_state(home)
    ih.ok_install(af_bin, leader, home)
    assert ih.tree_state(home) == before
    assert not (leader / ".codex").exists() and not (leader / ".omp").exists()


def test_hook_runtime_stays_repo_local_not_user_global(af_bin: Path, leader: Path, home: Path, tmp_path: Path):
    """원장 #164 — 유지(hook runtime·installer를 사용자 전역 공유 runtime으로 재중앙화하지 않는다)."""
    xdg = tmp_path / "xdg"
    xdg.mkdir()
    before = ih.tree_state(home), ih.tree_state(xdg)
    ih.ok_install(af_bin, leader, home, extra_env={"XDG_STATE_HOME": str(xdg), "XDG_CONFIG_HOME": str(xdg)})
    assert (ih.tree_state(home), ih.tree_state(xdg)) == before
    binary = ih.kit_json(leader)["binary"]["path"]
    assert binary.startswith(str((leader / ".git").resolve()) + "/")
    commands = ih.managed_commands(ih.claude_settings(leader))
    assert commands
    for _, command in commands:
        assert shlex.split(command)[0] == binary


def test_install_help_writes_nothing_and_unknown_args_are_rejected(af_bin: Path, leader: Path, home: Path):
    """원장 #187 — 유지(`install --help`는 root 오류보다 먼저 usage만 출력·무기록; 모르는 인자·값 없는 옵션은 거부)."""
    before = ih.tree_state(leader)
    for args in (("--help",), ("-h",), ("--root", str(leader / "missing"), "--help")):
        result = ih.install(af_bin, leader, home, *args)
        assert result.returncode == 0, result.stderr
        assert result.stdout.startswith("usage: af install")
        assert ih.tree_state(leader) == before
    for args in (("--bogus",), ("--profile",), ("--hosts",), ("--hosts", "vim"), ("--toolchain", "git"),
                 ("--toolchain", "git=relative/git"), ("extra",), ("--registration",),
                 ("--restore-backup",), ("--registration", "team"),
                 ("--registration", "shared", "--registration", "local")):
        result = ih.install(af_bin, leader, home, *args)
        assert result.returncode == 2, (args, result.stdout)
        assert result.stdout == ""
        assert ih.tree_state(leader) == before, args


@pytest.mark.parametrize("args", (("--root=",), ("--root", ""), ("--root", "--no-hooks")))
def test_install_root_requires_a_real_value(af_bin: Path, leader: Path, home: Path, args):
    """원장 #155 — 유지(빈 값·플래그 모양 값은 cwd로 접히지 않고 거부)."""
    (leader / "--no-hooks").mkdir()
    before = ih.tree_state(leader)
    result = ih.install(af_bin, leader, home, *args)
    assert result.returncode == 2
    assert result.stderr.strip().endswith("--root requires a value")
    assert ih.tree_state(leader) == before


def test_install_root_option_targets_that_root_or_fails(af_bin: Path, tmp_path: Path, home: Path):
    """원장 #155 — 유지(`--root`는 어느 진입점에서든 그 경로에 설치하거나 실패한다; cwd로 조용히 접히지 않는다)."""
    caller = ih.make_repo(tmp_path / "caller")
    target = ih.make_repo(tmp_path / "target")
    ih.ok_install(af_bin, target, home, "--root", str(target), cwd=caller)
    assert (target / ".agent-flow").is_dir() and not (caller / ".agent-flow").exists()
    assert not (caller / ".git" / "agent-flow").exists()

    rel = ih.make_repo(tmp_path / "rel" / "app")
    ih.ok_install(af_bin, rel, home, "--root", "app", cwd=tmp_path / "rel")
    assert (rel / ".agent-flow").is_dir()

    sub = target / "packages" / "app"
    sub.mkdir(parents=True)
    result = ih.install(af_bin, target, home, "--root", str(sub), cwd=caller)
    assert result.returncode == 2 and f"resolves to {target.resolve()}" in result.stderr
    assert not (sub / ".agent-flow").exists()

    plain = tmp_path / "plain.txt"
    plain.write_text("x")
    for bad in (plain, tmp_path / "missing", tmp_path):
        result = ih.install(af_bin, caller, home, "--root", str(bad), cwd=caller)
        assert result.returncode == 2, bad
    alias = tmp_path / "alias"
    alias.symlink_to(target, target_is_directory=True)
    result = ih.install(af_bin, caller, home, "--root", str(alias), cwd=caller)
    assert result.returncode == 2 and "symlink" in result.stderr


def test_run_install_alias_keeps_root_option(af_bin: Path, tmp_path: Path, home: Path):
    """원장 #16 — 유지(`run install` alias는 install로 동작하고 `--root`를 버리지 않는다)."""
    caller = ih.make_repo(tmp_path / "caller")
    target = ih.make_repo(tmp_path / "target")
    result = ih.run(af_bin, "run", "install", "--root", str(target), cwd=caller, home=home)
    assert result.returncode == 0, result.stderr
    assert (target / ".agent-flow").is_dir() and not (caller / ".agent-flow").exists()
    help_result = ih.run(af_bin, "run", "install", "--help", cwd=caller, home=home)
    assert help_result.returncode == 0 and help_result.stdout.startswith("usage: af install")


def test_worktrees_container_is_not_an_install_target(af_bin: Path, leader: Path, home: Path):
    """원장 #158 — 변경(architecture-lint는 1단계 gate에서 제외(P15); `<marker>/worktrees` 컨테이너 설치 금지·단일 resolver는 유지)."""
    for marker in (".claude", ".codex", ".omp", ".agent-flow"):
        container = leader / marker / "worktrees"
        container.mkdir(parents=True, exist_ok=True)
        result = ih.install(af_bin, leader, home, "--root", str(container))
        assert result.returncode == 2, marker
        assert list(container.iterdir()) == []
    outside = home / ".codex" / "worktrees"
    outside.mkdir(parents=True)
    result = ih.install(af_bin, leader, home, "--root", str(outside))
    assert result.returncode == 2 and list(outside.iterdir()) == []
    assert not (leader / ".git" / "agent-flow").exists()


def test_home_worktree_markers_are_not_project_roots(af_bin: Path, tmp_path: Path, home: Path):
    """원장 #29 — 유지(HOME의 worktree 마커는 프로젝트 루트가 아니고 leader는 common dir로 찾으며, 외부 checkout install은 leader를 덮지 않는다)."""
    ih.git(home, "init", "-q", "-b", "main")
    for bad in (home, home / ".codex" / "worktrees" / "x", Path("/")):
        bad.mkdir(parents=True, exist_ok=True)
        result = ih.install(af_bin, home, home, "--root", str(bad), cwd=home)
        assert result.returncode == 2, bad
    assert not (home / ".agent-flow").exists() and not (home / ".git" / "agent-flow").exists()
    leader = ih.make_repo(tmp_path / "leader")
    ih.ok_install(af_bin, leader, home)
    before = ih.tree_state(leader, skip=(".git",))
    kit_before = ih.tree_state(ih.kit_dir(leader))
    external = ih.linked_worktree(leader, tmp_path / "ext-home" / ".codex" / "worktrees" / "feat")
    result = ih.install(af_bin, leader, home, cwd=external)
    assert result.returncode == 0, result.stderr
    assert f"worktree install skipped: {leader.resolve()}" in result.stdout
    assert ih.tree_state(leader, skip=(".git",)) == before
    assert ih.tree_state(ih.kit_dir(leader)) == kit_before
    assert not (external / ".agent-flow").exists()


def test_install_inside_managed_worktree_uses_leader_install_or_blocks(af_bin: Path, leader: Path, home: Path):
    """원장 #15 — 유지(managed worktree 안 install은 설치본·run 상태를 만들지 않는다: leader 설치본 있으면 rc 0 skip, 없으면 rc 2; 둘 다 쓰기 0)."""
    wt = ih.linked_worktree(leader, leader.parent / "int-ws")
    leader_before = ih.tree_state(leader)
    wt_before = ih.tree_state(wt)
    result = ih.install(af_bin, leader, home, cwd=wt)
    assert result.returncode == 2
    assert f"install from the leader checkout: {leader.resolve()}" in result.stderr
    assert ih.tree_state(leader) == leader_before and ih.tree_state(wt) == wt_before

    ih.ok_install(af_bin, leader, home)
    leader_before = ih.tree_state(leader)
    for args in ((), ("--root", str(wt))):
        result = ih.install(af_bin, leader, home, *args, cwd=wt)
        assert result.returncode == 0, result.stderr
        assert f"worktree install skipped: {leader.resolve()}" in result.stdout
        assert ih.tree_state(leader) == leader_before and ih.tree_state(wt) == wt_before


def test_install_root_resolution_is_common_dir_based_and_omp_extension_has_no_resolver(
        af_bin: Path, leader: Path, home: Path):
    """원장 #314 — 유지(설치본 탐색은 common dir 해석 하나 — linked worktree 안 kit.json이 leader를 가리지 못한다; OMP extension은 1a에 없음)."""
    sub = leader / "src" / "deep"
    sub.mkdir(parents=True)
    ih.ok_install(af_bin, leader, home, cwd=sub)
    assert (leader / ".agent-flow").is_dir() and not (sub / ".agent-flow").exists()
    wt = ih.linked_worktree(leader, leader.parent / "wt")
    decoy = wt / ".agent-flow"
    decoy.mkdir()
    (decoy / "kit.json").write_text(json.dumps({"schema": 2, "binary": {"path": "/bin/false"}}))
    result = ih.run(af_bin, "status", cwd=wt, home=home)
    assert result.returncode == 0, result.stderr
    body = json.loads(result.stdout)
    assert body["root"]["leader"] == str(leader.resolve())
    assert body["install"]["binary"] == "verified"
    assert not (leader / ".omp").exists()


def test_run_from_codex_worktree_uses_leader_install_and_runtime_root(af_bin: Path, leader: Path, home: Path):
    """원장 #19 — 유지(프로젝트 안 `.codex` worktree의 실행은 leader 설치본·leader 쪽 runtime 상태를 쓰고 worktree에 상태를 만들지 않는다)."""
    ih.ok_install(af_bin, leader, home)
    wt = ih.linked_worktree(leader, leader / ".codex" / "worktrees" / "feat")
    before = ih.tree_state(wt)
    result = ih.run(af_bin, "status", cwd=wt, home=home)
    assert result.returncode == 0, result.stderr
    body = json.loads(result.stdout)
    assert body["root"] == {"leader": str(leader.resolve()), "common_dir": str((leader / ".git").resolve())}
    assert body["invocation"] == "installed"
    assert ih.tree_state(wt) == before


def test_linked_worktree_hooks_resolve_only_the_leader_install(af_bin: Path, leader: Path, home: Path,
                                                                tmp_path: Path):
    """원장 #330 — 유지(linked worktree의 hook·CLI는 HOME이 아닌 leader 설치본만 인정한다)."""
    ih.ok_install(af_bin, leader, home)
    home_kit = home / ".agent-flow"
    home_kit.mkdir()
    (home_kit / "kit.json").write_text("{}")
    wt = ih.linked_worktree(leader, tmp_path / "elsewhere" / "wt")
    binary = ih.kit_json(leader)["binary"]["path"]
    commands = ih.managed_commands(ih.claude_settings(leader))
    assert commands
    for _, command in commands:
        argv = shlex.split(command)
        assert argv[0] == binary and argv[1] == "hook"
        result = subprocess.run(command, shell=True, cwd=wt, env=ih.env(home), input="{}",
                                capture_output=True, text=True, timeout=30)
        assert result.returncode == 0, (command, result.stderr)
    body = json.loads(ih.run(af_bin, "status", cwd=wt, home=home).stdout)
    assert body["root"]["leader"] == str(leader.resolve())


def test_run_start_refuses_when_home_cannot_be_determined(af_bin: Path, leader: Path, home: Path):
    """원장 #315 — 유지(HOME을 정할 수 없으면 상태 루트 없음; `status`는 runtime root만 읽어 통과·보고하고 install은 경고만).

    This guard fixes the judgement table and that the recovery and install
    paths never stop on it.

    packaging r1 §4.7: HOME unset or empty falls back to passwd; a relative
    HOME is "cannot be determined"; empty or relative XDG_STATE_HOME is
    ignored; a relative AGENT_FLOW_STATE_ROOT is an explicit error.
    """
    ih.ok_install(af_bin, leader, home)

    def state_root(extra: dict) -> dict:
        environ = {"PATH": "/usr/bin:/bin", "LC_ALL": "C", **extra}
        result = subprocess.run([str(af_bin), "status"], cwd=leader, env=environ, capture_output=True,
                                text=True, timeout=30)
        assert result.returncode == 0, result.stderr
        return json.loads(result.stdout)["state_root"]

    passwd_home = pwd.getpwuid(os.getuid()).pw_dir
    assert state_root({"HOME": str(home)}) == {"path": f"{home}/.local/state/agent-flow"}
    assert state_root({"HOME": ""}) == {"path": f"{passwd_home}/.local/state/agent-flow"}
    assert state_root({}) == {"path": f"{passwd_home}/.local/state/agent-flow"}
    assert state_root({"HOME": "rel/home"}) == {"error": "home directory could not be determined"}
    assert state_root({"HOME": str(home), "XDG_STATE_HOME": ""}) == {"path": f"{home}/.local/state/agent-flow"}
    assert state_root({"HOME": str(home), "XDG_STATE_HOME": "rel"}) == {"path": f"{home}/.local/state/agent-flow"}
    assert state_root({"HOME": str(home), "XDG_STATE_HOME": "/x"}) == {"path": "/x/agent-flow"}
    assert state_root({"HOME": "rel", "AGENT_FLOW_STATE_ROOT": "/s"}) == {"path": "/s"}
    assert state_root({"HOME": str(home), "AGENT_FLOW_STATE_ROOT": ""}) == {"path": f"{home}/.local/state/agent-flow"}
    assert state_root({"HOME": str(home), "AGENT_FLOW_STATE_ROOT": "rel"}) == {
        "error": "AGENT_FLOW_STATE_ROOT must be an absolute path"}
    result = subprocess.run([str(af_bin), "install"], cwd=leader, env={"PATH": "/usr/bin:/bin", "HOME": "rel"},
                            capture_output=True, text=True, timeout=60)
    assert result.returncode == 0, result.stderr
    assert "home directory could not be determined" in result.stderr


def _active_claim(leader: Path, run: str) -> Path:
    claim = leader / ".agent-flow" / "runs" / run / "active"
    claim.parent.mkdir(parents=True, exist_ok=True)
    claim.write_text(json.dumps({"run": run}))
    return claim


def test_active_run_blocks_install_before_any_project_write(af_bin: Path, leader: Path, home: Path):
    """원장 #216 — 유지(활성 run 중 install은 프로젝트 쓰기 전에 거부된다; durable 판정 = claim ∨ ledger tail 미종료 ∨ ledger 손상)."""
    ih.ok_install(af_bin, leader, home)
    common = leader / ".git"
    run = lf.run_id(1)
    lf.write_run(common, run, lf.base_run())
    before = ih.tree_state(leader)
    result = ih.install(af_bin, leader, home, "--profile", "python")
    assert result.returncode == 2
    assert f"active run {run}" in result.stderr and "abort" in result.stderr
    assert ih.tree_state(leader) == before

    damaged = lf.run_id(2)
    ledger = lf.write_run(common, damaged, lf.base_run() + [lf.run_blocked("io")])
    ledger.write_bytes(ledger.read_bytes()[:-20])
    lf.write_run(common, run, lf.base_run() + [lf.rec("run.done", {"sha": lf.SHA_A})])
    before = ih.tree_state(leader)
    result = ih.install(af_bin, leader, home)
    assert result.returncode == 2 and f"active run {damaged}" in result.stderr
    assert f"active run {run}" not in result.stderr
    assert ih.tree_state(leader) == before
    damaged_bytes = ledger.read_bytes()
    aborted = ih.run(af_bin, "abort", "--run", damaged, cwd=leader, home=home)
    assert aborted.returncode == 0, aborted.stderr
    assert json.loads(aborted.stdout)["action"] == "marker_written"
    assert ledger.read_bytes() == damaged_bytes
    ih.ok_install(af_bin, leader, home)


def test_install_is_refused_while_any_run_is_active_and_stale_claims_do_not_count(af_bin: Path, leader: Path,
                                                                                   home: Path):
    """원장 #216 — 유지(claim 소실은 inactive가 아니다; ledger tail이 종결된 run의 stale claim은 비활성 — 진단만)."""
    common = leader / ".git"
    live = lf.run_id(3)
    lf.write_run(common, live, lf.base_run())
    result = ih.install(af_bin, leader, home)
    assert result.returncode == 2 and f"active run {live}" in result.stderr
    assert not (leader / ".agent-flow").exists()

    lf.write_run(common, live, lf.base_run() + [
        lf.rec("run.aborted", {"authorized_by": lf.AUTHORIZED, "recorded_by": lf.RECORDED})])
    claim = _active_claim(leader, live)
    result = ih.ok_install(af_bin, leader, home)
    assert f"stale claim: .agent-flow/runs/{live}/active" in result.stdout
    assert claim.is_file()

    orphan = lf.run_id(4)
    orphan_claim = _active_claim(leader, orphan)
    result = ih.install(af_bin, leader, home)
    assert result.returncode == 2 and f"active run {orphan}" in result.stderr
    released = ih.run(af_bin, "abort", "--run", orphan, cwd=leader, home=home)
    assert released.returncode == 0, released.stderr
    assert json.loads(released.stdout) == {"run": orphan, "action": "claim_released", "appended": [],
                                           "claim_released": True}
    assert not orphan_claim.exists()
    ih.ok_install(af_bin, leader, home)


def test_v1_kit_json_is_refused_without_writes(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — packaging r1 P8: v1 설치(`.agent-flow/kit.json`, `schema` 없음)는 거부 + 쓰기 0(1단계 cohort = 새 clone)."""
    v1 = leader / ".agent-flow"
    v1.mkdir()
    (v1 / "kit.json").write_text(json.dumps({"project_launcher_digest": "x"}))
    before = ih.tree_state(leader)
    result = ih.install(af_bin, leader, home)
    assert result.returncode == 2 and "v1" in result.stderr
    assert ih.tree_state(leader) == before


def test_damaged_kit_json_stops_install_without_writes(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — packaging r1 §4.3·§5.1 (5): schema 2 손상·필수 필드 부재는 손상이다 — 멈춤·보고, 쓰기 0."""
    ih.ok_install(af_bin, leader, home)
    path = ih.kit_dir(leader) / "kit.json"
    for damage in (b"{not json", json.dumps({**ih.kit_json(leader), "binary": None}).encode(),
                   json.dumps({k: v for k, v in ih.kit_json(leader).items() if k != "managed_hooks"}).encode()):
        path.write_bytes(damage)
        before = ih.tree_state(leader)
        result = ih.install(af_bin, leader, home)
        assert result.returncode == 2 and "kit.json" in result.stderr
        assert "af install --recover" in result.stderr
        assert ih.tree_state(leader) == before
        status = json.loads(ih.run(af_bin, "status", cwd=leader, home=home).stdout)
        assert status["install"]["state"] == "damaged"


def test_interrupted_install_is_resumed_in_the_same_generation_and_reported(af_bin: Path, leader: Path,
                                                                             home: Path):
    """원장 해당 없음 — packaging r1 §5.1 (5)·(7) G7: commit 전 중단된 journal은 `status`가 보고하고 다음 install이 같은 세대로 재개한다."""
    ih.ok_install(af_bin, leader, home)
    journal = ih.kit_dir(leader) / "install.journal.json"
    body = json.loads(journal.read_text("utf-8"))
    assert body["state"] == "committed" and body["generation"] == 1
    body.update({"generation": 2, "state": "started", "steps": []})
    journal.write_text(json.dumps(body))
    status = json.loads(ih.run(af_bin, "status", cwd=leader, home=home).stdout)
    assert status["install"]["state"] == "recovery_pending"
    assert status["install"]["generation"] == 1
    result = ih.ok_install(af_bin, leader, home)
    assert "resuming install generation 2" in result.stdout
    assert ih.kit_json(leader)["generation"] == 2
    assert json.loads(journal.read_text("utf-8"))["state"] == "committed"


def test_launcher_ignores_env_interpreter_and_detects_replacement(af_bin: Path, leader: Path, home: Path):
    """원장 #151 — 유지(launcher는 env로 인터프리터를 바꿀 수 없다 — 인터프리터 없음; 내용 교체는 기록 대조로 탐지된다)."""
    ih.ok_install(af_bin, leader, home)
    link = leader / ".agent-flow" / "bin" / "agent-flow"
    hostile = {"AGENT_FLOW_PYTHON": "/bin/false", "PYTHON": "/bin/false", "PYTHONPATH": "/nonexistent"}
    result = ih.run(link, "--version", cwd=leader, home=home, extra_env=hostile, path="/nonexistent")
    assert result.returncode == 0 and result.stdout.startswith("af ")
    binary = ih.installed_binary(leader)
    assert binary.read_bytes()[:4] == b"\x7fELF"
    binary.write_bytes(binary.read_bytes() + b"\0")
    before = ih.tree_state(leader)
    result = ih.install(af_bin, leader, home, "--profile", "python")
    assert result.returncode == 2
    assert "managed binary differs from the record" in result.stderr
    assert ih.tree_state(leader) == before
    status = json.loads(ih.run(af_bin, "status", cwd=leader, home=home).stdout)
    assert status["install"]["binary"] == "mismatch" and status["invocation"] == "origin"


def test_toolchain_probe_never_picks_an_executable_inside_the_target_or_managed_roots(af_bin: Path, leader: Path,
                                                                                       home: Path, tmp_path: Path):
    """원장 #200 — 유지(installer는 대상 checkout·worktree·runtime root·node_modules 아래 실행 파일을 toolchain·provider 후보로도 고르지 않고 실행하지 않는다)."""
    marker = tmp_path / "executed"
    planted = []
    for directory in (leader / "tools", tmp_path / "pkg" / "node_modules" / ".bin"):
        directory.mkdir(parents=True)
        for name in ("git", "uv", "python3", "node", "claude"):
            tool = directory / name
            tool.write_text(f"#!/bin/sh\necho {name} >> '{marker}'\necho fake\n")
            tool.chmod(0o755)
        planted.append(directory)
    good = tmp_path / "good-bin"
    good.mkdir()
    real_claude = good / "claude"
    real_claude.write_text("#!/bin/sh\necho '1.2.3 (Claude Code)'\n")
    real_claude.chmod(0o755)
    path = ":".join([*map(str, planted), str(good), "/usr/bin", "/bin"])
    ih.ok_install(af_bin, leader, home, path=path)
    assert not marker.exists()
    kit = ih.kit_json(leader)
    assert kit["toolchain"]["git"]["path"] == "/usr/bin/git"
    assert kit["toolchain"]["git"]["version"].startswith("git version")
    assert kit["toolchain"]["git"]["sha256"] == ih.sha256(Path("/usr/bin/git"))
    assert kit["providers"]["claude"] == {"path": str(real_claude), "version": "1.2.3 (Claude Code)",
                                          "sha256": ih.sha256(real_claude)}
    inside = leader / "tools" / "git"
    result = ih.install(af_bin, leader, home, "--toolchain", f"git={inside}", path=path)
    assert result.returncode == 2 and "inside" in result.stderr
    assert not marker.exists()


def test_origin_and_wrapper_forward_argv_and_stdin_to_the_installed_binary(af_bin: Path, leader: Path,
                                                                           home: Path, tmp_path: Path):
    """원장 #137 — 유지(설치본 밖에서 부른 명령은 검증한 설치본으로 argv·stdin 그대로 전달된다; 모르는 명령도 usage가 아니라 설치본이 판정)."""
    origin = ih.copy_binary(af_bin, tmp_path / "origin" / "agent-flow-kit")
    ih.ok_install(origin, leader, home)
    other = ih.copy_binary(af_bin, tmp_path / "global" / "agent-flow-kit")
    status = ih.run(other, "status", cwd=leader, home=home)
    assert status.returncode == 0, status.stderr
    assert json.loads(status.stdout)["invocation"] == "installed"
    outside = ih.run(other, "status", cwd=tmp_path, home=home)
    assert outside.returncode == 2 and outside.stdout == ""
    hooked = ih.run(other, "hook", "spool-command-run", "--host", "claude", cwd=leader, home=home,
                    stdin=json.dumps({"hook_event_name": "PostToolUse"}))
    assert hooked.returncode == 0 and hooked.stderr == ""
    empty = ih.run(other, "hook", "spool-command-run", "--host", "claude", cwd=leader, home=home, stdin="")
    assert empty.returncode == 0 and "hook payload is not a JSON object" in empty.stderr
    # argv contents and order reach the installed binary unchanged: the
    # installed binary's usage error quotes them (the origin refuses rather
    # than parse when there is no installation, so only a relay prints this).
    unknown = ih.run(other, "frobnicate", "--x", "a b", "--", "-y", cwd=leader, home=home)
    assert unknown.returncode == 2 and unknown.stdout == ""
    assert 'unknown or unsupported command: "frobnicate --x a b -- -y"' in unknown.stderr
    run = lf.run_id(9)
    lf.write_run(leader / ".git", run, lf.base_run())
    relayed = ih.run(other, "replay", "--run", run, cwd=leader, home=home)
    direct = ih.run(ih.installed_binary(leader), "replay", "--run", run, cwd=leader, home=home)
    assert relayed.returncode == direct.returncode == 0, relayed.stderr
    assert relayed.stdout == direct.stdout and json.loads(relayed.stdout)["run"] == run
    bare = ih.make_repo(tmp_path / "bare")
    refused = ih.run(other, "frobnicate", "--x", cwd=bare, home=home)
    assert refused.returncode == 2 and "unknown or unsupported command" not in refused.stderr


def test_installed_binary_delegates_install_to_the_recorded_kit_origin(af_bin: Path, leader: Path, home: Path,
                                                                        tmp_path: Path):
    """원장 #368 — 유지(설치본으로 부른 install은 기록된 신뢰 kit origin에 위임한다; origin 부재면 진단·쓰기 0)."""
    origin = ih.copy_binary(af_bin, tmp_path / "share" / "agent-flow" / "versions" / "9.9.9" / "af")
    ih.ok_install(origin, leader, home)
    assert ih.kit_json(leader)["kit_origin"]["kind"] == "installer"
    link = leader / ".agent-flow" / "bin" / "af"
    helped = ih.run(link, "install", "--help", cwd=leader, home=home)
    assert helped.returncode == 0 and helped.stdout.startswith("usage: af install")
    again = ih.run(link, "install", cwd=leader, home=home)
    assert again.returncode == 0, again.stderr
    assert ih.kit_json(leader)["generation"] == 2
    assert ih.kit_json(leader)["kit_origin"]["path"] == str(origin.resolve())
    origin.unlink()
    before = ih.tree_state(leader)
    missing = ih.run(link, "install", cwd=leader, home=home)
    assert missing.returncode == 2 and "agent-flow-kit install" in missing.stderr
    assert ih.tree_state(leader) == before


def test_filtered_reinstall_keeps_local_and_project_skills(af_bin: Path, leader: Path, home: Path):
    """원장 #95 — 유지(profile 필터는 bundled만 거른다 — local·project skill은 filtered reinstall 뒤에도 설치·등록 유지)."""
    local = leader / ".agent-flow" / "local-skills" / "mine"
    local.mkdir(parents=True)
    (local / "SKILL.md").write_bytes(b"---\nname: mine\n---\nlocal body\n")
    project = leader / ".agent-flow" / "project-skills" / "team"
    project.mkdir(parents=True)
    (project / "SKILL.md").write_bytes(b"project body\n")
    ih.ok_install(af_bin, leader, home)
    for profile in ("python", "node"):
        ih.ok_install(af_bin, leader, home, "--profile", profile)
        assert (local / "SKILL.md").read_bytes() == b"---\nname: mine\n---\nlocal body\n"
        assert (project / "SKILL.md").read_bytes() == b"project body\n"
        index = json.loads((leader / ".agent-flow" / "skills" / "index.json").read_text("utf-8"))
        tiers = {item["name"]: item["tier"] for item in index["skills"]}
        assert tiers["mine"] == "local" and tiers["team"] == "project" and tiers["agent-flow"] == "kit"
    assert not any("local-skills" in k or "project-skills" in k for k in ih.receipt(leader)["files"])


ANDROID_DETECTION_CASES = {
    "kts-application": ({"build.gradle.kts": 'plugins { id("com.android.application") version "8.9.0" }\n'}, True),
    "groovy-library": ({"build.gradle": "plugins { id 'com.android.library' version '8.9.0' }\n"}, True),
    "plugin-in-a-module": ({"settings.gradle.kts": 'include(":app")\n',
                            "app/build.gradle.kts": 'plugins { id("com.android.application") }\n'}, True),
    "settings-only": ({"settings.gradle.kts": 'rootProject.name = "probe"\n'}, False),
    "kotlin-jvm-only": ({"build.gradle.kts": 'plugins { kotlin("jvm") }\n'}, False),
    "ktor": ({"build.gradle.kts": 'plugins { id("io.ktor.plugin") version "3.2.0" }\n'}, False),
    "spring": ({"build.gradle.kts": 'plugins { id("org.springframework.boot") version "3.5.0" }\n'}, False),
    "commented-plugin": ({"build.gradle.kts": '// id("com.android.application")\nplugins { kotlin("jvm") }\n'}, False),
    "block-commented-plugin": ({"build.gradle.kts": '/* id("com.android.application") */\nplugins { kotlin("jvm") }\n'}, False),
    "trailing-comment": ({"build.gradle.kts": 'plugins { kotlin("jvm") } // com.android.application\n'}, False),
    "plain-string": ({"build.gradle.kts": 'val note = "com.android.application"\nplugins { kotlin("jvm") }\n'}, False),
    "id-suffix": ({"build.gradle.kts": 'plugins { id("com.android.applicationx") }\n'}, False),
    "groovy-apply-plugin": ({"build.gradle": "apply plugin: 'com.android.library'\n"}, True),
    "version-catalog-alias": ({"settings.gradle.kts": 'include(":app")\n',
                               "app/build.gradle.kts": "plugins {\n    alias(libs.plugins.android.application)\n}\n",
                               "gradle/libs.versions.toml": '[plugins]\nandroid-application = { id = "com.android.application", version.ref = "agp" }\n'},
                              True),
}


@pytest.mark.parametrize("name", sorted(ANDROID_DETECTION_CASES))
def test_detect_profile_android_only_with_android_plugin(af_bin: Path, leader: Path, home: Path, name: str):
    """원장 #10 — 유지(Android plugin이 있는 Kotlin/Groovy Gradle 프로젝트만 android; 모든 Gradle 프로젝트를 Android로 잡지 않는다).

    v1 `test_detect_profile_reports_android_for_android_plugin` and
    `..._for_groovy_android_plugin` carried over to `af stack detect` (design
    §20.2 PR 7): the checkout root is an exact `android` candidate only when
    a Gradle file of its build applies `com.android.application|library`;
    any other Gradle build never yields an exact `android` candidate.
    """
    files, android = ANDROID_DETECTION_CASES[name]
    ih.ok_install(af_bin, leader, home, "--ci")
    for rel, text in files.items():
        (leader / rel).parent.mkdir(parents=True, exist_ok=True)
        (leader / rel).write_text(text, "utf-8")
    result = ih.run(af_bin, "stack", "detect", "--json", cwd=leader, home=home)
    assert result.returncode == 0, result.stdout + result.stderr
    root = [c for c in json.loads(result.stdout)["candidates"] if c["root"] == "."]
    exact = [(c["profile"], c["confidence"]) for c in root if c["confidence"] == "exact"]
    if android:
        assert exact == [("android", "exact")]
        assert all(s["rule"] == "gradle:android-plugin" for s in root[0]["signals"])
    else:
        assert ("android", "exact") not in exact
        assert root, "a Gradle build is always reported (exact or ambiguous), never dropped"


# --- PR 9 rows of the mapping (#152·#128 install halves) ------------------------------------------


def test_linked_worktree_install_without_leader_install_is_blocked(af_bin: Path, leader: Path, home: Path):
    """원장 #152 — 유지(linked worktree에서 돌린 install은 leader 설치본 없이 leader 파일을 덮지 않고, hook 스크립트를 checkout에 복사하지 않는다)."""
    wt = ih.linked_worktree(leader, leader.parent / "orca-ws")
    leader_before = ih.tree_state(leader)
    result = ih.install(af_bin, leader, home, cwd=wt)
    assert result.returncode == 2
    assert ih.tree_state(leader) == leader_before
    assert not (wt / ".agent-flow").exists() and not (wt / ".claude").exists()
    ih.ok_install(af_bin, leader, home)
    assert not any(p.name in ("af", "agent-flow") for p in wt.rglob("*") if ".git" not in p.parts)


def test_installed_at_is_first_install_time(af_bin: Path, leader: Path, home: Path):
    """원장 #128 — 유지(`installed_at`은 최초 설치 시각으로 보존된다 — 재설치·복구가 바꾸지 않는다)."""
    ih.ok_install(af_bin, leader, home)
    first = ih.kit_json(leader)["installed_at"]
    for args in ((), ("--recover",)):
        ih.install(af_bin, leader, home, *args)
        assert ih.kit_json(leader)["installed_at"] == first


def test_install_runs_the_installed_copy_once_and_refuses_a_non_executable_location(af_bin: Path, tmp_path: Path):
    """원장 #164 — 유지(설치본은 clone별·kit 소유 등급) — 설계 §15 v2.10.15 R1(2026-10-29 설치 형태 리뷰): install은 commit 전에 설치 위치에서 바이너리 사본을 `--version`으로 한 번 실행한다 — `.git`이 noexec mount면 run 시점이 아니라 install에서 rc 2로 거부하고 kit.json·hook 등록·symlink를 쓰지 않는다(probe 사본도 남기지 않는다); 실행 가능한 위치에서는 평소대로 설치된다."""
    if shutil.which("unshare") is None:
        pytest.fail("unshare is required (CI and the dev container carry it)")
    leader = ih.make_repo(tmp_path / "leader")
    home = tmp_path / "home"
    home.mkdir()
    (leader / ".git" / "agent-flow").mkdir()
    script = (
        f"mount -t tmpfs -o noexec tmpfs {shlex.quote(str(leader / '.git' / 'agent-flow'))} || exit 99\n"
        f"cd {shlex.quote(str(leader))}\n"
        f"env -i PATH=/usr/bin:/bin HOME={shlex.quote(str(home))} {shlex.quote(str(af_bin))} install; echo \"rc=$?\"\n"
        "ls -A .git/agent-flow .git/agent-flow/kit/bin 2>/dev/null | tr '\\n' ' '; echo\n"
        "test -e .claude/settings.local.json && echo settings=yes || echo settings=no\n"
        "test -e .agent-flow/bin/af && echo link=yes || echo link=no\n"
    )
    out = subprocess.run(["unshare", "-rm", "sh", "-c", script], capture_output=True, text=True, timeout=120)
    assert "rc=2" in out.stdout, out.stdout + out.stderr
    assert "installed binary cannot run at" in out.stdout + out.stderr and "noexec" in out.stdout + out.stderr
    listing = out.stdout.split("rc=2", 1)[1].splitlines()[1]
    assert "kit.json" not in listing and ".probe-" not in listing, listing
    assert "settings=no" in out.stdout and "link=no" in out.stdout
    ih.ok_install(af_bin, leader, home)  # the same repo on an executable location installs as usual
    assert ih.kit_json(leader)["generation"] == 1
    assert not list((ih.kit_dir(leader) / "bin").glob(".probe-*"))


def test_moved_leader_is_reported_and_reinstall_repins_without_file_edits(af_bin: Path, tmp_path: Path):
    """원장 #164 — 유지 / #203 — 유지(hook은 무결성 실패에 exit 0) — 설계 §14.1 v2.10.15 R2: leader 디렉터리를 옮기면 설치본 직접 호출·origin·hook 모두 "the repository moved from <기록 경로>"로 이동을 이름 붙이고(hook은 판정 없이 exit 0), `status`의 `hook_integrity.detail`에도 같은 문장이 나온다; 새 위치에서 `af install` 한 번으로 새 세대가 pin되고 hook 등록·symlink가 새 경로를 가리키며 사람이 고치는 파일은 0이다."""
    old = ih.install_repo(af_bin, tmp_path / "old")
    home = tmp_path / "home"
    new = tmp_path / "new"
    old.rename(new)
    direct = ih.run(new / ".git" / "agent-flow" / "kit" / "bin" / "af", "start", "--composition", "core-stage1",
                    cwd=new, home=home)
    assert direct.returncode == 2 and f"moved from {old}" in direct.stderr, direct.stderr
    origin = ih.run(af_bin, "start", "--composition", "core-stage1", cwd=new, home=home)
    assert origin.returncode == 2 and f"moved from {old}" in origin.stderr, origin.stderr
    hook = ih.run(af_bin, "hook", "guard-host-worktree", cwd=new, home=home, stdin="{}")
    assert hook.returncode == 0 and "moved from" in hook.stderr
    status = json.loads(ih.run(af_bin, "status", cwd=new, home=home).stdout)
    assert any(f"moved from {old}" in d for d in status["install"]["hook_integrity"]["detail"])
    ih.ok_install(af_bin, new, home)
    record = ih.kit_json(new)
    assert record["generation"] == 2 and record["root"]["leader"] == str(new)
    assert all(str(new) in cmd and str(old) not in cmd for _, cmd in ih.managed_commands(ih.claude_settings(new)))
    assert os.readlink(new / ".agent-flow" / "bin" / "af") == str(ih.installed_binary(new))
    again = json.loads(ih.run(af_bin, "status", cwd=new, home=home).stdout)
    assert again["install"]["hook_integrity"]["state"] == "ok"


def test_missing_installation_message_names_the_team_min_version(af_bin: Path, tmp_path: Path):
    """원장 #15 — 유지(설치본 없는 checkout은 rc 2, 쓰기 0) — 설계 §16 v2.10.15 R3: 설치본 없는 clone에서 origin 밖 명령의 rc 2 안내는 tracked `.agent-flow/team.yaml`의 `kit.min_version`을 함께 말한다(읽기만 — 아무것도 쓰지 않고 자동 설치하지 않는다); team.yaml이 없으면 그 문장도 없다."""
    leader = ih.make_repo(tmp_path / "leader")
    home = tmp_path / "home"
    home.mkdir()
    plain = ih.run(af_bin, "start", "--composition", "core-stage1", cwd=leader, home=home)
    assert plain.returncode == 2 and "could not be found" in plain.stderr and "team requires" not in plain.stderr
    (leader / ".agent-flow").mkdir()
    (leader / ".agent-flow" / "team.yaml").write_text(
        "schema: 1\nkit:\n  min_version: 2.0.0-alpha.0\n  pin: compatible\n", encoding="utf-8")
    before = ih.tree_state(leader)
    told = ih.run(af_bin, "start", "--composition", "core-stage1", cwd=leader, home=home)
    assert told.returncode == 2 and "the team requires kit >= 2.0.0-alpha.0" in told.stderr, told.stderr
    assert ih.tree_state(leader) == before and not (leader / ".git" / "agent-flow").exists()


def test_a_personal_skill_with_the_entry_skill_name_is_reported_and_left_alone(af_bin: Path, tmp_path: Path):
    """원장 #228 — 유지(host 디렉터리의 외부 스킬은 관측·표시만) — 설계 §11 v2.10.15(진입 스킬 이름 `agent-flow`): Claude Code는 같은 이름이면 personal `~/.claude/skills/`가 project보다 우선하고 충돌을 알리지 않으므로 `[doc]`, install은 personal 위치에 `agent-flow` 스킬이 있으면 그 경로를 이름 붙여 경고하고(rc 0) 그 파일의 바이트는 그대로 둔다; 없으면 경고도 없다."""
    leader = ih.make_repo(tmp_path / "leader")
    home = tmp_path / "home"
    home.mkdir()
    quiet = ih.ok_install(af_bin, leader, home)
    assert "shadows this project" not in quiet.stderr
    personal = home / ".claude" / "skills" / "agent-flow" / "SKILL.md"
    personal.parent.mkdir(parents=True)
    personal.write_text("---\nname: agent-flow\ndescription: v1 leftover\n---\nold\n", encoding="utf-8")
    before = personal.read_bytes()
    told = ih.ok_install(af_bin, leader, home)
    assert f"a personal skill {personal.parent} shadows this project's `/agent-flow` entry skill" in told.stderr
    assert personal.read_bytes() == before
    assert (leader / ".claude" / "skills" / "agent-flow").is_symlink()


# --- 1b install maintenance (design §32.x `feat/1b-install-maint`, §20.3 #2) ------

RETIRED_SKILL = ".agent-flow/skills/retired-kit-skill/SKILL.md"
RETIRED_TEMPLATE = ".agent-flow/templates/_shared/review/retired.md"
ROOT_BLOCK = b"<!-- agent-flow:start -->\nRun `agent-flow status` first.\n<!-- agent-flow:end -->\n"


def _sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _retire(leader: Path, rel: str, data: bytes, *, recorded: bytes | None = None) -> Path:
    """An asset an older kit shipped and recorded (``recorded`` = the bytes it wrote; default ``data``)."""
    path = leader / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    record = ih.receipt(leader)
    record["files"][rel] = _sha(data if recorded is None else recorded)
    _write_receipt(leader, record)
    return path


def _generation(leader: Path) -> int:
    return ih.kit_json(leader)["generation"]


def test_prune_removes_only_after_durable_byte_exact_backup(af_bin: Path, leader: Path, home: Path):
    """원장 #181 — 변경(prune 부분 유지: 더는 배포하지 않는 receipt 소유 자산은 내구성 있는 바이트 정확 사본 뒤에만 지우고, 소유 불명·사용자 편집·기록 없는 파일은 지우지 않는다)."""
    ih.ok_install(af_bin, leader, home)
    owned_bytes = b"\xff\xfe retired kit skill \x00 not utf-8\n"
    owned = _retire(leader, RETIRED_SKILL, owned_bytes)
    template = _retire(leader, RETIRED_TEMPLATE, b"retired template\n")
    edited = _retire(leader, ".agent-flow/skills/retired-edited/SKILL.md", b"# our notes on top\n",
                     recorded=b"# what the kit wrote\n")
    mine = leader / ".agent-flow" / "skills" / "our-own" / "SKILL.md"
    mine.parent.mkdir(parents=True)
    mine.write_bytes(b"# never recorded\n")
    local = leader / ".agent-flow" / "profiles" / "generic.local.yaml"
    local.write_bytes(b"id: generic\n")
    gen = _generation(leader) + 1

    result = ih.ok_install(af_bin, leader, home)
    for rel, data in ((RETIRED_SKILL, owned_bytes), (RETIRED_TEMPLATE, b"retired template\n")):
        inner = rel.removeprefix(".agent-flow/")
        backup = f".agent-flow/backups/{gen}/{inner}"
        assert f"pruned: {rel} (backup: {backup})" in result.stdout.splitlines(), result.stdout
        assert (leader / backup).read_bytes() == data, "사본 없이 지웠다"
        assert rel not in ih.receipt(leader)["files"]
    assert not owned.exists() and not owned.parent.exists(), "빈 은퇴 디렉터리가 남았다"
    assert not template.exists() and (leader / TEMPLATE).is_file()
    assert edited.read_bytes() == b"# our notes on top\n", "사용자 편집을 지웠다"
    assert result.stdout.count(f"kept (user-modified, no longer shipped): {edited.relative_to(leader)}") == 1
    assert ".agent-flow/skills/retired-edited/SKILL.md" in ih.receipt(leader)["files"]
    assert mine.read_bytes() == b"# never recorded\n" and local.read_bytes() == b"id: generic\n"

    again = ih.ok_install(af_bin, leader, home)
    assert "kept (user-modified" not in again.stdout, "같은 편집을 두 번 알렸다"
    assert "pruned" not in again.stdout
    assert edited.is_file() and mine.is_file()
    assert (leader / ".agent-flow" / "backups").is_dir(), "백업을 지웠다"


def test_prune_never_removes_before_identical_backup_is_on_disk(af_bin: Path, leader: Path, home: Path):
    """원장 #106 — 유지(prune은 바이트가 같은 사본이 디스크에 있을 때만 원본을 지운다: 같은 사본은 재사용·한 벌만, 먼저 있던 다른 사본은 덮지 않는다; 사용자 custom workflow·조립 composition은 무손실)."""
    ih.ok_install(af_bin, leader, home)
    target = _retire(leader, RETIRED_TEMPLATE, b"kit template\n")
    gen = _generation(leader) + 1
    slot = leader / ".agent-flow" / "backups" / str(gen) / "templates" / "_shared" / "review" / "retired.md"
    slot.parent.mkdir(parents=True)
    slot.write_bytes(b"an older, different copy\n")
    Path(f"{slot}.1").write_bytes(b"kit template\n")
    workflow = leader / ".agent-flow" / "compositions" / "ours" / "1.yaml"
    workflow.parent.mkdir(parents=True)
    workflow.write_bytes(b"id: ours\n")

    result = ih.ok_install(af_bin, leader, home)
    reused = Path(f"{slot}.1").relative_to(leader).as_posix()
    assert f"pruned: {RETIRED_TEMPLATE} (backup: {reused})" in result.stdout.splitlines(), result.stdout
    assert slot.read_bytes() == b"an older, different copy\n", "먼저 있던 사본을 덮었다"
    assert Path(f"{slot}.1").read_bytes() == b"kit template\n"
    assert not Path(f"{slot}.2").exists(), "같은 내용을 한 벌 더 남겼다"
    assert not target.exists()
    assert workflow.read_bytes() == b"id: ours\n"


def test_prune_keeps_git_tracked_sources(af_bin: Path, leader: Path, home: Path):
    """원장 #43 — 유지(managed 사본 정리는 git이 추적하는 파일을 지우지 않는다 — `--force-managed`에서도; 기록은 남아 다음 install이 다시 판정)."""
    ih.ok_install(af_bin, leader, home)
    tracked = _retire(leader, RETIRED_TEMPLATE, b"tracked retired template\n")
    edited_tracked = _retire(leader, ".agent-flow/skills/retired-tracked/SKILL.md", b"# edited\n",
                             recorded=b"# kit\n")
    ih.git(leader, "add", "-f", str(tracked), str(edited_tracked))
    ih.git(leader, "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "track")
    for args in ((), ("--force-managed",)):
        result = ih.ok_install(af_bin, leader, home, *args)
        assert f"prune deferred (tracked by git): {RETIRED_TEMPLATE}" in result.stdout.splitlines(), result.stdout
        assert tracked.read_bytes() == b"tracked retired template\n"
        assert edited_tracked.read_bytes() == b"# edited\n"
        assert RETIRED_TEMPLATE in ih.receipt(leader)["files"]
    assert ih.git(leader, "status", "--porcelain") == ""


def test_prune_keeps_tracked_files_and_defers_on_git_error(af_bin: Path, leader: Path, home: Path, tmp_path: Path):
    """원장 #266 — 유지(git이 답하지 못하면 prune은 삭제하지 않고 기록을 남겨 다음 install에서 다시 판정한다)."""
    ih.ok_install(af_bin, leader, home, "--ci")
    retired = _retire(leader, RETIRED_TEMPLATE, b"kit template\n")
    real = shutil.which("git", path="/usr/bin:/bin")
    fake = tmp_path / "fakegit" / "git"
    fake.parent.mkdir()
    fake.write_text(f'#!/bin/sh\nfor a in "$@"; do [ "$a" = ls-files ] && exit 128; done\nexec "{real}" "$@"\n')
    fake.chmod(0o755)
    result = ih.ok_install(af_bin, leader, home, "--ci", "--toolchain", f"git={fake}")
    assert f"prune deferred (git could not answer): {RETIRED_TEMPLATE}" in result.stdout.splitlines(), result.stdout
    assert retired.read_bytes() == b"kit template\n"
    assert RETIRED_TEMPLATE in ih.receipt(leader)["files"]
    result = ih.ok_install(af_bin, leader, home, "--ci", "--toolchain", f"git={real}")
    assert any(line.startswith(f"pruned: {RETIRED_TEMPLATE} (backup: ") for line in result.stdout.splitlines())
    assert not retired.exists()


def test_force_managed_backs_up_user_edits_and_never_touches_tracked_or_unrecorded_files(
        af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — §32.x `feat/1b-install-maint` `--force-managed`: receipt가 기록한 편집 자산의 사용자 편집만 백업 뒤 kit 바이트로(은퇴 자산은 백업 뒤 삭제); git 추적·기록 없는 파일·host custom 항목·root 문서·`installed_at`(#107)은 그대로."""
    ih.ok_install(af_bin, leader, home)
    installed_at = ih.kit_json(leader)["installed_at"]
    skill = leader / SKILL_MD
    shipped = skill.read_bytes()
    skill.write_bytes(b"---\nname: agent-flow\n---\n# team rules\n")
    generic = leader / GENERIC
    generic.write_bytes(b"id: generic\n# tracked edit\n")
    ih.git(leader, "add", "-f", GENERIC)
    ih.git(leader, "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "track generic")
    retired = _retire(leader, ".agent-flow/skills/retired-edited/SKILL.md", b"# edited\n", recorded=b"# kit\n")
    unrecorded = leader / ".agent-flow" / "local-skills" / "mine" / "SKILL.md"
    unrecorded.parent.mkdir(parents=True)
    unrecorded.write_bytes(b"# mine\n")
    settings = ih.claude_settings(leader)
    settings["permissions"] = {"allow": ["Bash(ls)"]}
    (leader / ".claude" / "settings.local.json").write_text(json.dumps(settings))
    (leader / "AGENTS.md").write_bytes(b"# rules\n" + ROOT_BLOCK)
    gen = _generation(leader) + 1

    result = ih.ok_install(af_bin, leader, home, "--force-managed")
    lines = result.stdout.splitlines()
    assert skill.read_bytes() == shipped
    assert f"upgraded (--force-managed): {SKILL_MD}" in lines, result.stdout
    backup = leader / ".agent-flow" / "backups" / str(gen) / "skills" / "agent-flow" / "SKILL.md"
    assert backup.read_bytes() == b"---\nname: agent-flow\n---\n# team rules\n"
    assert f"backup: {backup.relative_to(leader).as_posix()}" in lines
    record = ih.receipt(leader)
    assert record["files"][SKILL_MD] == _sha(shipped) and SKILL_MD not in record.get("notified", {})
    assert generic.read_bytes() == b"id: generic\n# tracked edit\n"
    assert f"kept (tracked by git; --force-managed does not overwrite it): {GENERIC}" in lines
    assert not retired.exists()
    assert any(line.startswith(f"pruned (--force-managed): {retired.relative_to(leader)} (backup: ")
               for line in lines), result.stdout
    assert unrecorded.read_bytes() == b"# mine\n"
    assert ih.claude_settings(leader)["permissions"] == {"allow": ["Bash(ls)"]}
    assert (leader / "AGENTS.md").read_bytes() == b"# rules\n" + ROOT_BLOCK
    assert ih.kit_json(leader)["installed_at"] == installed_at


def test_restore_backup_returns_bytes_as_a_user_edit_and_refuses_other_backups(
        af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — §32.x `feat/1b-install-maint` 복구 동사 `install --restore-backup <path>`: 편집 자산 백업만 원래 경로로 되돌리고(현재 바이트는 먼저 백업) 기록은 세탁하지 않는다(사용자 편집으로 보존); 실행 자산·host·트리 밖 백업은 rc 2·쓰기 0."""
    ih.ok_install(af_bin, leader, home)
    template = leader / TEMPLATE
    shipped = template.read_bytes()
    template.write_bytes(b"# our review checklist\n")
    gen = _generation(leader) + 1
    ih.ok_install(af_bin, leader, home, "--force-managed")
    backup = f".agent-flow/backups/{gen}/templates/_shared/review/correctness.md"
    assert (leader / backup).read_bytes() == b"# our review checklist\n"

    result = ih.ok_install(af_bin, leader, home, "--restore-backup", backup)
    assert f"restored: {TEMPLATE} (from {backup}; kept as a user edit)" in result.stdout.splitlines(), result.stdout
    assert template.read_bytes() == b"# our review checklist\n"
    assert any(line.startswith("backup: ") for line in result.stdout.splitlines()), "현재 바이트를 사본 없이 덮었다"
    assert ih.receipt(leader)["files"][TEMPLATE] == _sha(shipped), "복원 바이트를 기록으로 세탁했다"
    again = ih.ok_install(af_bin, leader, home)
    assert template.read_bytes() == b"# our review checklist\n"
    assert "user-modified" not in again.stdout

    retired = _retire(leader, RETIRED_TEMPLATE, b"retired template\n")
    gen = _generation(leader) + 1
    ih.ok_install(af_bin, leader, home)
    assert not retired.exists()
    pruned_copy = f".agent-flow/backups/{gen}/templates/_shared/review/retired.md"
    result = ih.ok_install(af_bin, leader, home, "--restore-backup", pruned_copy)
    assert f"restored: {RETIRED_TEMPLATE} (from {pruned_copy})" in result.stdout.splitlines(), result.stdout
    assert retired.read_bytes() == b"retired template\n"
    assert RETIRED_TEMPLATE not in ih.receipt(leader)["files"]
    assert "pruned" not in ih.ok_install(af_bin, leader, home).stdout
    assert retired.is_file()

    kit_copy = leader / ".agent-flow" / "backups" / "1" / "kit" / "bin" / "af"
    kit_copy.parent.mkdir(parents=True)
    kit_copy.write_bytes(b"#!/bin/sh\necho not the kit\n")
    host_copy = leader / ".agent-flow" / "backups" / "1" / "host" / ".claude" / "settings.local.json"
    host_copy.parent.mkdir(parents=True)
    host_copy.write_text("{}")
    before = ih.tree_state(leader, skip=(".git/objects",))
    for bad in (kit_copy.relative_to(leader).as_posix(), host_copy.relative_to(leader).as_posix(), GENERIC,
                ".agent-flow/backups/1/templates/missing.md", "../outside.md",
                f".agent-flow/backups/{gen}/../{gen}/templates/_shared/review/retired.md"):
        refused = ih.install(af_bin, leader, home, "--restore-backup", bad)
        assert refused.returncode == 2, (bad, refused.stdout, refused.stderr)
        assert ih.tree_state(leader, skip=(".git/objects",)) == before, bad


def test_install_preserves_root_context_bytes(af_bin: Path, tmp_path: Path, home: Path):
    """원장 #168 — 유지(root 안내·인덱스는 만들지 않고, 재설치·`--force-managed`·`--migrate-root-context` 어느 것도 사용자 root 바이트를 바꾸지 않는다)."""
    fresh = ih.make_repo(tmp_path / "fresh")
    ih.ok_install(af_bin, fresh, home)
    ih.ok_install(af_bin, fresh, home, "--migrate-root-context")
    assert not (fresh / "AGENTS.md").exists() and not (fresh / "CLAUDE.md").exists()

    leader = ih.make_repo(tmp_path / "leader")
    agents = b"# Project rules\r\n\r\n" + ROOT_BLOCK + b"trailing \xe2\x80\x94 bytes"
    claude = b"@AGENTS.md\n"
    (leader / "AGENTS.md").write_bytes(agents)
    (leader / "CLAUDE.md").write_bytes(claude)
    for args in ((), (), ("--force-managed",), ("--migrate-root-context",),
                 ("--migrate-root-context", "--force-managed")):
        ih.ok_install(af_bin, leader, home, *args)
        assert (leader / "AGENTS.md").read_bytes() == agents, args
        assert (leader / "CLAUDE.md").read_bytes() == claude, args


def test_unreadable_receipt_stops_root_write_and_reports(af_bin: Path, leader: Path, home: Path):
    """원장 #172 — 유지(읽을 수 없거나 불명확한 receipt는 root 쓰기를 포함한 모든 쓰기를 멈추고 보고한다; tracked `.gitignore`는 쓰지 않는다)."""
    ih.ok_install(af_bin, leader, home)
    (leader / "AGENTS.md").write_bytes(b"# rules\n" + ROOT_BLOCK)
    (ih.kit_dir(leader) / "kit-assets.json").write_text('{"version": 1, "generation": 1, "files": {"x": 5}}')
    before = ih.tree_state(leader, skip=(".git/objects",))
    for args in (("--migrate-root-context",), ("--migrate-root-context", "--force-managed")):
        result = ih.install(af_bin, leader, home, *args)
        assert result.returncode == 2, result.stdout
        assert "kit-assets.json" in result.stderr and "--recover" in result.stderr
        assert ih.tree_state(leader, skip=(".git/objects",)) == before
    assert not (leader / ".gitignore").exists()


def test_reinstall_preserves_root_with_unproven_ownership(af_bin: Path, leader: Path, home: Path, tmp_path: Path):
    """원장 #184 — 유지(사용자 편집·소유 불명 블록은 보존하고 정리하지 못했다는 사실을 보고한다; v2는 root 바이트의 receipt가 없으므로 모든 블록이 소유 불명) · 원장 #189 — 유지(사용자 import·index 보존, root 생성 의무 없음)."""
    agents = b"# Project\n@docs/index.md\n" + ROOT_BLOCK.replace(b"first", b"first (we edited this)") + b"tail\n"
    (leader / "AGENTS.md").write_bytes(agents)
    shared = tmp_path / "shared-rules.md"
    shared.write_bytes(b"# shared\n" + ROOT_BLOCK)
    (leader / "CLAUDE.md").symlink_to(shared)
    plain = ih.ok_install(af_bin, leader, home)
    assert "root context" not in plain.stdout
    result = ih.ok_install(af_bin, leader, home, "--migrate-root-context")
    lines = result.stdout.splitlines()
    assert ("root context: AGENTS.md lines 3-5: agent-flow block — ownership unproven, kept (this release "
            "never writes root files; remove it yourself if unwanted)") in lines, result.stdout
    assert "root context: CLAUDE.md is a symlink — not followed" in lines
    assert (leader / "AGENTS.md").read_bytes() == agents
    assert shared.read_bytes() == b"# shared\n" + ROOT_BLOCK and (leader / "CLAUDE.md").is_symlink()


def test_root_migration_preserves_user_bytes_and_imports(af_bin: Path, leader: Path, home: Path, tmp_path: Path):
    """원장 #201·#24 — 유지(명령·경로·marker 의미·Claude import·블록 밖 사용자 바이트를 보존하고, 부모 디렉터리의 공유 규칙은 읽지도 쓰지도 않는다)."""
    agents = (b"# Rules\n- run `make test`\n@docs/ARCHITECTURE.md\n" + ROOT_BLOCK
              + b"\xc0\xc1 invalid utf-8 kept\n" + ROOT_BLOCK)
    claude = b"@AGENTS.md\n<!-- agent-flow:start -->\nunterminated\n"
    (leader / "AGENTS.md").write_bytes(agents)
    (leader / "CLAUDE.md").write_bytes(claude)
    parent_rules = leader.parent / "AGENTS.md"
    parent_rules.write_bytes(b"# parent\n" + ROOT_BLOCK)
    result = ih.ok_install(af_bin, leader, home, "--migrate-root-context")
    lines = [line for line in result.stdout.splitlines() if line.startswith("root context:")]
    assert [line.split(":", 2)[1].strip() for line in lines] == ["AGENTS.md lines 4-6", "AGENTS.md lines 8-10",
                                                                  "CLAUDE.md line 2"], lines
    assert lines[2] == ("root context: CLAUDE.md line 2: unterminated agent-flow block — ownership unproven, kept "
                        "(this release never writes root files; remove it yourself if unwanted)")
    assert (leader / "AGENTS.md").read_bytes() == agents
    assert (leader / "CLAUDE.md").read_bytes() == claude
    assert parent_rules.read_bytes() == b"# parent\n" + ROOT_BLOCK
    assert not any("parent" in line for line in lines)


def test_reinstall_removes_only_owned_root_context(af_bin: Path, leader: Path, home: Path):
    """원장 #335 — 유지(fresh install은 root 안내·index를 만들지 않고, 재설치는 receipt 일치 바이트만 은퇴시킨다 — v2 receipt는 root 문서를 기록하지 않으므로 은퇴 0)."""
    ih.ok_install(af_bin, leader, home)
    assert not (leader / "AGENTS.md").exists() and not (leader / "CLAUDE.md").exists()
    assert all(rel.startswith(".agent-flow/") for rel in ih.receipt(leader)["files"])
    result = ih.ok_install(af_bin, leader, home, "--migrate-root-context")
    assert "root context: no agent-flow block in AGENTS.md or CLAUDE.md — nothing to migrate" in result.stdout
    (leader / "AGENTS.md").write_bytes(ROOT_BLOCK)
    ih.ok_install(af_bin, leader, home, "--migrate-root-context", "--force-managed")
    assert (leader / "AGENTS.md").read_bytes() == ROOT_BLOCK
    assert all(rel.startswith(".agent-flow/") for rel in ih.receipt(leader)["files"])


def _other_origin(af_bin: Path, tmp_path: Path) -> Path:
    """The same kit with different bytes (a trailing byte after the ELF segments runs unchanged)."""
    other = ih.copy_binary(af_bin, tmp_path / "other-origin" / "af")
    with other.open("ab") as handle:
        handle.write(b"\0stale")
    return other


def test_install_reports_a_replaced_stale_installation(af_bin: Path, leader: Path, home: Path, tmp_path: Path):
    """원장 해당 없음 — packaging r1 §5.1 (9)·§4.3: install 출력은 이전 세대가 다른 origin(`kit.artifact_digest`)이었는지 말한다."""
    ih.ok_install(af_bin, leader, home, "--ci")
    old = ih.kit_json(leader)["kit"]["artifact_digest"]
    same = ih.ok_install(af_bin, leader, home, "--ci")
    assert "stale installation" not in same.stdout
    other = _other_origin(af_bin, tmp_path)
    result = ih.ok_install(other, leader, home, "--ci")
    new = ih.sha256(other)
    version = ih.kit_json(leader)["kit"]["version"]
    assert (f"stale installation replaced: agent-flow {version} ({old[:12]}) -> {version} ({new[:12]})"
            in result.stdout.splitlines()), result.stdout


def test_origin_relay_warns_when_the_installed_kit_is_stale(af_bin: Path, leader: Path, home: Path, tmp_path: Path):
    """원장 해당 없음 — packaging r1 §4.2 "origin 버전 ≠ 설치본은 stale 경고만": relay는 exec 전 stderr 1줄로 알리고 판정·exit code는 바꾸지 않는다."""
    ih.ok_install(af_bin, leader, home, "--ci")
    fresh = ih.run(af_bin, "status", cwd=leader, home=home)
    assert "stale installation" not in fresh.stderr
    other = _other_origin(af_bin, tmp_path)
    ih.ok_install(other, leader, home, "--ci")
    installed = ih.kit_json(leader)["kit"]
    result = ih.run(af_bin, "status", cwd=leader, home=home)
    assert result.returncode == fresh.returncode
    assert json.loads(result.stdout)["install"] == json.loads(ih.run(other, "status", cwd=leader,
                                                                     home=home).stdout)["install"]
    warnings = [line for line in result.stderr.splitlines() if "stale installation" in line]
    assert warnings == [
        f"af: warning: stale installation — {leader} runs agent-flow {installed['version']} "
        f"({installed['artifact_digest'][:12]}) but this agent-flow-kit is {installed['version']} "
        f"({ih.sha256(af_bin)[:12]}); run `agent-flow-kit install` there to update"
    ], result.stderr
    hook = ih.run(ih.installed_binary(leader), "status", cwd=leader, home=home)
    assert "stale installation" not in hook.stderr


def _ended_run(common: Path, n: int) -> str:
    run = lf.run_id(n)
    lf.write_run(common, run, lf.base_run() + [
        lf.rec("run.aborted", {"authorized_by": lf.AUTHORIZED, "recorded_by": lf.RECORDED})])
    return run


def _binding_log(common: Path, run: str) -> Path:
    log = lf.run_dir(common, run) / "bindings.jsonl"
    log.write_bytes(b'{"schema": 1, "run": "%s", "attempt": 1}\n' % run.encode())
    os.chmod(log, 0o600)
    return log


def test_gc_is_a_dry_run_by_default_and_collects_only_ended_runs_binding_logs(af_bin: Path, leader: Path,
                                                                               home: Path):
    """원장 해당 없음 — §32.x `feat/1b-install-maint` `gc`: 기본은 보고만(쓰기 0), `--apply`는 lock 아래 종결을 재확인한 run의 binding 로그만 지우고 활성·검증 불가 run과 ledger·claim·백업은 건드리지 않는다."""
    ih.ok_install(af_bin, leader, home, "--ci")
    common = ih.common(leader)
    ended = _ended_run(common, 5)
    active = lf.run_id(6)
    lf.write_run(common, active, lf.base_run())
    damaged = lf.run_id(7)
    damaged_dir = lf.run_dir(common, damaged)
    damaged_dir.mkdir(mode=0o700)
    (damaged_dir / "ledger.jsonl").write_bytes(b"{not a ledger\n")
    (damaged_dir / "aborted.json").write_text("{}")
    logs = {run: _binding_log(common, run) for run in (ended, active, damaged)}
    claim = _active_claim(leader, active)

    before = ih.tree_state(leader, skip=(".git/objects",))
    dry = ih.run(af_bin, "gc", cwd=leader, home=home)
    assert dry.returncode == 0, dry.stderr
    assert f"would remove: {logs[ended]} (run {ended} ended: run.aborted)" in dry.stdout.splitlines(), dry.stdout
    assert ih.tree_state(leader, skip=(".git/objects",)) == before, "dry run이 썼다"

    applied = ih.run(af_bin, "gc", "--apply", cwd=leader, home=home)
    assert applied.returncode == 0, applied.stderr
    lines = applied.stdout.splitlines()
    assert f"removed: {logs[ended]} (run {ended} ended: run.aborted)" in lines, applied.stdout
    assert f"kept: run {active} (active)" in lines
    assert f"kept: run {damaged} (ledger cannot be verified)" in lines
    assert not logs[ended].exists()
    assert logs[active].is_file() and logs[damaged].is_file() and claim.is_file()
    assert (lf.run_dir(common, ended) / "ledger.jsonl").is_file()
    again = ih.run(af_bin, "gc", "--apply", cwd=leader, home=home)
    assert again.returncode == 0 and "removed:" not in again.stdout


def test_gc_reports_superseded_bindings_and_receipts_and_keeps_them(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-multi` 4·§31: 활성 run의 지난 attempt binding 줄(`.superseded`)은 owner·carried owner·host usage·spool session 허용의 입력이라 `gc --apply`도 지우지 않고 개수만 보고한다; lifecycle receipt는 저장되지 않으므로 수거 대상 0을 한 줄로 말한다(쓰기 0)."""
    ih.ok_install(af_bin, leader, home, "--ci")
    common = ih.common(leader)
    active = lf.run_id(9)
    lf.write_run(common, active, lf.base_run() + [lf.attempt_reserved("t1", 2, nonce="nonce-2"),
                                                  lf.attempt_reserved("t1", 3, nonce="nonce-3")])
    log = lf.run_dir(common, active) / "bindings.jsonl"
    log.write_bytes(b"".join(b'{"schema": 1, "run": "%s", "attempt": %d}\n' % (active.encode(), n)
                             for n in (1, 1, 2, 3)))
    os.chmod(log, 0o600)
    _active_claim(leader, active)
    before = log.read_bytes()
    for args in ((), ("--apply",)):
        result = ih.run(af_bin, "gc", *args, cwd=leader, home=home)
        assert result.returncode == 0, result.stderr
        lines = result.stdout.splitlines()
        assert f"kept: run {active} (active)" in lines, result.stdout
        assert (f"kept: {log} (run {active} active: 3 superseded binding lines of earlier attempts "
                "— the run still reads them)") in lines, result.stdout
        assert "receipts: none stored (lifecycle receipts live only in the tool output)" in lines
        assert log.read_bytes() == before


def test_gc_runs_from_any_checkout_and_under_the_install_lease(af_bin: Path, leader: Path, home: Path,
                                                               tmp_path: Path):
    """원장 해당 없음 — §32.x `feat/1b-install-maint` `gc`(2026-11-02 개정: 어느 checkout에서나 — bound 세션은 셸이 자기 worktree에 묶이므로 leader 전용이면 공식 정리 명령에 닿지 못한다): linked worktree에서도 같은 저장소의 종결 run을 수거하고, install lease 아래(점유 중이면 rc 2·쓰기 0), 모르는 인자는 rc 2."""
    import fcntl

    ih.ok_install(af_bin, leader, home, "--ci")
    common = ih.common(leader)
    ended = _ended_run(common, 8)
    log = _binding_log(common, ended)
    linked = ih.linked_worktree(leader, tmp_path / "wt")
    dry = ih.run(af_bin, "gc", cwd=linked, home=home)
    assert dry.returncode == 0 and f"would remove: {log} (run {ended} ended: run.aborted)" in dry.stdout.splitlines(), \
        dry.stdout + dry.stderr
    assert log.is_file()
    with open(ih.runtime_root(leader) / "install.lock", "r+") as lease:
        fcntl.flock(lease, fcntl.LOCK_EX | fcntl.LOCK_NB)
        held = ih.run(af_bin, "gc", "--apply", cwd=linked, home=home)
    assert held.returncode == 2 and "lease" in held.stderr, held.stdout + held.stderr
    assert log.is_file()
    for bad in (("gc", "--force"), ("gc", "--apply", "--apply"), ("gc", "x")):
        refused = ih.run(af_bin, *bad, cwd=leader, home=home)
        assert refused.returncode == 2 and refused.stdout == "", bad
    assert log.is_file()
    applied = ih.run(af_bin, "gc", "--apply", cwd=linked, home=home)
    assert applied.returncode == 0 and f"removed: {log} (run {ended} ended: run.aborted)" in applied.stdout.splitlines()
    assert not log.exists()
