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
                with patch.dict(API, run=lambda *values: values):
                    self.assertEqual(API["main"](), (task, args, 1800, False))

    def test_full_server_suite_cannot_enter_parallel_lane(self):
        for args in [[], ["--workspace", "--lib"], ["--all", "--test", "a"], ["--all-targets", "--lib"], ["--", "--test"]]:
            with patch.object(sys, "argv", ["dev-check", "--parallel", "server", *args]):
                with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
                    API["main"]()
                self.assertEqual(error.exception.code, 2)

    def test_parallel_named_test_argument(self):
        args = ["--test=room_summary_e2e", "--", "--nocapture"]
        with patch.object(sys, "argv", ["dev-check", "--parallel", "server", *args]):
            with patch.dict(API, run=lambda *values: values):
                self.assertEqual(API["main"](), ("server", args, 1800, True))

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

    def test_admission_and_shared_waits_block_without_polling(self):
        gate = self.folder / f"af-desk-{os.getuid()}-admission.lock"
        with lock_handle(gate) as gate_holder, lock_handle(self.legacy) as legacy_holder:
            fcntl.flock(gate_holder, fcntl.LOCK_EX)
            fcntl.flock(legacy_holder, fcntl.LOCK_EX)
            timers = [threading.Timer(0.4, gate_holder.close), threading.Timer(0.05, legacy_holder.close)]
            for timer in timers:
                timer.start()
                self.addCleanup(timer.cancel)
            started = time.monotonic()
            with patch.dict(API, pressure=lambda: 1), contextlib.ExitStack() as stack:
                with patch.object(API["time"], "sleep", side_effect=AssertionError("polled")):
                    level, shared = API["admit"](stack, self.folder, "client", True, started + 5)
            self.assertGreaterEqual(time.monotonic() - started, 0.35)
            self.assertEqual((level, shared), (1, True))

    def test_blocking_wait_ends_at_its_deadline(self):
        script = (
            "import fcntl, runpy, sys, time\n"
            f"api = runpy.run_path({str(SCRIPT)!r})['run'].__globals__\n"
            "handle = open(sys.argv[1], 'a+b', buffering=0)\n"
            "started = time.monotonic()\n"
            "try:\n"
            "    api['acquire_blocking'](handle, fcntl.LOCK_EX, 'af-heavy', started + 0.2)\n"
            "except TimeoutError as exc:\n"
            "    late = time.monotonic() - started > 1\n"
            "    sys.exit(0 if str(exc) == 'af-heavy' and not late else 3)\n"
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


if __name__ == "__main__":
    unittest.main()
