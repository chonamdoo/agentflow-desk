#!/usr/bin/env python3
import fcntl
import os
import shutil
import subprocess
import tempfile
import time
import unittest

TOOLS_DIR = os.path.dirname(os.path.abspath(__file__))
FACTS_SH = os.path.join(TOOLS_DIR, "facts.sh")
PRUNE_PY = os.path.join(TOOLS_DIR, "prune-worktrees.py")
PURGE_PY = os.path.join(TOOLS_DIR, "purge-foreign-fingerprints.py")
QUIET_SH = os.path.join(TOOLS_DIR, "run-when-quiet.sh")
CARGO_CAPPED_SH = os.path.join(TOOLS_DIR, "cargo-capped.sh")


def parse_kv(text):
    data = {}
    for line in text.splitlines():
        if "=" in line:
            key, value = line.split("=", 1)
            data[key] = value
    return data


def git_run(args, cwd, env=None):
    full_env = os.environ.copy()
    full_env.setdefault("GIT_AUTHOR_NAME", "Tester")
    full_env.setdefault("GIT_AUTHOR_EMAIL", "tester@example.com")
    full_env.setdefault("GIT_COMMITTER_NAME", "Tester")
    full_env.setdefault("GIT_COMMITTER_EMAIL", "tester@example.com")
    if env:
        full_env.update(env)
    return subprocess.run(
        ["git", *args],
        cwd=cwd,
        env=full_env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        check=True,
    )


def backdate_worktree(wt_path, epoch_ts):
    for rel in ("index", "HEAD"):
        raw = git_run(["rev-parse", "--git-path", rel], wt_path).stdout.strip()
        target = raw if os.path.isabs(raw) else os.path.join(wt_path, raw)
        if os.path.exists(target):
            os.utime(target, (epoch_ts, epoch_ts))


def make_commit(repo_path, filename, content, message, epoch_ts=None):
    file_path = os.path.join(repo_path, filename)
    os.makedirs(os.path.dirname(file_path), exist_ok=True)
    with open(file_path, "w", encoding="utf-8") as handle:
        handle.write(content)
    git_run(["add", filename], repo_path)
    env = None
    if epoch_ts is not None:
        stamp = f"{int(epoch_ts)} +0000"
        env = {"GIT_AUTHOR_DATE": stamp, "GIT_COMMITTER_DATE": stamp}
    git_run(["commit", "-m", message], repo_path, env=env)


def make_fake_bin(bin_dir, name, body):
    os.makedirs(bin_dir, exist_ok=True)
    path = os.path.join(bin_dir, name)
    with open(path, "w", encoding="utf-8") as handle:
        handle.write("#!/usr/bin/env bash\n" + body + "\n")
    os.chmod(path, 0o755)
    return path


class HarnessTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="af-devloop-unit-")

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def _init_repo_with_origin_main(self):
        repo = os.path.join(self.tmp, "repo")
        os.makedirs(repo)
        git_run(["init", "-b", "main"], repo)
        make_commit(repo, "README.md", "root\n", "init", epoch_ts=time.time() - 10 * 86400)
        git_run(["update-ref", "refs/remotes/origin/main", "HEAD"], repo)
        return repo

    def test_facts_outputs_required_keys(self):
        repo = self._init_repo_with_origin_main()
        start = time.monotonic()
        done = subprocess.run(
            ["bash", FACTS_SH],
            cwd=repo,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        elapsed = time.monotonic() - start
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertLess(elapsed, 5.0)
        kv = parse_kv(done.stdout)
        expected = (
            "head",
            "branch",
            "origin_main",
            "behind_ahead",
            "dirty_count",
            "worktree_count",
            "host_load",
            "cpus",
            "rustc",
            "cargo_nextest",
            "sccache",
            "server_target_size",
        )
        for key in expected:
            self.assertIn(key, kv, f"missing key {key} in:\n{done.stdout}")
            self.assertTrue(len(kv[key]) > 0, f"empty value for {key}")
        self.assertEqual(kv["branch"], "main")
        self.assertEqual(kv["behind_ahead"], "0/0")
        self.assertEqual(kv["dirty_count"], "0")
        self.assertEqual(kv["worktree_count"], "1")
        self.assertEqual(kv["server_target_size"], "missing")

    def test_prune_worktrees_dry_run_and_apply(self):
        repo = self._init_repo_with_origin_main()
        old_ts = time.time() - 10 * 86400
        wt_old_merged = os.path.join(self.tmp, "wt-old-merged")
        wt_dirty = os.path.join(self.tmp, "wt-dirty")
        wt_unmerged = os.path.join(self.tmp, "wt-unmerged")
        wt_recent = os.path.join(self.tmp, "wt-recent")

        git_run(["worktree", "add", "-b", "br-old-merged", wt_old_merged, "main"], repo)
        os.makedirs(os.path.join(wt_old_merged, "server-rs", "target"), exist_ok=True)
        backdate_worktree(wt_old_merged, old_ts)

        git_run(["worktree", "add", "-b", "br-dirty", wt_dirty, "main"], repo)
        with open(os.path.join(wt_dirty, "dirty.txt"), "w", encoding="utf-8") as handle:
            handle.write("untracked\n")
        os.makedirs(os.path.join(wt_dirty, "server-rs", "target"), exist_ok=True)
        backdate_worktree(wt_dirty, old_ts)

        git_run(["worktree", "add", "-b", "br-unmerged", wt_unmerged, "main"], repo)
        make_commit(wt_unmerged, "feat.txt", "wip\n", "unmerged", epoch_ts=old_ts)
        backdate_worktree(wt_unmerged, old_ts)

        git_run(["worktree", "add", "-b", "br-recent", wt_recent, "main"], repo)
        os.makedirs(os.path.join(wt_recent, "server-rs", "target"), exist_ok=True)

        git_run(["branch", "br-detached-merged", "main"], repo)

        dry = subprocess.run(
            ["python3", PRUNE_PY, "--repo", repo, "--days", "3", "--clean-targets"],
            cwd=repo,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(dry.returncode, 0, dry.stderr)
        dry_kv = parse_kv(dry.stdout)
        self.assertEqual(dry_kv["mode"], "dry-run")
        self.assertEqual(dry_kv["worktrees"], "1")
        self.assertEqual(dry_kv["branches"], "2")
        self.assertEqual(dry_kv["targets"], "2")
        self.assertTrue(os.path.isdir(wt_old_merged))
        self.assertTrue(os.path.isdir(os.path.join(wt_dirty, "server-rs", "target")))

        applied = subprocess.run(
            ["python3", PRUNE_PY, "--repo", repo, "--days", "3", "--clean-targets", "--apply"],
            cwd=repo,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(applied.returncode, 0, applied.stderr)
        app_kv = parse_kv(applied.stdout)
        self.assertEqual(app_kv["mode"], "apply")
        self.assertEqual(app_kv["worktrees"], "1")
        self.assertEqual(app_kv["branches"], "2")
        self.assertEqual(app_kv["targets"], "2")
        self.assertFalse(os.path.exists(wt_old_merged))
        self.assertTrue(os.path.isdir(wt_dirty))
        self.assertFalse(os.path.exists(os.path.join(wt_dirty, "server-rs", "target")))
        self.assertTrue(os.path.isdir(wt_unmerged))
        self.assertTrue(os.path.isdir(wt_recent))
        self.assertTrue(os.path.isdir(os.path.join(wt_recent, "server-rs", "target")))

        branches = git_run(["for-each-ref", "--format=%(refname:short)", "refs/heads"], repo).stdout.splitlines()
        self.assertIn("main", branches)
        self.assertIn("br-dirty", branches)
        self.assertIn("br-unmerged", branches)
        self.assertIn("br-recent", branches)
        self.assertNotIn("br-old-merged", branches)
        self.assertNotIn("br-detached-merged", branches)

    def test_prune_worktrees_protects_cwd_worktree(self):
        repo = self._init_repo_with_origin_main()
        old_ts = time.time() - 10 * 86400
        wt_cwd = os.path.join(self.tmp, "wt-cwd")
        git_run(["worktree", "add", "-b", "br-cwd", wt_cwd, "main"], repo)
        backdate_worktree(wt_cwd, old_ts)
        applied = subprocess.run(
            ["python3", PRUNE_PY, "--repo", repo, "--days", "3", "--apply"],
            cwd=wt_cwd,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(applied.returncode, 0, applied.stderr)
        self.assertTrue(os.path.isdir(wt_cwd))
        branches = git_run(["for-each-ref", "--format=%(refname:short)", "refs/heads"], repo).stdout.splitlines()
        self.assertIn("br-cwd", branches)

    def test_purge_foreign_fingerprints(self):
        repo_root = os.path.join(self.tmp, "repo-root")
        checkout = os.path.join(repo_root, "checkout-a")
        foreign_repo = os.path.join(repo_root, "checkout-b")
        foreign_t3 = os.path.join(self.tmp, "home", ".t3", "worktrees", "proj", "t3-other")
        foreign_orch = os.path.join(self.tmp, "home", ".agentflow-orch", "worker-1")
        cargo_reg = os.path.join(self.tmp, "cargo", "registry", "src", "serde-1.0")
        target = os.path.join(self.tmp, "target")
        os.makedirs(checkout, exist_ok=True)

        fp_local = os.path.join(target, "debug", ".fingerprint", "local-111")
        fp_foreign_repo = os.path.join(target, "debug", ".fingerprint", "foreign-repo-222")
        fp_foreign_t3 = os.path.join(target, "release", ".fingerprint", "foreign-t3-333")
        fp_foreign_orch = os.path.join(target, "dist", ".fingerprint", "foreign-orch-444")
        fp_registry = os.path.join(target, "debug", ".fingerprint", "serde-555")
        for path in (fp_local, fp_foreign_repo, fp_foreign_t3, fp_foreign_orch, fp_registry):
            os.makedirs(path, exist_ok=True)

        with open(os.path.join(fp_local, "dep-lib-local"), "wb") as handle:
            handle.write(b"\x01\x00\x00\x00" + os.path.join(checkout, "src", "lib.rs").encode() + b"\x00\x00")
        with open(os.path.join(fp_foreign_repo, "dep-lib-foreign"), "wb") as handle:
            handle.write(b"\x01\x00\x00\x00" + os.path.join(foreign_repo, "src", "lib.rs").encode() + b"\x00\x00")
        with open(os.path.join(fp_foreign_t3, "dep-bin-t3"), "wb") as handle:
            handle.write(b"\x01\x00\x00\x00" + os.path.join(foreign_t3, "src", "main.rs").encode() + b"\x00\x00")
        with open(os.path.join(fp_foreign_orch, "dep-lib-orch"), "wb") as handle:
            handle.write(b"\x01\x00\x00\x00" + os.path.join(foreign_orch, "src", "lib.rs").encode() + b"\x00\x00")
        with open(os.path.join(fp_registry, "dep-lib-serde"), "wb") as handle:
            handle.write(b"\x01\x00\x00\x00" + os.path.join(cargo_reg, "src", "lib.rs").encode() + b"\x00\x00")

        dry = subprocess.run(
            ["python3", PURGE_PY, target, checkout, "--repo-root", repo_root, "--dry-run"],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(dry.returncode, 0, dry.stderr)
        dry_kv = parse_kv(dry.stdout)
        self.assertEqual(dry_kv["would_remove_count"], "3")
        self.assertEqual(dry_kv["removed_count"], "0")
        self.assertTrue(os.path.isdir(fp_foreign_repo))

        applied = subprocess.run(
            ["python3", PURGE_PY, target, checkout, "--repo-root", repo_root],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(applied.returncode, 0, applied.stderr)
        app_kv = parse_kv(applied.stdout)
        self.assertEqual(app_kv["removed_count"], "3")
        self.assertTrue(os.path.isdir(fp_local))
        self.assertTrue(os.path.isdir(fp_registry))
        self.assertFalse(os.path.exists(fp_foreign_repo))
        self.assertFalse(os.path.exists(fp_foreign_t3))
        self.assertFalse(os.path.exists(fp_foreign_orch))

    def test_run_when_quiet(self):
        fake_bin = os.path.join(self.tmp, "bin")
        make_fake_bin(fake_bin, "ps", "printf '  100 /sbin/launchd\\n  200 /usr/bin/bash\\n'")
        env = os.environ.copy()
        env["PATH"] = fake_bin + os.pathsep + env["PATH"]

        chk_quiet = subprocess.run(
            ["bash", QUIET_SH, "--check-only"],
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(chk_quiet.returncode, 0, chk_quiet.stderr)

        run_ok = subprocess.run(
            ["bash", QUIET_SH, "--quiet-secs", "0", "--", "echo", "OK"],
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(run_ok.returncode, 0, run_ok.stderr)
        self.assertEqual(run_ok.stdout.strip(), "OK")

        make_fake_bin(fake_bin, "ps", "printf '  100 /sbin/launchd\\n  201 /Users/x/.cargo/bin/rustc\\n'")
        chk_busy = subprocess.run(
            ["bash", QUIET_SH, "--check-only"],
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(chk_busy.returncode, 1)

    def test_cargo_capped_dry_run_and_slots(self):
        repo = self._init_repo_with_origin_main()
        fake_bin = os.path.join(self.tmp, "bin")
        make_fake_bin(fake_bin, "sccache", "exit 0")
        make_fake_bin(fake_bin, "rustup", "printf 'stable-aarch64-apple-darwin (default)\\n'")
        lock_dir = os.path.join(self.tmp, "locks")
        os.makedirs(lock_dir, exist_ok=True)

        env = os.environ.copy()
        env["PATH"] = fake_bin + os.pathsep + env["PATH"]
        env["AF_CARGO_LOCK_DIR"] = lock_dir
        env["AF_CARGO_SLOTS"] = "2"
        env["AF_CARGO_SCCACHE"] = "1"
        env.pop("AF_CARGO_JOBS", None)
        env.pop("AF_CARGO_LEAF_INCREMENTAL", None)
        env.pop("AF_CARGO_NIGHTLY", None)

        base = subprocess.run(
            ["bash", CARGO_CAPPED_SH, "--dry-run", "check", "-p", "af-core"],
            cwd=repo,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(base.returncode, 0, base.stderr)
        kv = parse_kv(base.stdout)
        cpus = int(kv["cpus"])
        expected_jobs = min(6, max(2, cpus // 2))
        self.assertEqual(kv["CARGO_BUILD_JOBS"], str(expected_jobs))
        self.assertEqual(kv["CARGO_INCREMENTAL"], "0")
        self.assertEqual(kv["RUSTC_WRAPPER"], "sccache")
        self.assertEqual(kv["lock_slot"], "0")
        self.assertNotIn("incremental=true", kv["cmd"])

        env_leaf = env.copy()
        env_leaf["AF_CARGO_LEAF_INCREMENTAL"] = "1"
        leaf = subprocess.run(
            ["bash", CARGO_CAPPED_SH, "--dry-run", "test", "-p", "af-core", "--package=af-api"],
            cwd=repo,
            env=env_leaf,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(leaf.returncode, 0, leaf.stderr)
        leaf_kv = parse_kv(leaf.stdout)
        self.assertIn("--config profile.dev.package.af-core.incremental=true", leaf_kv["cmd"])
        self.assertIn("--config profile.dev.package.af-api.incremental=true", leaf_kv["cmd"])

        slot0 = os.path.join(lock_dir, "slot-0.lock")
        with open(slot0, "a+") as held:
            fcntl.flock(held.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
            contended = subprocess.run(
                ["bash", CARGO_CAPPED_SH, "--dry-run", "check", "-p", "af-core"],
                cwd=repo,
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                check=False,
            )
            self.assertEqual(contended.returncode, 0, contended.stderr)
            contended_kv = parse_kv(contended.stdout)
            self.assertEqual(contended_kv["lock_slot"], "1")

        env_nightly_missing = env.copy()
        env_nightly_missing["AF_CARGO_NIGHTLY"] = "1"
        missing_nightly = subprocess.run(
            ["bash", CARGO_CAPPED_SH, "--dry-run", "check"],
            cwd=repo,
            env=env_nightly_missing,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertNotEqual(missing_nightly.returncode, 0)
        self.assertIn("rustup toolchain install", missing_nightly.stderr)

        make_fake_bin(fake_bin, "rustup", "printf 'stable-aarch64-apple-darwin (default)\\nnightly-aarch64-apple-darwin\\n'")
        env_nightly_ok = env.copy()
        env_nightly_ok["AF_CARGO_NIGHTLY"] = "1"
        nightly_ok = subprocess.run(
            ["bash", CARGO_CAPPED_SH, "--dry-run", "build", "-p", "af-core"],
            cwd=repo,
            env=env_nightly_ok,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(nightly_ok.returncode, 0, nightly_ok.stderr)
        n_kv = parse_kv(nightly_ok.stdout)
        self.assertIn("cargo +nightly", n_kv["cmd"])
        self.assertIn(f"-Zthreads={min(8, expected_jobs)}", n_kv["RUSTFLAGS"])

        env_no_sccache = env.copy()
        env_no_sccache["AF_CARGO_SCCACHE"] = "0"
        no_sccache = subprocess.run(
            ["bash", CARGO_CAPPED_SH, "--dry-run", "check"],
            cwd=repo,
            env=env_no_sccache,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(no_sccache.returncode, 0, no_sccache.stderr)
        self.assertEqual(parse_kv(no_sccache.stdout)["RUSTC_WRAPPER"], "")


if __name__ == "__main__":
    unittest.main()
