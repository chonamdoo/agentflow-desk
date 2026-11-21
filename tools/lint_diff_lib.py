from __future__ import annotations

import argparse
import re
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

HUNK_RE = re.compile(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@")

NOQA_DIRECTIVE_RE = re.compile(r"^noqa\b", re.IGNORECASE)
NOQA_VALID_RE = re.compile(
    r"^noqa:\s*[A-Z]{1,6}\d+(?:\s*,\s*[A-Z]{1,6}\d+)*\s+(?:\u2014|--|-|:)\s+\S"
)
TYPE_IGNORE_DIRECTIVE_RE = re.compile(r"^type:\s*ignore\b", re.IGNORECASE)
TYPE_IGNORE_VALID_RE = re.compile(
    r"^type:\s*ignore\[[A-Za-z0-9_,-]+(?:\s*,\s*[A-Za-z0-9_,-]+)*\]\s+(?:\u2014|--|-|:)\s+\S"
)
PRAGMA_DIRECTIVE_RE = re.compile(r"^pragma:\s*no\s+cover\b", re.IGNORECASE)
PRAGMA_VALID_RE = re.compile(r"^pragma:\s*no\s+cover\s+(?:\u2014|--|-|:)\s+\S")


@dataclass(frozen=True)
class Violation:
    rule: str
    path: str
    line: int
    message: str


@dataclass(frozen=True)
class LintTarget:
    path: str
    content: str
    added_lines: set[int] | None


def is_ident_char(ch: str) -> bool:
    return ch.isalnum() or ch == "_"


def report_violations(tool_name: str, violations: list[Violation]) -> int:
    for v in violations:
        print(f"{v.path}:{v.line}: [{v.rule}] {v.message}", file=sys.stderr)
    if violations:
        print(f"{tool_name}: {len(violations)} violation(s)", file=sys.stderr)
        return 1
    return 0


def parse_diff_head(diff_spec: str) -> str | None:
    if "..." in diff_spec:
        _, _, head = diff_spec.partition("...")
        return head or "HEAD"
    if ".." in diff_spec:
        _, _, head = diff_spec.partition("..")
        return head or "HEAD"
    return None


def _run_git(repo: Path, args: list[str], *, input_bytes: bytes | None = None) -> bytes:
    proc = subprocess.run(
        ["git", "-c", "core.quotePath=false", "-C", str(repo), *args],
        input=input_bytes,
        capture_output=True,
        check=False,
    )
    if proc.returncode != 0:
        stderr = proc.stderr.decode("utf-8", errors="replace").strip()
        raise RuntimeError(f"git {' '.join(args)} failed ({proc.returncode}): {stderr}")
    return proc.stdout


def read_git_blobs(repo: Path, specs: list[tuple[str, str]]) -> dict[str, str]:
    if not specs:
        return {}
    query = "".join(f"{rev}:{path}\n" for path, rev in specs).encode("utf-8")
    raw = _run_git(repo, ["cat-file", "--batch"], input_bytes=query)
    out: dict[str, str] = {}
    pos = 0
    for path, rev in specs:
        nl = raw.find(b"\n", pos)
        if nl == -1:
            raise RuntimeError(f"unexpected git cat-file output for {path}")
        header = raw[pos:nl].decode("utf-8", errors="replace")
        pos = nl + 1
        parts = header.split()
        if len(parts) >= 2 and parts[1] == "missing":
            raise RuntimeError(f"missing git blob for {rev}:{path}")
        if len(parts) < 3 or parts[1] != "blob":
            raise RuntimeError(f"unexpected git object header for {path}: {header}")
        size = int(parts[2])
        blob = raw[pos : pos + size]
        pos += size + 1
        out[path] = blob.decode("utf-8", errors="replace")
    return out


def _unquote_git_path(raw: str) -> str:
    raw = raw.rstrip("\t")
    if len(raw) >= 2 and raw[0] == '"' and raw[-1] == '"':
        buf = bytearray()
        i = 1
        end = len(raw) - 1
        escapes = {"n": 10, "r": 13, "t": 9, "\\": 92, '"': 34, "a": 7, "b": 8, "f": 12, "v": 11}
        while i < end:
            if raw[i] == "\\" and i + 1 < end:
                nxt = raw[i + 1]
                if nxt in escapes:
                    buf.append(escapes[nxt])
                    i += 2
                    continue
                if i + 3 < end and all(c in "01234567" for c in raw[i + 1 : i + 4]):
                    buf.append(int(raw[i + 1 : i + 4], 8))
                    i += 4
                    continue
            buf.extend(raw[i].encode("utf-8"))
            i += 1
        raw = buf.decode("utf-8", errors="replace")
    if raw.startswith("b/"):
        return raw[2:]
    return raw


def _parse_diff_added_lines(diff_text: str) -> dict[str, set[int]]:
    added: dict[str, set[int]] = {}
    current_path: str | None = None
    in_header = True
    remaining_hunk_lines = 0

    for line in diff_text.splitlines():
        if remaining_hunk_lines > 0:
            if line.startswith("\\"):
                continue
            if line.startswith(("+", "-", " ")):
                remaining_hunk_lines -= 1
                continue
            remaining_hunk_lines = 0
            in_header = True

        if line.startswith("diff --git "):
            in_header = True
            current_path = None
            continue

        if in_header:
            if line.startswith("+++ "):
                target = line[4:]
                if target.rstrip("\t") == "/dev/null":
                    current_path = None
                else:
                    current_path = _unquote_git_path(target)
                    added.setdefault(current_path, set())
                continue
            match = HUNK_RE.match(line)
            if match and current_path is not None:
                start = int(match.group(1))
                count = int(match.group(2)) if match.group(2) is not None else 1
                if count > 0:
                    added[current_path].update(range(start, start + count))
                remaining_hunk_lines = count
                in_header = False
            continue

        match = HUNK_RE.match(line)
        if match and current_path is not None:
            start = int(match.group(1))
            count = int(match.group(2)) if match.group(2) is not None else 1
            if count > 0:
                added[current_path].update(range(start, start + count))
            remaining_hunk_lines = count

    return added


def _read_working_tree(repo: Path, paths: list[str]) -> dict[str, str]:
    out: dict[str, str] = {}
    for rel in paths:
        full = repo / rel
        if full.is_file():
            out[rel] = full.read_text(encoding="utf-8", errors="replace")
    return out


def collect_targets(
    repo: Path,
    *,
    mode: str,
    diff_spec: str | None,
    files: list[str],
    exts: set[str],
) -> list[LintTarget]:
    if mode == "files":
        targets: list[LintTarget] = []
        for raw_path in files:
            p = Path(raw_path)
            full = p if p.is_absolute() else (repo / p)
            if not full.is_file():
                raise RuntimeError(f"file not found: {raw_path}")
            if full.suffix not in exts:
                continue
            try:
                rel = full.resolve().relative_to(repo.resolve()).as_posix()
            except ValueError:
                rel = p.as_posix()
            targets.append(
                LintTarget(
                    path=rel,
                    content=full.read_text(encoding="utf-8", errors="replace"),
                    added_lines=None,
                )
            )
        return targets

    diff_args = [
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--unified=0",
        "--diff-filter=AMCR",
    ]
    if mode == "staged":
        diff_args.append("--cached")
        blob_rev: str | None = ""
    else:
        assert diff_spec is not None
        diff_args.append(diff_spec)
        blob_rev = parse_diff_head(diff_spec)

    diff_bytes = _run_git(repo, diff_args)
    added_by_path = _parse_diff_added_lines(diff_bytes.decode("utf-8", errors="replace"))
    relevant = [p for p in sorted(added_by_path) if Path(p).suffix in exts and added_by_path[p]]
    if not relevant:
        return []
    if blob_rev is not None:
        contents = read_git_blobs(repo, [(p, blob_rev) for p in relevant])
    else:
        contents = _read_working_tree(repo, relevant)
    return [
        LintTarget(path=p, content=contents[p], added_lines=added_by_path[p])
        for p in relevant
        if p in contents
    ]


def collect_subdir_python_files(
    repo: Path,
    subdir: str,
    *,
    mode: str,
    diff_spec: str | None,
) -> dict[str, str]:
    if mode == "staged":
        raw = _run_git(repo, ["ls-files", "--cached", "--", subdir]).decode("utf-8", errors="replace")
        paths = [_unquote_git_path(p) for p in raw.splitlines() if p.endswith(".py")]
        return read_git_blobs(repo, [(p, "") for p in sorted(paths)])
    if mode == "diff" and diff_spec is not None:
        head_rev = parse_diff_head(diff_spec)
        if head_rev is not None:
            raw = _run_git(repo, ["ls-tree", "-r", "--name-only", head_rev, "--", subdir]).decode(
                "utf-8", errors="replace"
            )
            paths = [_unquote_git_path(p) for p in raw.splitlines() if p.endswith(".py")]
            return read_git_blobs(repo, [(p, head_rev) for p in sorted(paths)])
    root = repo / subdir
    if not root.is_dir():
        return {}
    out: dict[str, str] = {}
    for fpath in sorted(root.rglob("*.py")):
        if "__pycache__" in fpath.parts:
            continue
        rel = fpath.relative_to(repo).as_posix()
        out[rel] = fpath.read_text(encoding="utf-8", errors="replace")
    return out


def build_cli_parser(description: str, *, with_lang: bool = False) -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=description)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--diff", metavar="RANGE", help="git diff range (e.g. origin/main..HEAD)")
    group.add_argument("--staged", action="store_true", help="check staged git index changes")
    group.add_argument("--files", nargs="+", metavar="PATH", help="check explicit file paths")
    parser.add_argument("--repo", default=".", help="git repository root (default: .)")
    if with_lang:
        parser.add_argument(
            "--lang",
            default="rs,py,sh,ts,tsx",
            help="comma-separated extensions (default: rs,py,sh,ts,tsx)",
        )
    return parser


def resolve_mode(args: argparse.Namespace) -> tuple[str, str | None, list[str]]:
    if args.staged:
        return "staged", None, []
    if args.diff is not None:
        return "diff", args.diff, []
    return "files", None, list(args.files)
