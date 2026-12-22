import contextlib
import fcntl
import io
import json
import os
from pathlib import Path
import re
import runpy
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import warnings
from unittest.mock import patch

SCRIPT = Path(__file__).with_name("dev-check.py")
RUN = runpy.run_path(str(SCRIPT))["run"]
API = RUN.__globals__
START_SWEEP = API["start_sweep"]
API["start_sweep"] = lambda: None
READS = dict(API["READS"])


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

    def test_rust_slots_follow_cpus_and_memory(self):
        gib = 2**30
        for cpus, memory, expected in [(18, 48, 4), (18, 128, 4), (32, 48, 4), (32, 128, 8), (8, 38, 2), (12, 38, 3),
                                       (12, 37, 2), (4, 8, 2)]:
            with self.subTest(cpus=cpus, memory=memory):
                self.assertEqual(API["rust_slots"](cpus, memory * gib), expected)

    def test_this_machine_gets_the_computed_rust_slots(self):
        memory = os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES")
        self.assertEqual(API["LANE_SLOTS"]["rust"], API["rust_slots"](os.cpu_count(), memory))

    def test_every_rust_slot_admits_one_run_and_blocks_serial_runs(self):
        with patch.dict(API, pressure=lambda: 1), patch.dict(API["LANE_SLOTS"], rust=4), contextlib.ExitStack() as held:
            for _ in range(4):
                self.assertEqual(self.enter(held, "rust"), (1, True))
            with contextlib.ExitStack() as fifth, self.assertRaisesRegex(TimeoutError, "^rust$"):
                self.enter(fifth, "rust")
            with contextlib.ExitStack() as serial, self.assertRaisesRegex(TimeoutError, "^rust$"):
                self.enter(serial, "rust", False)

    def test_parallel_runs_leave_the_serial_slot_for_last(self):
        with patch.dict(API, pressure=lambda: 1), patch.dict(API["LANE_SLOTS"], rust=3), contextlib.ExitStack() as held:
            for _ in range(2):
                self.enter(held, "rust")
            with lock_handle(self.folder / f"af-desk-{os.getuid()}-rust.lock") as serial:
                fcntl.flock(serial, fcntl.LOCK_EX | fcntl.LOCK_NB)

    def test_two_lanes_exclude_duplicates_and_serial_runs(self):
        with patch.dict(API, pressure=lambda: 1), patch.dict(API["LANE_SLOTS"], rust=2):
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

    def test_run_admitted_under_pressure_shares_again_when_pressure_ends(self):
        with contextlib.ExitStack() as first:
            with patch.dict(API, pressure=lambda: 2):
                self.assertEqual(self.enter(first, "rust"), (2, False))
            with patch.dict(API, pressure=lambda: 1), contextlib.ExitStack() as second:
                self.assertEqual(self.enter(second, "rust"), (1, True))
                with contextlib.ExitStack() as serial, self.assertRaisesRegex(TimeoutError, "af-heavy"):
                    self.enter(serial, "client", False)

    def test_run_waiting_on_pressure_blocks_on_the_shared_lock(self):
        holder = lock_handle(self.legacy)
        fcntl.flock(holder, fcntl.LOCK_EX)
        timer = threading.Timer(0.3, holder.close)
        timer.start()
        self.addCleanup(timer.cancel)
        with patch.dict(API, pressure=lambda: 2), contextlib.ExitStack() as stack:
            with patch.object(API["time"], "sleep", side_effect=AssertionError("polled")):
                self.assertEqual(API["admit"](stack, self.folder, "rust", True, time.monotonic() + 30), (2, False))

    def test_run_with_unknown_pressure_stays_alone(self):
        with contextlib.ExitStack() as first:
            with patch.dict(API, pressure=lambda: None):
                self.assertEqual(self.enter(first, "rust"), (None, False))
            with patch.dict(API, pressure=lambda: 1), contextlib.ExitStack() as second, self.assertRaises(TimeoutError):
                self.enter(second, "rust")

    def test_serial_rust_run_waits_for_a_parallel_rust_run(self):
        with patch.dict(API, pressure=lambda: 1), contextlib.ExitStack() as first:
            self.assertEqual(self.enter(first, "rust"), (1, True))
            with contextlib.ExitStack() as serial, self.assertRaisesRegex(TimeoutError, "af-heavy"):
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
        self.assertEqual(API["select"](["app/apps/web/src/main.tsx"]), ["web", "web-shared", "server"])

    def test_contract_and_app_script_changes_run_the_shared_web_suite(self):
        for path in ("app/packages/contracts/test/api.test.ts", "app/scripts/lint-renderer-memory.test.mjs"):
            with self.subTest(path=path):
                self.assertIn("web-shared", API["select"]([path]))

    def test_shared_web_suite_runs_contract_and_app_script_tests(self):
        lane, directory, command = API["TASKS"]["web-shared"]
        self.assertEqual((lane, directory), ("client", "app"))
        contracts = json.loads((ROOT / "app" / "packages" / "contracts" / "package.json").read_text())["name"]
        projects = [command[n + 1] for n, arg in enumerate(command) if arg == "--project"]
        self.assertEqual(projects, [contracts, "scripts"])
        self.assertIn('name: "scripts", root: "scripts", include: ["**/*.test.mjs"]',
                      (ROOT / "app" / "vitest.config.ts").read_text())
        self.assertTrue(list((ROOT / "app" / "packages" / "contracts" / "test").glob("*.test.ts")))
        self.assertTrue(list((ROOT / "app" / "scripts").glob("*.test.mjs")))
        self.assertTrue(API["cacheable"]("web-shared", []))
        self.assertEqual(API["TOOLCHAINS"]["web-shared"], API["TOOLCHAINS"]["web"])

    def test_server_change_skips_web(self):
        self.assertEqual(API["select"](["server-rs/crates/af-protocol/src/lib.rs"]),
                         ["ios", "android", "gpui", "server"])

    def test_shared_fixture_and_unowned_paths(self):
        self.assertEqual(API["select"](["design/tokens/colors.json"]),
                         ["web", "web-shared", "ios", "android", "gpui", "server"])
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

        def fake(task, args, wait, parallel, force, spent):
            calls.append((task, args, wait, parallel, force))
            return 3 if task == "android" else 0

        output = io.StringIO()
        files = ["mobile/android/x.kt", "app/x.ts"]
        with patch.object(sys, "argv", ["dev-check", "--wait", "9", "changed", "main"]):
            with patch.dict(API, run=fake, changed_files=lambda base: files), contextlib.redirect_stderr(output):
                self.assertEqual(API["main"](), 3)
        android = API["CHANGED_ARGS"]["android"]
        self.assertEqual(calls, [("web", [], 9, False, False), ("web-shared", [], 9, False, False),
                                 ("android", android, 9, False, False)])
        plan = json.loads(output.getvalue().splitlines()[0])
        self.assertEqual(plan["tasks"], ["web", "web-shared", "android", "server"])
        self.assertEqual(plan["files"], 2)
        self.assertNotIn("main", output.getvalue())

    def test_changed_mode_outside_git_fails_without_running(self):
        output = io.StringIO()
        with tempfile.TemporaryDirectory() as plain, patch.dict(API, ROOT=Path(plain), run=None):
            with patch.object(sys, "argv", ["dev-check", "changed"]), contextlib.redirect_stderr(output):
                self.assertEqual(API["main"](), 1)
        self.assertIn("merge base", output.getvalue())

    def test_changed_android_runs_unit_tests_of_every_module(self):
        android = ROOT / "mobile" / "android"
        jvm = sorted(":" + ":".join(path.parent.relative_to(android).parts) + ":test"
                     for path in android.glob("**/build.gradle.kts")
                     if path.parent != android and "kotlin.jvm)" in path.read_text())
        self.assertTrue(jvm)
        self.assertEqual(API["CHANGED_ARGS"]["android"], ["testDebugUnitTest", *jvm])
        self.assertTrue(API["cacheable"]("android", API["CHANGED_ARGS"]["android"]))

    def test_changed_mode_shares_one_wait_budget(self):
        waits = []

        def fake(task, args, wait, parallel, force, spent):
            waits.append(wait)
            spent.append(4)
            return 0

        with patch.object(sys, "argv", ["dev-check", "--wait", "10", "changed"]):
            with patch.dict(API, run=fake, changed_files=lambda base: ["design/x"]):
                with contextlib.redirect_stderr(io.StringIO()):
                    self.assertEqual(API["main"](), 0)
        self.assertEqual(waits, [10, 6, 2, 0, 0, 0])

    def test_changed_mode_rejects_option_like_base(self):
        for argv in [["changed", "--force"], ["changed", "-x"]]:
            with patch.object(sys, "argv", ["dev-check", *argv]), patch.dict(API, changed_files=None):
                with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
                    API["main"]()
                self.assertEqual(error.exception.code, 2)

    def test_changed_mode_rejects_parallel_lane_and_extra_arguments(self):
        for argv in [["--parallel", "changed"], ["changed", "a", "b"]]:
            with patch.object(sys, "argv", ["dev-check", *argv]):
                with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
                    API["main"]()
                self.assertEqual(error.exception.code, 2)


