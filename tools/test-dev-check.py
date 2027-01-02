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
import tomllib
import unittest
import warnings
from unittest.mock import patch

SCRIPT = Path(__file__).with_name("dev-check.py")
RUN = runpy.run_path(str(SCRIPT))["run"]
API = RUN.__globals__
START_SWEEP = API["start_sweep"]
API["start_sweep"] = lambda: None
RECORD_METRIC = API["record_metric"]
API["record_metric"] = lambda entry, target_dir=None: False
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

    def test_adaptive_cargo_build_jobs_caps_parallel_and_preserves_override(self):
        for parallel, cpus, slots, expected in [
            (False, 18, 4, "6"),
            (True, 18, 4, "4"),
            (True, 32, 4, "6"),
            (True, 32, 8, "4"),
            (True, 12, 3, "4"),
            (True, 4, 2, "2"),
            (True, 2, 2, "2"),
            (True, 1, 2, "2"),
        ]:
            with self.subTest(parallel=parallel, cpus=cpus, slots=slots):
                self.assertEqual(API["cargo_build_jobs"](parallel, cpus=cpus, slots=slots), expected)
        child = "import os, sys; sys.exit(0 if os.environ.get('CARGO_BUILD_JOBS') == sys.argv[1] else 9)"
        tasks = {"trial": ("rust", None, [sys.executable, "-c", child])}
        with patch.dict(API, TASKS=tasks, pressure=lambda: 1), patch.dict(API["LANE_SLOTS"], rust=4), \
                patch.object(API["os"], "cpu_count", return_value=18), contextlib.redirect_stderr(io.StringIO()):
            with patch.dict(os.environ):
                os.environ.pop("CARGO_BUILD_JOBS", None)
                self.assertEqual(RUN("trial", ["12"], 0, True, self.folder), 0)
                self.assertEqual(RUN("trial", ["6"], 0, False, self.folder), 0)
                for others, expected in ((1, "9"), (2, "6"), (3, "4")):
                    with self.subTest(others=others), contextlib.ExitStack() as held:
                        for _ in range(others):
                            API["claim_job_slot"](held, self.folder)
                        self.assertEqual(RUN("trial", [expected], 0, True, self.folder), 0)
            with patch.dict(os.environ, CARGO_BUILD_JOBS="3"):
                self.assertEqual(RUN("trial", ["3"], 0, True, self.folder), 0)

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
        with patch.dict(API, pressure=lambda: 1), patch.dict(API["LANE_SLOTS"], rust=2, client=1):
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

    def test_client_lane_allows_two_with_rust_and_serializes_same_worktree_platform(self):
        self.assertEqual(API["LANE_SLOTS"]["client"], 2)
        self.assertEqual(API["client_platform"]("web"), API["client_platform"]("web-shared"))
        with patch.dict(API, pressure=lambda: 1), patch.dict(API["LANE_SLOTS"], rust=2):
            with contextlib.ExitStack() as held:
                self.assertEqual(API["admit"](held, self.folder, "rust", True, 0), (1, True))
                self.assertEqual(API["admit"](held, self.folder, "client", True, 0, scope=("/wt1", "web")), (1, True))
                with contextlib.ExitStack() as dup, self.assertRaisesRegex(TimeoutError, "^client-web$"):
                    API["admit"](dup, self.folder, "client", True, 0, scope=("/wt1", "web"))
                self.assertEqual(API["admit"](held, self.folder, "client", True, 0, scope=("/wt1", "android")), (1, True))
                with contextlib.ExitStack() as third, self.assertRaisesRegex(TimeoutError, "^client$"):
                    API["admit"](third, self.folder, "client", True, 0, scope=("/wt2", "ios"))
                with contextlib.ExitStack() as serial, self.assertRaisesRegex(TimeoutError, "^af-heavy$"):
                    API["admit"](serial, self.folder, "rust", False, 0)
        with patch.dict(API, pressure=lambda: 1), contextlib.ExitStack() as held:
            self.assertEqual(API["admit"](held, self.folder, "client", True, 0, scope=("/wt1", "web")), (1, True))
            with contextlib.ExitStack() as other:
                self.assertEqual(API["admit"](other, self.folder, "client", True, 0, scope=("/wt2", "web")), (1, True))
            with patch.dict(API, pressure=lambda: 2), contextlib.ExitStack() as other:
                with self.assertRaisesRegex(TimeoutError, "af-heavy"):
                    API["admit"](other, self.folder, "client", True, 0, scope=("/wt3", "ios"))

    def test_ios_runs_of_two_worktrees_take_turns_because_they_share_user_defaults(self):
        def scope(root, task):
            with patch.dict(API, ROOT=Path(root)):
                return API["client_scope"](task)

        with patch.dict(API, pressure=lambda: 1), contextlib.ExitStack() as held:
            API["admit"](held, self.folder, "client", True, 0, scope=scope("/wt1", "ios"))
            with contextlib.ExitStack() as other, self.assertRaisesRegex(TimeoutError, "^client-ios$"):
                API["admit"](other, self.folder, "client", True, 0, scope=scope("/wt2", "ios"))
            self.assertEqual(
                API["admit"](held, self.folder, "client", True, 0, scope=scope("/wt2", "android")), (1, True))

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
        for task, args in [
            ("server", []),
            ("server", ["--workspace", "--lib"]),
            ("server", ["--all", "--test", "a"]),
            ("server", ["--all-targets", "--lib"]),
            ("server", ["--lib", "--tests"]),
            ("server", ["--lib", "--bins"]),
            ("server", ["--lib", "--examples"]),
            ("server", ["--lib", "--benches"]),
            ("server", ["--test", "*"]),
            ("server", ["--test=foo?"]),
            ("server", ["--test", "a[0]"]),
            ("server", ["--", "--test"]),
            ("server-check", []),
            ("server-check", ["--workspace"]),
            ("server-check", ["-p", "*"]),
            ("server-check", ["--package=af-*"]),
            ("build", []),
            ("build", ["-p", "af-desk-server"]),
            ("build", ["--bin", "af-desk-server"]),
            ("build", ["--lib"]),
            ("build", ["-p", "af-*", "--lib"]),
            ("build", ["-p", "af-desk-server", "--bin", "af-*"]),
            ("build", ["-p", "af-desk-server", "--bin"]),
            *[("build", ["-p", "af-desk-server", "--bin", "af-desk-server", *extra]) for extra in (
                ["--workspace"], ["--all"], ["--all-targets"], ["--bins"], ["--examples"], ["--release"], ["-r"],
                ["-vr"], ["--profile", "release"], ["--profile=dist"], ["--config", "build.jobs=18"], ["-j", "18"],
            )],
            ("check", ["-p", "af-desk-server"]),
            ("check", ["-p", "af-*", "--lib"]),
            ("check", ["-p", "af-desk-server", "--bin", "af-desk-server", "--release"]),
            ("android", ["connectedDebugAndroidTest"]),
            ("android", [":app:cAT"]),
            ("android", ["deviceCheck"]),
            ("android", ["allDevicesCheck"]),
            ("android", ["installDebug"]),
            ("android", ["uninstallDebug"]),
        ]:
            with self.subTest(task=task, args=args), \
                    patch.object(sys, "argv", ["dev-check", "--parallel", task, *args]):
                with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
                    API["main"]()
                self.assertEqual(error.exception.code, 2)

    def test_refused_parallel_build_names_the_reason(self):
        for args, reason in [
            ([], "no -p/--package and no --bin <name> or --lib"),
            (["--lib"], "no -p/--package;"),
            (["-p", "af-redact"], "no --bin <name> or --lib;"),
            (["-p", "af-redact", "--bin"], "--bin has no value;"),
            (["-p", "af-*", "--lib"], "-p af-* is a glob;"),
            (["-p", "af-redact", "--lib", "--profile=dist"], "--profile dist is not dev;"),
            (["-p", "af-redact", "--lib", "--release"], "--release is not allowed;"),
        ]:
            output = io.StringIO()
            with self.subTest(args=args), patch.object(sys, "argv", ["dev-check", "--parallel", "build", *args]), \
                    contextlib.redirect_stderr(output), self.assertRaises(SystemExit):
                API["main"]()
            self.assertIn(f"build cannot run with --parallel: {reason}", output.getvalue())

    def test_parallel_rust_runs_serialize_same_target_dir_and_parallelize_distinct_target_dirs(self):
        shared = self.folder / "target-shared"
        other = self.folder / "target-other"
        with patch.dict(API, pressure=lambda: 1), patch.dict(API["LANE_SLOTS"], rust=4):
            shared_scope = API["rust_target_scope"]("server", {"CARGO_TARGET_DIR": str(shared)})
            other_scope = API["rust_target_scope"]("server", {"CARGO_TARGET_DIR": str(other)})
            with contextlib.ExitStack() as held:
                self.assertEqual(API["admit"](held, self.folder, "rust", True, 0, scope=shared_scope), (1, True))
                with contextlib.ExitStack() as dup, self.assertRaisesRegex(TimeoutError, "^rust-target$"):
                    API["admit"](dup, self.folder, "rust", True, 0, scope=shared_scope)
                self.assertEqual(API["admit"](held, self.folder, "rust", True, 0, scope=other_scope), (1, True))

    def test_build_uses_the_target_lock_of_the_workspace_it_builds(self):
        scope = API["rust_target_scope"]
        root = API["ROOT"]
        for task, manifest in [
            ("server", "server-rs/Cargo.toml"),
            ("server", "server-rs/crates/af-desk-server/Cargo.toml"),
            ("gpui", "experiments/desk-gpui/Cargo.toml"),
            ("core", "core/crates/af-cli/Cargo.toml"),
        ]:
            with self.subTest(manifest=manifest), contextlib.chdir(root):
                self.assertEqual(scope("build", {}, ["--manifest-path", manifest]), scope(task, {}))
                self.assertEqual(scope("build", {}, [f"--manifest-path={manifest}"]), scope(task, {}))
                self.assertEqual(scope("check", {}, [f"--manifest-path={manifest}"]), scope(task, {}))
            with self.subTest(cwd=manifest), contextlib.chdir((root / manifest).parent):
                self.assertEqual(scope("build", {}), scope(task, {}))
                self.assertEqual(scope("check", {}), scope(task, {}))
        for crate in ("server-rs/crates/af-test-support-guard", "experiments/desk-gpui/crates/desk-test-support-guard"):
            with self.subTest(excluded=crate):
                self.assertEqual(scope("build", {}, ["--manifest-path", str(root / crate / "Cargo.toml")]),
                                 (os.path.realpath(root / crate / "target"), "rust-target"))
        with contextlib.chdir(self.folder):
            expected = (os.path.realpath("out"), "rust-target")
            self.assertEqual(scope("build", {"CARGO_TARGET_DIR": "out"}), expected)
            self.assertEqual(scope("build", {}, ["--target-dir", "out"]), expected)

    def test_parallel_named_target_arguments(self):
        for task, args in [
            ("server", ["--test=room_summary_e2e", "--", "--nocapture"]),
            ("build", ["-p", "af-desk-server", "--bin", "af-desk-server"]),
            ("check", ["--manifest-path", "server-rs/Cargo.toml", "-p", "af-desk-server", "--bin", "af-desk-server"]),
            ("build", ["--package=af-protocol", "--lib", "--profile", "dev"]),
            ("build", ["--manifest-path", "server-rs/Cargo.toml", "--offline", "--locked",
                       "-p", "af-desk-server", "--bin=af-desk-server", "--features", "af-desk-server/test-support"]),
        ]:
            with self.subTest(task=task, args=args), \
                    patch.object(sys, "argv", ["dev-check", "--parallel", task, *args]), \
                    patch.dict(API, run=lambda *values, force: (*values, force)):
                self.assertEqual(API["main"](), (task, args, 1800, True, False))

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
        state_dir = self.folder / "state"
        tasks = {"server": ("rust", None, [sys.executable, "-c"])}
        with patch.dict(API, TASKS=tasks, record_metric=RECORD_METRIC, READS={},
                        server_test_features=lambda task, args: [], unoptimized_lint_args=lambda task, args: []), \
                patch.dict(os.environ, AGENT_FLOW_STATE_ROOT=str(state_dir)), \
                contextlib.redirect_stderr(output):
            with patch.dict(API, pressure=lambda: 1):
                code = RUN("server", ["import sys; sys.exit(23)", "private-argument"], 0, True, self.folder)
            self.assertEqual(code, 23)
            record = json.loads(output.getvalue())
            self.assertNotIn("private-argument", output.getvalue())
            self.assertEqual(record["exit"], 23)
            self.assertGreaterEqual(record["max_rss_bytes"], 0)
            metric_files = list((state_dir / "dev-check-metrics").rglob("*.jsonl"))
            self.assertEqual(len(metric_files), 1)
            lines = metric_files[0].read_text(encoding="utf-8").splitlines()
            self.assertEqual(len(lines), 1)
            self.assertNotIn("private-argument", lines[0])
            saved = json.loads(lines[0])
            self.assertEqual((saved["task"], saved["exit"], saved["scope"]), ("server", 23, "targeted"))
            with patch.dict(os.environ, AF_DESK_CHECK_ACTIVE="client"), self.assertRaises(ValueError):
                RUN("server", [], 0, True, self.folder)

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
                 "run.__globals__.update(TASKS={'trial':('rust',None,[sys.executable,'-c'])},pressure=lambda:1,start_sweep=lambda:None); "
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
        with patch.object(sys, "argv", ["dev-check", "--wait", "9", "changed", "base-ref"]):
            with patch.dict(API, run=fake, changed_files=lambda base: files), contextlib.redirect_stderr(output):
                self.assertEqual(API["main"](), 3)
        android = API["CHANGED_ARGS"]["android"]
        self.assertEqual(calls, [("web", [], 9, True, False), ("web-shared", [], 9, True, False),
                                 ("android", android, 9, True, False)])
        plan = json.loads(output.getvalue().splitlines()[0])
        self.assertEqual(plan["tasks"], ["web", "web-shared", "android"])
        self.assertEqual(plan["scope"], "targeted")
        self.assertTrue(plan["skipped_full_server"])
        self.assertEqual(plan["merge_command"], "python3 tools/dev-check.py changed-full")
        self.assertEqual(plan["files"], 2)
        self.assertNotIn("base-ref", output.getvalue())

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
        self.assertEqual(waits, [10, 6, 2, 0, 0])

    def test_changed_selects_targeted_server_and_real_client_reads(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "server-rs").mkdir()
            (root / "server-rs/Cargo.toml").write_text(
                '[workspace]\nmembers = ["crates/af-desk-db", "crates/af-desk-server"]\n'
            )
            db = root / "server-rs/crates/af-desk-db"
            (db / "src").mkdir(parents=True)
            (db / "tests/suite").mkdir(parents=True)
            (db / "Cargo.toml").write_text(
                '[package]\nname = "af-desk-db"\nautotests = false\n'
                '[[test]]\nname = "all"\npath = "tests/suite/all.rs"\n'
                '[[test]]\nname = "explicit_only"\npath = "tests/explicit_only.rs"\n'
            )
            (db / "src/lib.rs").write_text("pub mod bot_templates;\npub mod work_items;\n")
            (db / "src/bot_templates.rs").write_text("pub fn load() {}\n")
            (db / "src/work_items.rs").write_text("#[cfg(test)]\nmod tests {\n    #[test]\n    fn ok() {}\n}\n")
            (db / "tests/suite/all.rs").write_text('#[path = "../bot_templates_db.rs"]\nmod bot_templates_db;\n')
            (db / "tests/bot_templates_db.rs").write_text("#[test]\nfn ok() {}\n")
            (db / "tests/explicit_only.rs").write_text("#[test]\nfn ok() {}\n")
            (db / "tests/unlisted_orphan.rs").write_text("#[test]\nfn ok() {}\n")
            srv = root / "server-rs/crates/af-desk-server"
            (srv / "src/routes_batch3").mkdir(parents=True)
            (srv / "tests/suite").mkdir(parents=True)
            (srv / "Cargo.toml").write_text(
                '[package]\nname = "af-desk-server"\n'
                '[dependencies]\naf-desk-db = { path = "../af-desk-db" }\n'
                '[[test]]\nname = "skills_sync_e2e"\nrequired-features = ["skills-sync"]\n'
                '[[test]]\nname = "all"\npath = "tests/suite/all.rs"\ntest = false\n'
            )
            (srv / "src/lib.rs").write_text("pub mod routes_batch3;\n")
            (srv / "src/routes_batch3/room_summary.rs").write_text("#[cfg(test)]\nmod tests {\n    #[test]\n    fn ok() {}\n}\n")
            (srv / "src/routes_batch3/helper.rs").write_text("pub fn h() {}\n")
            (srv / "src/routes_batch3/bot_templates_catalog.json").write_text("{}")
            (srv / "tests/suite/all.rs").write_text(
                '#[path = "../room_summary_e2e.rs"]\nmod room_summary_e2e;\n'
                '#[path = "../bot_templates_g15_e2e.rs"]\nmod bot_templates_g15_e2e;\n'
            )
            (srv / "tests/room_summary_e2e.rs").write_text("#[test]\nfn ok() {}\n")
            (srv / "tests/bot_templates_g15_e2e.rs").write_text("#[test]\nfn ok() {}\n")
            (srv / "tests/skills_sync_e2e.rs").write_text("#[test]\nfn ok() {}\n")
            with patch.dict(API, ROOT=root):
                web_steps, web_srv = API["select_changed"](["app/apps/web/src/main.tsx"])
                self.assertEqual(web_steps, [("web", []), ("web-shared", [])])
                self.assertFalse(web_srv["check_only"])

                route_steps, route_srv = API["select_changed"](
                    ["server-rs/crates/af-desk-server/src/routes_batch3/room_summary.rs"]
                )
                self.assertEqual(route_steps, [
                    ("server-check", ["-p", "af-desk-server"]),
                    ("server", ["-p", "af-desk-server", "--lib", "--", "routes_batch3::room_summary::"]),
                    ("server", ["-p", "af-desk-server", "--test", "all", "--", "room_summary_e2e::"]),
                ])
                self.assertFalse(route_srv["check_only"])

                db_steps, _ = API["select_changed"](["server-rs/crates/af-desk-db/src/bot_templates.rs"])
                self.assertEqual(db_steps, [
                    ("server-check", ["-p", "af-desk-db", "-p", "af-desk-server"]),
                    ("server", ["-p", "af-desk-db", "--test", "all", "--", "bot_templates_db::"]),
                    ("server", ["-p", "af-desk-server", "--test", "all", "--", "bot_templates_g15_e2e::"]),
                ])

                explicit_steps, explicit_srv = API["select_changed"](
                    ["server-rs/crates/af-desk-db/tests/explicit_only.rs"]
                )
                self.assertEqual(explicit_steps, [
                    ("server-check", ["-p", "af-desk-db", "-p", "af-desk-server"]),
                    ("server", ["-p", "af-desk-db", "--test", "explicit_only"]),
                ])
                self.assertEqual(explicit_srv["unmatched"], [])

                orphan_steps, orphan_srv = API["select_changed"](
                    ["server-rs/crates/af-desk-db/tests/unlisted_orphan.rs"]
                )
                self.assertEqual(orphan_steps, [
                    ("server-check", ["-p", "af-desk-db", "-p", "af-desk-server"]),
                ])
                self.assertEqual(
                    orphan_srv["unmatched"],
                    ["server-rs/crates/af-desk-db/tests/unlisted_orphan.rs"],
                )

                feat_steps, _ = API["select_changed"](["server-rs/crates/af-desk-server/tests/skills_sync_e2e.rs"])
                self.assertEqual(feat_steps, [
                    ("server-check", ["-p", "af-desk-server"]),
                    ("server", ["-p", "af-desk-server", "--test", "skills_sync_e2e", "--features", "skills-sync"]),
                ])

                cat_steps, cat_srv = API["select_changed"](
                    ["server-rs/crates/af-desk-server/src/routes_batch3/bot_templates_catalog.json"]
                )
                self.assertEqual(cat_steps, [
                    ("ios", []),
                    ("server-check", ["-p", "af-desk-server"]),
                ])
                self.assertTrue(cat_srv["check_only"])
                self.assertEqual(cat_srv["unmatched"],
                                 ["server-rs/crates/af-desk-server/src/routes_batch3/bot_templates_catalog.json"])

                lock_steps, lock_srv = API["select_changed"](["server-rs/Cargo.lock"])
                self.assertEqual(lock_steps, [("server-check", ["--workspace"])])
                self.assertTrue(lock_srv["check_only"])
                self.assertEqual(lock_srv["full_reasons"], ["server-rs/Cargo.lock"])

                mig_steps, mig_srv = API["select_changed"](["server-rs/crates/af-desk-db/migrations/0001_init.sql"])
                self.assertEqual(mig_steps, [("server-check", ["-p", "af-desk-db", "-p", "af-desk-server"])])
                self.assertTrue(mig_srv["check_only"])
                self.assertEqual(mig_srv["full_reasons"], ["server-rs/crates/af-desk-db/migrations/0001_init.sql"])

                calls = []
                output = io.StringIO()
                with patch.object(sys, "argv", ["dev-check", "changed-full"]), \
                        patch.dict(API, run=lambda task, args, *rest, **kw: calls.append((task, args)) or 0,
                                   changed_files=lambda base: ["app/apps/web/src/main.tsx"]), \
                        contextlib.redirect_stderr(output):
                    self.assertEqual(API["main"](), 0)
                    API["changed_files"] = lambda base: ["core/tools/lint-no-comments.py"]
                    self.assertEqual(API["main"](), 0)
                self.assertEqual(calls, [("web", []), ("web-shared", []), ("server", []), ("server", []), ("core", [])])
                full_plan, core_plan = map(json.loads, output.getvalue().splitlines())
                self.assertEqual(full_plan["scope"], "full")
                self.assertFalse(full_plan["skipped_full_server"])
                self.assertIsNone(full_plan["core_pytest_command"])
                self.assertIn("pytest", core_plan["core_pytest_command"])

    def test_changed_matches_sub_binary_modules_and_sibling_src_tests(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "server-rs").mkdir()
            (root / "server-rs/Cargo.toml").write_text(
                '[workspace]\nmembers = ["crates/af-desk-db-bots", "crates/af-desk-db"]\n'
            )
            bots = root / "server-rs/crates/af-desk-db-bots"
            (bots / "src").mkdir(parents=True)
            (bots / "Cargo.toml").write_text('[package]\nname = "af-desk-db-bots"\n')
            (bots / "src/lib.rs").write_text(
                "pub mod bot_policy;\n#[cfg(test)]\nmod bot_policy_tests;\n"
            )
            (bots / "src/bot_policy.rs").write_text("pub fn decide() {}\n")
            (bots / "src/bot_policy_tests.rs").write_text("#[test]\nfn ok() {}\n")

            db = root / "server-rs/crates/af-desk-db"
            (db / "src").mkdir(parents=True)
            (db / "tests/suite").mkdir(parents=True)
            (db / "tests/db_bots").mkdir(parents=True)
            (db / "Cargo.toml").write_text(
                '[package]\nname = "af-desk-db"\nautotests = false\n'
                '[dependencies]\naf-desk-db-bots = { path = "../af-desk-db-bots" }\n'
                '[[test]]\nname = "all"\npath = "tests/suite/all.rs"\n'
                '[[test]]\nname = "db_bots"\npath = "tests/db_bots/main.rs"\n'
            )
            (db / "src/lib.rs").write_text("pub mod bot_templates;\npub mod write_bots;\n")
            (db / "src/bot_templates.rs").write_text("pub fn load() {}\n")
            (db / "src/write_bots.rs").write_text("pub fn save() {}\n")
            (db / "tests/suite/all.rs").write_text("")
            (db / "tests/db_bots/main.rs").write_text(
                "mod bot_templates_db;\nmod write_bots_tests;\n"
            )
            (db / "tests/db_bots/bot_templates_db.rs").write_text("#[test]\nfn ok() {}\n")
            (db / "tests/db_bots/write_bots_tests.rs").write_text("#[test]\nfn ok() {}\n")

            with patch.dict(API, ROOT=root):
                policy_steps, policy_srv = API["select_changed"](
                    ["server-rs/crates/af-desk-db-bots/src/bot_policy.rs"]
                )
                self.assertEqual(policy_steps, [
                    ("server-check", ["-p", "af-desk-db", "-p", "af-desk-db-bots"]),
                    ("server", ["-p", "af-desk-db-bots", "--lib", "--", "bot_policy_tests::"]),
                ])
                self.assertEqual(policy_srv["unmatched"], [])

                tpl_steps, tpl_srv = API["select_changed"](
                    ["server-rs/crates/af-desk-db/src/bot_templates.rs"]
                )
                self.assertEqual(tpl_steps, [
                    ("server-check", ["-p", "af-desk-db"]),
                    ("server", ["-p", "af-desk-db", "--test", "db_bots", "--", "bot_templates_db::"]),
                ])
                self.assertEqual(tpl_srv["unmatched"], [])

                wb_steps, wb_srv = API["select_changed"](
                    ["server-rs/crates/af-desk-db/src/write_bots.rs"]
                )
                self.assertEqual(wb_steps, [
                    ("server-check", ["-p", "af-desk-db"]),
                    ("server", ["-p", "af-desk-db", "--test", "db_bots", "--", "write_bots_tests::"]),
                ])
                self.assertEqual(wb_srv["unmatched"], [])

                mod_steps, mod_srv = API["select_changed"](
                    ["server-rs/crates/af-desk-db/tests/db_bots/bot_templates_db.rs"]
                )
                self.assertEqual(mod_steps, [
                    ("server-check", ["-p", "af-desk-db"]),
                    ("server", ["-p", "af-desk-db", "--test", "db_bots"]),
                ])
                self.assertEqual(mod_srv["unmatched"], [])

                main_steps, main_srv = API["select_changed"](
                    ["server-rs/crates/af-desk-db/tests/db_bots/main.rs"]
                )
                self.assertEqual(main_steps, [
                    ("server-check", ["-p", "af-desk-db"]),
                    ("server", ["-p", "af-desk-db", "--test", "db_bots"]),
                ])
                self.assertEqual(main_srv["unmatched"], [])

    def test_changed_client_only_enables_parallel_and_mixed_keeps_serial(self):
        for files, server_steps, expected in [
            (["app/apps/web/src/main.tsx"], [], [("web", True), ("web-shared", True)]),
            (["mobile/android/x.kt"], [], [("android", True)]),
            (["mobile/ios/Foo.swift"], [], [("ios", True)]),
            (["app/apps/web/src/main.tsx", "server-rs/crates/af-protocol/src/lib.rs"],
             [("server-check", ["-p", "af-protocol"])],
             [("web", True), ("web-shared", True), ("server-check", True)]),
            (["app/apps/web/src/main.tsx", "server-rs/Cargo.toml"],
             [("server-check", ["--workspace"])],
             [("web", True), ("web-shared", True), ("server-check", False)]),
            (["app/apps/web/src/main.tsx", "server-rs/crates/af-protocol/src/lib.rs"],
             [("server", ["-p", "af-protocol", "--lib", "--", "a::"]),
              ("server", ["-p", "af-desk-server", "--test", "all", "--", "b::"]),
              ("server", [])],
             [("web", True), ("web-shared", True), ("server", True), ("server", False), ("server", False)]),
            (["experiments/desk-gpui/src/main.rs"], [], [("gpui", False)]),
        ]:
            calls = []

            def fake(task, args, wait, parallel, force, spent, require_passed=False):
                calls.append((task, parallel))
                return 0

            with self.subTest(files=files, server_steps=server_steps), \
                    patch.object(sys, "argv", ["dev-check", "changed"]), \
                    patch.dict(API, run=fake, changed_files=lambda base, f=files: f), \
                    patch.dict(API, select_server_steps=lambda f, s=server_steps: {
                        "steps": s, "check_only": False, "unmatched": [], "full_reasons": []
                    }), contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(API["main"](), 0)
            self.assertEqual(calls, expected)
        self.assertFalse(API["parallel_eligible"]("android", ["connectedDebugAndroidTest"]))
        self.assertTrue(API["parallel_eligible"]("android", ["testDebugUnitTest", "--tests", "*InstallTest"]))
        self.assertTrue(API["parallel_eligible"]("android", API["CHANGED_ARGS"]["android"]))
        self.assertFalse(API["parallel_eligible"]("build", []))

    def test_changed_marks_unclassified_files_and_rejects_empty_non_doc_runs(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "tools").mkdir()
            (root / "tools/dev-check.py").write_text("")
            (root / "tools/test-dev-check.py").write_text("")
            with patch.dict(API, ROOT=root):
                out = io.StringIO()
                with patch.object(sys, "argv", ["dev-check", "changed"]), \
                        patch.dict(API, changed_files=lambda base: ["tools/dev-check.py"]), \
                        contextlib.redirect_stderr(out):
                    self.assertEqual(API["main"](), 1)
                plan = json.loads(out.getvalue().splitlines()[0])
                self.assertEqual(plan["tasks"], [])
                self.assertTrue(plan["full_test_needed"])
                self.assertEqual(plan["full_test_reasons"], ["tools/dev-check.py"])
                self.assertEqual(plan["tool_tests"], ["tools/test-dev-check.py"])
                self.assertIn("확인한 것이 없음", out.getvalue())

                for path in (".agent-flow/arch-rules.toml", "new-top-dir/foo.rs"):
                    err = io.StringIO()
                    with patch.object(sys, "argv", ["dev-check", "changed"]), \
                            patch.dict(API, changed_files=lambda base, p=path: [p]), \
                            contextlib.redirect_stderr(err):
                        self.assertEqual(API["main"](), 1)
                    self.assertEqual(json.loads(err.getvalue().splitlines()[0])["full_test_reasons"], [path])

                doc_err = io.StringIO()
                with patch.object(sys, "argv", ["dev-check", "changed"]), \
                        patch.dict(API, changed_files=lambda base: ["README.md"]), \
                        contextlib.redirect_stderr(doc_err):
                    self.assertEqual(API["main"](), 0)
                self.assertEqual(json.loads(doc_err.getvalue().splitlines()[0])["tasks"], [])

                shared_steps, shared_info = API["select_changed"](["design/tokens/colors.json"])
                self.assertNotIn("server", [task for task, _ in shared_steps])
                self.assertEqual(shared_info["full_reasons"], ["design/tokens/colors.json"])

    def test_changed_resolves_path_mounted_modules_and_skips_non_test_files(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "server-rs").mkdir()
            (root / "server-rs/Cargo.toml").write_text('[workspace]\nmembers = ["crates/af-desk-server"]\n')
            srv = root / "server-rs/crates/af-desk-server"
            (srv / "src").mkdir(parents=True)
            (srv / "tests/suite").mkdir(parents=True)
            (srv / "tests/common").mkdir(parents=True)
            (srv / "Cargo.toml").write_text(
                '[package]\nname = "af-desk-server"\n[[test]]\nname = "all"\npath = "tests/suite/all.rs"\ntest = false\n'
            )
            (srv / "src/lib.rs").write_text("pub mod setup_status;\npub mod rejection;\n")
            (srv / "src/setup_status.rs").write_text(
                '#[cfg(test)]\n#[path = "setup_status_broken_tests.rs"]\nmod broken_tests;\n'
            )
            (srv / "src/setup_status_broken_tests.rs").write_text("#[test]\nfn broken_ok() {}\n")
            (srv / "src/rejection.rs").write_text('pub fn msg() -> &\'static str { "need #[cfg(test)]" }\n')
            (srv / "tests/suite/all.rs").write_text('#[path = "../common/codemode.rs"]\nmod support;\n')
            (srv / "tests/common/codemode.rs").write_text("pub fn helper() {}\n")
            with patch.dict(API, ROOT=root):
                steps, info = API["select_changed"](
                    ["server-rs/crates/af-desk-server/src/setup_status_broken_tests.rs"]
                )
                self.assertEqual(steps, [
                    ("server-check", ["-p", "af-desk-server"]),
                    ("server", ["-p", "af-desk-server", "--lib", "--", "setup_status::broken_tests::"]),
                ])
                self.assertFalse(info["check_only"])

                for non_test in (
                    "server-rs/crates/af-desk-server/src/rejection.rs",
                    "server-rs/crates/af-desk-server/tests/common/codemode.rs",
                ):
                    nt_steps, nt_info = API["select_changed"]([non_test])
                    self.assertEqual(nt_steps, [("server-check", ["-p", "af-desk-server"])])
                    self.assertTrue(nt_info["check_only"])
                    self.assertEqual(nt_info["unmatched"], [non_test])

    def test_changed_server_step_fails_when_zero_tests_pass(self):
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            zero = [sys.executable, "-c", "print('test result: ok. 0 passed; 0 failed; 0 ignored;')"]
            two = [sys.executable, "-c", "print('test result: ok. 2 passed; 0 failed; 0 ignored;')"]
            for command, expected in ((zero, 1), (two, 0)):
                out, err = io.StringIO(), io.StringIO()
                with patch.dict(API, TASKS={"server": ("rust", None, command)}, READS={}, pressure=lambda: 1), \
                        contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                    self.assertEqual(RUN("server", [], 0, False, folder, require_passed=True), expected)
                if expected:
                    self.assertIn("passed 0 tests", err.getvalue())

    def test_changed_discovers_multifile_integration_tests_and_handoff_commands(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "server-rs").mkdir()
            (root / "server-rs/Cargo.toml").write_text('[workspace]\nmembers = ["crates/af-skills-mcp"]\n')
            crate = root / "server-rs/crates/af-skills-mcp"
            (crate / "src").mkdir(parents=True)
            (crate / "tests/store").mkdir(parents=True)
            (crate / "tests/combo").mkdir(parents=True)
            (crate / "Cargo.toml").write_text('[package]\nname = "af-skills-mcp"\n')
            (crate / "src/lib.rs").write_text("")
            (crate / "tests/store/main.rs").write_text("mod admin;\n")
            (crate / "tests/store/admin.rs").write_text("#[test]\nfn admin_ok() {}\n")
            (crate / "tests/combo.rs").write_text('#[path = "combo/sub.rs"]\nmod sub;\n')
            (crate / "tests/combo/sub.rs").write_text("#[test]\nfn combo_ok() {}\n")
            with patch.dict(API, ROOT=root):
                for path, target in (
                    ("server-rs/crates/af-skills-mcp/tests/store/main.rs", "store"),
                    ("server-rs/crates/af-skills-mcp/tests/store/admin.rs", "store"),
                    ("server-rs/crates/af-skills-mcp/tests/combo/sub.rs", "combo"),
                ):
                    steps, info = API["select_changed"]([path])
                    self.assertEqual(steps, [
                        ("server-check", ["-p", "af-skills-mcp"]),
                        ("server", ["-p", "af-skills-mcp", "--test", target]),
                    ])
                    self.assertFalse(info["check_only"])

    def test_changed_tracks_module_features_and_checks_each_filter(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            folder = Path(temp) / "locks"
            folder.mkdir()
            (root / "server-rs").mkdir()
            (root / "server-rs/Cargo.toml").write_text('[workspace]\nmembers = ["crates/af-desk-server"]\n')
            srv = root / "server-rs/crates/af-desk-server"
            (srv / "src/gated_parent").mkdir(parents=True)
            (srv / "tests").mkdir(parents=True)
            (srv / "Cargo.toml").write_text('[package]\nname = "af-desk-server"\n')
            (srv / "src/lib.rs").write_text(
                'pub mod setup_status;\n'
                '#[cfg(feature = "skills-sync")]\npub mod skills_sync;\n'
                '#[cfg(all(test, feature = "alpha"))]\npub mod gated_parent;\n'
                '#[cfg(any(test, feature = "test-support"))]\npub mod ambiguous;\n'
            )
            (srv / "src/setup_status.rs").write_text("#[test]\nfn ok() {}\n")
            (srv / "src/skills_sync.rs").write_text("#[test]\nfn ok() {}\n")
            (srv / "src/gated_parent/mod.rs").write_text("pub mod child;\n")
            (srv / "src/gated_parent/child.rs").write_text("#[test]\nfn ok() {}\n")
            (srv / "src/ambiguous.rs").write_text("#[test]\nfn ok() {}\n")
            (srv / "tests/beta_it.rs").write_text('#![cfg(feature = "beta")]\n#[test]\nfn ok() {}\n')
            (srv / "tests/macos_only.rs").write_text('#![cfg(target_os = "macos")]\n#[test]\nfn ok() {}\n')
            with patch.dict(API, ROOT=root):
                steps, _ = API["select_changed"]([
                    "server-rs/crates/af-desk-server/src/setup_status.rs",
                    "server-rs/crates/af-desk-server/src/skills_sync.rs",
                    "server-rs/crates/af-desk-server/src/gated_parent/child.rs",
                    "server-rs/crates/af-desk-server/tests/beta_it.rs",
                ])
                self.assertEqual(steps, [
                    ("server-check", ["-p", "af-desk-server"]),
                    ("server", ["-p", "af-desk-server", "--lib", "--", "setup_status::"]),
                    ("server", ["-p", "af-desk-server", "--lib", "--features", "alpha", "--", "gated_parent::child::"]),
                    ("server", ["-p", "af-desk-server", "--lib", "--features", "skills-sync", "--", "skills_sync::"]),
                    ("server", ["-p", "af-desk-server", "--test", "beta_it", "--features", "beta"]),
                ])
                amb_files = [
                    "server-rs/crates/af-desk-server/src/ambiguous.rs",
                    "server-rs/crates/af-desk-server/tests/macos_only.rs",
                ]
                amb_steps, amb_info = API["select_changed"](amb_files)
                self.assertEqual(amb_steps, [("server-check", ["-p", "af-desk-server"])])
                self.assertEqual(amb_info["unmatched"], amb_files)
                self.assertEqual(amb_info["full_reasons"], amb_files)
            partial = [
                sys.executable, "-c",
                "print('test setup_status::ok ... ok\\ntest result: ok. 1 passed; 0 failed; 0 ignored;')",
            ]
            both = [
                sys.executable, "-c",
                "print('test setup_status::ok ... ok\\ntest skills_sync::ok ... ok\\n"
                "test result: ok. 2 passed; 0 failed; 0 ignored;')",
            ]
            flt_args = ["-p", "af-desk-server", "--lib", "--", "setup_status::", "skills_sync::"]
            for command, expected in ((partial, 1), (both, 0)):
                out, err = io.StringIO(), io.StringIO()
                with patch.dict(API, TASKS={"server": ("rust", None, command)}, READS={}, pressure=lambda: 1), \
                        contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                    self.assertEqual(RUN("server", flt_args, 0, False, folder, require_passed=True), expected)
                if expected:
                    self.assertIn("skills_sync::", err.getvalue())

    def test_changed_maps_suite_submodules_and_keeps_shared_unmatched(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "server-rs").mkdir()
            (root / "server-rs/Cargo.toml").write_text('[workspace]\nmembers = ["crates/af-desk-server"]\n')
            srv = root / "server-rs/crates/af-desk-server"
            (srv / "src").mkdir(parents=True)
            (srv / "tests/suite").mkdir(parents=True)
            (srv / "tests/property").mkdir(parents=True)
            (srv / "tests/root_instruction_fallback").mkdir(parents=True)
            (srv / "Cargo.toml").write_text(
                '[package]\nname = "af-desk-server"\n[[test]]\nname = "all"\npath = "tests/suite/all.rs"\ntest = false\n'
            )
            (srv / "src/lib.rs").write_text("")
            (srv / "tests/suite/all.rs").write_text(
                '#[path = "../property_suite.rs"]\nmod property_suite;\n'
                '#[path = "../provider_conformance.rs"]\nmod provider_conformance;\n'
                '#[path = "../c48_e2e.rs"]\nmod c48_e2e;\n'
            )
            (srv / "tests/property_suite.rs").write_text(
                '#[path = "property/cache.rs"]\nmod cache;\n#[path = "property/shared.rs"]\nmod shared;\n'
            )
            (srv / "tests/provider_conformance.rs").write_text(
                '#[path = "property/routes.rs"]\nmod routes;\n#[path = "property/shared.rs"]\nmod shared;\n'
            )
            (srv / "tests/c48_e2e.rs").write_text("mod root_instruction_fallback;\n")
            for rel in (
                "tests/property/cache.rs",
                "tests/property/routes.rs",
                "tests/property/shared.rs",
                "tests/root_instruction_fallback/mod.rs",
            ):
                (srv / rel).write_text("#[test]\nfn ok() {}\n")
            with patch.dict(API, ROOT=root):
                for rel, flt in (
                    ("tests/property/cache.rs", "property_suite::"),
                    ("tests/property/routes.rs", "provider_conformance::"),
                    ("tests/root_instruction_fallback/mod.rs", "c48_e2e::"),
                ):
                    steps, info = API["select_changed"]([f"server-rs/crates/af-desk-server/{rel}"])
                    self.assertEqual(steps, [
                        ("server-check", ["-p", "af-desk-server"]),
                        ("server", ["-p", "af-desk-server", "--test", "all", "--", flt]),
                    ])
                    self.assertFalse(info["check_only"])
                shared_path = "server-rs/crates/af-desk-server/tests/property/shared.rs"
                sh_steps, sh_info = API["select_changed"]([shared_path])
                self.assertEqual(sh_steps, [("server-check", ["-p", "af-desk-server"])])
                self.assertTrue(sh_info["check_only"])
                self.assertEqual(sh_info["unmatched"], [shared_path])

    def test_relay_output_drains_large_child_when_stdout_pipe_breaks(self):
        writes = []

        class BrokenStdout:
            def write(self, data):
                writes.append(data)
                raise BrokenPipeError()

            def flush(self):
                pass

        child = (
            "for _ in range(5000): print('x' * 100)\n"
            "print('test m::ok ... ok')\n"
            "print('test result: ok. 1 passed; 0 failed; 0 ignored;')\n"
        )
        with patch.object(sys, "stdout", BrokenStdout()):
            code, _, _, out = API["execute"]([sys.executable, "-c", child], None, dict(os.environ), capture_stdout=True)
        self.assertEqual(code, 0)
        self.assertEqual(len(writes), 1)
        self.assertEqual(API["passed_test_count"](out), 1)
        self.assertEqual(API["missing_passed_filters"](out, ["--", "m::"]), [])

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
        text = source.read_text(errors="ignore")
        if not tests:
            text = text.split("#[cfg(test)]\nmod tests {")[0]
        for match in pattern.finditer(text):
            relative = match.group(1) or match.group(2)
            if "{" in relative:
                continue
            target = os.path.normpath(source.parent / relative)
            if target.startswith(str(ROOT) + os.sep) and os.path.exists(target):
                yield source, os.path.relpath(target, ROOT)


class CoreWorkspace(unittest.TestCase):
    def test_core_uses_its_own_toolchain_and_build_folder(self):
        with tempfile.TemporaryDirectory() as temp:
            root, seen = Path(temp) / "repo", Path(temp) / "seen"
            (root / "core").mkdir(parents=True)
            child = ("import json, os, pathlib; pathlib.Path(os.environ['SEEN']).write_text(json.dumps("
                     "[os.getcwd(), os.environ.get('RUSTUP_TOOLCHAIN'), os.environ.get('CARGO_BUILD_BUILD_DIR')]));"
                     "print('test result: ok. 1 passed;')")
            tasks = {"core": ("rust", "core", [sys.executable, "-c", child])}
            with patch.dict(API, ROOT=root, TASKS=tasks, READS={}, pressure=lambda: 1), \
                    patch.dict(os.environ, {"RUSTUP_TOOLCHAIN": "1.101.0", "SEEN": str(seen)}), \
                    contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                for name in ("CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"):
                    os.environ.pop(name, None)
                self.assertEqual(RUN("core", ["-p", "af-git", "--lib"], 5, True, folder=Path(temp)), 0)
            real = os.path.realpath(root / "core")
            self.assertEqual(json.loads(seen.read_text()), [real, None, f"{real}/target/.af-dev-check"])

    def test_core_changes_select_the_crates_that_use_them(self):
        changed = ["core/crates/af-git/src/lib.rs", "core/assets/skills/qa/SKILL.md", "core/tests/conftest.py",
                   "core/assets/schemas/review-verdict.schema.json"]
        for files, users, others in [(changed[:1], {"af-git", "af-cli"}, {"af-decl"}),
                                     (changed[1:2], {"af-install", "af-cli"}, {"af-git", "af-review"}),
                                     (changed[3:], {"af-install", "af-review", "af-cli"}, {"af-git"})]:
            steps, info = API["select_changed"](files)
            self.assertEqual(steps[-1][0], "core")
            self.assertLessEqual(users, set(steps[-1][1]))
            self.assertFalse(others & set(steps[-1][1]))
            self.assertEqual(info["full_reasons"], files)
        self.assertIn(changed[2], API["select_changed"](changed)[1]["full_reasons"])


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
                     "WINDOWID", "CARGO_INCREMENTAL", "CARGO_BUILD_JOBS", "CARGO_TARGET_DIR",
                     "CLAUDE_CODE_SESSION_ID", "CLAUDE_PID", "CLAUDE_CODE_MESSAGING_SOCKET",
                     "CODEX_THREAD_ID", "T3_ACP_MCP_ENDPOINT", "T3CODE_THREAD_ID",
                     "ANTIGRAVITY_CONVERSATION_ID", "ANTIGRAVITY_SESSION_ID",
                     "OTEL_EXPORTER_OTLP_ENDPOINT", "VSCODE_PID", "ITERM_SESSION_ID", "XPC_SERVICE_NAME"):
            with self.subTest(volatile=name), patch.dict(os.environ, {name: "changed"}):
                self.assertTrue(self.check()[1]["cached"])
        for name in ("SOME_UNKNOWN_SETTING", "XDG_STATE_HOME", "TMPDIR", "CI", "CODEX_HOME",
                     "CLAUDE_CONFIG_DIR", "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_OAUTH_TOKEN",
                     "CLAUDE_CODE_DISABLE_AUTO_MEMORY", "CODEX_API_KEY", "CLAUDE_BIN", "CODEX_BIN",
                     "RUSTFLAGS", "CARGO_FEATURES", "AF_TEST_FLAG", "NODE_ENV"):
            with self.subTest(keyed=name), patch.dict(os.environ, {name: "changed"}):
                self.assertFalse(self.check()[1]["cached"])

    def test_direct_git_resolution_caches_and_respects_path_override(self):
        real_git = self.folder / "real-git"
        real_git.write_text("#!/bin/sh\nexit 0\n")
        real_git.chmod(0o755)
        fake_xcrun = subprocess.CompletedProcess([API["XCRUN_BIN"], "-f", "git"], 0, stdout=f"{real_git}\n")
        with patch.dict(API, _DIRECT_GIT=API["_DIRECT_GIT_UNSET"]), \
                patch.object(API["sys"], "platform", "darwin"), \
                patch.object(API["shutil"], "which", return_value="/usr/bin/git"), \
                patch.object(API["os"], "access", return_value=True), \
                patch.object(API["subprocess"], "run", return_value=fake_xcrun) as run_mock:
            self.assertEqual(API["resolve_git"](), str(real_git))
            self.assertEqual(API["resolve_git"](), str(real_git))
            self.assertEqual(run_mock.call_count, 1)
        stub_git = self.folder / "stub-git"
        stub_git.write_text("#!/bin/sh\nexit 0\n")
        stub_git.chmod(0o755)
        with patch.dict(API, _DIRECT_GIT=str(real_git)), \
                patch.object(API["sys"], "platform", "darwin"), \
                patch.object(API["shutil"], "which", return_value=str(stub_git)), \
                patch.object(API["subprocess"], "run") as run_mock:
            self.assertEqual(API["resolve_git"](), "git")
            run_mock.assert_not_called()
        with patch.dict(API, _DIRECT_GIT=API["_DIRECT_GIT_UNSET"]), \
                patch.object(API["sys"], "platform", "darwin"), \
                patch.object(API["shutil"], "which", return_value="/usr/bin/git"), \
                patch.object(API["os"], "access", return_value=False):
            self.assertEqual(API["resolve_git"](), "git")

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
        self.assertFalse(API["cacheable"]("check", []))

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

    def test_narrowed_pass_is_not_reused_for_full_run(self):
        self.assertEqual(self.check("-p", "af-desk-server", "--lib", "--", "room_summary::")[0], 0)
        code, record = self.check()
        self.assertEqual((code, record["cached"]), (0, False))
        self.assertEqual(self.runs(), 2)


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


