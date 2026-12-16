import contextlib
import fcntl
import io
import json
import os
from pathlib import Path
import runpy
import signal
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).with_name("dev-check.py")
RUN = runpy.run_path(str(SCRIPT))["run"]
API = RUN.__globals__


def lock_handle(path):
    return open(path, "a+b", buffering=0)


class BuildChecks(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.folder = Path(self.temp.name)
        self.legacy = self.folder / "af-heavy.lock"

    def enter(self, stack, lane, parallel=True):
        return API["admit"](stack, self.folder, lane, parallel, 0)

    def test_two_lanes_exclude_duplicates_and_serial_runs(self):
        with patch.dict(API, pressure=lambda: 1):
            with contextlib.ExitStack() as first:
                self.assertEqual(self.enter(first, "rust"), (1, True))
                with contextlib.ExitStack() as other:
                    self.assertEqual(self.enter(other, "client"), (1, True))
                    with contextlib.ExitStack() as second_rust:
                        self.assertEqual(self.enter(second_rust, "rust"), (1, True))
                        with contextlib.ExitStack() as third, self.assertRaises(TimeoutError):
                            self.enter(third, "rust")
                        with contextlib.ExitStack() as client, self.assertRaises(TimeoutError):
                            self.enter(client, "client")
                with contextlib.ExitStack() as serial, self.assertRaises(TimeoutError):
                    self.enter(serial, "client", False)
            with contextlib.ExitStack() as serial:
                self.assertEqual(self.enter(serial, "client", False), (None, False))

    def test_second_rust_slot_is_refused_under_memory_pressure(self):
        with contextlib.ExitStack() as first:
            with patch.dict(API, pressure=lambda: 1):
                self.assertEqual(self.enter(first, "rust"), (1, True))
            with patch.dict(API, pressure=lambda: 2):
                with contextlib.ExitStack() as second, self.assertRaisesRegex(TimeoutError, "af-heavy"):
                    self.enter(second, "rust")

    def test_serial_rust_run_waits_for_a_parallel_rust_run(self):
        with patch.dict(API, pressure=lambda: 1), contextlib.ExitStack() as first:
            self.assertEqual(self.enter(first, "rust"), (1, True))
            with contextlib.ExitStack() as serial, self.assertRaisesRegex(TimeoutError, "^rust$"):
                self.enter(serial, "rust", False)

    def test_legacy_wait_blocks_until_release(self):
        holder = lock_handle(self.legacy)
        fcntl.flock(holder, fcntl.LOCK_EX)
        timer = threading.Timer(0.3, holder.close)
        timer.start()
        self.addCleanup(timer.cancel)
        with lock_handle(self.legacy) as waiter:
            with patch.object(API["time"], "sleep", side_effect=AssertionError("polled")):
                API["acquire_blocking"](waiter, fcntl.LOCK_EX, "af-heavy", time.monotonic() + 5)

    def test_memory_pressure_and_missing_probe_allow_only_exclusive_runs(self):
        for level in (None, 2, 4):
            with self.subTest(level=level), patch.dict(API, pressure=lambda: level):
                with contextlib.ExitStack() as stack:
                    self.assertEqual(self.enter(stack, "rust"), (level, False))
                    with contextlib.ExitStack() as other, self.assertRaises(TimeoutError):
                        self.enter(other, "client")
                with contextlib.ExitStack() as serial:
                    self.assertEqual(self.enter(serial, "client", False), (None, False))

    def test_child_arguments_are_forwarded_verbatim(self):
        for task, args in [("server", ["--", "--nocapture"]), ("ios", ["--parallel", "--filter", "Foo"]),
                           ("web", ["--help"]), ("android", ["--wait", "7"])]:
            with self.subTest(task=task), patch.object(sys, "argv", ["dev-check", task, *args]):
                with patch.dict(API, run=lambda *values, force: (*values, force)):
                    self.assertEqual(API["main"](), (task, args, 1800, False, False))

    def test_full_server_suite_cannot_enter_parallel_lane(self):
        for args in [[], ["--workspace", "--lib"], ["--all", "--test", "a"], ["--all-targets", "--lib"], ["--", "--test"]]:
            with patch.object(sys, "argv", ["dev-check", "--parallel", "server", *args]):
                with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
                    API["main"]()
                self.assertEqual(error.exception.code, 2)

    def test_parallel_named_test_argument(self):
        args = ["--test=room_summary_e2e", "--", "--nocapture"]
        with patch.object(sys, "argv", ["dev-check", "--parallel", "server", *args]):
            with patch.dict(API, run=lambda *values, force: (*values, force)):
                self.assertEqual(API["main"](), ("server", args, 1800, True, False))

    def test_child_cannot_leak_a_lock_to_a_daemon(self):
        child = """
import os, sys
for fd in os.listdir("/dev/fd"):
    try:
        info = os.fstat(int(fd))
    except (OSError, ValueError):
        continue
    if any(os.path.samestat(info, os.stat(path)) for path in sys.argv[1:]):
        sys.exit(42)
"""
        tasks = {"trial": ("rust", None, [sys.executable, "-c"])}
        lane = self.folder / f"af-desk-{os.getuid()}-rust.lock"
        with patch.dict(API, TASKS=tasks), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(RUN("trial", [child, str(self.legacy), str(lane)], 0, False, self.folder), 0)

    def test_slot_wait_retries_after_the_final_sleep(self):
        first, second = self.folder / "slot-1.lock", self.folder / "slot-2.lock"
        with lock_handle(first) as held_first, lock_handle(second) as held_second:
            fcntl.flock(held_first, fcntl.LOCK_EX)
            fcntl.flock(held_second, fcntl.LOCK_EX)
            with lock_handle(first) as wait_first, lock_handle(second) as wait_second:
                with patch.object(API["time"], "sleep", side_effect=lambda _: held_second.close()):
                    with patch.object(API["time"], "monotonic", side_effect=[0, 1]):
                        won = API["acquire_any"]([wait_first, wait_second], "rust", 0.1)
                self.assertIs(won, wait_second)

    def assert_admit_blocks_on(self, held):
        with lock_handle(held) as holder:
            fcntl.flock(holder, fcntl.LOCK_EX)
            timer = threading.Timer(0.3, holder.close)
            timer.start()
            self.addCleanup(timer.cancel)
            started = time.monotonic()
            with patch.dict(API, pressure=lambda: 1), contextlib.ExitStack() as stack:
                with patch.object(API["time"], "sleep", side_effect=AssertionError("polled")):
                    level, shared = API["admit"](stack, self.folder, "client", True, started + 5)
            self.assertGreaterEqual(time.monotonic() - started, 0.25)
            self.assertEqual((level, shared), (1, True))

    def test_admission_wait_blocks_without_polling(self):
        self.assert_admit_blocks_on(self.folder / f"af-desk-{os.getuid()}-admission.lock")

    def test_shared_wait_blocks_without_polling(self):
        self.assert_admit_blocks_on(self.legacy)

    def test_blocking_wait_ends_at_its_deadline(self):
        script = (
            "import fcntl, runpy, sys, time\n"
            f"api = runpy.run_path({str(SCRIPT)!r})['run'].__globals__\n"
            "handle = open(sys.argv[1], 'a+b', buffering=0)\n"
            "started = time.monotonic()\n"
            "try:\n"
            "    api['acquire_blocking'](handle, fcntl.LOCK_EX, 'af-heavy', started + 0.2)\n"
            "except TimeoutError as exc:\n"
            "    waited = time.monotonic() - started\n"
            "    sys.exit(0 if str(exc) == 'af-heavy' and 0.18 <= waited <= 1 else 3)\n"
            "sys.exit(4)\n"
        )
        with lock_handle(self.legacy) as holder:
            fcntl.flock(holder, fcntl.LOCK_EX)
            done = subprocess.run([sys.executable, "-c", script, str(self.legacy)], timeout=10)
        self.assertEqual(done.returncode, 0)

    def test_legacy_exclusion_in_both_directions(self):
        command = ["lockf", "-k", "-t", "0", str(self.legacy), "true"]
        with patch.dict(API, pressure=lambda: 1), contextlib.ExitStack() as first:
            self.enter(first, "rust")
            if sys.platform == "darwin":
                self.assertEqual(subprocess.call(command, stderr=subprocess.DEVNULL), 75)
            with self.legacy.open("rb") as contender, self.assertRaises(BlockingIOError):
                fcntl.flock(contender, fcntl.LOCK_EX | fcntl.LOCK_NB)
        if sys.platform == "darwin":
            subprocess.run(command, check=True)
        with self.legacy.open("rb") as legacy, patch.dict(API, pressure=lambda: 1):
            fcntl.flock(legacy, fcntl.LOCK_EX | fcntl.LOCK_NB)
            with contextlib.ExitStack() as stack, self.assertRaisesRegex(TimeoutError, "af-heavy"):
                self.enter(stack, "client")

    def test_exit_status_metrics_and_no_argument_logging(self):
        output = io.StringIO()
        tasks = {"trial": ("rust", None, [sys.executable, "-c"])}
        with patch.dict(API, TASKS=tasks), contextlib.redirect_stderr(output):
            with patch.dict(API, pressure=lambda: 1):
                code = RUN("trial", ["import sys; sys.exit(23)", "private-argument"], 0, True, self.folder)
            self.assertEqual(code, 23)
            record = json.loads(output.getvalue())
            self.assertNotIn("private-argument", output.getvalue())
            self.assertEqual(record["exit"], 23)
            self.assertGreaterEqual(record["max_rss_bytes"], 0)
            with patch.dict(os.environ, AF_DESK_CHECK_ACTIVE="client"), self.assertRaises(ValueError):
                RUN("trial", [], 0, True, self.folder)

    def test_timeout_does_not_start_a_child(self):
        marker = self.folder / "should-not-exist"
        output = io.StringIO()
        tasks = {"trial": ("rust", None, ["touch", str(marker)])}
        with patch.dict(API, TASKS=tasks, pressure=lambda: 4), contextlib.redirect_stderr(output):
            with self.legacy.open("wb") as holder:
                fcntl.flock(holder, fcntl.LOCK_EX)
                self.assertEqual(RUN("trial", [], 0, True, self.folder), 75)
        self.assertEqual(json.loads(output.getvalue())["waiting_for"], "af-heavy")
        self.assertFalse(marker.exists())

    def test_signal_forwarding_holds_lock_until_child_exits(self):
        child = "import time; print('ready',flush=True); time.sleep(30)"
        with tempfile.TemporaryFile() as err:
            with subprocess.Popen(
                [sys.executable, "-c",
                 "import runpy,sys,pathlib; run=runpy.run_path(sys.argv[1])['run']; "
                 "run.__globals__.update(TASKS={'trial':('rust',None,[sys.executable,'-c'])},pressure=lambda:1); "
                 "sys.exit(run('trial',[sys.argv[3]],0,True,pathlib.Path(sys.argv[2])))",
                 str(SCRIPT), str(self.folder), child],
                stdout=subprocess.PIPE, stderr=err, text=True,
            ) as process:
                self.assertEqual(process.stdout.readline().strip(), "ready")
                with contextlib.ExitStack() as other, self.assertRaises(TimeoutError):
                    self.enter(other, "client", False)
                process.terminate()
                self.assertEqual(process.wait(timeout=5), 128 + signal.SIGTERM)
            err.seek(0)
            self.assertEqual(json.load(err)["exit"], 143)
        with contextlib.ExitStack() as stack, patch.dict(API, pressure=lambda: 1):
            self.enter(stack, "rust", False)

    def test_link_cannot_redirect_legacy_lock(self):
        target = self.folder / "other"
        target.write_text("kept")
        self.legacy.symlink_to(target)
        with contextlib.ExitStack() as stack, self.assertRaises(OSError):
            self.enter(stack, "client")
        self.assertEqual(target.read_text(), "kept")


def git(root, *args):
    subprocess.run(["git", "-C", str(root), "-c", "user.name=t", "-c", "user.email=t@t",
                    "-c", "commit.gpgsign=false", *args], check=True, capture_output=True)


class ChangeSelection(unittest.TestCase):
    def test_web_change_runs_web_and_repo_wide_server_gates_only(self):
        self.assertEqual(API["select"](["app/apps/web/src/main.tsx"]), ["web", "server"])

    def test_server_change_skips_web(self):
        self.assertEqual(API["select"](["server-rs/crates/af-protocol/src/lib.rs"]),
                         ["ios", "android", "gpui", "server"])

    def test_shared_fixture_and_unowned_paths(self):
        self.assertEqual(API["select"](["design/tokens/colors.json"]), ["web", "ios", "android", "gpui", "server"])
        self.assertEqual(API["select"](["mobile/android/app/build.gradle.kts"]), ["android", "server"])
        self.assertEqual(API["select"](["appendix.md", "tools/dev-check.py"]), ["server"])
        self.assertEqual(API["select"]([]), [])

    def test_changed_files_cover_commits_worktree_untracked_and_renames(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "app").mkdir()
            (root / "server-rs").mkdir()
            (root / "app" / "a.ts").write_text("a")
            (root / "server-rs" / "b.rs").write_text("b")
            git(root, "init", "-q", "-b", "main")
            git(root, "add", "-A")
            git(root, "commit", "-q", "-m", "base")
            git(root, "checkout", "-q", "-b", "topic")
            git(root, "mv", "server-rs/b.rs", "app/b.rs")
            git(root, "commit", "-q", "-m", "move")
            (root / "app" / "a.ts").write_text("changed")
            (root / "docs").mkdir()
            (root / "docs" / "new.md").write_text("n")
            with patch.dict(API, ROOT=root):
                files = API["changed_files"]("main")
            self.assertEqual(sorted(files), ["app/a.ts", "app/b.rs", "docs/new.md", "server-rs/b.rs"])

    def test_changed_mode_runs_selected_suites_in_order_and_stops_at_first_failure(self):
        calls = []

        def fake(task, args, wait, parallel, force):
            calls.append((task, args, wait, parallel, force))
            return 3 if task == "android" else 0

        output = io.StringIO()
        files = ["mobile/android/x.kt", "app/x.ts"]
        with patch.object(sys, "argv", ["dev-check", "--wait", "9", "changed", "main"]):
            with patch.dict(API, run=fake, changed_files=lambda base: files), contextlib.redirect_stderr(output):
                self.assertEqual(API["main"](), 3)
        self.assertEqual(calls, [("web", [], 9, False, False), ("android", [], 9, False, False)])
        plan = json.loads(output.getvalue().splitlines()[0])
        self.assertEqual(plan["tasks"], ["web", "android", "server"])
        self.assertEqual(plan["files"], 2)
        self.assertNotIn("main", output.getvalue())

    def test_changed_mode_outside_git_fails_without_running(self):
        output = io.StringIO()
        with tempfile.TemporaryDirectory() as plain, patch.dict(API, ROOT=Path(plain), run=None):
            with patch.object(sys, "argv", ["dev-check", "changed"]), contextlib.redirect_stderr(output):
                self.assertEqual(API["main"](), 1)
        self.assertIn("merge base", output.getvalue())

    def test_changed_mode_rejects_parallel_lane_and_extra_arguments(self):
        for argv in [["--parallel", "changed"], ["changed", "a", "b"]]:
            with patch.object(sys, "argv", ["dev-check", *argv]):
                with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
                    API["main"]()
                self.assertEqual(error.exception.code, 2)


class SameContentRuns(unittest.TestCase):
    def setUp(self):
        repo = tempfile.TemporaryDirectory()
        locks = tempfile.TemporaryDirectory()
        self.addCleanup(repo.cleanup)
        self.addCleanup(locks.cleanup)
        self.root = Path(repo.name)
        self.folder = Path(locks.name)
        (self.root / "app").mkdir()
        (self.root / "app" / "a.ts").write_text("a")
        (self.root / "other.md").write_text("o")
        git(self.root, "init", "-q", "-b", "main")
        git(self.root, "add", "-A")
        git(self.root, "commit", "-q", "-m", "base")
        self.counter = self.folder / "runs"
        self.code = self.folder / "code"
        self.code.write_text("0")
        child = "import pathlib, sys; pathlib.Path(sys.argv[1]).open('a').write('x'); sys.exit(int(pathlib.Path(sys.argv[2]).read_text()))"
        self.tasks = {"trial": ("client", None, [sys.executable, "-c", child, str(self.counter), str(self.code)])}
        self.patcher = patch.dict(API, TASKS=self.tasks, READS={"trial": ("app",)}, ROOT=self.root,
                                  pressure=lambda: 1)
        self.patcher.start()
        self.addCleanup(self.patcher.stop)

    def check(self, *args, force=False):
        output = io.StringIO()
        with contextlib.redirect_stderr(output):
            code = RUN("trial", list(args), 0, False, self.folder, force=force)
        return code, json.loads(output.getvalue())

    def runs(self):
        return len(self.counter.read_text()) if self.counter.exists() else 0

    def test_passed_content_is_not_rebuilt(self):
        self.assertEqual(self.check()[0], 0)
        code, record = self.check()
        self.assertEqual((code, record["cached"], record["exit"]), (0, True, 0))
        self.assertEqual(self.runs(), 1)

    def test_unrelated_change_reuses_and_related_change_reruns(self):
        self.check()
        (self.root / "other.md").write_text("changed")
        (self.root / "loose.txt").write_text("new")
        self.assertTrue(self.check()[1]["cached"])
        (self.root / "app" / "a.ts").write_text("edited")
        self.assertFalse(self.check()[1]["cached"])
        (self.root / "app" / "new.ts").write_text("untracked")
        self.assertFalse(self.check()[1]["cached"])
        git(self.root, "add", "-A")
        git(self.root, "commit", "-q", "-m", "next")
        self.assertTrue(self.check()[1]["cached"])
        self.assertEqual(self.runs(), 3)

    def test_arguments_failures_and_force_rerun(self):
        self.check()
        self.assertFalse(self.check("--other")[1]["cached"])
        self.assertTrue(self.check(force=True)[1]["cached"] is False)
        self.code.write_text("4")
        (self.root / "app" / "a.ts").write_text("broken")
        self.assertEqual(self.check()[0], 4)
        self.assertEqual(self.check()[0], 4)
        self.assertEqual(self.runs(), 5)

    def test_run_reports_cpu_time(self):
        record = self.check()[1]
        self.assertGreaterEqual(record["cpu_s"], 0)
        self.assertFalse(record["cached"])

    def test_edit_during_run_is_not_recorded_as_passed(self):
        edit = f"import pathlib; pathlib.Path({str(self.root / 'app' / 'a.ts')!r}).write_text('mid')"
        self.tasks["trial"] = ("client", None, [sys.executable, "-c", edit])
        self.assertEqual(self.check()[0], 0)
        (self.root / "app" / "a.ts").write_text("a")
        self.assertFalse(self.check()[1]["cached"])

    def test_identical_concurrent_request_waits_and_reuses_result(self):
        gate = self.folder / "release"
        child = ("import pathlib, sys, time\n"
                 "pathlib.Path(sys.argv[1]).open('a').write('x')\n"
                 "print('ready', flush=True)\n"
                 "while not pathlib.Path(sys.argv[2]).exists(): time.sleep(0.05)\n")
        command = [sys.executable, "-c", child, str(self.counter), str(gate)]
        self.tasks["trial"] = ("client", None, command)
        script = ("import json, pathlib, runpy, sys\n"
                  "run = runpy.run_path(sys.argv[1])['run']\n"
                  "run.__globals__.update(TASKS={'trial': ('client', None, json.loads(sys.argv[4]))},\n"
                  "    READS={'trial': ('app',)}, ROOT=pathlib.Path(sys.argv[3]), pressure=lambda: 1)\n"
                  "sys.exit(run('trial', [], 0, True, pathlib.Path(sys.argv[2])))\n")
        with subprocess.Popen([sys.executable, "-c", script, str(SCRIPT), str(self.folder), str(self.root),
                               json.dumps(command)],
                              stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True) as first:
            self.assertEqual(first.stdout.readline().strip(), "ready")
            threading.Timer(0.3, gate.touch).start()
            output = io.StringIO()
            started = time.monotonic()
            with contextlib.redirect_stderr(output):
                code = RUN("trial", [], 5, True, self.folder)
            self.assertEqual(first.wait(timeout=5), 0)
        record = json.loads(output.getvalue())
        self.assertEqual((code, record["cached"]), (0, True))
        self.assertGreaterEqual(time.monotonic() - started, 0.25)
        self.assertEqual(self.runs(), 1)

    def test_timeout_on_identical_running_request_does_not_start_a_child(self):
        self.check()
        (self.root / "app" / "a.ts").write_text("edited")
        key = API["fingerprint"]("trial", [])
        record = self.folder / f"af-desk-{os.getuid()}-passed" / key
        with lock_handle(record) as holder:
            fcntl.flock(holder, fcntl.LOCK_EX)
            code, report = self.check()
        self.assertEqual((code, report["waiting_for"]), (75, "same-check"))
        self.assertEqual(self.runs(), 1)

    def test_outside_git_runs_without_reuse(self):
        with tempfile.TemporaryDirectory() as plain, patch.dict(API, ROOT=Path(plain)):
            self.assertFalse(self.check()[1]["cached"])
            self.assertFalse(self.check()[1]["cached"])
        self.assertEqual(self.runs(), 2)

    def test_unhashable_content_or_missing_git_runs_without_reuse(self):
        (self.root / "app" / "line\nbreak.ts").write_text("x")
        self.assertFalse(self.check()[1]["cached"])
        self.assertFalse(self.check()[1]["cached"])
        (self.root / "app" / "line\nbreak.ts").unlink()
        with patch.dict(os.environ, PATH=str(self.folder)):
            self.assertFalse(self.check()[1]["cached"])
            self.assertFalse(self.check()[1]["cached"])
        self.assertEqual(self.runs(), 4)

    def test_linked_record_folder_is_refused(self):
        target = self.folder / "elsewhere"
        target.mkdir()
        (self.folder / f"af-desk-{os.getuid()}-passed").symlink_to(target)
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(OSError):
            RUN("trial", [], 0, False, self.folder)
        self.assertEqual(self.runs(), 0)


if __name__ == "__main__":
    unittest.main()
