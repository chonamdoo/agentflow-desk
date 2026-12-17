import contextlib
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("reclaim-merged.py")
RUN = runpy.run_path(str(SCRIPT))["run"]


def sh(args, cwd):
    return subprocess.run(args, cwd=cwd, check=True, capture_output=True, text=True).stdout.strip()


class Reclaim(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(os.path.realpath(self.temp.name))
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
        (self.repo / ".gitignore").write_text("*.log\ntarget/\n")
        (self.repo / "a.txt").write_text("a\n")
        sh(["git", "add", "."], self.repo)
        sh(["git", "commit", "-qm", "init"], self.repo)
        self.prs = []
        self.seen = []
        self.cwd = os.getcwd()
        os.chdir(self.repo)
        self.addCleanup(os.chdir, self.cwd)

    def tree(self, name, state, number, title=""):
        path = self.trees / name
        sh(["git", "worktree", "add", "-q", "-b", name, str(path)], self.repo)
        (path / f"{name}.txt").write_text(name)
        sh(["git", "add", "."], path)
        sh(["git", "commit", "-qm", name], path)
        head = sh(["git", "rev-parse", "HEAD"], path)
        if state:
            self.prs.append({
                "number": number, "state": state, "headRefName": name, "headRefOid": head,
                "mergeCommit": {"oid": "f" * 40} if state == "MERGED" else None,
                "closingIssuesReferences": [], "title": title,
            })
        return path

    def run_tool(self, *extra):
        args = ["--repo", str(self.repo), "--trash", str(self.trash), "--ledger", str(self.ledger),
                "--tmp-root", str(self.tmp), "--no-fetch", "--json", *extra]
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(RUN(args, prs=self.prs, seen=self.seen), 0)
        data = json.loads(out.getvalue())
        return {r["path"]: r for r in data["rows"]}, data

    def test_merged_clean_tree_goes_to_trash_with_evidence_and_record(self):
        path = self.tree("done", "MERGED", 10)
        (path / "run.log").write_text("evidence\n")
        (path / "target").mkdir()
        (path / "target" / "big.log").write_text("cache\n")
        rows, data = self.run_tool("--apply")
        row = rows[str(path)]
        self.assertEqual((row["decision"], row["reason"]), ("trashed", "finished-clean-unused"))
        self.assertEqual(row["evidence"], ["run.log"])
        self.assertFalse(path.exists())
        self.assertTrue(Path(row["trash_path"]).is_dir())
        record = self.ledger / data["time"]
        self.assertEqual((record / "evidence" / "done" / "run.log").read_text(), "evidence\n")
        self.assertFalse((record / "evidence" / "done" / "target").exists())
        saved = json.loads((record / "record.json").read_text())
        self.assertEqual(saved["rows"][1]["merge_sha"], "f" * 40)
        self.assertIn("done", sh(["git", "branch", "--list", "done"], self.repo))
        self.assertNotIn(str(path), sh(["git", "worktree", "list"], self.repo))

    def test_plan_only_moves_nothing(self):
        path = self.tree("plan", "MERGED", 11)
        rows, _ = self.run_tool()
        self.assertEqual(rows[str(path)]["decision"], "reclaim")
        self.assertTrue(path.exists())
        self.assertFalse(self.trash.exists())
        self.assertFalse(self.ledger.exists())

    def test_unsafe_trees_are_kept_with_reasons(self):
        dirty = self.tree("dirty", "MERGED", 20)
        (dirty / "new.txt").write_text("x")
        opened = self.tree("opened", "OPEN", 21)
        ahead = self.tree("ahead", "CLOSED", 22)
        (ahead / "more.txt").write_text("y")
        sh(["git", "add", "."], ahead)
        sh(["git", "commit", "-qm", "more"], ahead)
        busy = self.tree("busy", "MERGED", 23)
        self.seen.append(str(busy / "target" / "debug" / "af-desk-server"))
        orphan = self.tree("orphan", None, 0)
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(dirty)]["reason"], "dirty-1")
        self.assertEqual(rows[str(opened)]["reason"], "open-pr")
        self.assertEqual(rows[str(ahead)]["reason"], "local-commits-not-in-pr")
        self.assertEqual(rows[str(busy)]["reason"], "in-use")
        self.assertEqual(rows[str(orphan)]["reason"], "no-pr")
        self.assertEqual(rows[str(self.repo)]["reason"], "current-or-main")
        for path in (dirty, opened, ahead, busy, orphan, self.repo):
            self.assertTrue(path.exists())
            self.assertEqual(rows[str(path)]["decision"], "keep")

    def test_pr_filter_limits_scope(self):
        first = self.tree("first", "MERGED", 30)
        second = self.tree("second", "MERGED", 31)
        rows, _ = self.run_tool("--apply", "--pr", "31")
        self.assertEqual(rows[str(first)]["reason"], "not-selected")
        self.assertTrue(first.exists())
        self.assertFalse(second.exists())

    def test_tmp_entries_follow_merged_owner_only(self):
        self.tree("owner", "MERGED", 40, title="feat: x (#884) (#40)")
        self.tree("other", "OPEN", 41, title="feat: y (#885)")
        owned = self.tmp / "af-884-build"
        owned.mkdir()
        lock = self.tmp / "af-884.lock"
        lock.write_text("")
        shared = self.tmp / "af-885-build"
        shared.mkdir()
        self.prs.append({"number": 42, "state": "MERGED", "headRefName": "gone", "headRefOid": "0" * 40,
                         "mergeCommit": {"oid": "e" * 40}, "closingIssuesReferences": [{"number": 885}],
                         "title": ""})
        busy = self.tmp / "af-40-server"
        busy.mkdir()
        self.seen.append(str(busy))
        stranger = self.tmp / "af-999-x"
        stranger.mkdir()
        rows, _ = self.run_tool("--apply")
        self.assertEqual(rows[str(owned)]["decision"], "trashed")
        self.assertFalse(owned.exists())
        self.assertEqual(rows[str(lock)]["reason"], "lock-file")
        self.assertEqual(rows[str(shared)]["reason"], "issue-has-open-pr")
        self.assertEqual(rows[str(busy)]["reason"], "in-use")
        self.assertNotIn(str(stranger), rows)
        for path in (lock, shared, busy, stranger):
            self.assertTrue(path.exists())

    def test_protected_paths_are_never_candidates(self):
        protected = runpy.run_path(str(SCRIPT))["protected"]
        self.assertTrue(protected("/x/agentflow-desk/server-rs/target"))
        self.assertTrue(protected("/x/.codex-attachments/abc"))
        self.assertFalse(protected("/x/.codex/worktrees/abc"))


if __name__ == "__main__":
    unittest.main()
