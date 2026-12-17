import contextlib
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).with_name("reclaim-merged.py")
API = runpy.run_path(str(SCRIPT))
RUN = API["run"]


def sh(args, cwd):
    return subprocess.run(args, cwd=cwd, check=True, capture_output=True, text=True).stdout.strip()


class Base(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(os.path.realpath(self.temp.name))
        self.base = base
        self.repo = base / "repo"
        self.trees = base / "trees"
        self.trash = base / "trash"
        self.ledger = base / "ledger"
        self.tmp = base / "tmp"
        for d in (self.repo, self.trees, self.tmp):
            d.mkdir()
        sh(["git", "init", "-q", "-b", "main"], self.repo)
        sh(["git", "config", "user.email", "t@example.invalid"], self.repo)
        sh(["git", "config", "user.name", "t"], self.repo)
        (self.repo / ".gitignore").write_text("*.log\ntarget/\n.env\n")
        (self.repo / "a.txt").write_text("a\n")
        sh(["git", "add", "."], self.repo)
        sh(["git", "commit", "-qm", "init"], self.repo)
        self.prs = []
        self.names = []
        self.issues = {}
        self.probe_error = False
        self.fetches = 0
        self.after_first_fetch = None
        self.cwd = os.getcwd()
        os.chdir(self.repo)
        self.addCleanup(os.chdir, self.cwd)

    def tree(self, name, state, number, title="", where=None, closes=(), fork=False):
        path = (where or self.trees) / name
        sh(["git", "worktree", "add", "-q", "-b", name, str(path)], self.repo)
        (path / f"{name}.txt").write_text(name)
        sh(["git", "add", "."], path)
        sh(["git", "commit", "-qm", name], path)
        head = sh(["git", "rev-parse", "HEAD"], path)
        if state:
            self.pr(number, state, name, head, title=title, closes=closes, fork=fork)
        return path

    def pr(self, number, state, branch, head, title="", closes=(), fork=False):
        self.prs.append({
            "number": number, "state": state, "headRefName": branch, "headRefOid": head,
            "mergeCommit": {"oid": "f" * 40} if state == "MERGED" else None,
            "closingIssuesReferences": [{"number": n} for n in closes], "title": title,
            "isCrossRepository": fork,
        })

    def fetch(self):
        self.fetches += 1
        if self.fetches > 1 and self.after_first_fetch:
            self.after_first_fetch()
        return [dict(p) for p in self.prs]

    def probe(self):
        if self.probe_error:
            raise API["ProbeError"]("lsof rc=1")
        return list(self.names)

    def run_tool(self, *extra, repo=None, mover=None, rc=0):
        args = ["--repo", str(repo or self.repo), "--trash", str(self.trash), "--ledger", str(self.ledger),
                "--tmp-root", str(self.tmp), "--no-fetch", "--json", *extra]
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = RUN(args, fetch_prs=self.fetch, probe=self.probe,
                       issue_state=lambda n: self.issues.get(n, "OPEN"), mover=mover)
        self.assertEqual(code, rc, err.getvalue())
        if rc:
            return None, err.getvalue()
        data = json.loads(out.getvalue())
        return {r["path"]: r for r in data["rows"]}, data


class Apply(Base):
    def test_sensitive_names_are_never_archived_as_evidence(self):
        path = self.tree("private", "MERGED", 56)
        (path / ".env.production.log").write_text("private")
        tmp = self.tmp / "af-56-logs"
        tmp.mkdir()
        (tmp / "evidence.key").write_text("private")
        (tmp / "normal.log").write_text("public")
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["evidence"], [])
        self.assertEqual(rows[str(tmp)]["evidence"], ["normal.log"])
        self.assertEqual([p.name for p in self.ledger.rglob("*") if p.name in {"evidence.key", ".env.production.log"}], [])

    def test_fork_pr_referencing_closed_issue_keeps_tmp(self):
        self.tree("tmp-owner", "MERGED", 58, closes=(920,))
        self.issues[920] = "CLOSED"
        self.pr(59, "OPEN", "tmp-owner", "0" * 40, title="Refs #920", fork=True)
        folder = self.tmp / "af-920-build"
        folder.mkdir()
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(folder)]["reason"], "issue-has-open-pr")
        self.assertTrue(folder.exists())

    def test_issue_lookup_rechecks_reopened_issue(self):
        lookup = API["gh_issue_state"](self.repo)
        replies = [subprocess.CompletedProcess([], 0, json.dumps({"state": state})) for state in ("CLOSED", "OPEN")]
        with patch.object(subprocess, "run", side_effect=replies):
            self.assertEqual(lookup(920), "CLOSED")
            self.assertEqual(lookup(920), "OPEN")

    def test_new_evidence_is_included_at_recheck(self):
        path = self.tree("new-log", "MERGED", 60)
        self.after_first_fetch = lambda: (path / "late.log").write_text("late")
        rows, _ = self.run_tool("--apply")
        self.assertEqual((Path(rows[str(path)]["evidence_dir"]) / "late.log").read_text(), "late")

    def test_committing_during_inspection_blocks_reclaim(self):
        path = self.tree("advanced", "MERGED", 61)
        self.after_first_fetch = lambda: sh(["git", "commit", "--allow-empty", "-qm", "later"], path)
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["decision"], "keep")
        self.assertTrue(path.exists())

    def test_switching_branch_at_same_commit_blocks_reclaim(self):
        path = self.tree("old", "MERGED", 62)
        self.after_first_fetch = lambda: sh(["git", "switch", "-qc", "other"], path)
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["decision"], "keep")
        self.assertTrue(path.exists())

    def test_merged_clean_tree_goes_to_trash_with_evidence_and_record(self):
        path = self.tree("done", "MERGED", 10)
        (path / "run.log").write_text("evidence\n")
        (path / "검증 결과.log").write_text("한글\n")
        (path / ".env").write_text("X=1\n")
        (path / "target").mkdir()
        (path / "target" / "big.log").write_text("cache\n")
        rows, data = self.run_tool("--apply")
        row = rows[str(path)]
        self.assertEqual((row["decision"], row["reason"]), ("trashed", "finished-clean-unused"))
        self.assertEqual(sorted(row["evidence"]), ["run.log", "검증 결과.log"])
        self.assertEqual(row["ignored_secrets"], [".env"])
        self.assertFalse(path.exists())
        self.assertTrue(Path(row["trash_path"]).is_dir())
        slot = Path(row["evidence_dir"])
        self.assertEqual((slot / "검증 결과.log").read_text(), "한글\n")
        self.assertFalse((slot / "target").exists())
        record = self.ledger / data["time"]
        events = [json.loads(line)["event"] for line in (record / "record.jsonl").read_text().splitlines()]
        self.assertEqual(events, ["before-move", "moved"])
        saved = json.loads((record / "record.json").read_text())
        self.assertEqual([r["merge_sha"] for r in saved["rows"] if r["path"] == str(path)], ["f" * 40])
        self.assertIn("done", sh(["git", "branch", "--list", "done"], self.repo))
        self.assertNotIn(str(path), sh(["git", "worktree", "list"], self.repo))

    def test_plan_only_moves_nothing(self):
        path = self.tree("plan", "MERGED", 11)
        rows, _ = self.run_tool()
        self.assertEqual(rows[str(path)]["decision"], "reclaim")
        self.assertTrue(path.exists())
        self.assertFalse(self.trash.exists())
        self.assertFalse(self.ledger.exists())

    def test_ledger_is_written_before_the_move(self):
        path = self.tree("crash", "MERGED", 12)

        def broken(_path, _bucket):
            raise OSError("disk gone")

        with self.assertRaises(OSError):
            self.run_tool("--apply", mover=broken)
        journals = list(self.ledger.glob("*/record.jsonl"))
        self.assertEqual(len(journals), 1)
        line = json.loads(journals[0].read_text().splitlines()[0])
        self.assertEqual((line["event"], line["path"]), ("before-move", str(path)))

    def test_state_change_before_move_keeps_tree(self):
        path = self.tree("race", "MERGED", 13)

        def reopen():
            self.prs[0]["state"] = "OPEN"

        self.after_first_fetch = reopen
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["reason"], "changed-before-move:open-pr")
        self.assertTrue(path.exists())

    def test_new_use_before_move_keeps_tree(self):
        path = self.tree("late", "MERGED", 14)

        def busy():
            self.names.append(str(path / "x.lock"))

        self.after_first_fetch = busy
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["reason"], "changed-before-move:in-use")
        self.assertTrue(path.exists())

    def test_pr_filter_limits_scope(self):
        first = self.tree("first", "MERGED", 30)
        second = self.tree("second", "MERGED", 31)
        rows, _ = self.run_tool("--apply", "--pr", "31")
        self.assertEqual(rows[str(first)]["reason"], "not-selected")
        self.assertTrue(first.exists())
        self.assertFalse(second.exists())

    def test_same_basename_evidence_does_not_collide(self):
        a = self.trees / "a"
        b = self.trees / "b"
        a.mkdir()
        b.mkdir()
        one = self.tree("same", "MERGED", 15, where=a)
        sh(["git", "branch", "-m", "same", "same-a"], one)
        self.prs[-1]["headRefName"] = "same-a"
        two = self.tree("same", "MERGED", 16, where=b)
        (one / "r.log").write_text("one\n")
        (two / "r.log").write_text("two\n")
        rows, _ = self.run_tool("--apply")
        texts = sorted((Path(rows[str(p)]["evidence_dir"]) / "r.log").read_text() for p in (one, two))
        self.assertEqual(texts, ["one\n", "two\n"])


