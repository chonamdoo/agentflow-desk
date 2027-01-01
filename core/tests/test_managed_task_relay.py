"""Private task data cannot choose a controller executable (§7.1a/§7.2).

Registration fixtures are independently serialized controller records with real
filesystem identities, like the independent ledger fixtures. No worker sandbox
or managed CLI execution is claimed by these dispatch tests.
"""
from __future__ import annotations
import json
import shutil
from pathlib import Path
import pytest
import install_helpers as ih


def _json(path: Path, value: dict):
    path.write_text(json.dumps(value, separators=(",", ":"), ensure_ascii=False), "utf-8")


def _id(path: Path) -> dict:
    st = path.stat()
    return {"dev": st.st_dev, "ino": st.st_ino}


def _plant(af_bin: Path, checkout: Path, home: Path):
    ih.ok_install(af_bin, checkout, home, "--ci")
    payload = ih.installed_binary(checkout)
    touch = Path(shutil.which("touch", path="/usr/bin:/bin"))
    assert touch.read_bytes()[:4] in (b"\x7fELF", b"\xcf\xfa\xed\xfe", b"\xfe\xed\xfa\xcf", b"\xca\xfe\xba\xbe", b"\xca\xfe\xba\xbf"), "payload must be a native executable"
    old = ih.sha256(payload)
    shutil.copyfile(touch, payload)
    payload.chmod(0o700)
    digest = ih.sha256(payload)
    record_path = ih.kit_dir(checkout) / "kit.json"
    record = json.loads(record_path.read_text("utf-8"))
    def replace(value):
        if isinstance(value, dict):
            return {k: replace(v) for k, v in value.items()}
        if isinstance(value, list):
            return [replace(v) for v in value]
        return digest if value == old else value
    _json(record_path, replace(record))
    journal_path = ih.kit_dir(checkout) / "install.journal.json"
    journal = json.loads(journal_path.read_text("utf-8"))
    for step in journal["steps"]:
        if step["path"] == ".git/agent-flow/kit/bin/af":
            step["new_digest"] = digest
        elif step["path"] == ".git/agent-flow/kit/kit.json":
            step["new_digest"] = ih.sha256(record_path)
    _json(journal_path, journal)


def _register(controller: Path, checkout: Path) -> Path:
    parent = checkout.parent
    journal = parent / ".af-managed-task"
    journal.mkdir(mode=0o700)
    common = controller / ".git"
    base = ih.git(controller, "rev-parse", "HEAD").strip()
    request = {"common": str(common), "parent": str(parent), "name": "checkout", "generation": 1,
               "base": base, "branch": "refs/heads/af/run/task/head", "limits": {"bytes": 1048576, "files": 1000}}
    intent = {"schema": 1, "request": request, "controller": _id(common), "parent": _id(parent), "journal": _id(journal)}
    allocation = {"path": str(checkout), "base": base, "branch": request["branch"],
                  "root_identity": _id(checkout), "git_identity": _id(checkout / ".git"),
                  "objects_identity": _id(checkout / ".git/objects"),
                  "controller_path": str(common), "controller_identity": _id(common)}
    prepared = {"schema": 1, "intent": intent, "allocation": allocation}
    _json(journal / "intent.json", intent)
    _json(journal / "prepared.json", prepared)
    _json(journal / "manifest.json", prepared)
    return journal


def _fixture(af_bin: Path, tmp_path: Path):
    home = tmp_path / "home"
    home.mkdir()
    controller = ih.make_repo(tmp_path / "controller")
    ih.ok_install(af_bin, controller, home, "--ci")
    container = tmp_path / "generation1"
    container.mkdir(mode=0o700)
    checkout = ih.make_repo(container / "checkout")
    _plant(af_bin, checkout, home)
    return home, controller, checkout


@pytest.mark.parametrize("caller", ["origin", "installed"])
def test_registered_private_task_never_relays_its_planted_kit(af_bin: Path, tmp_path: Path, caller: str):
    home, controller, checkout = _fixture(af_bin, tmp_path)
    journal = _register(controller, checkout)
    before = ih.tree_state(journal)
    binary = af_bin if caller == "origin" else ih.installed_binary(controller)
    result = ih.run(binary, "status", cwd=checkout, home=home)
    assert result.returncode == 2, result.stdout + result.stderr
    assert "managed_task_workspace" in result.stderr
    assert not (checkout / "status").exists(), "worker-selected executable escaped into controller dispatch"
    assert ih.tree_state(journal) == before, "refusal lookup must be read-only"
    # Installed callers and self-handled mutations also refuse before changing
    # either the real controller or task installation.
    controller_before = ih.tree_state(controller)
    task_before = ih.tree_state(checkout)
    denied = ih.run(binary, "install", "--ci", cwd=checkout, home=home)
    assert denied.returncode == 2 and "managed_task_workspace" in denied.stderr
    assert ih.tree_state(controller) == controller_before
    assert ih.tree_state(checkout) == task_before


