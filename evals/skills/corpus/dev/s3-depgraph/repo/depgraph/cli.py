"""Command line: `python -m depgraph <index.json> <requirement>... [--lock]`."""

from __future__ import annotations

import argparse
import sys

from depgraph import lockfile
from depgraph.errors import DepgraphError
from depgraph.graph import install_order
from depgraph.index import PackageIndex
from depgraph.resolver import resolve_latest


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="depgraph")
    parser.add_argument("index")
    parser.add_argument("requirements", nargs="+")
    parser.add_argument("--lock", action="store_true", help="print a lock file instead")
    args = parser.parse_args(argv)
    try:
        index = PackageIndex.load(args.index)
        solution = resolve_latest(index, args.requirements)
        if args.lock:
            sys.stdout.write(lockfile.dump(solution))
        else:
            for name in install_order(index, solution):
                print(f"{name} {solution[name]}")
        return 0
    except DepgraphError as err:
        print(f"error: {err}", file=sys.stderr)
        return 1