class Refusals(Base):
    def test_dirty_tree_is_kept(self):
        path = self.tree("dirty", "MERGED", 20)
        (path / "new.txt").write_text("x")
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["reason"], "dirty-1")
        self.assertTrue(path.exists())

    def test_failed_status_keeps_the_tree_and_its_evidence(self):
        path = self.tree("unreadable", "MERGED", 39)
        evidence = path / "run.log"
        evidence.write_text("retained")
        broken = self.base / "invalid-index"
        broken.write_bytes(b"invalid")
        rows, _ = self.run_tool()
        self.assertEqual(rows[str(path)]["decision"], "reclaim")
        self.assertEqual(rows[str(path)]["evidence"], ["run.log"])

        original_git = API["git"]

        def git(args, cwd, check=True):
            if args[0] == "status" and ("--ignored" in args) == ignored:
                with patch.dict(os.environ, GIT_INDEX_FILE=str(broken)):
                    return original_git(args, cwd, check)
            return original_git(args, cwd, check)

        for ignored, reason in [(False, "git-status-failed"), (True, "evidence-scan-failed")]:
            with self.subTest(reason=reason), patch.dict(RUN.__globals__, git=git):
                rows, _ = self.run_tool()
                row = rows[str(path)]
                self.assertEqual((row["decision"], row["reason"]), ("keep", reason))
                self.assertEqual(evidence.read_text(), "retained")

    def test_open_pr_is_kept(self):
        path = self.tree("opened", "OPEN", 21)
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["reason"], "open-pr")

    def test_local_commits_not_in_pr_are_kept(self):
        path = self.tree("ahead", "MERGED", 22)
        (path / "more.txt").write_text("y")
        sh(["git", "add", "."], path)
        sh(["git", "commit", "-qm", "more"], path)
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["reason"], "local-commits-not-in-pr")
        self.assertTrue(path.exists())

    def test_no_pr_and_main_are_kept(self):
        orphan = self.tree("orphan", None, 0)
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(orphan)]["reason"], "no-pr")
        self.assertEqual(rows[str(self.repo)]["reason"], "current-repo-or-cwd")

    def test_locked_tree_is_kept(self):
        path = self.tree("locked", "MERGED", 23)
        sh(["git", "worktree", "lock", str(path)], self.repo)
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["reason"], "locked")
        self.assertTrue(path.exists())

    def test_closed_unmerged_needs_flag(self):
        path = self.tree("closed", "CLOSED", 24)
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["reason"], "state-closed")
        self.assertTrue(path.exists())
        rows, _ = self.run_tool("--apply", "--include-closed")
        self.assertEqual(rows[str(path)]["decision"], "trashed")

    def test_fork_pr_does_not_own_branch(self):
        path = self.tree("forked", "MERGED", 25, fork=True)
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["reason"], "no-pr")
        self.assertTrue(path.exists())

    def test_truncated_pr_list_fails(self):
        self.tree("many", "MERGED", 26)
        self.prs.extend({**self.prs[0], "number": 1000 + i, "headRefName": f"x{i}"} for i in range(API["PR_LIMIT"]))
        _, err = self.run_tool("--apply", rc=2)
        self.assertIn("truncated", err)

    def test_protected_path_is_kept(self):
        holder = self.trees / ".codex-attachments"
        holder.mkdir()
        path = self.tree("attached", "MERGED", 27, where=holder)
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["reason"], "protected-path")
        self.assertTrue(path.exists())

    def test_tree_holding_another_tree_is_kept(self):
        outer = self.tree("outer", "MERGED", 28)
        inner = self.tree("inner", None, 0, where=outer)
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(outer)]["reason"], "contains-worktree")
        self.assertTrue(inner.exists())

    def test_repo_argument_tree_is_kept(self):
        path = self.tree("selfrepo", "MERGED", 29)
        rows, _ = self.run_tool("--apply", repo=path)
        self.assertEqual(rows[str(path)]["reason"], "current-repo-or-cwd")
        self.assertTrue(path.exists())

    def test_cwd_subfolder_tree_is_kept(self):
        path = self.tree("selfcwd", "MERGED", 32)
        sub = path / "sub"
        sub.mkdir()
        (sub / "keep.txt").write_text("k")
        sh(["git", "add", "."], path)
        sh(["git", "commit", "-qm", "sub"], path)
        self.prs[-1]["headRefOid"] = sh(["git", "rev-parse", "HEAD"], path)
        os.chdir(sub)
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["reason"], "current-repo-or-cwd")
        self.assertTrue(path.exists())

    def test_command_argument_marks_use(self):
        path = self.tree("busyarg", "MERGED", 33)
        self.names.append(str(path))
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["reason"], "in-use")
        self.assertTrue(path.exists())

    def test_probe_failure_keeps_everything(self):
        path = self.tree("blind", "MERGED", 34)
        self.probe_error = True
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["reason"], "probe-failed")
        self.assertTrue(path.exists())

    def test_symlinked_evidence_is_not_followed(self):
        path = self.tree("linky", "MERGED", 35)
        secret = self.base / "outside.log"
        secret.write_text("outside\n")
        (path / "leak.log").symlink_to(secret)
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["evidence"], [])