def test_project_selector_respects_the_calling_workspace(af_bin: Path, tmp_path: Path):
    home = tmp_path / "home"
    home.mkdir()
    controller = ih.make_repo(tmp_path / "controller")
    ih.ok_install(af_bin, controller, home, "--ci")
    parent = tmp_path / "task"
    parent.mkdir(mode=0o700)
    checkout = ih.make_repo(parent / "checkout")
    journal = _register(controller, checkout)
    ordinary = ih.make_repo(tmp_path / "ordinary")
    before = [ih.tree_state(path) for path in (controller, checkout, journal, ordinary)]

    for binary in (af_bin, ih.installed_binary(controller)):
        for selector in (("--project", str(controller)), (f"--project={ordinary}",)):
            for args in (("status",), ("project", "add")):
                result = ih.run(binary, *selector, *args, cwd=checkout, home=home)
                assert result.returncode == 2, result.stdout + result.stderr
                assert "managed_task_workspace" in result.stderr

    assert [ih.tree_state(path) for path in (controller, checkout, journal, ordinary)] == before


def test_unregistered_repository_and_copied_registration_keep_ordinary_relay_semantics(af_bin: Path, tmp_path: Path):
    home, controller, checkout = _fixture(af_bin, tmp_path)
    real = _register(controller, checkout)
    other_container = tmp_path / "ordinary"
    other_container.mkdir()
    other = ih.make_repo(other_container / "checkout")
    _plant(af_bin, other, home)
    # Baseline normal installation semantics are deliberately retained.
    first = ih.run(af_bin, "status", cwd=other, home=home)
    assert first.returncode == 0, first.stdout + first.stderr
    assert (other / "status").is_file(), "native payload really executes in the ordinary control"
    (other / "status").unlink()
    shutil.copytree(real, other_container / ".af-managed-task")
    copied = ih.run(af_bin, "status", cwd=other, home=home)
    assert copied.returncode == 0, copied.stdout + copied.stderr
    assert (other / "status").is_file(), "copied inode/path registration cannot claim another checkout"
    assert not (checkout / "status").exists()


@pytest.mark.parametrize("damage", ["missing_manifest", "symlink_manifest", "replaced_root", "task_git_replaced", "symlink_cwd", "renamed_root", "renamed_container", "replaced_journal", "moved_children", "replaced_container"])
def test_managed_registration_damage_and_mutable_task_git_never_enable_relay(af_bin: Path, tmp_path: Path, damage: str):
    home, controller, checkout = _fixture(af_bin, tmp_path)
    journal = _register(controller, checkout)
    cwd = checkout
    if damage == "missing_manifest":
        (journal / "manifest.json").unlink()
    elif damage == "symlink_manifest":
        (journal / "manifest.json").rename(journal / "preserved.json")
        (journal / "manifest.json").symlink_to(journal / "preserved.json")
    elif damage == "replaced_root":
        preserved = checkout.parent / "preserved"
        checkout.rename(preserved)
        shutil.copytree(preserved, checkout, symlinks=True)
        cwd = checkout
    elif damage == "renamed_root":
        renamed = checkout.parent / "renamed-worker-data"
        checkout.rename(renamed)
        checkout = cwd = renamed
    elif damage == "renamed_container":
        renamed = checkout.parent.with_name("renamed-container")
        checkout.parent.rename(renamed)
        checkout = cwd = renamed / "checkout"
    elif damage == "replaced_journal":
        journal.rename(journal.with_name("preserved-journal"))
        shutil.copytree(journal.with_name("preserved-journal"), journal)
    elif damage == "moved_children":
        moved = tmp_path / "moved-children"
        moved.mkdir()
        journal.rename(moved / journal.name)
        checkout.rename(moved / "checkout")
        checkout = cwd = moved / "checkout"
    elif damage == "replaced_container":
        old = checkout.parent
        preserved = old.with_name("preserved-container")
        old.rename(preserved)
        shutil.copytree(preserved, old, symlinks=True)
    elif damage == "task_git_replaced":
        (checkout / ".git").rename(checkout / "preserved-git")
        # A different private Git inode with a locally valid planted kit
        # must not erase this checkout's external registration. The fixture
        # copies worker-owned bytes without invoking a privileged installer.
        shutil.copytree(checkout / "preserved-git", checkout / ".git", symlinks=True)
    elif damage == "symlink_cwd":
        alias = tmp_path / "alias"
        alias.symlink_to(checkout, target_is_directory=True)
        (checkout / "nested").mkdir()
        cwd = alias / "nested"
    for binary in [af_bin, ih.installed_binary(controller)]:
        result = ih.run(binary, "status", cwd=cwd, home=home)
        assert result.returncode == 2, (damage, result.stdout, result.stderr)
        assert "managed_task_workspace" in result.stderr
        assert not (cwd / "status").exists()
        assert not (checkout / "status").exists()