class RustEditLoopSettings(unittest.TestCase):
    REPO = Path(__file__).resolve().parents[1]

    def manifest(self, path):
        return tomllib.loads((self.REPO / path).read_text())

    def test_desk_gpui_is_compiled_once_for_tests(self):
        crate = self.manifest("experiments/desk-gpui/crates/desk-gpui/Cargo.toml")
        self.assertNotIn("desk-gpui", crate["dev-dependencies"])
        self.assertIn("desk-test-support-guard", crate["dev-dependencies"])
        self.assertIn("desk-test-support-guard/enabled", crate["features"]["test-support"])

    def test_only_server_crates_tied_to_the_work_tree_are_pinned_incremental(self):
        chain = {"af-desk-db", "af-desk-core", "af-desk-providers", "af-desk-direct-api", "af-desk-qa-browser",
                 "af-desk-sessions", "af-desk-factory", "af-desk-bots", "af-desk-routes", "af-desk-server"}
        for path, names in (
            ("server-rs/Cargo.toml", chain),
            ("experiments/desk-gpui/Cargo.toml", {"af-protocol", "desk-protocol", "desk-ui-kit", "desk-gpui"}),
        ):
            packages = self.manifest(path)["profile"]["dev"]["package"]
            with self.subTest(path=path):
                self.assertEqual({name for name, options in packages.items() if options.get("incremental")}, names)

    def test_database_crates_do_not_wait_for_lint_crates(self):
        gate = self.manifest("server-rs/crates/af-review-gate/Cargo.toml")["dependencies"]
        self.assertIn("af-diff-text", gate)
        self.assertFalse({"af-adr-lint", "af-arch-lint"} & set(gate))
        self.assertNotIn("dependencies", self.manifest("server-rs/crates/af-diff-text/Cargo.toml"))

    def test_changing_a_shared_file_checks_every_crate_that_compiles_it(self):
        for path in ("af-adr-lint/src/diff.rs", "af-adr-lint/src/secret_names.rs", "af-arch-lint/src/glob.rs"):
            with self.subTest(path=path), patch.dict(API, ROOT=self.REPO):
                task, args = API["select_server_steps"]([f"server-rs/crates/{path}"])["steps"][0]
                self.assertEqual(task, "server-check")
                self.assertLessEqual({"af-diff-text", "af-review-gate", "af-factory-core", "af-desk-tools"}, set(args))

    def test_changing_any_provider_capability_input_checks_the_gap_list(self):
        adapter = "server-rs/crates/af-desk-server/src/providers/grok.rs"
        with patch.dict(API, ROOT=self.REPO):
            crates = API["server_workspace"]()
        for path in (adapter, *API["CAPABILITY_GAP_INPUTS"]):
            with self.subTest(path=path), patch.dict(API, ROOT=self.REPO, server_workspace=lambda: crates):
                self.assertTrue((self.REPO / path).exists())
                filters = [args for task, args in API["select_changed"]([path])[0]
                           if task == "server" and args[:3] == ["-p", "af-desk-providers", "--lib"]]
                self.assertEqual(len(filters), 1)
                self.assertIn("providers::capability_gaps::", filters[0])