class Probes(unittest.TestCase):
    def test_probe_excludes_only_own_pinned_descriptor(self):
        fields = [
            f"p{os.getpid()}", "fcwd", "n/tmp/current", "f3", "n/tmp/af-71.log",
            "f1", "n/tmp/af-71.log", "f4", "n/tmp/af-72.log",
            "f5", "n/tmp/af-73.log", f"p{os.getpid() + 1}", "f3", "n/tmp/af-74.log",
            "f5", "n/tmp/af-75\np1\nf3.log",
        ]
        output = ("\0\n".join(fields) + "\0\n").encode()
        self.assertEqual(API["open_file_names"](output, [3, 5]), [
            "/tmp/current", "/tmp/af-71.log", "/tmp/af-72.log", "/tmp/af-74.log", "/tmp/af-75\np1\nf3.log",
        ])

    def test_probe_keeps_same_process_writer_on_recheck(self):
        pid = str(os.getpid()).encode()
        output = b"p" + pid + b"\0\nf3\0n/tmp/af-73.log\0\nf7\0n/tmp/af-73.log\0\n"
        replies = [subprocess.CompletedProcess([], 0, output), subprocess.CompletedProcess([], 0, "test")]
        with patch.object(subprocess, "run", side_effect=replies) as run:
            self.assertEqual(API["probe_processes"]([3]), ["/tmp/af-73.log"])
        self.assertEqual(run.call_args_list[0].args[0], ["lsof", "-n", "-F0pfn"])

    def test_path_boundaries_and_tmp_alias(self):
        in_use = API["in_use"]
        self.assertTrue(in_use("/private/tmp/af-1-x", ["/tmp/af-1-x/server.sock"]))
        self.assertTrue(in_use("/tmp/af-1-x", ["/private/tmp/af-1-x"]))
        self.assertFalse(in_use("/private/tmp/af-1-x", ["/private/tmp/af-1-xy/file"]))

    def test_ps_tokens_split_on_spaces_and_equals(self):
        names = API["command_paths"]("codex exec -C /w/t --json --root=/w/u '/w/with space/x'")
        self.assertIn("/w/with space/x", names)
        self.assertTrue(API["in_use"]("/w/t", names))
        self.assertTrue(API["in_use"]("/w/u", names))

    def test_protected_covers_subpaths_and_symlinks(self):
        protected = API["protected"]
        self.assertTrue(protected("/x/agentflow-desk/server-rs/target"))
        self.assertTrue(protected("/x/agentflow-desk/server-rs/target/debug"))
        self.assertTrue(protected("/x/.codex-attachments/abc"))
        self.assertFalse(protected("/x/.codex/worktrees/abc"))
        with tempfile.TemporaryDirectory() as tmp:
            holder = Path(tmp) / ".codex-attachments" / "a"
            holder.mkdir(parents=True)
            link = Path(tmp) / "plain"
            link.symlink_to(holder)
            self.assertTrue(protected(str(link)))