@pytest.mark.parametrize("caller", ["origin", "installed"])
def test_registered_private_task_refuses_self_handled_install_before_any_write(af_bin: Path, tmp_path: Path, caller: str):
    home, controller, checkout = _fixture(af_bin, tmp_path)
    journal = _register(controller, checkout)
    binary = af_bin if caller == "origin" else ih.installed_binary(controller)
    before = {"controller": ih.tree_state(controller), "task": ih.tree_state(checkout), "journal": ih.tree_state(journal)}
    result = ih.run(binary, "install", "--ci", cwd=checkout, home=home)
    assert result.returncode == 2, result.stdout + result.stderr
    assert ih.tree_state(checkout) == before["task"], "entry refusal must precede self-handled installation writes"
    assert ih.tree_state(controller) == before["controller"]
    assert ih.tree_state(journal) == before["journal"]


@pytest.mark.parametrize("shape", ["empty", "file", "garbage", "symlink"])
def test_unanchored_managed_name_keeps_ordinary_dispatch(af_bin: Path, tmp_path: Path, shape: str):
    home, controller, checkout = _fixture(af_bin, tmp_path)
    name = checkout.parent / ".af-managed-task"
    if shape == "file":
        name.write_text("ordinary tracked data")
    elif shape == "symlink":
        target = tmp_path / "unrelated-directory"
        target.mkdir()
        name.symlink_to(target, target_is_directory=True)
    else:
        name.mkdir()
        if shape == "garbage":
            (name / "manifest.json").write_text("not registration JSON")
            (name / "intent.json").write_text("not intent JSON")
    result = ih.run(af_bin, "status", cwd=checkout, home=home)
    assert result.returncode == 0, result.stdout + result.stderr
    assert (checkout / "status").is_file(), "ordinary dispatch still executes its own installed native payload"
    # A genuine installed caller must not mistake the ordinary name for a task.
    result = ih.run(ih.installed_binary(controller), "status", cwd=checkout, home=home)
    assert "managed_task_workspace" not in result.stderr, result.stderr


@pytest.mark.parametrize("external_change", ["moved_out", "removed_journal"])
def test_external_loss_of_sibling_registration_is_a_documented_discovery_limit(af_bin: Path, tmp_path: Path, external_change: str):
    home, controller, checkout = _fixture(af_bin, tmp_path)
    journal = _register(controller, checkout)
    if external_change == "moved_out":
        destination = tmp_path / "outside-container"
        destination.mkdir()
        checkout.rename(destination / "checkout")
        checkout = destination / "checkout"
    else:
        journal.rename(journal.with_name("externally-removed-registration"))
    result = ih.run(af_bin, "status", cwd=checkout, home=home)
    assert result.returncode == 0, result.stdout + result.stderr
    assert "managed_task_workspace" not in result.stderr, result.stderr
    if external_change == "removed_journal":
        assert (checkout / "status").is_file(), "unmoved installation actually takes the ordinary relay path"
    else:
        # Moving the checkout also changes the ordinary install-root binding;
        # discovery loss means no managed refusal, not guaranteed relay of an
        # installation whose own path has changed.
        assert not (checkout / "status").exists()


# R1 (§7.2 discovery): an anchored registration that cannot be *observed* is
# uncertainty, never absence. The oracle is the external effect of the planted
# native payload (`touch status`), not af's own classification logic.

def _restore_modes(modes: dict[Path, int]):
    for path, mode in modes.items():
        path.chmod(mode)


