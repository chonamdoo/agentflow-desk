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
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).with_name("dev-check.py")
RUN = runpy.run_path(str(SCRIPT))["run"]
API = RUN.__globals__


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
                    with contextlib.ExitStack() as third, self.assertRaises(TimeoutError):
                        self.enter(third, "rust")
                with contextlib.ExitStack() as serial, self.assertRaises(TimeoutError):
                    self.enter(serial, "client", False)
            with contextlib.ExitStack() as serial:
                self.assertEqual(self.enter(serial, "client", False), (1, False))

    def test_memory_pressure_defers_and_missing_probe_serializes(self):
        with patch.dict(API, pressure=lambda: 2):
            with contextlib.ExitStack() as stack, self.assertRaisesRegex(TimeoutError, "memory"):
                self.enter(stack, "rust")
        with patch.dict(API, pressure=lambda: None), contextlib.ExitStack() as stack:
            self.assertEqual(self.enter(stack, "rust"), (None, False))
            with contextlib.ExitStack() as other, self.assertRaises(TimeoutError):
                self.enter(other, "client")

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
            self.assertEqual(RUN("trial", [], 0, True, self.folder), 75)
        self.assertEqual(json.loads(output.getvalue())["waiting_for"], "memory")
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