class TmpEntries(Base):
    def test_in_place_overwrite_after_copy_is_kept(self):
        self.tree("overwrite", "MERGED", 76)
        path = self.tmp / "af-76.log"
        path.write_text("old")
        copy = API["shutil"].copy2

        def overwrite(src, dest, **kwargs):
            result = copy(src, dest, **kwargs)
            if src == path:
                src.write_text("new contents")
            return result

        with patch.object(API["shutil"], "copy2", side_effect=overwrite):
            rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["decision"], "keep")
        self.assertEqual(path.read_text(), "new contents")

    def test_unlinked_file_stays_pinned_until_replacement_is_rejected(self):
        self.tree("tmp-reuse", "MERGED", 73)
        path = self.tmp / "af-73-evidence.log"
        path.write_text("old")
        original = path.stat()
        opened = []
        real_open = os.open
        copy = API["shutil"].copy2

        def capture(name, *args, **kwargs):
            fd = real_open(name, *args, **kwargs)
            if Path(name) == path:
                opened.append(fd)
            return fd

        def replace(src, dest, **kwargs):
            result = copy(src, dest, **kwargs)
            if src == path:
                path.unlink()
                path.write_text("new")
                self.assertTrue(opened)
                self.assertTrue(os.path.samestat(original, os.fstat(opened[0])))
                self.assertFalse(os.path.samestat(original, path.stat()))
            return result

        with patch.object(os, "open", side_effect=capture), patch.object(API["shutil"], "copy2", side_effect=replace):
            rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["decision"], "keep")
        self.assertEqual(path.read_text(), "new")
        with self.assertRaises(OSError):
            os.fstat(opened[0])

    def test_recreated_tmp_directory_and_links_are_not_moved(self):
        self.tree("tmp-recreate", "MERGED", 74)
        path = self.tmp / "af-74-run"
        path.mkdir()
        original = path.stat()
        link = self.tmp / "af-74-other"
        link.symlink_to(path, target_is_directory=True)

        def replace():
            self.after_first_fetch = None
            path.rmdir()
            path.mkdir()
            self.assertFalse(os.path.samestat(original, path.stat()))

        self.after_first_fetch = replace
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["decision"], "keep")
        self.assertEqual(rows[str(link)]["decision"], "keep")
        self.assertTrue(link.is_symlink())
        self.assertTrue(path.is_dir())

    def test_failed_tmp_open_keeps_item(self):
        self.tree("pin-failure", "MERGED", 75)
        path = self.tmp / "af-75.log"
        path.write_text("keep")
        real_open = os.open

        def refuse(name, *args, **kwargs):
            if Path(name) == path:
                raise PermissionError()
            return real_open(name, *args, **kwargs)

        with patch.object(os, "open", side_effect=refuse):
            rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["decision"], "keep")
        self.assertEqual(path.read_text(), "keep")

    def test_replacement_at_same_tmp_path_is_not_moved(self):
        self.tree("owner-switch", "MERGED", 70)
        entry = self.tmp / "af-70-evidence.log"
        entry.write_text("old")
        copy = API["shutil"].copy2

        def replace(src, dest, **kwargs):
            result = copy(src, dest, **kwargs)
            if src == entry:
                src.rename(self.base / "previous")
                src.write_text("new")
            return result

        with patch.object(API["shutil"], "copy2", side_effect=replace):
            rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(entry)]["decision"], "keep")
        self.assertEqual(entry.read_text(), "new")

    def test_new_directory_at_planned_path_is_kept(self):
        self.tree("tmp-swap", "MERGED", 71)
        path = self.tmp / "af-71-tools"
        path.mkdir()

        def swap():
            self.after_first_fetch = None
            path.rename(self.base / "previous")
            path.mkdir()

        self.after_first_fetch = swap
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["decision"], "keep")
        self.assertTrue(path.is_dir())

    def test_late_worktree_inspection_failure_preserves_records(self):
        path = self.tree("locked-late", "MERGED", 72)
        with patch.dict(RUN.__globals__, {"unchanged_worktree": unittest.mock.Mock(side_effect=OSError("busy"))}):
            rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["decision"], "keep")
        self.assertTrue(path.exists())
        self.assertTrue(list(self.ledger.glob("*/record.json")))

    def test_vanished_temporary_file_is_skipped(self):
        self.tree("disappearing", "MERGED", 63)
        tmp = self.tmp / "af-63-run.log"
        tmp.write_text("temporary")
        self.after_first_fetch = lambda: tmp.unlink(missing_ok=True)
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(tmp)]["reason"], "changed-before-move:missing")
        self.assertTrue(list(self.ledger.glob("*/record.md")))

    def test_failed_recheck_is_recorded(self):
        path = self.tree("transient", "MERGED", 64)

        def fail():
            raise subprocess.CalledProcessError(1, ["gh", "pr", "list"])

        self.after_first_fetch = fail
        rows, _ = self.run_tool("--apply")
        self.assertTrue(rows[str(path)]["reason"].startswith("recheck-failed:"))
        self.assertTrue(path.exists())
        self.assertTrue(list(self.ledger.glob("*/record.json")))

    def test_disappearing_evidence_blocks_move(self):
        path = self.tree("missing-proof", "MERGED", 65)
        (path / "proof.log").write_text("evidence")
        with patch.object(API["shutil"], "copy2", side_effect=FileNotFoundError()):
            rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(path)]["reason"], "evidence-copy-failed")
        self.assertTrue(path.exists())

    def test_existing_dangling_link_is_not_replaced(self):
        src = self.tmp / "copy.log"
        src.write_text("test")
        self.trash.mkdir()
        dest = self.trash / src.name
        dest.symlink_to(self.base / "missing")
        target = API["move_to_trash"](src, self.trash)
        self.assertTrue(dest.is_symlink())
        self.assertEqual(Path(target).read_text(), "test")

    def test_closed_issue_owner_moves_with_evidence(self):
        self.tree("owner", "MERGED", 40, closes=(884,))
        self.issues[884] = "CLOSED"
        owned = self.tmp / "af-884-build"
        owned.mkdir()
        (owned / "run.log").write_text("tmp evidence\n")
        own_pr = self.tmp / "af-40-run.log"
        own_pr.write_text("pr log\n")
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(owned)]["decision"], "trashed")
        self.assertEqual((Path(rows[str(owned)]["evidence_dir"]) / "run.log").read_text(), "tmp evidence\n")
        self.assertEqual((Path(rows[str(own_pr)]["evidence_dir"]) / own_pr.name).read_text(), "pr log\n")
        self.assertFalse(owned.exists())

    def test_open_issue_is_kept(self):
        self.tree("owner", "MERGED", 41, closes=(885,))
        held = self.tmp / "af-885-build"
        held.mkdir()
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(held)]["reason"], "issue-not-closed")
        self.assertTrue(held.exists())

    def test_title_mention_is_not_ownership(self):
        self.tree("owner", "MERGED", 42, title="docs: epic (#886)")
        self.issues[886] = "CLOSED"
        stray = self.tmp / "af-886-x"
        stray.mkdir()
        rows, _ = self.run_tool("--apply")
        self.assertNotIn(str(stray), rows)
        self.assertTrue(stray.exists())

    def test_registered_worktree_under_tmp_is_kept(self):
        path = self.tree("af-43-wt", "MERGED", 43, where=self.tmp)
        (path / "dirt.txt").write_text("x")
        _, data = self.run_tool("--apply")
        mine = {r["kind"]: r for r in data["rows"] if r["path"] == str(path)}
        self.assertEqual(mine["worktree"]["reason"], "dirty-1")
        self.assertEqual((mine["tmp"]["decision"], mine["tmp"]["reason"]), ("keep", "registered-worktree"))
        self.assertTrue(path.exists())

    def test_tmp_guards_keep_lock_open_pr_and_busy(self):
        self.tree("owner", "MERGED", 44, closes=(887, 888))
        self.issues.update({887: "CLOSED", 888: "CLOSED"})
        self.tree("other", "OPEN", 45, title="feat: y (#888)")
        lock = self.tmp / "af-887.lock"
        lock.write_text("")
        shared = self.tmp / "af-888-build"
        shared.mkdir()
        busy = self.tmp / "af-44-server"
        busy.mkdir()
        self.names.append(str(busy / "sock"))
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(lock)]["reason"], "lock-file")
        self.assertEqual(rows[str(shared)]["reason"], "issue-has-open-pr")
        self.assertEqual(rows[str(busy)]["reason"], "in-use")
        for path in (lock, shared, busy):
            self.assertTrue(path.exists())

    def test_tmp_probe_failure_keeps(self):
        self.tree("owner", "MERGED", 46)
        held = self.tmp / "af-46-x"
        held.mkdir()
        self.probe_error = True
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(held)]["reason"], "probe-failed")


if __name__ == "__main__":
    unittest.main()