ROOT = SCRIPT.parents[1]


def literal_inputs(folder, tests=True):
    pattern = re.compile(r'include_(?:str|bytes)!\(\s*"([^"]+)"|path\s*=\s*"([^"]+)"')
    for source in list(folder.glob("**/*.rs")) + list(folder.glob("**/Cargo.toml")):
        parts = source.relative_to(ROOT).parts
        if "target" in parts or (not tests and "tests" in parts):
            continue
        for match in pattern.finditer(source.read_text(errors="ignore")):
            relative = match.group(1) or match.group(2)
            if "{" in relative:
                continue
            target = os.path.normpath(source.parent / relative)
            if target.startswith(str(ROOT) + os.sep) and os.path.exists(target):
                yield source, os.path.relpath(target, ROOT)


class ReadsMatchBuildInputs(unittest.TestCase):
    def test_compile_time_inputs_are_covered(self):
        reads = API["READS"]
        self.assertTrue(list(literal_inputs(ROOT / "server-rs")))
        for task, folders in [("server", [("server-rs", True)]),
                              ("gpui", [("experiments/desk-gpui", True), ("server-rs", False)])]:
            for folder, tests in folders:
                for source, target in literal_inputs(ROOT / folder, tests):
                    with self.subTest(task=task, source=str(source.relative_to(ROOT)), target=target):
                        self.assertTrue(any(API["covers"](prefix, target) for prefix in reads[task]))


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
        self.assertFalse(self.check()[1]["cached"])
        self.assertTrue(self.check()[1]["cached"])
        self.assertEqual(self.runs(), 4)

    def test_head_and_index_are_part_of_the_key(self):
        self.check()
        (self.root / "app" / "a.ts").write_text("next")
        git(self.root, "commit", "-q", "-am", "next")
        self.check()
        git(self.root, "reset", "-q", "--soft", "HEAD~1")
        self.assertFalse(self.check()[1]["cached"])
        (self.root / "loose.txt").write_text("new")
        self.check()
        self.assertTrue(self.check()[1]["cached"])
        git(self.root, "add", "loose.txt")
        self.assertFalse(self.check()[1]["cached"])
        self.assertEqual(self.runs(), 4)

    def test_hidden_or_special_changes_are_not_reused(self):
        cases = []

        def skip_worktree():
            git(self.root, "update-index", "--skip-worktree", "app/a.ts")
            (self.root / "app" / "a.ts").write_text("hidden")

        def mode_only():
            git(self.root, "config", "core.fileMode", "false")
            (self.root / "app" / "a.ts").chmod(0o755)

        def fifo():
            (self.root / "app" / "a.ts").unlink()
            os.mkfifo(self.root / "app" / "a.ts")

        def directory():
            (self.root / "app" / "a.ts").unlink()
            (self.root / "app" / "a.ts").mkdir()

        def deleted():
            (self.root / "app" / "a.ts").unlink()

        def link_target():
            (self.root / "app" / "link").symlink_to("a.ts")
            self.check()
            (self.root / "app" / "link").unlink()
            (self.root / "app" / "link").symlink_to("b.ts")

        for change in (skip_worktree, mode_only, fifo, directory, deleted, link_target):
            cases.append(change.__name__)
            with self.subTest(change=change.__name__):
                tracked = self.root / "app" / "a.ts"
                if tracked.is_dir():
                    tracked.rmdir()
                elif os.path.lexists(tracked) and not tracked.is_file():
                    tracked.unlink()
                git(self.root, "update-index", "--no-skip-worktree", "app/a.ts")
                git(self.root, "reset", "-q", "--hard")
                git(self.root, "clean", "-qfdx")
                git(self.root, "config", "core.fileMode", "true")
                (self.root / "app" / "a.ts").chmod(0o644)
                self.check()
                self.assertTrue(self.check()[1]["cached"])
                change()
                self.assertFalse(self.check()[1]["cached"])

    def test_environment_toolchain_env_files_and_age_are_part_of_the_key(self):
        tool = self.folder / "tool"
        tool.write_text("1.0")
        tools = {"trial": [[sys.executable, "-c", "import sys; print(open(sys.argv[1]).read())", str(tool)]]}
        with patch.dict(API, TOOLCHAINS=tools):
            self.check()
            self.assertTrue(self.check()[1]["cached"])
            for variable in ("AF_DESK_SERVER_BIN", "AFDESK_SERVER_BIN", "PATH"):
                with self.subTest(variable=variable), patch.dict(os.environ, {variable: os.environ.get("PATH", "") + ":/x"}):
                    self.assertFalse(self.check()[1]["cached"])
            tool.write_text("2.0")
            self.assertFalse(self.check()[1]["cached"])
            (self.root / ".gitignore").write_text(".env*\n")
            git(self.root, "add", ".gitignore")
            self.check()
            (self.root / ".env.local").write_text("A=1")
            self.assertFalse(self.check()[1]["cached"])
            self.check()
            self.assertTrue(self.check()[1]["cached"])
            record = self.folder / f"af-desk-{os.getuid()}-passed" / API["fingerprint"]("trial", [])
            record.write_text(f"pass {int(time.time()) - API['TTL'] - 1}")
            self.assertFalse(self.check()[1]["cached"])

    def test_whole_environment_is_keyed_except_volatile_names(self):
        self.check()
        for name in ("PWD", "OLDPWD", "SHLVL", "_", "TERM_SESSION_ID", "SSH_TTY", "TMUX_PANE", "COLUMNS", "LINES",
                     "WINDOWID"):
            with self.subTest(volatile=name), patch.dict(os.environ, {name: "changed"}):
                self.assertTrue(self.check()[1]["cached"])
        for name in ("SOME_UNKNOWN_SETTING", "XDG_STATE_HOME", "TMPDIR", "CI", "CODEX_HOME"):
            with self.subTest(keyed=name), patch.dict(os.environ, {name: "changed"}):
                self.assertFalse(self.check()[1]["cached"])

    def test_binaries_named_by_environment_are_keyed_by_size_and_time(self):
        binary = self.folder / "server-bin"
        binary.write_text("one")
        with patch.dict(os.environ, AF_DESK_SERVER_BIN=str(binary)):
            self.check()
            self.assertTrue(self.check()[1]["cached"])
            binary.write_text("other")
            self.assertFalse(self.check()[1]["cached"])
            self.assertTrue(self.check()[1]["cached"])
            os.utime(binary, ns=(1, 1))
            self.assertFalse(self.check()[1]["cached"])

    def test_relative_binary_is_resolved_from_the_task_folder(self):
        (self.root / "app" / "web").mkdir()
        (self.root / ".gitignore").write_text("tool-bin\n")
        git(self.root, "add", ".gitignore")
        self.tasks["trial"] = ("client", "app/web", self.tasks["trial"][2])
        binary = self.root / "app" / "web" / "tool-bin"
        binary.write_text("one")
        with patch.dict(os.environ, AF_DESK_TOOL_BIN="tool-bin"):
            self.check()
            self.assertTrue(self.check()[1]["cached"])
            binary.write_text("other")
            self.assertFalse(self.check()[1]["cached"])
            self.assertTrue(self.check()[1]["cached"])

    def test_bare_binary_name_is_resolved_on_path(self):
        tools = self.folder / "path-bin"
        tools.mkdir()
        binary = tools / "af-fake-tool"
        binary.write_text("one")
        binary.chmod(0o755)
        path = f"{tools}{os.pathsep}{os.environ.get('PATH', '')}"
        with patch.dict(os.environ, PATH=path, AF_DESK_TOOL_BIN="af-fake-tool"):
            self.check()
            self.assertTrue(self.check()[1]["cached"])
            binary.write_text("other")
            self.assertFalse(self.check()[1]["cached"])
            self.assertTrue(self.check()[1]["cached"])

    def test_state_lock_is_read_once_for_its_hash_and_binary(self):
        state = self.folder / "state"
        state.mkdir()
        lock = state / "tools.lock.json"
        binary = self.folder / "af"
        binary.write_text("af")
        lock.write_text(json.dumps({"af": {"path": str(binary)}}))
        reads = []
        original = Path.read_bytes

        def counted(path):
            if path == lock:
                reads.append(path)
            return original(path)

        with patch.dict(os.environ, AGENT_FLOW_STATE_ROOT=str(state)), \
                patch.object(Path, "read_bytes", autospec=True, side_effect=counted):
            found = API["state_inputs"]()
        self.assertEqual(len(reads), 1)
        self.assertEqual(found[:2], [str(lock), API["content"](lock)])
        self.assertEqual(found[2], [str(binary), API["shape"](binary)])
        with patch.dict(os.environ, AGENT_FLOW_STATE_ROOT=str(self.folder / "missing")):
            self.assertEqual(API["state_inputs"](), [str(self.folder / "missing" / "tools.lock.json"),
                                                     "FileNotFoundError"])

    def test_prune_does_not_recreate_a_record_removed_by_another_prune(self):
        records = self.folder / f"af-desk-{os.getuid()}-passed"
        records.mkdir(mode=0o700)
        stale = records / ("2" * 64)
        stale.write_text("pass 0")
        os.utime(stale, (0, 0))
        original = os.scandir

        def raced(path):
            with original(path) as listing:
                entries = list(listing)
            for entry in entries:
                entry.stat(follow_symlinks=False)
            stale.unlink()
            return iter(entries)

        with patch.object(API["os"], "scandir", side_effect=raced):
            API["prune"](records)
        self.assertFalse(stale.exists())
        self.assertEqual(list(records.iterdir()), [])

    def test_claim_retry_stops_at_the_deadline(self):
        calls = []
        started = time.monotonic()

        def replaced(path, handle):
            calls.append(path)
            if time.monotonic() - started > 5:
                raise AssertionError("claim retried past its deadline")
            return False

        with contextlib.ExitStack() as stack, patch.dict(API, live=replaced), \
                self.assertRaisesRegex(TimeoutError, "same-check"):
            API["claim"](stack, self.folder, "3" * 64, started + 0.2)
        self.assertLess(time.monotonic() - started, 1.0)
        self.assertTrue(calls)

    def test_agent_flow_state_lock_and_its_binary_are_keyed(self):
        state = self.folder / "state"
        xdg = self.folder / "xdg"
        home = self.folder / "home"
        locks = [state / "tools.lock.json", xdg / "agent-flow" / "tools.lock.json",
                 home / ".local" / "state" / "agent-flow" / "tools.lock.json"]
        binary = self.folder / "af"
        binary.write_text("af")
        for lock in locks:
            lock.parent.mkdir(parents=True)
            lock.write_text(json.dumps({"af": {"path": str(binary), "sha256": "a"}}))
        settings = [{"AGENT_FLOW_STATE_ROOT": str(state), "XDG_STATE_HOME": str(xdg), "HOME": str(home)},
                    {"XDG_STATE_HOME": str(xdg), "HOME": str(home)},
                    {"HOME": str(home)}]
        with patch.dict(API, STATE_TASKS=("trial",)):
            for lock, setting in zip(locks, settings):
                with self.subTest(lock=str(lock.relative_to(self.folder))), patch.dict(os.environ, setting):
                    for name in {"AGENT_FLOW_STATE_ROOT", "XDG_STATE_HOME"} - set(setting):
                        os.environ.pop(name, None)
                    self.check()
                    self.assertTrue(self.check()[1]["cached"])
                    lock.write_text(json.dumps({"af": {"path": str(binary), "sha256": "b"}}))
                    self.assertFalse(self.check()[1]["cached"])
                    binary.write_text(binary.read_text() + "x")
                    self.assertFalse(self.check()[1]["cached"])
        self.assertEqual(API["STATE_TASKS"], ("server", "gpui"))

    def test_ignored_env_files_above_the_task_folder_and_extra_files_are_keyed(self):
        (self.root / "app" / "web").mkdir()
        (self.root / ".gitignore").write_text(".env*\nlocal.properties\n")
        git(self.root, "add", ".gitignore")
        self.tasks["trial"] = ("client", "app/web", self.tasks["trial"][2])
        with patch.dict(API, EXTRA_FILES={"trial": ["app/local.properties"]}):
            self.check()
            self.assertTrue(self.check()[1]["cached"])
            (self.root / "app" / ".env.test").write_text("A=1")
            self.assertFalse(self.check()[1]["cached"])
            self.assertTrue(self.check()[1]["cached"])
            (self.root / "app" / "local.properties").write_text("sdk.dir=/a")
            self.assertFalse(self.check()[1]["cached"])
        self.assertEqual(API["EXTRA_FILES"]["android"], ["mobile/android/local.properties"])

    def test_prune_leaves_a_record_that_is_in_use(self):
        records = self.folder / f"af-desk-{os.getuid()}-passed"
        records.mkdir(mode=0o700)
        stale = records / ("1" * 64)
        stale.write_text("pass 0")
        os.utime(stale, (0, 0))
        with lock_handle(stale) as holder:
            fcntl.flock(holder, fcntl.LOCK_EX)
            self.check()
            self.assertTrue(stale.exists())
        self.check()
        self.assertFalse(stale.exists())

    def test_waiter_on_a_replaced_record_retries_on_the_live_file(self):
        key = API["fingerprint"]("trial", [])
        records = self.folder / f"af-desk-{os.getuid()}-passed"
        records.mkdir(mode=0o700)
        with lock_handle(records / key) as holder:
            fcntl.flock(holder, fcntl.LOCK_EX)
            holder.write(f"pass {int(time.time())}".encode())

            def replace_then_release():
                (records / key).unlink()
                (records / key).write_text("")
                holder.close()

            timer = threading.Timer(0.3, replace_then_release)
            timer.start()
            self.addCleanup(timer.cancel)
            code, record = self.check_waiting()
        self.assertEqual((code, record["cached"]), (0, False))
        self.assertEqual((records / key).read_text().split()[0], "pass")
        self.assertEqual(self.runs(), 1)

    def test_forced_failure_clears_the_previous_pass(self):
        self.check()
        self.code.write_text("4")
        self.assertEqual(self.check(force=True)[0], 4)
        self.assertEqual(self.check()[0], 4)
        self.assertEqual(self.runs(), 3)

    def test_build_like_commands_are_not_reused(self):
        with patch.dict(API, READS=READS):
            self.assert_only_tests_are_cacheable()
        with patch.dict(API, TASKS={"android": self.tasks["trial"]}, READS={"android": ("app",)}):
            output = io.StringIO()
            with contextlib.redirect_stderr(output):
                RUN("android", ["assembleDebug"], 0, False, self.folder)
                RUN("android", ["assembleDebug"], 0, False, self.folder)
            self.assertNotIn('"cached": true', output.getvalue())
        self.assertEqual(self.runs(), 2)

    def assert_only_tests_are_cacheable(self):
        self.assertFalse(API["cacheable"]("android", []))
        self.assertFalse(API["cacheable"]("android", ["assembleDebug"]))
        self.assertFalse(API["cacheable"]("android", ["--max-workers", "2", ":app:testDebugUnitTest"]))
        self.assertTrue(API["cacheable"]("android", [":app:testDebugUnitTest", "--tests", "*Foo*"][:1]))
        self.assertFalse(API["cacheable"]("server", ["--no-run"]))
        self.assertTrue(API["cacheable"]("server", ["-p", "af-protocol"]))
        self.assertFalse(API["cacheable"]("build", []))

    def test_old_records_are_removed(self):
        records = self.folder / f"af-desk-{os.getuid()}-passed"
        records.mkdir(mode=0o700)
        stale = records / ("0" * 64)
        stale.write_text("pass 0")
        os.utime(stale, (0, 0))
        self.check()
        self.assertFalse(stale.exists())
        self.assertEqual(len(list(records.iterdir())), 1)

    def test_change_while_waiting_for_the_same_check_is_not_reused(self):
        key = API["fingerprint"]("trial", [])
        records = self.folder / f"af-desk-{os.getuid()}-passed"
        records.mkdir(mode=0o700)
        with lock_handle(records / key) as holder:
            fcntl.flock(holder, fcntl.LOCK_EX)
            holder.write(f"pass {int(time.time())}".encode())

            def edit_then_release():
                (self.root / "app" / "a.ts").write_text("edited while waiting")
                holder.close()

            timer = threading.Timer(0.3, edit_then_release)
            timer.start()
            self.addCleanup(timer.cancel)
            code, record = self.check_waiting()
        self.assertEqual((code, record["cached"]), (0, False))
        self.assertEqual(self.runs(), 1)

    def check_waiting(self):
        output = io.StringIO()
        with contextlib.redirect_stderr(output):
            code = RUN("trial", [], 5, False, self.folder)
        return code, json.loads(output.getvalue())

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

    def test_unsafe_record_folder_runs_without_reuse(self):
        records = self.folder / f"af-desk-{os.getuid()}-passed"
        target = self.folder / "elsewhere"
        target.mkdir()
        records.symlink_to(target)
        self.assertFalse(self.check()[1]["cached"])
        self.assertFalse(self.check()[1]["cached"])
        records.unlink()
        records.mkdir(mode=0o755)
        records.chmod(0o755)
        self.assertEqual(records.lstat().st_mode & 0o777, 0o755)
        self.assertFalse(self.check()[1]["cached"])
        self.assertFalse(self.check()[1]["cached"])
        self.assertEqual(list(target.iterdir()), [])
        self.assertEqual(list(records.iterdir()), [])
        records.chmod(0o700)
        self.assertEqual(records.lstat().st_mode & 0o777, 0o700)
        record = records / API["fingerprint"]("trial", [])
        record.symlink_to(target / "record")
        self.assertFalse(self.check()[1]["cached"])
        self.assertFalse(self.check()[1]["cached"])
        self.assertEqual(list(target.iterdir()), [])
        self.assertEqual(self.runs(), 6)
        record.unlink()
        self.assertFalse(self.check()[1]["cached"])
        self.assertTrue(self.check()[1]["cached"])
        self.assertEqual(self.runs(), 7)