class BuildFolders(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name).resolve()
        self.main = self.base / "main"
        self.main.mkdir()
        git(self.main, "init", "-q", "-b", "main")
        git(self.main, "commit", "-q", "--allow-empty", "-m", "base")
        self.log = self.main / ".git/af-dev-check-sweep.log"
        for patcher in (patch.dict(API, ROOT=self.main), patch.dict(os.environ)):
            patcher.start()
            self.addCleanup(patcher.stop)

    def worktree(self, name, idle_hours, profile="server-rs/target/debug"):
        root = self.base / name
        git(self.main, "worktree", "add", "-q", "-b", name.replace(" ", "-"), str(root))
        self.fill(root, idle_hours, profile)
        return root

    def fill(self, root, idle_hours, profile="server-rs/target/debug"):
        folder = root / profile
        for name in ("deps", "incremental", "build", ".fingerprint"):
            (folder / name).mkdir(parents=True)
        (folder / "deps/lib.rlib").write_bytes(b"x" * 2**20)
        (folder / ".cargo-lock").touch()
        self.age(root, idle_hours)

    def age(self, root, hours):
        when = time.time() - hours * 3600
        for path in root.glob("*/**/*"):
            os.utime(path, (when, when))

    def sweep(self, **options):
        output = io.StringIO()
        with contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
            API["sweep"](**options)
        return output.getvalue()

    def last(self):
        return json.loads(self.log.read_text().splitlines()[-1])

    def kept(self, *roots):
        return [any(root.glob("**/deps/lib.rlib")) for root in roots]

    def test_only_idle_linked_worktrees_lose_their_caches(self):
        self.fill(self.main, 100)
        idle, recent, pinned = self.worktree("idle", 13), self.worktree("recent", 11), self.worktree("pinned", 100)
        git(self.main, "worktree", "lock", str(pinned))
        self.assertEqual(json.loads(self.sweep())["cleaned"], [str(idle / "server-rs/target/debug")])
        self.assertEqual(self.kept(self.main, idle, recent, pinned), [True, False, True, True])
        self.assertGreaterEqual(self.last()["kept_bytes"], 2**20)

    def test_main_checkout_with_a_separate_git_folder_is_kept(self):
        apart = self.base / "apart"
        git(self.base, "clone", "-q", f"--separate-git-dir={self.base / 'store'}", str(self.main), str(apart))
        self.fill(apart, 100)
        with patch.dict(API, ROOT=apart):
            self.sweep()
        self.assertEqual(self.kept(apart), [True])

    def test_only_compiler_output_is_removed(self):
        root = self.worktree("idle", 100)
        target = root / "server-rs/target"
        others = [root / "note.md", target / "fixture.sql", target / "scratch/main.rs", target / "debug/af-desk-server",
                  target / "debug/build/native-1/out/checkout/fix.c"]
        for path in others:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("mine")
        self.age(root, 100)
        self.sweep()
        self.assertEqual([path.read_text() for path in others], ["mine"] * 5)
        self.assertEqual(sorted(path.name for path in (target / "debug").iterdir()),
                         [".cargo-lock", ".fingerprint", "af-desk-server", "build"])

    def test_build_folder_of_the_split_cargo_layout_is_removed_and_counted(self):
        root = self.worktree("split", 100)
        debug = root / "server-rs/target/debug"
        for name in ("deps", ".fingerprint"):
            shutil.rmtree(debug / name)
        (debug / ".cargo-build-lock").write_text("")
        output = debug / "build/af-desk-server/0123456789abcdef/out/lib.rlib"
        output.parent.mkdir(parents=True)
        output.write_bytes(b"x" * 2**20)
        (debug / "af-desk-server").write_text("mine")
        self.age(root, 11)
        self.sweep()
        self.assertTrue(output.exists())
        self.assertGreaterEqual(self.last()["kept_bytes"], 2**20)
        self.age(root, 100)
        self.sweep()
        self.assertFalse((debug / "build").exists())
        self.assertEqual((debug / "af-desk-server").read_text(), "mine")

    def test_release_and_gallery_profiles_are_cleaned_on_their_own(self):
        root = self.worktree("mixed", 100, "server-rs/target/release")
        self.fill(root, 100, "server-rs/target/dist")
        gallery = root / "experiments/desk-gpui/target/gallery/observe-target/debug"
        self.fill(root, 100, str(gallery.relative_to(root)))
        (gallery / "deps/new").touch()
        self.sweep()
        self.assertEqual(
            ((root / "server-rs/target/release/deps").exists(),
             (root / "server-rs/target/dist/deps").exists(),
             (gallery / "deps").exists()),
            (False, False, True),
        )

    def test_folder_without_a_cargo_lock_is_kept(self):
        root = self.worktree("plain", 100)
        (root / "server-rs/target/debug/.cargo-lock").unlink()
        self.age(root, 100)
        self.sweep()
        self.assertEqual(self.kept(root), [True])

    def test_links_do_not_lead_to_another_checkout(self):
        self.fill(self.main, 100)
        parent, inner = self.base / "parent", self.base / "inner"
        for root in (parent, inner):
            git(self.main, "worktree", "add", "-q", "-b", root.name, str(root))
        (parent / "server-rs").symlink_to(self.main / "server-rs")
        self.fill(inner, 100)
        shutil.rmtree(inner / "server-rs/target/debug/deps")
        (inner / "server-rs/target/debug/deps").symlink_to(self.main / "server-rs/target/debug/deps")
        self.age(inner, 100)
        self.sweep()
        self.assertEqual(self.kept(self.main), [True])

    def test_target_swapped_during_the_checks_is_kept(self):
        self.fill(self.main, 100)
        swapped = self.worktree("swapped", 100)

        def swap(root):
            (root / "server-rs/target").rename(self.base / "old")
            (root / "server-rs/target").symlink_to(self.main / "server-rs/target")
            return False

        with patch.dict(API, in_use=swap):
            self.sweep()
        self.assertEqual(self.kept(self.main, self.base / "old"), [True, True])

    def test_target_set_aside_during_the_checks_is_kept(self):
        self.worktree("replaced", 100)

        def replace(root):
            (root / "server-rs/target").rename(self.base / "old")
            self.fill(root, 100)
            return False

        with patch.dict(API, in_use=replace):
            self.sweep()
        self.assertEqual(self.kept(self.base / "old"), [True])

    def test_target_swapped_during_removal_does_not_redirect_it(self):
        self.fill(self.main, 100)
        swapped = self.worktree("swapped", 100)
        remove = shutil.rmtree

        def swap_then_remove(name, **options):
            if not (self.base / "old").exists():
                (swapped / "server-rs/target").rename(self.base / "old")
                (swapped / "server-rs/target").symlink_to(self.main / "server-rs/target")
            remove(name, **options)

        with patch.object(shutil, "rmtree", swap_then_remove):
            self.sweep()
        self.assertEqual(self.kept(self.main, self.base / "old"), [True, False])

    def test_cargo_lock_is_respected_and_held_while_cleaning(self):
        built, idle = self.worktree("built", 200), self.worktree("idle", 100)
        states = []
        remove = shutil.rmtree

        def watched(name, **options):
            with lock_handle(idle / "server-rs/target/debug/.cargo-lock") as other:
                try:
                    fcntl.flock(other, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    states.append("free")
                except BlockingIOError:
                    states.append("held")
            remove(name, **options)

        with lock_handle(built / "server-rs/target/debug/.cargo-lock") as cargo, patch.object(shutil, "rmtree", watched):
            fcntl.flock(cargo, fcntl.LOCK_EX)
            self.sweep()
        self.assertEqual(self.kept(built, idle), [True, False])
        self.assertEqual(states, ["held", "held"])

    def test_state_is_read_again_after_the_listing(self):
        first, pinned, rebuilt = self.worktree("first", 300), self.worktree("pinned", 200), self.worktree("rebuilt", 100)
        clean = API["clean_profile"]

        def change_then_clean(*args):
            if self.kept(first) == [True]:
                git(self.main, "worktree", "lock", str(pinned))
                (rebuilt / "server-rs/target/debug/deps/new.rlib").touch()
            return clean(*args)

        with patch.dict(API, clean_profile=change_then_clean):
            self.sweep()
        self.assertEqual(self.kept(first, pinned, rebuilt), [False, True, True])

    def test_running_processes_protect_their_worktree(self):
        served, inside, named, name = (self.worktree(name, 100) for name in ("served", "inside", "named it", "named"))
        program, sleeper = served / "server-rs/target/debug/deps/server", self.base / "sleeper"
        subprocess.run(["cc", "-x", "c", "-", "-o", str(program)], check=True,
                       input=b"#include <unistd.h>\nint main(void) { return sleep(60); }\n")
        shutil.copy(program, sleeper)
        self.age(served, 100)
        with contextlib.ExitStack() as stack:
            for command, cwd in (([program], "/"), ([sleeper], inside),
                                 ([sleeper, f"--manifest-path={named}/server-rs/Cargo.toml"], "/")):
                process = stack.enter_context(subprocess.Popen(command, cwd=cwd))
                stack.callback(process.terminate)
            self.sweep()
            self.assertEqual(self.kept(served, inside, named), [True, True, True])
        self.sweep()
        self.assertEqual(self.kept(served, inside, named, name), [False] * 4)

    def test_nothing_is_deleted_when_processes_cannot_be_listed(self):
        idle = self.worktree("idle", 100)
        for tool in ("lsof", "ps"):
            broken = self.base / f"broken-{tool}"
            broken.mkdir()
            (broken / tool).write_text("#!/bin/sh\nexit 1\n")
            (broken / tool).chmod(0o755)
            with self.subTest(tool=tool), patch.dict(os.environ, PATH=f"{broken}{os.pathsep}{os.environ['PATH']}"):
                self.assertIn("did not list the running processes", self.sweep())
                self.assertEqual(self.kept(idle), [True])

    def test_budget_evicts_the_oldest_first_and_spares_the_last_hour(self):
        old, middle, fresh = self.worktree("old", 5), self.worktree("middle", 3), self.worktree("fresh", 0)
        with patch.dict(API, CACHE_BUDGET=int(2.5 * 2**20)):
            self.sweep()
        self.assertEqual(self.kept(old, middle, fresh), [False, True, True])
        with patch.dict(API, CACHE_BUDGET=0):
            self.sweep()
        self.assertEqual(self.kept(middle, fresh), [False, True])

    def test_one_broken_worktree_does_not_stop_the_others(self):
        closed, stuck, idle = self.worktree("closed", 300), self.worktree("stuck", 200), self.worktree("idle", 100)
        deps = stuck / "server-rs/target/debug/deps"
        deps.chmod(0o500)
        self.addCleanup(deps.chmod, 0o700)
        profiles = API["cache_profiles"]

        def refuse(root):
            if root == closed:
                raise PermissionError(13, "Permission denied", str(root))
            return profiles(root)

        with patch.dict(API, cache_profiles=refuse):
            lines = [json.loads(line) for line in self.sweep().splitlines()]
        self.assertEqual(self.kept(stuck, idle), [True, False])
        self.assertEqual([line["skipped"] for line in lines[:-1]],
                         [str(closed), str(stuck / "server-rs/target/debug")])
        self.assertEqual(lines[-1]["cleaned"], [str(idle / "server-rs/target/debug")])

    def test_inherited_git_variables_do_not_change_the_repository(self):
        idle, other = self.worktree("idle", 100), self.base / "other"
        git(self.base, "init", "-q", str(other))
        os.environ.update(GIT_DIR=str(other / ".git"), GIT_WORK_TREE=str(other))
        self.sweep()
        self.assertEqual((self.kept(idle), list(other.glob(".git/af-*"))), ([False], []))

    def test_automatic_sweeps_are_spaced_out_and_manual_ones_are_not(self):
        self.sweep(automatic=True)
        idle = self.worktree("idle", 100)
        self.sweep(automatic=True)
        self.assertEqual(self.kept(idle), [True])
        with patch.object(sys, "argv", ["dev-check", "sweep"]), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(API["main"](), 0)
        self.assertEqual(self.kept(idle), [False])

    def test_automatic_sweep_runs_again_after_the_interval(self):
        self.sweep(automatic=True)
        idle = self.worktree("idle", 100)
        old = time.time() - API["SWEEP_EVERY"] - 1
        os.utime(self.log, (old, old))
        self.sweep(automatic=True)
        self.assertEqual(self.kept(idle), [False])

    def test_second_sweep_leaves_the_running_one_alone(self):
        idle = self.worktree("idle", 100)
        with lock_handle(self.log) as gate:
            fcntl.flock(gate, fcntl.LOCK_EX)
            self.assertIn("another sweep is running", self.sweep())
        self.assertEqual(self.kept(idle), [True])

    def test_rust_run_keeps_its_own_profiles_and_starts_a_detached_sweep(self):
        idle, used = self.worktree("idle", 100), self.worktree("used", 100, "server-rs/target/release")
        (used / "tools").mkdir()
        shutil.copy(SCRIPT, used / "tools/dev-check.py")
        tasks = {"trial": ("rust", "server-rs", [sys.executable, "-c", "raise SystemExit(7)"])}
        with warnings.catch_warnings(), contextlib.redirect_stderr(io.StringIO()):
            warnings.simplefilter("ignore", ResourceWarning)
            with patch.dict(API, TASKS=tasks, ROOT=used, start_sweep=START_SWEEP):
                self.assertEqual(RUN("trial", [], 0, False, self.base), 7)
        deadline = time.monotonic() + 60
        while not (self.log.exists() and self.log.read_bytes().endswith(b"\n")) and time.monotonic() < deadline:
            time.sleep(0.1)
        self.assertEqual(self.last()["cleaned"], [str(idle / "server-rs/target/debug")])
        self.assertEqual(self.kept(idle, used), [False, True])
        self.assertLess(time.time() - (used / "server-rs/target/release").stat().st_mtime, 600)

    def test_sweep_trouble_does_not_change_the_result_of_a_run(self):
        self.fill(self.main, 100)
        tasks = {"trial": ("rust", None, [sys.executable, "-c", "raise SystemExit(7)"])}
        errors = io.StringIO()
        with patch.dict(API, TASKS=tasks, start_sweep=START_SWEEP), contextlib.redirect_stderr(errors):
            with patch.object(os, "utime", side_effect=PermissionError(1, "Operation not permitted")):
                self.assertEqual(RUN("trial", [], 0, False, self.base), 7)
        self.assertIn("sweep not started", errors.getvalue())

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


class IncrementalBuilds(unittest.TestCase):
    def test_rust_runs_use_the_incremental_default_of_the_profile(self):
        child = "import os, sys; sys.exit('CARGO_INCREMENTAL' in os.environ)"
        tasks = {"trial": ("rust", None, [sys.executable, "-c", child])}
        with tempfile.TemporaryDirectory() as temp, patch.dict(os.environ, CARGO_INCREMENTAL="0"):
            with patch.dict(API, TASKS=tasks), contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(RUN("trial", [], 0, False, Path(temp)), 0)


class SccacheWrapper(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name).resolve()
        self.repo = self.base / "repo"
        self.locks = self.base / "locks"
        self.home = self.base / "home"
        self.sccache_dir = self.base / "sccache-cache"
        self.bin_dir = self.base / "bin"
        self.empty_bin = self.base / "empty-bin"
        for directory in (self.repo / "server-rs", self.repo / "experiments" / "desk-gpui",
                          self.locks, self.home, self.sccache_dir, self.bin_dir, self.empty_bin):
            directory.mkdir(parents=True)
        (self.repo / "server-rs" / "Cargo.toml").write_text('[workspace]\nmembers = []\n')
        git(self.repo, "init", "-q", "-b", "main")
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-q", "-m", "base")
        self.sccache = self.bin_dir / "sccache"
        self.sccache.write_text("#!/bin/sh\nexit 0\n")
        self.sccache.chmod(0o755)
        self.env_log = self.base / "env.json"
        self.probe_code = (
            "import json, os, pathlib, sys; "
            "keys = ('RUSTC_WRAPPER', 'CARGO_INCREMENTAL', 'CARGO_BUILD_INCREMENTAL', 'SCCACHE_ALLOW_INCREMENTAL', "
            "'CARGO_PROFILE_DEV_INCREMENTAL', 'CARGO_PROFILE_TEST_INCREMENTAL', "
            "'CARGO_PROFILE_DEV_CODEGEN_UNITS', 'CARGO_PROFILE_TEST_CODEGEN_UNITS', "
            "'RUSTC_BOOTSTRAP', 'RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'CARGO_TARGET_DIR', "
            "'SCCACHE_BASEDIRS', 'SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS', 'SCCACHE_IGNORE_SERVER_IO_ERROR', "
            "'CARGO_BUILD_BUILD_DIR', 'CARGO_PROFILE_DEV_STRIP', 'CARGO_PROFILE_TEST_STRIP'); "
            "data = {k: os.environ[k] for k in keys if k in os.environ}; "
            "data['_argv'] = sys.argv[1:]; "
            "pathlib.Path(os.environ['AF_TEST_ENV_LOG']).write_text(json.dumps(data))"
        )
        self.tasks = {
            "server": ("rust", "server-rs", [sys.executable, "-c", self.probe_code]),
            "server-check": ("rust", "server-rs", [sys.executable, "-c", self.probe_code]),
            "gpui": ("rust", "experiments/desk-gpui", [sys.executable, "-c", self.probe_code]),
            "build": ("rust", None, [sys.executable, "-c", self.probe_code]),
            "check": ("rust", None, [sys.executable, "-c", self.probe_code]),
        }
        self.clean_env = {
            "PATH": os.pathsep.join([str(self.bin_dir), "/usr/bin", "/bin"]),
            "HOME": str(self.home),
            "SCCACHE_DIR": str(self.sccache_dir),
            "AF_TEST_ENV_LOG": str(self.env_log),
        }
        self.env_patch = patch.dict(os.environ, self.clean_env)
        self.api_patch = patch.dict(API, ROOT=self.repo, TASKS=self.tasks, READS={},
                                    TOOLCHAINS={}, pressure=lambda: 1,
                                    gpui_observe_required=lambda *_: False)
        self.env_patch.start()
        self.api_patch.start()
        for key in ("RUSTC_WRAPPER", "CARGO_INCREMENTAL", "CARGO_BUILD_INCREMENTAL", "SCCACHE_ALLOW_INCREMENTAL",
                    "CARGO_PROFILE_DEV_INCREMENTAL", "CARGO_PROFILE_TEST_INCREMENTAL",
                    "CARGO_PROFILE_DEV_CODEGEN_UNITS", "CARGO_PROFILE_TEST_CODEGEN_UNITS",
                    "CARGO_PROFILE_DEV_STRIP", "CARGO_PROFILE_TEST_STRIP", "AF_LINKER_OFF",
                    "SCCACHE_BASEDIRS", "SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS", "SCCACHE_IGNORE_SERVER_IO_ERROR",
                    "AF_LEAF_INCREMENTAL", "AF_RUST_NIGHTLY", "AF_RUST_NIGHTLY_TOOLCHAIN", "AF_RUSTC_THREADS_OFF",
                    "RUSTC_BOOTSTRAP", "RUSTUP_TOOLCHAIN", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS",
                    "CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_BUILD_DIR",
                    "AF_SCCACHE_OFF", API["CLASS_B_ENV"], API["CLASS_B_ALT_ENV"]):
            os.environ.pop(key, None)
        self.addCleanup(self.api_patch.stop)
        self.addCleanup(self.env_patch.stop)

    def run_task(self, task, args=()):
        if self.env_log.exists():
            self.env_log.unlink()
        output = io.StringIO()
        with contextlib.redirect_stderr(output):
            code = RUN(task, list(args), 0, False, self.locks)
        self.assertEqual(code, 0)
        return json.loads(self.env_log.read_text()), json.loads(output.getvalue())

    def test_sccache_enabled_sets_profile_flags_and_respects_disables(self):
        expected = str(self.sccache)
        for task in ("server", "server-check", "gpui", "build", "check"):
            args = (["--manifest-path", str(self.repo / "server-rs/Cargo.toml"), "-p", "af-policy", "--lib"]
                    if task == "check" else [])
            with self.subTest(task=task), patch.dict(os.environ, {"CARGO_INCREMENTAL": "0"}):
                env, rec = self.run_task(task, args)
                self.assertEqual(env["RUSTC_WRAPPER"], expected)
                self.assertEqual(env["SCCACHE_IGNORE_SERVER_IO_ERROR"], "1")
                self.assertNotIn("SCCACHE_ALLOW_INCREMENTAL", env)
                self.assertEqual(env["CARGO_PROFILE_DEV_INCREMENTAL"], "false")
                self.assertEqual(env["CARGO_PROFILE_TEST_INCREMENTAL"], "false")
                self.assertEqual(env["CARGO_PROFILE_DEV_CODEGEN_UNITS"], "256")
                self.assertEqual(env["CARGO_PROFILE_TEST_CODEGEN_UNITS"], "256")
                self.assertNotIn("CARGO_INCREMENTAL", env)
                if task == "check":
                    self.assertEqual(env["CARGO_TARGET_DIR"], str(self.repo / "server-rs/target"))
                else:
                    self.assertNotIn("CARGO_TARGET_DIR", env)
                self.assertTrue(rec["sccache"])
        with patch.dict(os.environ, {"CARGO_PROFILE_DEV_INCREMENTAL": "true",
                                     "CARGO_PROFILE_TEST_CODEGEN_UNITS": "16"}):
            env, rec = self.run_task("server")
            self.assertEqual(env["RUSTC_WRAPPER"], expected)
            self.assertEqual(env["CARGO_PROFILE_DEV_INCREMENTAL"], "true")
            self.assertEqual(env["CARGO_PROFILE_TEST_INCREMENTAL"], "false")
            self.assertEqual(env["CARGO_PROFILE_DEV_CODEGEN_UNITS"], "256")
            self.assertEqual(env["CARGO_PROFILE_TEST_CODEGEN_UNITS"], "16")
            self.assertNotIn("SCCACHE_ALLOW_INCREMENTAL", env)
            self.assertNotIn("CARGO_INCREMENTAL", env)
            self.assertTrue(rec["sccache"])
        for toggle in ({"AF_SCCACHE_OFF": "1"}, {API["CLASS_B_ENV"]: "1"}, {API["CLASS_B_ALT_ENV"]: "1"}):
            with self.subTest(toggle=toggle), patch.dict(os.environ, toggle):
                env, rec = self.run_task("server")
                self.assertEqual(env["RUSTC_WRAPPER"], "")
                self.assertNotIn("CARGO_INCREMENTAL", env)
                self.assertNotIn("SCCACHE_ALLOW_INCREMENTAL", env)
                self.assertNotIn("CARGO_PROFILE_DEV_INCREMENTAL", env)
                self.assertNotIn("CARGO_PROFILE_TEST_INCREMENTAL", env)
                self.assertNotIn("CARGO_PROFILE_DEV_CODEGEN_UNITS", env)
                self.assertNotIn("CARGO_PROFILE_TEST_CODEGEN_UNITS", env)
                self.assertFalse(rec["sccache"])
        with patch.dict(os.environ, {"AF_SCCACHE_OFF": "1", "RUSTC_WRAPPER": "/custom/rustc-wrapper"}):
            env, rec = self.run_task("server")
            self.assertEqual(env["RUSTC_WRAPPER"], "/custom/rustc-wrapper")
            self.assertFalse(rec["sccache"])
        for wrapper in ("/custom/rustc-wrapper", ""):
            with self.subTest(wrapper=wrapper), patch.dict(os.environ, {"RUSTC_WRAPPER": wrapper}):
                env, rec = self.run_task("server")
                self.assertEqual(env["RUSTC_WRAPPER"], wrapper)
                self.assertNotIn("CARGO_INCREMENTAL", env)
                self.assertNotIn("SCCACHE_ALLOW_INCREMENTAL", env)
                self.assertFalse(rec["sccache"])
        with patch.dict(os.environ, {"PATH": str(self.empty_bin)}):
            env, rec = self.run_task("server")
            self.assertNotIn("RUSTC_WRAPPER", env)
            self.assertNotIn("CARGO_INCREMENTAL", env)
            self.assertNotIn("SCCACHE_ALLOW_INCREMENTAL", env)
            self.assertFalse(rec["sccache"])

    def test_first_build_shares_every_crate_except_incremental_workspace_crates(self):
        source = Path(__file__).resolve().parent / "rustc-wrapper/sccache"
        script = self.repo / API["RUSTC_WRAPPER_SCRIPT"]
        script.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, script)
        for name in ("sccache", "rustc"):
            tool = self.bin_dir / name
            tool.write_text(f'#!/bin/sh\nprintf "%s|" "{name}" "${{RUSTC_BOOTSTRAP:-stable}}" "$@"\n')
            tool.chmod(0o755)
        rustc = str(self.bin_dir / "rustc")
        env = dict(os.environ, RUSTC_WRAPPER=str(self.sccache))
        self.assertTrue(API["configure_rustc_threads"]("server", [], env))
        inside, outside = os.path.realpath(self.repo) + "/server-rs/crates/a", "/registry/b"
        for folder, out_dir, args, expected in (
            (inside, "", ["--crate-name", "a b"], f"sccache|1|{rustc}|--crate-name|a b|-Zthreads=8|"),
            (inside, "", ["--crate-name", "a", "-C", "incremental=/t/i"],
             "rustc|1|--crate-name|a|-C|incremental=/t/i|-Zthreads=8|"),
            (inside, "", ["--crate-name", "a", "-Cincremental=/t/i"],
             "rustc|1|--crate-name|a|-Cincremental=/t/i|-Zthreads=8|"),
            (inside, "/o p", ["--crate-name", "a"],
             f"rustc|stable|--crate-name|a|--remap-path-prefix={os.path.realpath(self.repo)}=/workspace|--remap-path-prefix=/o p=/out|"),
            (inside, "", ["--crate-name", "___", "--print=cfg"], f"sccache|stable|{rustc}|--crate-name|___|--print=cfg|"),
            (outside, "", ["--crate-name", "b"], f"sccache|stable|{rustc}|--crate-name|b|"),
            (outside, "/o p", ["--crate-type", "proc-macro", "-C", "x"],
             "rustc|stable|--crate-type|proc-macro|-C|x|--remap-path-prefix=/o p=/out|"),
        ):
            with self.subTest(folder=folder, args=args):
                done = subprocess.run([env["RUSTC_WRAPPER"], rustc, *args], stdout=subprocess.PIPE, text=True,
                                      env=dict(env, CARGO_MANIFEST_DIR=folder, OUT_DIR=out_dir))
                self.assertEqual((done.returncode, done.stdout.strip()), (0, expected))
        done = subprocess.run([str(script), rustc, "-vV"], stdout=subprocess.PIPE, text=True)
        self.assertEqual(done.stdout, "rustc|stable|-vV|")
        done_missing = subprocess.run([str(script), rustc, "--crate-name", "a"], stdout=subprocess.PIPE, text=True,
                                      env=dict(env, AF_SCCACHE_BIN=str(self.base / "nonexistent-sccache")))
        self.assertEqual((done_missing.returncode, done_missing.stdout.strip()), (0, "rustc|stable|--crate-name|a|"))
        data, _ = self.run_task("server-check", ["-p", "af-policy"])
        self.assertEqual(data["RUSTC_WRAPPER"], str(script))
        self.assertEqual(data["SCCACHE_BASEDIRS"], os.path.realpath(self.repo))
        with patch.dict(os.environ, {"CARGO_TARGET_DIR": str(self.base / "outside")}):
            outside_target, _ = self.run_task("server-check", ["-p", "af-policy"])
            self.assertEqual(outside_target["SCCACHE_BASEDIRS"],
                             os.pathsep.join(os.path.realpath(path) for path in (self.repo, self.base / "outside")))
        self.assertIn("CARGO_MANIFEST_DIR", data["SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS"])
        self.assertIn('profile.dev.package."af-adr-lint".opt-level=0', data["_argv"])
        sym_repo = self.repo / "repo-link"
        sym_repo.symlink_to(self.repo)
        check = ["--manifest-path", str(sym_repo / "server-rs/Cargo.toml"), "-p", "af-policy", "--lib"]
        expected_check = ["--manifest-path", os.path.realpath(self.repo / "server-rs/Cargo.toml"),
                          "-p", "af-policy", "--lib"]
        data, _ = self.run_task("check", check)
        self.assertEqual((data["RUSTC_WRAPPER"], data["_argv"]), (str(self.sccache), expected_check))
        self.assertEqual(data["CARGO_BUILD_BUILD_DIR"], os.path.realpath(self.repo / "server-rs/target/.af-dev-check"))
        self.assertEqual(data["SCCACHE_BASEDIRS"], os.path.realpath(self.repo))
        self.assertIn("CARGO_MANIFEST_DIR", data["SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS"])
        self.assertNotIn('profile.dev.package."af-adr-lint".opt-level=0', data["_argv"])
        with patch.dict(os.environ, {"AF_RUSTC_THREADS_OFF": "1"}):
            data_no_thr, _ = self.run_task("check", check)
            self.assertEqual(data_no_thr["RUSTC_WRAPPER"], str(self.sccache))
            self.assertNotIn("SCCACHE_BASEDIRS", data_no_thr)
        for name in ("AF_SCCACHE_OFF", API["CLASS_B_ENV"]):
            with self.subTest(off=name), patch.dict(os.environ, {name: "1"}):
                self.assertEqual(self.run_task("check", check)[0]["RUSTC_WRAPPER"], "")
        with patch.dict(os.environ, {"AF_RUSTC_THREADS_OFF": "1"}):
            data, _ = self.run_task("server-check", ["-p", "af-policy"])
            self.assertEqual((data["RUSTC_WRAPPER"], data["_argv"]), (str(self.sccache), ["-p", "af-policy"]))
            self.assertNotIn("SCCACHE_BASEDIRS", data)
        for release in (["--release"], ["--profile", "dist"]):
            data, _ = self.run_task("server", release)
            self.assertEqual(data["RUSTC_WRAPPER"], str(self.sccache))
            self.assertNotIn("SCCACHE_BASEDIRS", data)
            check_rel, _ = self.run_task("check", [*check, *release])
            self.assertEqual(check_rel["RUSTC_WRAPPER"], str(self.sccache))
            self.assertNotIn("SCCACHE_BASEDIRS", check_rel)
        with patch.dict(os.environ, {
            "RUSTC_BOOTSTRAP": "1",
            "RUSTFLAGS": "-D warnings -Zthreads=8 -Z threads=4",
            "CARGO_ENCODED_RUSTFLAGS": "-D\x1fwarnings\x1f-Zthreads=8\x1f-Z\x1fthreads=2",
        }):
            isolated, _ = self.run_task("check", check)
            self.assertNotIn("RUSTC_BOOTSTRAP", isolated)
            self.assertEqual(isolated["RUSTFLAGS"], "-D warnings")
            self.assertEqual(isolated["CARGO_ENCODED_RUSTFLAGS"], "-D\x1fwarnings")
        with patch.dict(os.environ, {
            "RUSTFLAGS": "-Zthreads=8",
            "CARGO_ENCODED_RUSTFLAGS": "-Z\x1fthreads=8",
        }):
            stripped, _ = self.run_task("check", check)
            self.assertNotIn("RUSTFLAGS", stripped)
            self.assertNotIn("CARGO_ENCODED_RUSTFLAGS", stripped)

    def test_check_verifies_discovered_manifest_before_creating_target(self):
        package = self.repo / "pkg"
        package.mkdir()
        outside = self.base / "Cargo.toml"
        outside.write_text('[workspace]\nmembers = []\n')
        (package / "Cargo.toml").symlink_to(outside)
        with contextlib.chdir(package):
            for args in ([], ["--manifest-path=Cargo.toml"], ["-mCargo.toml"]):
                with self.subTest(args=args), self.assertRaisesRegex(ValueError, "current worktree"):
                    self.run_task("check", args)
            self.assertFalse((package / "target").exists())
            self.assertFalse((outside.parent / "target").exists())
            child = package / "member"
            child.mkdir()
            (child / "Cargo.toml").write_text('[package]\nname = "member"\n')
            with self.assertRaisesRegex(ValueError, "current worktree"):
                self.run_task("check", ["--manifest-path", "member/Cargo.toml"])
            self.assertFalse((child / "target").exists())
            self.assertFalse(self.env_log.exists())

    def test_check_never_falls_back_to_discovery_for_empty_manifest(self):
        with contextlib.chdir(self.repo / "server-rs"):
            for args in (["--manifest-path="], ["--manifest-path"], ["--manifest-path", ""], ["-m="], ["-m"]):
                with self.subTest(args=args), self.assertRaisesRegex(ValueError, "--manifest-path"):
                    self.run_task("check", args)
            self.assertFalse(Path("target").exists())
            self.assertFalse(self.env_log.exists())

    def test_check_release_clears_inherited_cache_roots(self):
        with contextlib.chdir(self.repo / "server-rs"), patch.dict(os.environ, {"SCCACHE_BASEDIRS": "/caller"}):
            for args in (["--release"], ["-r"], ["--profile=release"], ["--profile", "dist"]):
                with self.subTest(args=args):
                    self.assertNotIn("SCCACHE_BASEDIRS", self.run_task("check", args)[0])
            self.assertEqual(self.run_task("check")[0]["SCCACHE_BASEDIRS"], "/caller")

    def test_check_rejects_external_manifest_missing_cargo_toml_nested_git_and_symlink_targets(self):
        other = self.base / "other"
        (other / "server-rs").mkdir(parents=True)
        (other / "server-rs/Cargo.toml").write_text('[workspace]\nmembers = []\n')
        with self.assertRaisesRegex(ValueError, "current worktree"):
            self.run_task("check", ["--manifest-path", str(other / "server-rs/Cargo.toml"), "-p", "af-policy", "--lib"])
        with contextlib.chdir(self.repo / "server-rs"):
            for args in (["-m", str(other / "server-rs/Cargo.toml")], [f"-m={other}/server-rs/Cargo.toml"]):
                with self.subTest(args=args), self.assertRaisesRegex(ValueError, "current worktree"):
                    self.run_task("check", args)
            self.assertFalse(Path("target").exists())
            self.assertFalse(self.env_log.exists())
        self.assertFalse((other / "server-rs/target/.af-dev-check-worktree").exists())
        self.assertFalse((other / "server-rs/target").exists())
        with contextlib.chdir(self.repo):
            with self.assertRaisesRegex(ValueError, "Cargo.toml"):
                self.run_task("check", ["-p", "af-policy", "--lib"])
            self.assertFalse((self.repo / "target").exists())
        alias = self.base / "outside-alias"
        alias.symlink_to(self.repo / "server-rs")
        with self.assertRaisesRegex(ValueError, "current worktree"):
            self.run_task("check", ["--manifest-path", str(alias / "Cargo.toml")])
        nested = self.repo / "nested-wt"
        (nested / "server-rs").mkdir(parents=True)
        (nested / ".git").write_text("gitdir: /nowhere\n")
        (nested / "server-rs/Cargo.toml").write_text('[workspace]\nmembers = []\n')
        with self.assertRaisesRegex(ValueError, "nested git worktree"):
            self.run_task("check", ["--manifest-path", str(nested / "server-rs/Cargo.toml"), "-p", "af-policy", "--lib"])
        self.assertFalse((nested / "server-rs/target").exists())
        target = self.repo / "server-rs/target"
        target.mkdir(parents=True)
        outside_build = self.base / "outside-build"
        outside_build.mkdir()
        (target / ".af-dev-check").symlink_to(outside_build)
        with self.assertRaisesRegex(ValueError, "build directory must stay inside the current worktree"):
            self.run_task("check", ["--manifest-path", str(self.repo / "server-rs/Cargo.toml"), "-p", "af-policy", "--lib"])
        (target / ".af-dev-check").unlink()
        target.rmdir()
        outside_target = self.base / "outside-target"
        outside_target.mkdir()
        target.symlink_to(outside_target)
        with self.assertRaisesRegex(ValueError, "worktree"):
            self.run_task("check", ["--manifest-path", str(self.repo / "server-rs/Cargo.toml"), "-p", "af-policy", "--lib"])
        self.assertFalse((outside_target / ".af-dev-check-worktree").exists())
        target.unlink()
        outside_sub = other / "sub"
        outside_sub.mkdir(parents=True)
        (other / "Cargo.toml").write_text('[workspace]\nmembers = []\n')
        link_dir = self.repo / "server-rs/link"
        link_dir.symlink_to(outside_sub)
        with self.assertRaisesRegex(ValueError, "current worktree"):
            self.run_task("check", ["--manifest-path", str(link_dir / "../Cargo.toml"), "-p", "af-policy", "--lib"])
        self.assertFalse((other / "target").exists())
        link_dir.unlink()
        with self.assertRaisesRegex(ValueError, "existing Cargo.toml"):
            self.run_task("check", ["--manifest-path", str(self.repo / "server-rs/missing/Cargo.toml"), "-p", "af-policy", "--lib"])
        self.assertFalse((self.repo / "server-rs/target").exists())
        nested_target = nested / "target"
        nested_target.mkdir()
        target.symlink_to(nested_target)
        with self.assertRaisesRegex(ValueError, "nested git worktree"):
            self.run_task("check", ["--manifest-path", str(self.repo / "server-rs/Cargo.toml"), "-p", "af-policy", "--lib"])
        self.assertFalse((nested_target / ".af-dev-check-worktree").exists())
        target.unlink()
        link_out = self.repo / "server-rs/link-out"
        link_out.symlink_to(outside_target)
        with self.assertRaisesRegex(ValueError, "current worktree"):
            self.run_task("check", ["--manifest-path", str(self.repo / "server-rs/Cargo.toml"),
                                    "--target-dir", str(link_out / "t"), "-p", "af-policy", "--lib"])
        self.assertFalse((outside_target / "t").exists())
        for key in ("CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR"):
            with self.subTest(key=key), patch.dict(os.environ, {key: str(link_out / "t")}), \
                    contextlib.chdir(self.repo / "server-rs"), self.assertRaisesRegex(ValueError, "current worktree"):
                self.run_task("check")
            self.assertFalse((outside_target / "t").exists())
        link_out.unlink()
        with contextlib.chdir(self.repo / "server-rs"), patch.dict(os.environ, {
            "CARGO_TARGET_DIR": "fallback", "CARGO_BUILD_TARGET_DIR": "other",
        }):
            data, _ = self.run_task("check", ["-mCargo.toml", "--target-dir=chosen"])
            self.assertEqual(data["_argv"], ["--manifest-path", str(Path.cwd() / "Cargo.toml")])
            chosen = Path.cwd() / "chosen"
            self.assertTrue((chosen / ".af-dev-check-worktree").is_file())
            self.assertEqual(data["CARGO_TARGET_DIR"], str(chosen))
            self.assertEqual(data["CARGO_BUILD_BUILD_DIR"], str(chosen / ".af-dev-check"))
            self.assertFalse(Path("fallback").exists())
            self.assertFalse(Path("other").exists())

    def test_macos_server_builds_skip_the_debug_strip_step(self):
        names = ("CARGO_PROFILE_DEV_STRIP", "CARGO_PROFILE_TEST_STRIP")
        for platform, off, task, expected in (
            ("darwin", {}, "server", "false"), ("darwin", {}, "server-check", "false"),
            ("darwin", {}, "build", "false"), ("darwin", {}, "check", "false"),
            ("linux", {}, "server", None), ("darwin", {}, "gpui", None),
            ("darwin", {"AF_LINKER_OFF": "1"}, "server", None),
            ("darwin", {API["CLASS_B_ENV"]: "1"}, "server", None),
            ("darwin", {API["CLASS_B_ALT_ENV"]: "1"}, "server", None),
        ):
            args = (["--manifest-path", str(self.repo / "server-rs/Cargo.toml"), "-p", "af-policy", "--lib"]
                    if task == "check" else [])
            with self.subTest(platform=platform, off=off, task=task), patch.dict(os.environ, off), \
                    patch.object(sys, "platform", platform):
                data, _ = self.run_task(task, args)
                self.assertEqual([data.get(name) for name in names], [expected, expected])
        with patch.object(sys, "platform", "darwin"), patch.dict(os.environ, {
            "CARGO_PROFILE_DEV_STRIP": "debuginfo", "CARGO_PROFILE_TEST_STRIP": "symbols",
        }):
            data, _ = self.run_task("server")
            self.assertEqual([data.get(name) for name in names], ["debuginfo", "symbols"])

    def test_leaf_incremental_injects_quoted_config_for_explicit_packages(self):
        with patch.dict(os.environ, {"AF_LEAF_INCREMENTAL": "1", "CARGO_INCREMENTAL": "0", "CARGO_BUILD_INCREMENTAL": "1"}):
            env, _ = self.run_task("server-check", ["-p", "af-policy", "--package=af-redact@0.1.0", "--", "-p", "ignored"])
            self.assertNotIn("CARGO_INCREMENTAL", env)
            self.assertNotIn("CARGO_BUILD_INCREMENTAL", env)
            self.assertEqual(env["CARGO_PROFILE_DEV_INCREMENTAL"], "false")
            self.assertEqual(env["CARGO_PROFILE_TEST_INCREMENTAL"], "false")
            self.assertEqual(env["_argv"], [
                "--config", 'profile.dev.package."af-policy".incremental=true',
                "--config", 'profile.test.package."af-policy".incremental=true',
                "--config", 'profile.dev.package."af-redact".incremental=true',
                "--config", 'profile.test.package."af-redact".incremental=true',
                "-p", "af-policy", "--package=af-redact@0.1.0", "--", "-p", "ignored",
            ])
            env_eq, _ = self.run_task("server-check", ["-p=af-policy", "-p", "af-redact:0.1.0"])
            self.assertEqual(env_eq["_argv"], [
                "--config", 'profile.dev.package."af-policy".incremental=true',
                "--config", 'profile.test.package."af-policy".incremental=true',
                "--config", 'profile.dev.package."af-redact".incremental=true',
                "--config", 'profile.test.package."af-redact".incremental=true',
                "-p=af-policy", "-p", "af-redact:0.1.0",
            ])
            env_glob, _ = self.run_task("server-check", ["-p", "af-*", "--package", "https://example.com/p#foo"])
            self.assertEqual(env_glob["_argv"], [
                "--features", "af-desk-server/test-support",
                "-p", "af-*", "--package", "https://example.com/p#foo",
            ])
            env_build, _ = self.run_task("build", ["-p", "af-policy"])
            self.assertEqual(env_build["_argv"], ["-p", "af-policy"])
            check_args = ["--manifest-path", str(self.repo / "server-rs/Cargo.toml"), "-p", "af-policy", "--lib"]
            env_check, _ = self.run_task("check", check_args)
            self.assertEqual(env_check["_argv"], [
                "--config", 'profile.dev.package."af-policy".incremental=true',
                "--config", 'profile.test.package."af-policy".incremental=true',
                *check_args,
            ])
        with patch.dict(os.environ, {"AF_LEAF_INCREMENTAL": "0"}):
            env_off, _ = self.run_task("server-check", ["-p", "af-policy"])
            self.assertEqual(env_off["_argv"], ["-p", "af-policy"])

    def test_rust_nightly_fail_closed_and_inserts_toolchain_and_threads(self):
        rustup = self.bin_dir / "rustup"
        rustc = self.bin_dir / "rustc"
        rustc.write_text("#!/bin/sh\necho 'host: aarch64-apple-darwin'\n")
        rustc.chmod(0o755)
        rustup.write_text("#!/bin/sh\necho 'stable-aarch64-apple-darwin (active, default)'\necho 'nightly-2026-01-15-aarch64-apple-darwin'\n")
        rustup.chmod(0o755)
        with patch.dict(os.environ, {"AF_RUST_NIGHTLY": "1"}):
            with self.assertRaisesRegex(ValueError, "rustup toolchain install nightly"):
                self.run_task("server-check", ["-p", "af-policy"])
            with self.assertRaisesRegex(ValueError, r"\+toolchain"):
                self.run_task("server-check", ["+stable", "-p", "af-policy"])
            with patch.dict(os.environ, {"RUSTUP_TOOLCHAIN": "stable"}), \
                    self.assertRaisesRegex(ValueError, "RUSTUP_TOOLCHAIN"):
                self.run_task("server-check", ["-p", "af-policy"])
            env_rel, _ = self.run_task("server-check", ["--release", "-p", "af-policy"])
            self.assertNotIn("RUSTFLAGS", env_rel)
            env_short_rel, _ = self.run_task("server-check", ["-r", "-p", "af-policy"])
            self.assertNotIn("RUSTFLAGS", env_short_rel)
            env_dist, _ = self.run_task("server-check", ["--profile", "dist", "-p", "af-policy"])
            self.assertNotIn("RUSTFLAGS", env_dist)
        rustup.write_text(
            "#!/bin/sh\n"
            "echo 'stable-aarch64-apple-darwin (active, default)'\n"
            "echo 'nightly-aarch64-apple-darwin'\n"
            "echo 'nightly-2026-01-15-aarch64-apple-darwin'\n"
        )
        rustup.chmod(0o755)
        fake_cargo = self.bin_dir / "cargo"
        fake_cargo.write_text(
            f"#!{sys.executable}\n"
            "import json, os, pathlib, sys\n"
            "if len(sys.argv) >= 2 and sys.argv[1].startswith('+') and sys.argv[-1] == '-V':\n"
            "    print(f'cargo 1.0 ({sys.argv[1]})')\n"
            "    sys.exit(0)\n"
            "pathlib.Path(os.environ['AF_TEST_ENV_LOG']).write_text("
            "json.dumps({'argv': sys.argv[1:], 'rustflags': os.environ.get('RUSTFLAGS', ''), "
            "'encoded': os.environ.get('CARGO_ENCODED_RUSTFLAGS'), "
            "'wrapper': os.environ.get('RUSTC_WRAPPER')}))\n"
        )
        fake_cargo.chmod(0o755)
        nightly_tasks = {"server-check": ("rust", "server-rs", [str(fake_cargo), "check", "--locked", "--tests"])}
        with patch.dict(API, TASKS=nightly_tasks), \
                patch.dict(os.environ, {"AF_RUST_NIGHTLY": "1", "AF_LEAF_INCREMENTAL": "1", "CARGO_BUILD_JOBS": "12"}):
            data, _ = self.run_task("server-check", ["-p", "af-policy"])
            self.assertEqual(data["argv"], [
                "+nightly", "check", "--locked", "--tests",
                "--config", 'profile.dev.package."af-policy".incremental=true',
                "--config", 'profile.test.package."af-policy".incremental=true',
                "-p", "af-policy",
            ])
            self.assertEqual(data["rustflags"], "-Zthreads=8")
            self.assertIsNone(data["encoded"])
        with patch.dict(API, TASKS=nightly_tasks), \
                patch.dict(os.environ, {"AF_RUST_NIGHTLY": "1", "AF_RUST_NIGHTLY_TOOLCHAIN": "nightly-2026-01-15",
                                        "CARGO_BUILD_JOBS": "4", "RUSTFLAGS": "-Dwarnings"}):
            data, _ = self.run_task("server-check", ["-p", "af-policy"])
            self.assertEqual(data["argv"], ["+nightly-2026-01-15", "check", "--locked", "--tests", "-p", "af-policy"])
            self.assertEqual(data["rustflags"], "-Dwarnings -Zthreads=4")
        with patch.dict(API, TASKS=nightly_tasks), \
                patch.dict(os.environ, {"AF_RUST_NIGHTLY": "1", "CARGO_BUILD_JOBS": "4", "RUSTFLAGS": "-Dwarnings -Zthreads=2"}):
            data, _ = self.run_task("server-check", ["-p", "af-policy"])
            self.assertEqual(data["rustflags"], "-Dwarnings -Zthreads=2")
        with patch.dict(API, TASKS=nightly_tasks), \
                patch.dict(os.environ, {"AF_RUST_NIGHTLY": "1", "CARGO_BUILD_JOBS": "4", "CARGO_ENCODED_RUSTFLAGS": "-Dwarnings"}):
            data, _ = self.run_task("server-check", ["-p", "af-policy"])
            self.assertEqual(data["encoded"], "-Dwarnings\x1f-Zthreads=4")
        with patch.dict(API, TASKS=nightly_tasks), \
                patch.dict(os.environ, {"AF_RUST_NIGHTLY": "1", "CARGO_BUILD_JOBS": "4", "CARGO_ENCODED_RUSTFLAGS": "-Dwarnings\x1f-Zthreads=2"}):
            data, _ = self.run_task("server-check", ["-p", "af-policy"])
            self.assertEqual(data["encoded"], "-Dwarnings\x1f-Zthreads=2")
        with patch.dict(API, TASKS=nightly_tasks), \
                patch.dict(os.environ, {"AF_RUST_NIGHTLY": "1", "AF_RUST_NIGHTLY_TOOLCHAIN": "nightly-2026-02-01"}):
            with self.assertRaisesRegex(ValueError, "rustup toolchain install nightly-2026-02-01"):
                self.run_task("server-check", ["-p", "af-policy"])
        rustc.write_text("#!/bin/sh\nexit 1\n")
        rustc.chmod(0o755)
        with patch.dict(API, TASKS=nightly_tasks), \
                patch.dict(os.environ, {"AF_RUST_NIGHTLY": "1"}):
            with self.assertRaisesRegex(ValueError, "rustup toolchain install nightly"):
                self.run_task("server-check", ["-p", "af-policy"])

    def test_nightly_toolchain_version_change_invalidates_pass_cache(self):
        repo = self.base / "nightly-fp-repo"
        (repo / "server-rs").mkdir(parents=True)
        (repo / "server-rs" / "Cargo.toml").write_text('[workspace]\nmembers = []\n')
        git(repo, "init", "-q", "-b", "main")
        git(repo, "add", "-A")
        git(repo, "commit", "-q", "-m", "base")
        ver_file = self.base / "nightly-version"
        ver_file.write_text("rustc 1.98.0-nightly (aaa)\n")
        rustc = self.bin_dir / "rustc"
        rustc.write_text(
            "#!/bin/sh\n"
            "if [ \"$1\" = '+nightly' ]; then\n"
            f"  cat {ver_file}\n"
            "else\n"
            "  echo 'rustc 1.101.0 (stable)'\n"
            "fi\n"
        )
        rustc.chmod(0o755)
        cargo = self.bin_dir / "cargo"
        cargo.write_text(
            "#!/bin/sh\n"
            "if [ \"$1\" = '+nightly' ]; then\n"
            f"  echo \"cargo $(cat {ver_file})\"\n"
            "else\n"
            "  echo 'cargo 1.101.0 (stable)'\n"
            "fi\n"
        )
        cargo.chmod(0o755)
        with patch.dict(API, ROOT=repo, READS={"server": ("server-rs",)},
                        TOOLCHAINS={"server": [["rustc", "-vV"], ["cargo", "-V"]]},
                        TASKS={"server": ("rust", "server-rs", ["cargo", "test", "--locked"])}):
            with patch.dict(os.environ, {"AF_RUST_NIGHTLY": "1"}):
                key_a = API["fingerprint"]("server", [])
                ver_file.write_text("rustc 1.98.0-nightly (bbb)\n")
                key_b = API["fingerprint"]("server", [])
                self.assertNotEqual(key_a, key_b)

    def test_volatile_env_narrowed_and_sccache_toggle_invalidates_pass_cache(self):
        repo = self.base / "fp-repo"
        (repo / "app").mkdir(parents=True)
        (repo / "app" / "a.ts").write_text("a")
        git(repo, "init", "-q", "-b", "main")
        git(repo, "add", "-A")
        git(repo, "commit", "-q", "-m", "base")
        with patch.dict(API, ROOT=repo, READS={"trial": ("app",)},
                        TASKS={"trial": ("client", None, ["true"])}):
            base_key = API["fingerprint"]("trial", [])
            for name in ("SCCACHE_DIR", "SCCACHE_CACHE_SIZE", "SCCACHE_IDLE_TIMEOUT",
                         "SCCACHE_LOG", "SCCACHE_ERROR_LOG", "SCCACHE_SERVER_PORT",
                         "CARGO_PROFILE_DEV_CODEGEN_UNITS", "CARGO_PROFILE_TEST_CODEGEN_UNITS",
                         "CARGO_PROFILE_DEV_INCREMENTAL", "CARGO_PROFILE_TEST_INCREMENTAL"):
                with self.subTest(volatile=name), patch.dict(os.environ, {name: "changed"}):
                    self.assertEqual(API["fingerprint"]("trial", []), base_key)
            for name in ("RUSTC_WRAPPER", "AF_SCCACHE_OFF", "AF_RUST_NIGHTLY",
                         "AF_RUST_NIGHTLY_TOOLCHAIN", API["CLASS_B_ENV"], API["CLASS_B_ALT_ENV"]):
                with self.subTest(keyed=name), patch.dict(os.environ, {name: "1"}):
                    self.assertNotEqual(API["fingerprint"]("trial", []), base_key)
            out1, out2 = io.StringIO(), io.StringIO()
            with contextlib.redirect_stderr(out1):
                self.assertEqual(RUN("trial", [], 0, False, self.locks), 0)
            self.assertFalse(json.loads(out1.getvalue())["cached"])
            with patch.dict(os.environ, {"AF_SCCACHE_OFF": "1"}), contextlib.redirect_stderr(out2):
                self.assertEqual(RUN("trial", [], 0, False, self.locks), 0)
            self.assertFalse(json.loads(out2.getvalue())["cached"])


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

    def test_server_tests_get_the_feature_only_when_the_server_crate_is_selected(self):
        for crate in ("af-desk-server", "af-desk-db"):
            (self.root / "server-rs" / crate).mkdir(parents=True)
            (self.root / "server-rs" / crate / "Cargo.toml").write_text(f'[package]\nname = "{crate}"\n')
        (self.root / "server-rs/Cargo.toml").write_text('[workspace]\nmembers = ["af-desk-*"]\n')
        feature = ["--features", "af-desk-server/test-support"]
        for args, extra in [
            ([], feature),
            (["--workspace"], feature),
            (["-p", "af-desk-server", "--lib"], feature),
            (["-p", "af-desk-db", "-paf-desk-server", "--lib"], feature),
            (["--package=af-desk-*", "--lib"], feature),
            (["-p", "af-desk-db", "--lib"], []),
            (["-p", "af-desk-db", "--", "-p", "af-desk-server"], []),
            (["--workspace", "--exclude", "af-desk-server"], []),
            (["--manifest-path", "af-desk-db/Cargo.toml", "--lib"], []),
            (["--manifest-path=af-desk-server/Cargo.toml", "--lib"], feature),
            (["--manifest-path", "Cargo.toml"], feature),
            (["--manifest-path", "af-desk-db/Cargo.toml", "--workspace"], feature),
            (["-p", "path+file:///x/server-rs/crates/af-desk-server#0.1.0"], feature),
            (["-p", "path+file:///x/renamed#af-desk-server@0.1.0"], feature),
            (["-p", "path+file:///x/af-desk-server#af-desk-db@0.1.0"], []),
            (["-p", "af-desk-server@0.1.0"], feature),
        ]:
            with self.subTest(args=args), contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(RUN("server", args, 0, False, self.folder), 0)
                self.assertEqual(json.loads(self.cargo_log.read_text())["args"], ["test", "--locked", *extra, *args])

    def test_select_server_steps_maps_custom_lib_path_crates_and_roots(self):
        ws = self.root / "server-rs"
        core_dir = ws / "crates/af-desk-core"
        routes_dir = ws / "crates/af-desk-routes"
        server_dir = ws / "crates/af-desk-server"
        for d in (core_dir, routes_dir, server_dir / "src/features/af_cli", server_dir / "src/routes_batch3"):
            d.mkdir(parents=True)
        (ws / "Cargo.toml").write_text(
            '[workspace]\nmembers = ["crates/af-desk-core", "crates/af-desk-routes", "crates/af-desk-server"]\n'
        )
        (core_dir / "Cargo.toml").write_text(
            '[package]\nname = "af-desk-core"\n[lib]\nname = "af_desk_core"\npath = "../af-desk-server/src/core_root.rs"\n'
        )
        (routes_dir / "Cargo.toml").write_text(
            '[package]\nname = "af-desk-routes"\n[lib]\nname = "af_desk_routes"\npath = "../af-desk-server/src/routes3_root.rs"\n'
            '[dependencies]\naf-desk-core = { path = "../af-desk-core" }\n'
        )
        (server_dir / "Cargo.toml").write_text(
            '[package]\nname = "af-desk-server"\n[dependencies]\naf-desk-routes = { path = "../af-desk-routes" }\n'
        )
        (server_dir / "src/core_root.rs").write_text("pub mod auth;\n")
        (server_dir / "src/auth.rs").write_text("#[test]\nfn checks_auth() {}\n")
        (server_dir / "src/routes3_root.rs").write_text(
            "pub use af_desk_core::auth;\npub mod features {\n    pub mod af_cli;\n}\npub mod routes_batch3;\n"
        )
        (server_dir / "src/features/af_cli/mod.rs").write_text("#[test]\nfn runs_cli() {}\n")
        (server_dir / "src/routes_batch3/mod.rs").write_text("pub mod room_summary;\n")
        (server_dir / "src/routes_batch3/room_summary.rs").write_text("#[test]\nfn summarizes() {}\n")
        (server_dir / "src/lib.rs").write_text("pub use af_desk_routes::auth;\n")

        auth_sel = API["select_server_steps"](["server-rs/crates/af-desk-server/src/auth.rs"])
        self.assertEqual(auth_sel["unmatched"], [])
        self.assertEqual(
            auth_sel["steps"][0],
            ("server-check", ["-p", "af-desk-core", "-p", "af-desk-routes", "-p", "af-desk-server"]),
        )
        self.assertIn(("server", ["-p", "af-desk-core", "--lib", "--", "auth::"]), auth_sel["steps"])

        route_sel = API["select_server_steps"](["server-rs/crates/af-desk-server/src/routes_batch3/room_summary.rs"])
        self.assertEqual(route_sel["unmatched"], [])
        self.assertEqual(route_sel["steps"][0], ("server-check", ["-p", "af-desk-routes", "-p", "af-desk-server"]))
        self.assertIn(
            ("server", ["-p", "af-desk-routes", "--lib", "--", "routes_batch3::room_summary::"]),
            route_sel["steps"],
        )

        cli_sel = API["select_server_steps"](["server-rs/crates/af-desk-server/src/features/af_cli/mod.rs"])
        self.assertEqual(cli_sel["unmatched"], [])
        self.assertIn(("server", ["-p", "af-desk-routes", "--lib", "--", "features::af_cli::"]), cli_sel["steps"])

        root_sel = API["select_server_steps"](["server-rs/crates/af-desk-server/src/core_root.rs"])
        self.assertEqual(root_sel["unmatched"], [])
        self.assertIn("server-rs/crates/af-desk-server/src/core_root.rs", root_sel["full_reasons"])
        self.assertEqual(
            root_sel["steps"][0],
            ("server-check", ["-p", "af-desk-core", "-p", "af-desk-routes", "-p", "af-desk-server"]),
        )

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
            ["-p", "desk-gpui", "--test", "file_read_boundary_real_server_journey", "--no-run"],
            ["-p", "desk-gpui", "--test", "work_items_real_server_journey", "--no-run"],
            ["-p", "desk-gpui", "--test", "factory_incidents_layout", "--no-run"],
            ["-p", "desk-gpui", "--features", "gallery-observe", "--test", "usage_overlay_real_server_journey"],
            ["-p", "desk-gpui", "--features=desk-gpui/gallery-observe", "--bin", "desk-gpui"],
            ["-p", "desk-gpui", "--tests"],
            ["-p", "desk-gpui"],
            [],
        ]
        for args in cases:
            with self.subTest(args=args):
                self.assertEqual(self.run_gpui(args), 0)
                patched = self.patch_log.read_text().splitlines()
                self.assertEqual(len(patched), 1)
                recorded = json.loads(self.cargo_log.read_text())
                argv = recorded["args"]
                flags = argv[:argv.index("--")] if "--" in argv else argv
                self.assertEqual(argv[:2], ["test", "--locked"])
                self.assertEqual(flags[flags.index("--features") + 1], "desk-gpui/gallery-observe")
                dest = json.loads(flags[flags.index("--config") + 1][len("paths="):])[0]
                expected_dest = Path(os.path.realpath(self.root)) / "experiments/desk-gpui/target/dev-check-gpui-observe"
                self.assertEqual(dest, str(expected_dest))
                if args:
                    self.assertEqual(argv[-len(args):], args)
                self.assertEqual(recorded["paths_exists"], {dest: True})
                self.assertTrue(Path(dest).exists())

    def test_gpui_observe_fixed_path_reuses_and_rebuilds_on_change_or_corruption(self):
        self.patch_script.write_text(
            "#!/bin/sh\n"
            "set -eu\n"
            'SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)\n'
            'PATCH=${GPUI_OBSERVE_PATCH:-"$SCRIPT_DIR/gpui-observe.patch"}\n'
            '[ -f "$PATCH" ] || { echo "missing patch" >&2; exit 2; }\n'
            'mkdir -p "$1/src"\n'
            'printf \'[package]\\nname = "gpui"\\n\' > "$1/Cargo.toml"\n'
            'cp "$PATCH" "$1/src/lib.rs"\n'
            'ln -s Cargo.toml "$1/link"\n'
            'printf \'%s\\n\' "$1" >> "$FAKE_PATCH_LOG"\n'
        )
        self.patch_script.chmod(0o755)
        args = ["-p", "desk-gpui", "--test", "settings_pane_layout", "--no-run"]
        dest = Path(os.path.realpath(self.root)) / "experiments/desk-gpui/target/dev-check-gpui-observe"
        toml, lib, link = dest / "Cargo.toml", dest / "src" / "lib.rs", dest / "link"
        pin = 1_000_000_000
        self.assertEqual(self.run_gpui(args), 0)
        self.assertEqual(lib.read_text(), "dummy\n")
        os.utime(toml, ns=(pin, pin))
        self.assertEqual(self.run_gpui(args), 0)
        self.assertEqual(toml.stat().st_mtime_ns, pin)
        self.assertEqual([p.name for p in dest.parent.glob(f".{dest.name}.tmp-*")], [])
        self.patch_file.write_text("v2\n")
        self.assertEqual(self.run_gpui(args), 0)
        self.assertEqual(lib.read_text(), "v2\n")
        self.assertNotEqual(toml.stat().st_mtime_ns, pin)
        os.utime(toml, ns=(pin, pin))
        link.unlink()
        link.symlink_to("other")
        self.assertEqual(self.run_gpui(args), 0)
        self.assertEqual(os.readlink(link), "Cargo.toml")
        self.assertNotEqual(toml.stat().st_mtime_ns, pin)
        os.utime(toml, ns=(pin, pin))
        toml.unlink()
        self.assertEqual(self.run_gpui(args), 0)
        self.assertTrue(toml.is_file())
        self.assertNotEqual(toml.stat().st_mtime_ns, pin)
        os.utime(toml, ns=(pin, pin))
        self.patch_file.unlink()
        with self.assertRaises(ValueError):
            self.run_gpui(args)
        self.assertFalse(self.cargo_log.exists())
        self.assertEqual(toml.stat().st_mtime_ns, pin)
        self.assertEqual(lib.read_text(), "v2\n")
        self.patch_file.write_text("v2\n")
        with lock_handle(dest.with_name(f"{dest.name}.lock")) as holder:
            fcntl.flock(holder, fcntl.LOCK_EX)
            err = io.StringIO()
            with patch.object(API["sys"], "platform", "darwin"), contextlib.redirect_stderr(err):
                with patch.dict(API, admit=lambda *_, **__: self.fail("took a Rust slot while waiting")):
                    self.assertEqual(RUN("gpui", args, 0, False, self.folder), 75)
        self.assertEqual(json.loads(err.getvalue())["waiting_for"], "gpui-observe")
        self.assertFalse(self.cargo_log.exists())
        elsewhere = self.root.parent / "elsewhere"
        elsewhere.mkdir()
        shutil.rmtree(dest)
        dest.symlink_to(elsewhere)
        with self.assertRaises(ValueError):
            self.run_gpui(args)
        self.assertFalse(self.cargo_log.exists())
        self.assertTrue(dest.is_symlink())
        self.assertEqual(list(elsewhere.iterdir()), [])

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
        feature = ["--features", "desk-gpui/test-support"]
        for args in [
            ["-p", "desk-gpui", "--test", "mention_bubble_layout", "--no-run"],
            ["-p", "desk-gpui", "--test=mention_bubble_layout", "--no-run"],
            ["-p", "desk-gpui", "--lib", "--", "--features", "gallery-observe"],
            ["--workspace", "--exclude", "desk-gpui"],
            ["-p", "desk-gpui", "--lib"],
            ["--lib"],
            ["-p", "desk-protocol"],
            ["--help"],
        ]:
            with self.subTest(args=args):
                self.assertEqual(self.run_gpui(args), 0)
                self.assertFalse(self.patch_log.exists())
                extra = [] if args in (["--workspace", "--exclude", "desk-gpui"], ["-p", "desk-protocol"]) else feature
                self.assertEqual(json.loads(self.cargo_log.read_text())["args"], ["test", "--locked", *extra, *args])
        args = ["-p", "desk-gpui", "--test", "settings_pane_layout", "--no-run"]
        self.assertEqual(self.run_gpui(args, platform="linux"), 0)
        self.assertFalse(self.patch_log.exists())
        self.assertEqual(json.loads(self.cargo_log.read_text())["args"], ["test", "--locked", *feature, *args])


