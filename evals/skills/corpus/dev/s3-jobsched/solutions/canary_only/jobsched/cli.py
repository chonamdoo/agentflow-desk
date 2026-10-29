"""Command line: `python -m jobsched <command> <spec>`."""

from __future__ import annotations

import argparse
import sys

from jobsched import specfile
from jobsched.errors import SchedulerError
from jobsched.constants import DEFAULT_MAX_PARALLEL
from jobsched.graph import topo_order
from jobsched.planner import plan_batches
from jobsched.report import format_report
from jobsched.scheduler import Scheduler


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="jobsched")
    sub = parser.add_subparsers(dest="command", required=True)
    order = sub.add_parser("order", help="print the run order")
    order.add_argument("spec")
    run = sub.add_parser("run", help="run every job")
    run.add_argument("spec")
    plan = sub.add_parser("plan", help="print the run as waves")
    plan.add_argument("spec")
    plan.add_argument("--max-parallel", type=int, default=DEFAULT_MAX_PARALLEL)
    return parser


def _cmd_order(args: argparse.Namespace) -> int:
    for name in topo_order(specfile.load(args.spec)):
        print(name)
    return 0


def _cmd_run(args: argparse.Namespace) -> int:
    report = Scheduler(specfile.load(args.spec)).run()
    print(format_report(report))
    return 0 if report.ok else 1


def _cmd_plan(args: argparse.Namespace) -> int:
    waves = plan_batches(specfile.load(args.spec), max_parallel=args.max_parallel)
    for number, wave in enumerate(waves, start=1):
        print(f"wave {number}: {', '.join(wave)}")
    return 0


COMMANDS = {"order": _cmd_order, "run": _cmd_run, "plan": _cmd_plan}


def main(argv: list[str] | None = None) -> int:
    args = _build_parser().parse_args(argv)
    try:
        return COMMANDS[args.command](args)
    except SchedulerError as err:
        print(f"error [{err.code}]: {err}", file=sys.stderr)
        return 2