class BuildFolders(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name).resolve()
        self.main = self.base / "main"
        self.main.mkdir()
        (self.main / ".gitignore").write_text("/server-rs/target/\n")
        git(self.main, "init", "-q", "-b", "main")
        git(self.main, "add", "-A")
        git(self.main, "commit", "-q", "-m", "base")
        self.common = self.main / ".git"
        patcher = patch.dict(API, ROOT=self.main, SWEEP_EVERY=0)
        patcher.start()
        self.addCleanup(patcher.stop)

    def worktree(self, name, idle_hours):
        root = self.base / name
        git(self.main, "worktree", "add", "-q", "-b", name, str(root))
        self.fill(root, idle_hours)
        return root

    def fill(self, root, idle_hours):
        deps = root / "server-rs/target/debug/deps"
        deps.mkdir(parents=True)
        (deps / "lib.rlib").write_bytes(b"x" * 2**20)
        (root / "server-rs/target/CACHEDIR.TAG").write_bytes(API["CARGO_TAG"] + b"\n")
        self.age(root, idle_hours)

    def age(self, root, hours):
        when = time.time() - hours * 3600
        target = root / "server-rs/target"
        for path in [*target.rglob("*"), target]:
            os.utime(path, (when, when))

    def sweep(self):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            API["sweep"]()
        return [json.loads(line) for line in output.getvalue().splitlines()]

    def kept(self, *roots):
        return [(root / "server-rs/target").exists() for root in roots]

    def test_only_idle_linked_worktrees_lose_their_build_folder(self):
        self.fill(self.main, 100)
        idle, recent, pinned = self.worktree("idle", 13), self.worktree("recent", 11), self.worktree("pinned", 100)
        git(self.main, "worktree", "lock", str(pinned))
        (idle / "note.md").write_text("uncommitted")
        self.assertGreaterEqual(self.sweep()[0]["freed_bytes"], 2**20)
        self.assertEqual(self.kept(self.main, idle, recent, pinned), [True, False, True, True])
        self.assertEqual((idle / "note.md").read_text(), "uncommitted")
        self.assertFalse((self.common / "worktrees/idle" / API["TRASH"]).exists())

    def test_folder_that_is_not_only_cargo_output_is_kept(self):
        untagged, tracked, untracked = (self.worktree(name, 100) for name in ("untagged", "tracked", "untracked"))
        (untagged / "server-rs/target/CACHEDIR.TAG").write_text("mine")
        (tracked / "server-rs/target/fixture.sql").write_text("select 1")
        git(tracked, "add", "-f", "server-rs/target/fixture.sql")
        (untracked / ".gitignore").write_text("")
        for root in (untagged, tracked, untracked):
            self.age(root, 100)
        self.sweep()
        self.assertEqual(self.kept(untagged, tracked, untracked), [True, True, True])

    def test_links_do_not_lead_to_another_checkout(self):
        self.fill(self.main, 100)
        parent, direct = self.base / "parent", self.base / "direct"
        for root in (parent, direct):
            git(self.main, "worktree", "add", "-q", "-b", root.name, str(root))
        (parent / "server-rs").symlink_to(self.main / "server-rs")
        (direct / "server-rs").mkdir()
        (direct / "server-rs/target").symlink_to(self.main / "server-rs/target")
        self.sweep()
        self.assertEqual(self.kept(self.main), [True])

    def test_other_repository_at_a_registered_path_is_kept(self):
        moved = self.worktree("moved", 100)
        moved.rename(self.base / "elsewhere")
        git(self.base, "clone", "-q", str(self.main), str(moved))
        self.fill(moved, 100)
        self.sweep()
        self.assertEqual(self.kept(moved), [True])

    def test_copy_of_another_worktree_at_a_registered_path_is_kept(self):
        first, second = self.worktree("first", 0), self.worktree("second", 0)
        second.rename(self.base / "elsewhere")
        shutil.copytree(first, second)
        self.age(second, 100)
        self.sweep()
        self.assertEqual(self.kept(first, second), [True, True])

    def test_worktree_locked_or_used_after_the_listing_is_kept(self):
        first, pinned, rebuilt = self.worktree("first", 200), self.worktree("pinned", 100), self.worktree("rebuilt", 100)
        probe = API["running_paths"]

        def change_then_probe():
            git(self.main, "worktree", "lock", str(pinned))
            (rebuilt / "server-rs/target/debug/deps/new.rlib").touch()
            return probe()

        with patch.dict(API, running_paths=change_then_probe):
            self.sweep()
        self.assertEqual(self.kept(first, pinned, rebuilt), [False, True, True])

    def test_folders_held_by_a_check_or_by_cargo_are_kept(self):
        checked, built = self.worktree("checked", 100), self.worktree("built", 100)
        cargo_lock = built / "server-rs/target/debug/.cargo-lock"
        cargo_lock.touch()
        self.age(built, 100)
        script = "import pathlib, sys, time; pathlib.Path(sys.argv[1]).touch(); time.sleep(60)"
        ready = self.base / "ready"
        runner = ("import runpy, sys, pathlib; run = runpy.run_path(sys.argv[1])['run']; "
                  "run.__globals__.update(TASKS={'trial': ('rust', None, [sys.executable, '-c'])}, "
                  "ROOT=pathlib.Path(sys.argv[2]), start_sweep=lambda: None, stamp=lambda handle: None); "
                  "run('trial', [sys.argv[4], sys.argv[5]], 0, False, pathlib.Path(sys.argv[3]))")
        with lock_handle(cargo_lock) as cargo, subprocess.Popen(
            [sys.executable, "-c", runner, str(SCRIPT), str(checked), str(self.base), script, str(ready)],
            stderr=subprocess.DEVNULL,
        ) as process:
            fcntl.flock(cargo, fcntl.LOCK_EX)
            try:
                while not ready.exists() and process.poll() is None:
                    time.sleep(0.05)
                self.sweep()
                self.assertEqual(self.kept(checked, built), [True, True])
            finally:
                process.terminate()
        self.sweep()
        self.assertEqual(self.kept(checked, built), [False, False])

    def test_run_marks_the_build_folder_as_used_when_it_ends(self):
        root = self.worktree("used", 100)
        lock = self.common / "worktrees/used" / API["USE_LOCK"]
        started_long_ago = "import pathlib, sys; pathlib.Path(sys.argv[1]).write_text(sys.argv[2])"
        long_ago = str(int(time.time()) - 13 * 3600)
        tasks = {"trial": ("rust", None, [sys.executable, "-c", started_long_ago, str(lock), long_ago])}
        with patch.dict(API, TASKS=tasks, ROOT=root), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(RUN("trial", [], 0, False, self.base), 0)
        self.sweep()
        self.assertEqual(self.kept(root), [True])
        lock.write_text(long_ago)
        self.sweep()
        self.assertEqual(self.kept(root), [False])

    def test_running_programs_and_cargo_processes_protect_the_folder(self):
        served, nested = self.worktree("served", 100), self.worktree("nested", 100)
        server = served / "server-rs/target/debug/server"
        cargo = self.base / "cargo"
        subprocess.run(["cc", "-x", "c", "-", "-o", str(server)], check=True,
                       input=b"#include <unistd.h>\nint main(void) { return sleep(60); }\n")
        shutil.copy(server, cargo)
        self.age(served, 100)
        with subprocess.Popen([server], cwd="/") as one, subprocess.Popen([cargo], cwd=nested) as two:
            try:
                self.sweep()
                self.assertEqual((one.poll(), two.poll()), (None, None))
                self.assertEqual(self.kept(served, nested), [True, True])
            finally:
                one.terminate()
                two.terminate()
        self.sweep()
        self.assertEqual(self.kept(served, nested), [False, False])

    def test_nothing_is_deleted_when_processes_cannot_be_listed(self):
        idle = self.worktree("idle", 100)
        empty = self.base / "empty"
        empty.mkdir()
        (empty / "lsof").write_text("#!/bin/sh\nexit 1\n")
        (empty / "lsof").chmod(0o755)
        with patch.dict(os.environ, PATH=f"{empty}{os.pathsep}{os.environ['PATH']}"), self.assertRaises(OSError):
            self.sweep()
        self.assertEqual(self.kept(idle), [True])

    def test_build_in_any_profile_or_nested_folder_counts_as_use(self):
        release, nested = self.worktree("release", 100), self.worktree("nested", 100)
        for root, name in ((release, "release/deps"), (nested, "gallery/observe-target/debug/deps")):
            (root / "server-rs/target" / name).mkdir(parents=True)
            self.age(root, 100)
            (root / "server-rs/target" / name / "app").touch()
        self.sweep()
        self.assertEqual(self.kept(release, nested), [True, True])

    def test_budget_evicts_the_oldest_first_and_spares_the_last_hour(self):
        old, middle, fresh = self.worktree("old", 5), self.worktree("middle", 3), self.worktree("fresh", 0)
        with patch.dict(API, TARGET_BUDGET=int(2.5 * 2**20)):
            self.sweep()
        self.assertEqual(self.kept(old, middle, fresh), [False, True, True])
        with patch.dict(API, TARGET_BUDGET=0):
            self.sweep()
        self.assertEqual(self.kept(middle, fresh), [False, True])

    def test_hard_links_are_counted_once(self):
        root = self.worktree("linked", 0)
        target = root / "server-rs/target"
        os.link(target / "debug/deps/lib.rlib", target / "debug/lib.rlib")
        self.assertLess(API["disk_bytes"]([target])[target], 2 * 2**20)

    def test_one_broken_worktree_does_not_stop_the_others(self):
        broken, idle = self.worktree("broken", 200), self.worktree("idle", 100)
        (self.common / "worktrees/broken" / API["USE_LOCK"]).write_text("broken")
        reports = self.sweep()
        self.assertEqual(self.kept(broken, idle), [True, False])
        self.assertIn(str(broken), reports[0]["skipped"])

    def test_sweeps_are_spaced_out(self):
        self.sweep()
        idle = self.worktree("idle", 100)
        with patch.dict(API, SWEEP_EVERY=1800):
            self.sweep()
        self.assertEqual(self.kept(idle), [True])

    def test_only_an_executed_rust_run_starts_a_sweep(self):
        started = []
        tasks = {"rusty": ("rust", None, [sys.executable, "-c", "raise SystemExit(7)"]),
                 "other": ("client", None, [sys.executable, "-c", "pass"])}
        with patch.dict(API, TASKS=tasks, start_sweep=lambda: started.append(1)):
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(RUN("other", [], 0, False, self.base), 0)
                self.assertEqual(started, [])
                self.assertEqual(RUN("rusty", [], 0, False, self.base), 7)
        self.assertEqual(started, [1])

    def test_detached_sweep_runs_the_checkout_script(self):
        idle = self.worktree("idle", 100)
        (self.main / "tools").mkdir()
        shutil.copy(SCRIPT, self.main / "tools/dev-check.py")
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", ResourceWarning)
            START_SWEEP()
        deadline = time.monotonic() + 60
        while self.kept(idle) == [True] and time.monotonic() < deadline:
            time.sleep(0.1)
        self.assertEqual(self.kept(idle), [False])
        log = self.common / "af-dev-check-sweep.log"
        while not log.read_bytes() and time.monotonic() < deadline:
            time.sleep(0.1)
        self.assertEqual(json.loads(log.read_bytes())["event"], "af-dev-check-sweep")

    def test_unwritable_git_folder_does_not_stop_a_check(self):
        root = self.worktree("sandboxed", 0)
        folder = self.common / "worktrees/sandboxed"
        folder.chmod(0o500)
        self.addCleanup(folder.chmod, 0o700)
        tasks = {"trial": ("rust", None, [sys.executable, "-c", "raise SystemExit(3)"])}
        with patch.dict(API, TASKS=tasks, ROOT=root), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(RUN("trial", [], 0, False, self.base), 3)

    def test_rust_runs_use_the_incremental_default_of_the_profile(self):
        child = "import os, sys; sys.exit('CARGO_INCREMENTAL' in os.environ)"
        with patch.dict(os.environ, CARGO_INCREMENTAL="0"):
            with patch.dict(API, TASKS={"trial": ("rust", None, [sys.executable, "-c", child])}):
                with contextlib.redirect_stderr(io.StringIO()):
                    self.assertEqual(RUN("trial", [], 0, False, self.base), 0)


