"""Command line: `python -m kvsnap <file> <command> [args]`."""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

from kvsnap import persist
from kvsnap.errors import KVError
from kvsnap.snapshot import diff
from kvsnap.store import Store


def _open(path: str) -> Store:
    return persist.load(path) if Path(path).exists() else Store()


def _parse_value(text: str):
    try:
        return json.loads(text)
    except ValueError:
        return text


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="kvsnap")
    parser.add_argument("file")
    sub = parser.add_subparsers(dest="command", required=True)
    p_set = sub.add_parser("set")
    p_set.add_argument("key")
    p_set.add_argument("value")
    p_set.add_argument("--ttl", type=float)
    sub.add_parser("get").add_argument("key")
    sub.add_parser("del").add_argument("key")
    sub.add_parser("keys")
    sub.add_parser("snap")
    sub.add_parser("snapshots")
    p_diff = sub.add_parser("diff")
    p_diff.add_argument("old", type=int)
    p_diff.add_argument("new", type=int)
    args = parser.parse_args(argv)
    try:
        store = _open(args.file)
        if args.command == "set":
            store.set(args.key, _parse_value(args.value), ttl=args.ttl)
            persist.save(store, args.file)
        elif args.command == "get":
            print(json.dumps(store.get(args.key)))
        elif args.command == "del":
            store.delete(args.key)
            persist.save(store, args.file)
        elif args.command == "keys":
            for key in store.keys():
                print(key)
        elif args.command == "snap":
            snap = store.snapshot()
            persist.save(store, args.file)
            print(snap.id)
        elif args.command == "snapshots":
            for snap in store.snapshots():
                print(f"{snap.id} seq={snap.seq} keys={len(snap)}")
        elif args.command == "diff":
            for line in diff(store.get_snapshot(args.old), store.get_snapshot(args.new)).lines():
                print(line)
        return 0
    except KVError as err:
        print(f"error: {err}", file=sys.stderr)
        return 1