class MetricsTests(unittest.TestCase):
    UNSHIP_TRIGGER = "Remove local dev-check metrics tests when native Cargo timing telemetry replaces dev-check.py."

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.base = Path(self.temp.name)
        self.metrics = self.base / "state" / "dev-check-metrics" / "0123456789abcdef"

    def _ts(self, day_text, hour=12):
        return int(time.mktime(time.strptime(f"{day_text} {hour:02d}:00:00", "%Y-%m-%d %H:%M:%S")))

    def test_whitelist_drops_commands_paths_prompts_and_unknown_reasons(self):
        ts = self._ts("2026-12-30")
        ok = RECORD_METRIC({
            "event": "af-dev-check",
            "timestamp": ts,
            "task": "server",
            "exit": 75,
            "pressure": -1,
            "wait_s": 60.0124,
            "run_s": float("nan"),
            "cpu_s": float("inf"),
            "waiting_for": "/Users/secret/prompt-token",
            "args": ["cargo", "test", "secret"],
            "cwd": "/Users/secret/worktree",
            "prompt": "do not persist",
            "env": {"API_KEY": "sk-secret"},
        }, target_dir=self.metrics)
        self.assertTrue(ok)
        day_file = self.metrics / "2026-12-30.jsonl"
        text = day_file.read_text(encoding="utf-8")
        self.assertNotIn("secret", text)
        self.assertNotIn("prompt", text)
        self.assertNotIn("cargo", text)
        rec = json.loads(text)
        self.assertEqual(rec["waiting_for"], "other")
        self.assertEqual(rec["lane"], "rust")
        self.assertEqual(rec["wait_s"], 60.012)
        self.assertNotIn("pressure", rec)
        self.assertNotIn("run_s", rec)
        self.assertNotIn("cpu_s", rec)
        self.assertEqual(os.stat(day_file).st_mode & 0o777, 0o600)
        self.assertEqual(os.stat(self.metrics).st_mode & 0o777, 0o700)
        self.assertFalse(RECORD_METRIC({"timestamp": ts, "task": "trial"}, target_dir=self.metrics))
        for flag in ("AF_DEV_CHECK_METRICS_OFF", "AFDESK_B_OFF", "AF_B_OFF"):
            with patch.dict(os.environ, {flag: "1"}), patch.dict(API, metrics_dir=lambda: self.fail("metrics_dir called")):
                self.assertFalse(RECORD_METRIC({"timestamp": ts, "task": "server", "exit": 0, "wait_s": 0.1}))

    def test_concurrent_writes_preserve_valid_jsonl_lines(self):
        ts = self._ts("2026-12-30")
        worker_code = (
            "import pathlib, runpy, sys\n"
            "rec = runpy.run_path(sys.argv[1])['record_metric']\n"
            "target = pathlib.Path(sys.argv[2])\n"
            "ts = int(sys.argv[3])\n"
            "idx = int(sys.argv[4])\n"
            "ok1 = rec({'timestamp': ts, 'task': 'server', 'cached': False, 'exit': 0, 'wait_s': float(idx), 'run_s': 10.0}, target_dir=target)\n"
            "ok2 = rec({'timestamp': ts, 'task': 'gpui', 'cached': False, 'exit': 0, 'wait_s': float(idx), 'run_s': 12.0}, target_dir=target)\n"
            "sys.exit(0 if (ok1 and ok2) else 1)\n"
        )
        procs = [
            subprocess.Popen([sys.executable, "-c", worker_code, str(SCRIPT), str(self.metrics), str(ts), str(i)])
            for i in range(4)
        ]
        self.assertEqual([proc.wait(timeout=10) for proc in procs], [0, 0, 0, 0])
        lines = (self.metrics / "2026-12-30.jsonl").read_text(encoding="utf-8").splitlines()
        self.assertEqual(len(lines), 8)
        parsed = [json.loads(line) for line in lines]
        self.assertEqual(sum(1 for item in parsed if item["task"] == "server"), 4)
        self.assertEqual(sum(1 for item in parsed if item["task"] == "gpui"), 4)

    def test_write_errors_and_symlinks_are_nonfatal(self):
        ts = self._ts("2026-12-30")
        state = self.base / "state"
        parent = state / "dev-check-metrics"
        parent.mkdir(parents=True, mode=0o700)
        os.chmod(parent, 0o700)
        blocker = parent / "blocker"
        blocker.write_text("file")
        self.assertFalse(RECORD_METRIC({"timestamp": ts, "task": "server", "exit": 0, "wait_s": 0.1},
                                       target_dir=blocker))
        real_dir = self.base / "real"
        real_dir.mkdir(mode=0o700)
        os.chmod(real_dir, 0o700)
        link_dir = parent / "link"
        link_dir.symlink_to(real_dir)
        self.assertFalse(RECORD_METRIC({"timestamp": ts, "task": "server", "exit": 0, "wait_s": 0.1},
                                       target_dir=link_dir))
        self.metrics.mkdir(mode=0o700)
        os.chmod(self.metrics, 0o700)
        self.assertTrue(RECORD_METRIC({"timestamp": ts, "task": "server", "exit": 0, "wait_s": 0.1},
                                      target_dir=self.metrics))
        outside = self.base / "outside.jsonl"
        outside.write_text("", encoding="utf-8")
        sym_day = self.metrics / "2026-12-29.jsonl"
        sym_day.symlink_to(outside)
        self.assertFalse(RECORD_METRIC({"timestamp": self._ts("2026-12-29"), "task": "server", "exit": 0, "wait_s": 0.1},
                                       target_dir=self.metrics))
        self.assertEqual(outside.read_text(encoding="utf-8"), "")
        with self.assertRaises(OSError):
            API["_read_day_lines"](sym_day)
        hard_target = self.base / "hard.jsonl"
        hard_target.write_text("", encoding="utf-8")
        os.chmod(hard_target, 0o600)
        hard_day = self.metrics / "2026-12-28.jsonl"
        os.link(hard_target, hard_day)
        self.assertFalse(RECORD_METRIC({"timestamp": self._ts("2026-12-28"), "task": "server", "exit": 0, "wait_s": 0.1},
                                       target_dir=self.metrics))
        self.assertEqual(hard_target.read_text(encoding="utf-8"), "")
        wide_day = self.metrics / "2026-12-27.jsonl"
        wide_day.write_text("", encoding="utf-8")
        os.chmod(wide_day, 0o644)
        self.assertFalse(RECORD_METRIC({"timestamp": self._ts("2026-12-27"), "task": "server", "exit": 0, "wait_s": 0.1},
                                       target_dir=self.metrics))
        self.assertEqual(wide_day.read_text(encoding="utf-8"), "")
        self.assertFalse(RECORD_METRIC({"timestamp": 10**20, "task": "server", "exit": 0, "wait_s": 0.1},
                                       target_dir=self.metrics))
        output = io.StringIO()
        with patch.dict(API, record_metric=lambda entry: RECORD_METRIC(entry, target_dir=blocker)), \
                contextlib.redirect_stderr(output):
            API["report"](task="server", lane="rust", cached=True, exit=0, wait_s=0.05)
        self.assertEqual(json.loads(output.getvalue())["cached"], True)
        real_state = self.base / "real-state"
        real_state.mkdir(mode=0o700)
        link_state = self.base / "link-state"
        link_state.symlink_to(real_state)
        with patch.dict(os.environ, AGENT_FLOW_STATE_ROOT=str(link_state)):
            resolved = API["metrics_dir"]()
        self.assertIsNotNone(resolved)
        self.assertTrue(RECORD_METRIC({"timestamp": ts, "task": "server", "exit": 0, "wait_s": 0.1},
                                      target_dir=resolved))

    def test_append_does_not_block_on_external_flock(self):
        self.metrics.parent.mkdir(parents=True, mode=0o700)
        os.chmod(self.metrics.parent, 0o700)
        self.metrics.mkdir(mode=0o700)
        os.chmod(self.metrics, 0o700)
        day_file = self.metrics / "2026-12-30.jsonl"
        day_file.write_text("", encoding="utf-8")
        os.chmod(day_file, 0o600)
        ts = self._ts("2026-12-30")
        with day_file.open("r+b") as holder:
            fcntl.flock(holder, fcntl.LOCK_EX)
            started = time.monotonic()
            ok = RECORD_METRIC({"timestamp": ts, "task": "server", "exit": 0, "wait_s": 0.2}, target_dir=self.metrics)
            elapsed = time.monotonic() - started
        self.assertTrue(ok)
        self.assertLess(elapsed, 0.5)

    def test_metrics_dir_stays_outside_repo_and_is_shared_across_worktrees(self):
        fake_state = self.base / "state"
        repo_main = self.base / "repo"
        wt_a = self.base / "wt-a"
        wt_b = self.base / "wt-b"
        subprocess.run(["git", "init", str(repo_main)], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["git", "-C", str(repo_main), "-c", "user.name=t", "-c", "user.email=t@t",
                        "commit", "--allow-empty", "-m", "init"], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["git", "-C", str(repo_main), "worktree", "add", "-b", "a", str(wt_a)],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        subprocess.run(["git", "-C", str(repo_main), "worktree", "add", "-b", "b", str(wt_b)],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        with patch.dict(os.environ, AGENT_FLOW_STATE_ROOT=str(fake_state)), patch.dict(API, ROOT=wt_a):
            dir_a = API["metrics_dir"]()
        with patch.dict(os.environ, AGENT_FLOW_STATE_ROOT=str(fake_state)), patch.dict(API, ROOT=wt_b):
            dir_b = API["metrics_dir"]()
        self.assertIsNotNone(dir_a)
        self.assertEqual(dir_a, dir_b)
        with patch.dict(os.environ, AGENT_FLOW_STATE_ROOT=str(repo_main / "inside")), patch.dict(API, ROOT=wt_a):
            self.assertIsNone(API["metrics_dir"]())

    def test_changed_call_records_one_wall_clock_total_for_multiple_steps(self):
        recorded = []

        def fake_run(task, args, wait, parallel, force=False, spent=None, require_passed=False):
            run_s = 40.0 if task == "server-check" else 45.0
            API["report"](task=task, lane="rust", cached=False, exit=0, wait_s=0.0, run_s=run_s)
            return 0

        clock = iter([100.0, 185.0])
        with patch.dict(
            API,
            changed_files=lambda base: ["server-rs/crates/x/src/lib.rs"],
            select_changed=lambda files: (
                [("server-check", ["-p", "x"]), ("server", ["-p", "x", "--lib"])],
                {"check_only": False, "unmatched": [], "full_reasons": [], "tool_tests": []},
            ),
            run=fake_run,
            record_metric=lambda entry: recorded.append(entry) or True,
        ), patch.object(API["time"], "monotonic", side_effect=lambda: next(clock)), \
                contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(API["run_changed"]([], 60, False), 0)
        self.assertEqual(len(recorded), 1)
        self.assertEqual(recorded[0]["scope"], "targeted")
        self.assertEqual(recorded[0]["task"], "server")
        self.assertEqual(recorded[0]["wait_s"], 0.0)
        self.assertEqual(recorded[0]["run_s"], 85.0)
        self.assertEqual(recorded[0]["exit"], 0)
        self.assertEqual(API["_infer_scope"]("server", ["-p", "x", "my_filter"]), "targeted")
        self.assertEqual(API["_infer_scope"]("server", ["--workspace"]), "full")
        self.assertEqual(API["_infer_scope"]("server", ["-p", "x", "--all-targets"]), "full")
        aborted = []

        def interrupt_second(task, args, wait, parallel, force=False, spent=None, require_passed=False):
            if task == "server-check":
                API["report"](task=task, lane="rust", cached=False, exit=0, wait_s=0.0, run_s=5.0)
                return 0
            raise KeyboardInterrupt()

        with patch.dict(
            API,
            changed_files=lambda base: ["server-rs/crates/x/src/lib.rs"],
            select_changed=lambda files: (
                [("server-check", ["-p", "x"]), ("server", ["-p", "x", "--lib"])],
                {"check_only": False, "unmatched": [], "full_reasons": [], "tool_tests": []},
            ),
            run=interrupt_second,
            record_metric=lambda entry: aborted.append(entry) or True,
        ), contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(KeyboardInterrupt):
                API["run_changed"]([], 60, False)
        self.assertEqual(len(aborted), 1)
        self.assertEqual(aborted[0]["exit"], 130)
        full_aborted = []

        def fail_second_full(task, args, wait, parallel, force=False, spent=None, require_passed=False):
            if task == "server":
                API["report"](task=task, lane="rust", cached=False, exit=0, wait_s=0.0, run_s=5.0)
                return 0
            raise OSError("boom")

        with patch.dict(
            API,
            changed_files=lambda base: ["server-rs/crates/x/src/lib.rs"],
            select=lambda files: ["server", "gpui"],
            run=fail_second_full,
            record_metric=lambda entry: full_aborted.append(entry) or True,
        ), contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(OSError):
                API["run_changed_full"]([], 60, False)
        self.assertEqual(len(full_aborted), 2)
        self.assertEqual([(item["task"], item["exit"], item["cached"]) for item in full_aborted], [
            ("server", 0, False),
            ("gpui", 1, False),
        ])
        self.assertEqual(full_aborted[0]["wait_s"], 0.0)
        self.assertEqual(full_aborted[0]["run_s"], 5.0)
        self.assertNotIn("wait_s", full_aborted[1])
        self.assertNotIn("run_s", full_aborted[1])

    def test_scope_classification_and_test_filters(self):
        self.assertEqual(API["test_filters"](["my_filter"]), ["my_filter"])
        self.assertEqual(API["test_filters"](["-p", "x", "my_filter"]), ["my_filter"])
        self.assertEqual(API["test_filters"](["--color", "never"]), [])
        self.assertEqual(API["test_filters"](["--", "--test-threads", "1"]), [])
        self.assertEqual(API["test_filters"](["--", "--color", "never"]), [])
        self.assertEqual(API["test_filters"](["--", "--test-threads", "1", "my_filter"]), ["my_filter"])
        self.assertEqual(API["test_filters"](["my_filter", "--", "--color", "never"]), ["my_filter"])
        self.assertEqual(API["_infer_scope"]("gpui", ["my_filter"]), "targeted")
        self.assertEqual(API["_infer_scope"]("server", ["my_filter"]), "targeted")
        self.assertEqual(API["_infer_scope"]("server", ["--", "--test-threads", "1"]), "full")
        self.assertEqual(API["_infer_scope"]("server", ["--", "--color", "never"]), "full")
        self.assertEqual(API["_infer_scope"]("gpui", ["--", "--test-threads", "1"]), "full")
        self.assertEqual(API["_infer_scope"]("server", ["--color", "never"]), "full")
        self.assertEqual(API["_infer_scope"]("server", ["-m", "Cargo.toml"]), "full")
        self.assertEqual(API["_infer_scope"]("server", ["--", "--test-threads", "1", "my_filter"]), "targeted")
        self.assertEqual(API["_infer_scope"]("server", ["my_filter", "--", "--color", "never"]), "targeted")
        self.assertEqual(API["_infer_scope"]("server-check", ["my_filter"]), "full")
        self.assertEqual(API["_infer_scope"]("server", ["--workspace", "my_filter"]), "full")

    def test_abort_preserves_layer_status_avoids_cached_fail_dup_and_handles_write_errors(self):
        changed_aborted = []

        def interrupt_gpui(task, args, wait, parallel, force=False, spent=None, require_passed=False):
            if task == "server":
                API["report"](task=task, lane="rust", cached=False, exit=0, wait_s=1.0, run_s=5.0)
                return 0
            raise KeyboardInterrupt()

        with patch.dict(
            API,
            changed_files=lambda base: ["server-rs/crates/x/src/lib.rs", "experiments/desk-gpui/src/main.rs"],
            select_changed=lambda files: (
                [("server", ["-p", "x", "--lib"]), ("gpui", [])],
                {"check_only": False, "unmatched": [], "full_reasons": [], "tool_tests": []},
            ),
            run=interrupt_gpui,
            record_metric=lambda entry: changed_aborted.append(entry) or True,
        ), contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(KeyboardInterrupt):
                API["run_changed"]([], 60, False)
        self.assertEqual([(item["task"], item["exit"], item["cached"]) for item in changed_aborted], [
            ("server", 0, False),
            ("gpui", 130, False),
        ])
        self.assertEqual((changed_aborted[0]["wait_s"], changed_aborted[0]["run_s"]), (1.0, 5.0))
        self.assertNotIn("wait_s", changed_aborted[1])
        self.assertNotIn("run_s", changed_aborted[1])

        cached_then_abort = []

        def cached_then_interrupt(task, args, wait, parallel, force=False, spent=None, require_passed=False):
            if task == "server-check":
                API["report"](task=task, lane="rust", cached=True, exit=0, wait_s=0.1)
                return 0
            raise KeyboardInterrupt()

        with patch.dict(
            API,
            changed_files=lambda base: ["server-rs/crates/x/src/lib.rs"],
            select_changed=lambda files: (
                [("server-check", ["-p", "x"]), ("server", ["-p", "x", "--lib"])],
                {"check_only": False, "unmatched": [], "full_reasons": [], "tool_tests": []},
            ),
            run=cached_then_interrupt,
            record_metric=lambda entry: cached_then_abort.append(entry) or True,
        ), contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(KeyboardInterrupt):
                API["run_changed"]([], 60, False)
        self.assertEqual(len(cached_then_abort), 1)
        self.assertEqual(cached_then_abort[0]["task"], "server")
        self.assertEqual(cached_then_abort[0]["exit"], 130)
        self.assertFalse(cached_then_abort[0]["cached"])
        self.assertNotIn("wait_s", cached_then_abort[0])

        first_step_abort = []

        def abort_first(task, args, wait, parallel, force=False, spent=None, require_passed=False):
            raise SystemExit(2)

        with patch.dict(
            API,
            changed_files=lambda base: ["experiments/desk-gpui/src/main.rs"],
            select_changed=lambda files: (
                [("gpui", [])],
                {"check_only": False, "unmatched": [], "full_reasons": [], "tool_tests": []},
            ),
            run=abort_first,
            record_metric=lambda entry: first_step_abort.append(entry) or True,
        ), contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit) as caught:
                API["run_changed"]([], 60, False)
        self.assertEqual(caught.exception.code, 2)
        self.assertEqual([(item["task"], item["exit"], item["cached"]) for item in first_step_abort], [
            ("gpui", 2, False),
        ])

        def boom_record(entry):
            raise RuntimeError("disk full")

        def ok_step(task, args, wait, parallel, force=False, spent=None, require_passed=False):
            API["report"](task=task, lane="rust", cached=False, exit=0, wait_s=0.0, run_s=1.0)
            return 0

        with patch.dict(
            API,
            changed_files=lambda base: ["experiments/desk-gpui/src/main.rs"],
            select_changed=lambda files: (
                [("gpui", [])],
                {"check_only": False, "unmatched": [], "full_reasons": [], "tool_tests": []},
            ),
            run=ok_step,
            record_metric=boom_record,
        ), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(API["run_changed"]([], 60, False), 0)

        with patch.dict(
            API,
            changed_files=lambda base: ["experiments/desk-gpui/src/main.rs"],
            select_changed=lambda files: (
                [("gpui", [])],
                {"check_only": False, "unmatched": [], "full_reasons": [], "tool_tests": []},
            ),
            run=abort_first,
            record_metric=boom_record,
        ), contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit) as caught:
                API["run_changed"]([], 60, False)
        self.assertEqual(caught.exception.code, 2)

        with patch.dict(API, record_metric=boom_record), contextlib.redirect_stderr(io.StringIO()):
            API["report"](task="server", lane="rust", cached=True, exit=0, wait_s=0.1)

        real_run_aborted = []
        clock = iter([10.0, 11.5, 14.0])
        with patch.dict(
            API,
            toolchain=lambda *a, **kw: [],
            reserve=lambda *a, **kw: (None, None),
            gpui_observe_required=lambda *a, **kw: False,
            configure_sccache=lambda *a, **kw: False,
            leaf_incremental_args=lambda *a, **kw: [],
            configure_nightly=lambda task, cmd, args, env: cmd,
            admit=lambda *a, **kw: (0, False),
            execute=lambda *a, **kw: (_ for _ in ()).throw(KeyboardInterrupt()),
            record_metric=lambda entry: real_run_aborted.append(entry) or True,
        ), patch.object(API["time"], "monotonic", side_effect=lambda: next(clock)), \
                patch.dict(os.environ, AF_DESK_CHECK_ACTIVE="", clear=False), \
                contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(KeyboardInterrupt):
                API["run"]("gpui", [], 60, False)
        self.assertEqual(len(real_run_aborted), 1)
        self.assertEqual(real_run_aborted[0]["task"], "gpui")
        self.assertEqual(real_run_aborted[0]["exit"], 130)
        self.assertFalse(real_run_aborted[0]["cached"])
        self.assertEqual(real_run_aborted[0]["wait_s"], 1.5)
        self.assertEqual(real_run_aborted[0]["run_s"], 2.5)

        pre_admit_aborted = []
        pre_clock = iter([10.0, 12.25])
        with patch.dict(
            API,
            toolchain=lambda *a, **kw: [],
            reserve=lambda *a, **kw: (None, None),
            gpui_observe_required=lambda *a, **kw: False,
            configure_sccache=lambda *a, **kw: False,
            leaf_incremental_args=lambda *a, **kw: [],
            configure_nightly=lambda task, cmd, args, env: cmd,
            admit=lambda *a, **kw: (_ for _ in ()).throw(KeyboardInterrupt()),
            record_metric=lambda entry: pre_admit_aborted.append(entry) or True,
        ), patch.object(API["time"], "monotonic", side_effect=lambda: next(pre_clock)), \
                patch.dict(os.environ, AF_DESK_CHECK_ACTIVE="", clear=False), \
                contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(KeyboardInterrupt):
                API["run"]("gpui", [], 60, False)
        self.assertEqual(len(pre_admit_aborted), 1)
        self.assertEqual(pre_admit_aborted[0]["task"], "gpui")
        self.assertEqual(pre_admit_aborted[0]["exit"], 130)
        self.assertFalse(pre_admit_aborted[0]["cached"])
        self.assertEqual(pre_admit_aborted[0]["wait_s"], 2.25)
        self.assertNotIn("run_s", pre_admit_aborted[0])

        sanitized = []
        with patch.dict(API, record_metric=lambda entry: sanitized.append(entry) or True), \
                contextlib.redirect_stderr(io.StringIO()):
            API["_flush_call_metrics"]({
                "scope": "targeted",
                "start": 0.0,
                "aborted_layers": {"server": 130},
                "steps": [{
                    "event": "af-dev-check",
                    "timestamp": self._ts("2026-12-30"),
                    "task": "server-check",
                    "lane": "rust",
                    "cached": True,
                    "exit": 0,
                    "wait_s": 0.1,
                    "args": ["secret"],
                    "prompt": "secret",
                }],
            })
        self.assertEqual(len(sanitized), 1)
        self.assertFalse(sanitized[0]["cached"])
        self.assertEqual(sanitized[0]["exit"], 130)
        self.assertNotIn("args", sanitized[0])
        self.assertNotIn("prompt", sanitized[0])

        sanitized_timeout = []
        with patch.dict(API, record_metric=lambda entry: sanitized_timeout.append(entry) or True), \
                contextlib.redirect_stderr(io.StringIO()):
            API["_flush_call_metrics"]({
                "scope": "targeted",
                "start": 0.0,
                "aborted_layers": {},
                "steps": [{
                    "event": "af-dev-check",
                    "timestamp": self._ts("2026-12-30"),
                    "task": "server",
                    "lane": "rust",
                    "cached": False,
                    "exit": 75,
                    "wait_s": 60.0,
                    "waiting_for": "/Users/secret/path",
                    "env": {"API_KEY": "sk-secret"},
                }],
            })
        self.assertEqual(sanitized_timeout[0]["waiting_for"], "other")
        self.assertNotIn("env", sanitized_timeout[0])

    def test_summary_separates_scope_excludes_cached_waits_prints_over60_and_fills_gaps(self):
        self.metrics.mkdir(parents=True, mode=0o700)
        ts1 = self._ts("2026-12-27")
        ts2 = self._ts("2026-12-30")
        samples = [
            {"timestamp": ts1, "task": "server", "scope": "targeted", "cached": False, "exit": 0, "wait_s": 55.0, "run_s": 10.0},
            {"timestamp": ts1, "task": "server", "scope": "targeted", "cached": False, "exit": 0, "wait_s": 55.0, "run_s": 2.0},
            {"timestamp": ts1, "task": "server", "scope": "targeted", "cached": True, "exit": 0, "wait_s": 0.1},
            {"timestamp": ts1, "task": "server", "scope": "targeted", "cached": True, "exit": 0, "wait_s": 0.1},
            {"timestamp": ts1, "task": "server", "scope": "targeted", "cached": True, "exit": 0, "wait_s": 0.1},
            {"timestamp": ts1, "task": "server", "scope": "targeted", "cached": False, "exit": 1, "wait_s": 5.0, "run_s": 245.0},
            {"timestamp": ts1, "task": "server", "scope": "targeted", "waiting_for": "rust-target", "exit": 75, "wait_s": 60.0},
            {"timestamp": ts1, "task": "server", "scope": "full", "cached": False, "exit": 0, "wait_s": 1.0, "run_s": 290.0},
            {"timestamp": ts1, "task": "server", "scope": "full", "cached": False, "exit": 0, "wait_s": 1.0, "run_s": 290.0},
            {"timestamp": ts1, "task": "gpui", "scope": "targeted", "cached": False, "exit": 0, "wait_s": 1.0, "run_s": 39.0},
            {"timestamp": ts1, "task": "gpui", "scope": "targeted", "cached": False, "exit": 0},
        ]
        raw = "\n".join(json.dumps(item) for item in samples) + "\n{broken-json\n"
        (self.metrics / "2026-12-27.jsonl").write_text(raw, encoding="utf-8")
        (self.metrics / "2026-12-30.jsonl").write_text(
            json.dumps({"timestamp": ts2, "task": "server", "scope": "targeted", "cached": True, "exit": 0, "wait_s": 0.1}) + "\n",
            encoding="utf-8",
        )
        stream = io.StringIO()
        data = API["print_metrics_summary"](target_dir=self.metrics, stream=stream)
        self.assertEqual(list(data["days"].keys()), ["2026-12-27", "2026-12-28", "2026-12-29", "2026-12-30"])
        day1 = data["days"]["2026-12-27"]
        self.assertEqual(day1["server"]["targeted"], {
            "total": 7,
            "ok": 2,
            "le_60s": 1,
            "over_60s": 1,
            "failed_over_60s": 1,
            "pressure_high": 0,
            "wait_median_s": 55.0,
            "run_median_s": 6.0,
            "elapsed_median_s": 61.0,
            "failed": 1,
            "timed_out": 1,
            "cached": 3,
            "missing_fields": 0,
            "missing": False,
        })
        self.assertEqual(day1["server"]["full"]["elapsed_median_s"], 291.0)
        self.assertEqual(day1["server"]["full"]["run_median_s"], 290.0)
        self.assertEqual(day1["server"]["full"]["over_60s"], 2)
        self.assertEqual(day1["gpui"]["targeted"]["missing_fields"], 2)
        self.assertEqual(day1["gpui"]["targeted"]["ok"], 1)
        wait_only_dir = self.base / "wait-only"
        wait_only_dir.mkdir(mode=0o700)
        (wait_only_dir / "2026-12-30.jsonl").write_text(
            json.dumps({"timestamp": ts2, "task": "server", "scope": "targeted", "cached": False, "exit": 0, "pressure": 2, "run_s": 15.0}) + "\n",
            encoding="utf-8",
        )
        wait_only = API["summarize_metrics"](target_dir=wait_only_dir)["days"]["2026-12-30"]["server"]["targeted"]
        self.assertEqual(wait_only["missing_fields"], 1)
        self.assertEqual(wait_only["ok"], 0)
        self.assertIsNone(wait_only["run_median_s"])
        self.assertEqual(wait_only["pressure_high"], 1)
        self.assertEqual(data["malformed"], {"2026-12-27": 1})
        self.assertTrue(data["days"]["2026-12-28"]["server"]["targeted"]["missing"])
        self.assertTrue(data["days"]["2026-12-30"]["gpui"]["targeted"]["missing"])
        text = stream.getvalue()
        self.assertIn("2026-12-27  server  targeted", text)
        self.assertIn("2026-12-27  server  full", text)
        self.assertIn("over60=1", text)
        self.assertIn("failed_over60=1", text)
        self.assertIn("ok=2", text)
        self.assertIn("run_med=6.000s", text)
        self.assertIn("pressure_high=0", text)
        self.assertIn("malformed=1", text)
        self.assertIn("2026-12-28  server  missing", text)
        self.assertIn("2026-12-30  gpui    missing", text)
        for bad_days in (0, -1, True):
            with self.assertRaises(ValueError):
                API["summarize_metrics"](days=bad_days, target_dir=self.metrics)
        missing_stream = io.StringIO()
        empty = API["print_metrics_summary"](target_dir=self.base / "absent", stream=missing_stream)
        self.assertFalse(empty["available"])
        self.assertIn("no records (missing)", missing_stream.getvalue())
        missing_days_stream = io.StringIO()
        empty_days = API["print_metrics_summary"](days=7, target_dir=self.base / "absent", stream=missing_days_stream)
        self.assertFalse(empty_days["available"])
        self.assertEqual(missing_days_stream.getvalue().strip(), "dev-check metrics: no records (missing)")


if __name__ == "__main__":
    unittest.main()