class GpuiObserveGate(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.root = base / "repo"
        self.folder = base / "locks"
        self.bin_dir = base / "bin"
        (self.root / "experiments" / "desk-gpui").mkdir(parents=True)
        (self.root / "tools" / "gallery").mkdir(parents=True)
        self.folder.mkdir()
        self.bin_dir.mkdir()
        self.patch_log = base / "patch.log"
        self.cargo_log = base / "cargo.log"
        self.patch_file = self.root / "tools" / "gallery" / "gpui-observe.patch"
        self.patch_file.write_text("dummy\n")
        self.patch_script = self.root / "tools" / "gallery" / "apply-gpui-observe.sh"
        self.patch_script.write_text(
            "#!/bin/sh\n"
            "set -eu\n"
            'SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)\n'
            'PATCH=${GPUI_OBSERVE_PATCH:-"$SCRIPT_DIR/gpui-observe.patch"}\n'
            'if [ ! -f "$PATCH" ]; then\n'
            '  echo "missing patch" >&2\n'
            "  exit 2\n"
            "fi\n"
            'mkdir -p "$1"\n'
            'printf \'[package]\\nname = "gpui"\\n\' > "$1/Cargo.toml"\n'
            'printf \'%s\\n\' "$1" >> "$FAKE_PATCH_LOG"\n'
            'echo "$1"\n'
        )
        self.patch_script.chmod(0o755)
        cargo_py = base / "fake_cargo.py"
        cargo_py.write_text(
            "import json, os, pathlib, sys\n"
            "args = sys.argv[1:]\n"
            "if args == ['-V']:\n"
            "    print('cargo 1.85.0')\n"
            "    sys.exit(0)\n"
            "paths_exists = {}\n"
            "for i, arg in enumerate(args):\n"
            "    if arg == '--config' and i + 1 < len(args) and args[i + 1].startswith('paths='):\n"
            "        for item in json.loads(args[i + 1][len('paths='):]):\n"
            "            paths_exists[item] = (pathlib.Path(item) / 'Cargo.toml').is_file()\n"
            "pathlib.Path(os.environ['FAKE_CARGO_LOG']).write_text(\n"
            "    json.dumps({'args': args, 'paths_exists': paths_exists})\n"
            ")\n"
        )
        cargo_sh = self.bin_dir / "cargo"
        cargo_sh.write_text('#!/bin/sh\nexec "$FAKE_PYTHON" "$FAKE_CARGO_PY" "$@"\n')
        cargo_sh.chmod(0o755)
        rustc_sh = self.bin_dir / "rustc"
        rustc_sh.write_text("#!/bin/sh\necho 'rustc 1.85.0'\n")
        rustc_sh.chmod(0o755)
        env = {
            "PATH": os.pathsep.join([str(self.bin_dir), "/usr/bin", "/bin"]),
            "FAKE_PYTHON": sys.executable,
            "FAKE_CARGO_PY": str(cargo_py),
            "FAKE_PATCH_LOG": str(self.patch_log),
            "FAKE_CARGO_LOG": str(self.cargo_log),
        }
        self.api_patch = patch.dict(API, ROOT=self.root, pressure=lambda: 1)
        self.env_patch = patch.dict(os.environ, env)
        self.api_patch.start()
        self.env_patch.start()
        os.environ.pop("GPUI_OBSERVE_PATCH", None)
        os.environ.pop("GPUI_OBSERVE_LOCK", None)
        self.addCleanup(self.env_patch.stop)
        self.addCleanup(self.api_patch.stop)

    def run_gpui(self, args, platform="darwin"):
        for log in (self.patch_log, self.cargo_log):
            if log.exists():
                log.unlink()
        with patch.object(API["sys"], "platform", platform), contextlib.redirect_stderr(io.StringIO()):
            return RUN("gpui", args, 0, False, self.folder)

    def test_selected_gpui_invocations_apply_patch_and_pass_locked_paths_and_feature(self):
        cases = [
            ["-p", "desk-gpui", "--test", "settings_pane_layout", "--no-run", "--", "--nocapture"],
            ["-p", "desk-gpui", "--test=settings_pane_layout", "--no-run"],
            ["-p", "desk-gpui", "--tests"],
            ["-p", "desk-gpui"],
            [],
        ]
        for args in cases:
            with self.subTest(args=args):
                self.assertEqual(self.run_gpui(args), 0)
                patched = self.patch_log.read_text().splitlines()
                self.assertEqual(len(patched), 1)
                dest = patched[0]
                self.assertTrue(os.path.isabs(dest))
                recorded = json.loads(self.cargo_log.read_text())
                argv = recorded["args"]
                flags = argv[:argv.index("--")] if "--" in argv else argv
                self.assertEqual(argv[:2], ["test", "--locked"])
                self.assertEqual(flags[flags.index("--features") + 1], "desk-gpui/gallery-observe")
                self.assertEqual(flags[flags.index("--config") + 1], f"paths=[{json.dumps(dest)}]")
                if args:
                    self.assertEqual(argv[-len(args):], args)
                self.assertEqual(recorded["paths_exists"], {dest: True})
                self.assertFalse(Path(dest).exists())

    def test_missing_patch_fails_closed_without_running_cargo(self):
        self.patch_file.unlink()
        with self.assertRaises(ValueError):
            self.run_gpui(["-p", "desk-gpui", "--test", "settings_pane_layout", "--no-run"])
        self.assertFalse(self.cargo_log.exists())
        self.patch_file.write_text("dummy\n")
        self.patch_script.unlink()
        with self.assertRaises(ValueError):
            self.run_gpui(["-p", "desk-gpui", "--test", "settings_pane_layout", "--no-run"])
        self.assertFalse(self.cargo_log.exists())

    def test_non_selected_gpui_invocations_bypass_observer(self):
        for args in [
            ["-p", "desk-gpui", "--test", "mention_bubble_layout", "--no-run"],
            ["-p", "desk-gpui", "--test=mention_bubble_layout", "--no-run"],
            ["--workspace", "--exclude", "desk-gpui"],
            ["-p", "desk-gpui", "--lib"],
            ["--lib"],
            ["-p", "desk-protocol"],
            ["--help"],
        ]:
            with self.subTest(args=args):
                self.assertEqual(self.run_gpui(args), 0)
                self.assertFalse(self.patch_log.exists())
                self.assertEqual(json.loads(self.cargo_log.read_text())["args"], ["test", "--locked", *args])
        args = ["-p", "desk-gpui", "--test", "settings_pane_layout", "--no-run"]
        self.assertEqual(self.run_gpui(args, platform="linux"), 0)
        self.assertFalse(self.patch_log.exists())
        self.assertEqual(json.loads(self.cargo_log.read_text())["args"], ["test", "--locked", *args])


if __name__ == "__main__":
    unittest.main()
