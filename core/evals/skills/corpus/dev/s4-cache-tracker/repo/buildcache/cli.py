"""Command line: ``python -m buildcache.cli BUILDFILE MANIFEST ROOT [--explain]``."""

from __future__ import annotations

import sys
from pathlib import Path

from buildcache.buildfile import parse_buildfile, to_graph
from buildcache.hashing import digest
from buildcache.invalidate import changed_files, stale_targets
from buildcache.report import explain
from buildcache.scan import add_includes
from buildcache.state import load_manifest


def main(argv: list[str] | None = None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    verbose = "--explain" in args
    args = [a for a in args if a != "--explain"]
    if len(args) != 3:
        sys.stderr.write("usage: buildcache BUILDFILE MANIFEST ROOT [--explain]\n")
        return 2
    buildfile_path, manifest_path, root_dir = args
    root = Path(root_dir)

    def read(path: str) -> str | None:
        file = root / path
        return file.read_text(encoding="utf-8") if file.is_file() else None

    try:
        buildfile = parse_buildfile(Path(buildfile_path).read_text(encoding="utf-8"))
        graph = to_graph(buildfile)
        headers = add_includes(graph, buildfile, read)
        files = sorted(set(buildfile.sources()) | set(headers))
        current = {p: digest((root / p).read_bytes()) for p in files if (root / p).is_file()}
        recorded = load_manifest(Path(manifest_path).read_text(encoding="utf-8"))
        stale = stale_targets(graph, buildfile.targets, recorded, current)
    except (OSError, ValueError) as exc:
        sys.stderr.write(f"buildcache: {exc}\n")
        return 1
    if verbose:
        sys.stdout.write(explain(graph, stale, changed_files(recorded, current)) + "\n")
    else:
        sys.stdout.write("".join(f"{t}\n" for t in stale))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