@pytest.mark.parametrize("unreadable", ["journal", "records"])
def test_unreadable_anchored_registration_refuses_and_never_relays(af_bin: Path, tmp_path: Path, unreadable: str):
    import os
    if os.geteuid() == 0:
        pytest.skip("mode 000 does not deny root; run this guard as an unprivileged user (CI runner)")
    home, controller, checkout = _fixture(af_bin, tmp_path)
    journal = _register(controller, checkout)
    before = ih.tree_state(journal)
    targets = [journal] if unreadable == "journal" else [journal / n for n in ("intent.json", "prepared.json", "manifest.json")]
    modes = {path: path.stat().st_mode & 0o7777 for path in targets}
    for path in targets:
        path.chmod(0o000)
    try:
        for binary in [af_bin, ih.installed_binary(controller)]:
            result = ih.run(binary, "status", cwd=checkout, home=home)
            assert not (checkout / "status").exists(), (unreadable, "planted kit executed", result.stderr)
            assert result.returncode == 2, (unreadable, result.returncode, result.stderr)
            assert "managed_task_workspace" in result.stderr, result.stderr
    finally:
        _restore_modes(modes)
    assert ih.tree_state(journal) == before, "refusal lookup must be read-only"


def _limited_run(binary: Path, nofile: int, **kw):
    import resource
    import subprocess
    def limit():
        resource.setrlimit(resource.RLIMIT_NOFILE, (nofile, nofile))
    return subprocess.run([str(binary), "status"], cwd=kw["cwd"], env=ih.env(kw["home"], None, path="/usr/bin:/bin"),
                          capture_output=True, text=True, timeout=60, check=False, preexec_fn=limit)


def test_fd_exhaustion_during_registration_lookup_never_relays(af_bin: Path, tmp_path: Path):
    home, controller, checkout = _fixture(af_bin, tmp_path)
    journal = _register(controller, checkout)
    before = ih.tree_state(journal)
    other_container = tmp_path / "ordinary"
    other_container.mkdir()
    other = ih.make_repo(other_container / "checkout")
    _plant(af_bin, other, home)
    outcomes = []
    for nofile in range(4, 96):
        registered = _limited_run(af_bin, nofile, cwd=checkout, home=home)
        escaped = (checkout / "status").exists()
        ordinary = _limited_run(af_bin, nofile, cwd=other, home=home)
        ran = (other / "status").exists()
        if ran:
            (other / "status").unlink()
        outcomes.append((nofile, registered.returncode, escaped, ordinary.returncode, ran))
        assert not escaped, ("planted kit executed under fd pressure", nofile, registered.stderr)
        # I3: an ordinary repository without the registration name never
        # becomes a managed refusal because of fd pressure.
        assert "managed_task_workspace" not in ordinary.stderr, (nofile, ordinary.stderr)
    print("outcomes(nofile, reg_rc, reg_escaped, ord_rc, ord_ran):", outcomes)
    assert outcomes[-1][1] == 2, "ample fds: registered checkout refuses"
    assert outcomes[-1][4], "ample fds: ordinary control really relays its own payload"
    assert ih.tree_state(journal) == before


def test_forged_path_only_record_refuses_its_subtree_without_relay(af_bin: Path, tmp_path: Path):
    """R4 (§7.2 decision): a same-uid, schema-valid record whose request.parent
    names an ordinary subdirectory anchors by path. Its subtree refuses (hook:
    no judgement); nothing relays, and the repository root keeps ordinary
    dispatch."""
    home, controller, checkout = _fixture(af_bin, tmp_path)
    sub = checkout / "sub"
    (sub / "x").mkdir(parents=True)
    forged = sub / ".af-managed-task"
    forged.mkdir()
    fake_id = {"dev": 1, "ino": 1}
    request = {"common": str(controller / ".git"), "parent": str(sub), "name": "checkout", "generation": 1,
               "base": "0" * 40, "branch": "refs/heads/af/run/task/head", "limits": {"bytes": 1, "files": 1}}
    _json(forged / "intent.json", {"schema": 1, "request": request, "controller": fake_id, "parent": fake_id, "journal": fake_id})
    status = ih.run(af_bin, "status", cwd=sub / "x", home=home)
    assert not (sub / "x" / "status").exists() and not (checkout / "status").exists(), "forged subtree relayed"
    assert status.returncode == 2 and "managed_task_workspace" in status.stderr, status.stderr
    hook = ih.run(af_bin, "hook", "pre-tool-use", cwd=sub / "x", home=home, stdin="{}")
    assert hook.returncode == 0 and "no judgement made" in hook.stderr, (hook.returncode, hook.stderr)
    assert not (sub / "x" / "status").exists()
    root = ih.run(af_bin, "status", cwd=checkout, home=home)
    assert root.returncode == 0 and (checkout / "status").is_file(), "repository root keeps ordinary dispatch"
