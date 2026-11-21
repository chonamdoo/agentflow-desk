#!/usr/bin/env python3
from __future__ import annotations

import bisect
import re
import sys
from dataclasses import dataclass
from pathlib import Path

from lint_diff_lib import build_cli_parser, collect_targets, resolve_mode
from lint_rust_lex import scan_rust_source

OFLAGS_OPEN_RE = re.compile(r"\bOFlags::(?:RDONLY|WRONLY|RDWR|DIRECTORY|CREATE)\b")
OFLAGS_CLOEXEC_RE = re.compile(r"\bOFlags::CLOEXEC\b")
RUSTIX_OPEN_CALL_RE = re.compile(r"(?<!\.)\b(?:rustix::fs::)?(?:open|openat)\s*\(")
OFLAGS_QUERY_RE = re.compile(r"(?:==|!=|\.(?:contains|intersects)\s*\()")

CRITICAL_CALL_RE = re.compile(
    r"\b(?:"
    r"seams::fault\w*|"
    r"fsync|"
    r"sync_all|"
    r"write_[A-Za-z0-9_]*atomic[A-Za-z0-9_]*|"
    r"kill_scope|"
    r"reconcile_one_run\w*|"
    r"lock_timeout\w*|"
    r"confirm_durable"
    r")\b"
)
LET_UNDERSCORE_RE = re.compile(r"\blet\s+_(?:\s*:\s*[^=]+)?\s*=")
TUPLE_HIDE_RE = re.compile(r"^\(\s*[A-Za-z_]\w*(?:\s*,\s*[A-Za-z_]\w*)+\s*,?\s*\)$")
OK_CALL_RE = re.compile(r"\.ok\s*\(\s*\)")

PROC_LOCK_RE = re.compile(r"^/proc/locks$")
PROC_MOUNTINFO_RE = re.compile(r"^/proc/self/mountinfo$")
PROC_CGROUP_RE = re.compile(r"^/proc/(?:self|\{[^}]*\}|\d+|<pid>)/cgroup$")
PROC_STAT_RE = re.compile(r"^/proc/(?:self|\{[^}]*\}|\d+|<pid>)/stat$")
PROC_BOOT_ID_RE = re.compile(r"^/proc/sys/kernel/random/boot_id$")
PROC_FS_OP_RE = re.compile(
    r"\b(?:read|read_to_string|open|openat|OpenOptions|File::open|Path::new|metadata|symlink_metadata|exists|is_file)\b"
)

PROC_SSOT_MODULES: dict[str, frozenset[str]] = {
    "locks": frozenset({"crates/af-cli/src/control.rs", "crates/af-sandbox/src/cgroup.rs"}),
    "mountinfo": frozenset(
        {
            "crates/af-sandbox/src/protect.rs",
            "crates/af-sandbox/src/landlock.rs",
            "crates/af-sandbox/src/cgroup.rs",
        }
    ),
    "cgroup": frozenset({"crates/af-sandbox/src/cgroup.rs"}),
    "stat": frozenset({"crates/af-sandbox/src/supervise.rs"}),
    "boot_id": frozenset({"crates/af-sandbox/src/epoch.rs"}),
}

ATTR_START_RE = re.compile(r"#!?\[")
ALLOW_IN_ATTR_RE = re.compile(r"\ballow\s*\(")
EXPECT_IN_ATTR_RE = re.compile(r"\bexpect\s*\(")
DEAD_CODE_RE = re.compile(r"\bdead_code\b")
REASON_STR_RE = re.compile(r'\breason\s*=\s*"[^"]+"')

UNWRAP_RE = re.compile(r"\.\s*unwrap\s*\(")
PANIC_MACRO_RE = re.compile(r"\bpanic!\s*\(")
UNSAFE_BLOCK_RE = re.compile(r"\bunsafe\s*\{")
TEST_ATTR_RE = re.compile(r"\b(?:cfg\s*\([^)]*\btest\b|(?:\w+::)*test)\b")
SAFETY_TEXT_RE = re.compile(r"\bSAFETY\s*:", re.IGNORECASE)


@dataclass(frozen=True)
class Violation:
    rule: str
    path: str
    line: int
    message: str


def _line_starts(lines: list[str]) -> list[int]:
    starts = [0]
    offset = 0
    for ln in lines:
        offset += len(ln) + 1
        starts.append(offset)
    return starts


def _offset_to_line(starts: list[int], offset: int) -> int:
    return bisect.bisect_right(starts, offset)


def _line_overlaps(start_line: int, end_line: int, added_lines: set[int] | None) -> bool:
    if added_lines is None:
        return True
    return any(ln in added_lines for ln in range(start_line, end_line + 1))


def _is_test_path(path: str) -> bool:
    parts = Path(path).parts
    return "tests" in parts or "fuzz" in parts or "examples" in parts


def _balanced_end(text: str, open_idx: int, open_ch: str, close_ch: str) -> int:
    depth = 0
    n = len(text)
    i = open_idx
    while i < n:
        ch = text[i]
        if ch == open_ch:
            depth += 1
        elif ch == close_ch:
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    return n


def _statement_bounds(text: str, pos: int) -> tuple[int, int]:
    depth = 0
    start = pos
    while start > 0:
        ch = text[start - 1]
        if ch in ")]}":
            depth += 1
        elif ch in "([{":
            if depth == 0:
                break
            depth -= 1
        elif depth == 0 and ch == ";":
            break
        start -= 1

    depth = 0
    end = pos
    n = len(text)
    while end < n:
        ch = text[end]
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            if depth == 0:
                break
            depth -= 1
        elif depth == 0 and ch == ";":
            end += 1
            break
        end += 1
    return start, end


def _collect_test_lines(path: str, code_lines: list[str]) -> set[int]:
    if _is_test_path(path):
        return set(range(1, len(code_lines) + 1))

    test_lines: set[int] = set()
    code_text = "\n".join(code_lines)
    starts = _line_starts(code_lines)
    n = len(code_text)
    i = 0
    pending_test_start: int | None = None

    while i < n:
        if code_text.startswith("#[", i) or code_text.startswith("#![", i):
            attr_start_line = _offset_to_line(starts, i)
            bracket_pos = code_text.find("[", i)
            attr_end = _balanced_end(code_text, bracket_pos, "[", "]")
            if TEST_ATTR_RE.search(code_text[i:attr_end]):
                if pending_test_start is None:
                    pending_test_start = attr_start_line
            i = attr_end
            continue

        if code_text[i].isspace():
            i += 1
            continue

        if pending_test_start is not None:
            brace_pos = code_text.find("{", i)
            semi_pos = code_text.find(";", i)
            if semi_pos != -1 and (brace_pos == -1 or semi_pos < brace_pos):
                end_line = _offset_to_line(starts, semi_pos)
                test_lines.update(range(pending_test_start, end_line + 1))
                pending_test_start = None
                i = semi_pos + 1
                continue
            if brace_pos != -1:
                block_end = _balanced_end(code_text, brace_pos, "{", "}")
                end_line = _offset_to_line(starts, max(0, block_end - 1))
                test_lines.update(range(pending_test_start, end_line + 1))
                pending_test_start = None
                i = block_end
                continue
            pending_test_start = None
        i += 1

    return test_lines


def _check_r_inv_1(
    path: str,
    code_text: str,
    starts: list[int],
    added_lines: set[int] | None,
) -> list[Violation]:
    violations: list[Violation] = []
    seen_lines: set[int] = set()

    for m in RUSTIX_OPEN_CALL_RE.finditer(code_text):
        open_paren = m.end() - 1
        call_end = _balanced_end(code_text, open_paren, "(", ")")
        call_expr = code_text[m.start() : call_end]
        start_line = _offset_to_line(starts, m.start())
        end_line = _offset_to_line(starts, max(m.start(), call_end - 1))
        if not _line_overlaps(start_line, end_line, added_lines):
            continue
        if OFLAGS_OPEN_RE.search(call_expr) and not OFLAGS_CLOEXEC_RE.search(call_expr):
            seen_lines.add(start_line)
            violations.append(
                Violation(
                    rule="R-INV-1",
                    path=path,
                    line=start_line,
                    message="OFlags open mode must include OFlags::CLOEXEC",
                )
            )

    for m in OFLAGS_OPEN_RE.finditer(code_text):
        stmt_start, stmt_end = _statement_bounds(code_text, m.start())
        stmt = code_text[stmt_start:stmt_end]
        if OFLAGS_QUERY_RE.search(stmt):
            continue
        start_line = _offset_to_line(starts, m.start())
        stmt_start_line = _offset_to_line(starts, stmt_start)
        stmt_end_line = _offset_to_line(starts, max(stmt_start, stmt_end - 1))
        if not _line_overlaps(stmt_start_line, stmt_end_line, added_lines):
            continue
        if start_line in seen_lines:
            continue
        if not OFLAGS_CLOEXEC_RE.search(stmt):
            seen_lines.add(start_line)
            violations.append(
                Violation(
                    rule="R-INV-1",
                    path=path,
                    line=start_line,
                    message="OFlags open mode constant/expression must include OFlags::CLOEXEC",
                )
            )

    return violations


def _check_r_inv_2(
    path: str,
    code_text: str,
    starts: list[int],
    added_lines: set[int] | None,
) -> list[Violation]:
    violations: list[Violation] = []
    seen_lines: set[int] = set()

    for m in LET_UNDERSCORE_RE.finditer(code_text):
        _, stmt_end = _statement_bounds(code_text, m.start())
        rhs = code_text[m.end() : stmt_end].rstrip()
        if rhs.endswith(";"):
            rhs = rhs[:-1].rstrip()
        start_line = _offset_to_line(starts, m.start())
        end_line = _offset_to_line(starts, max(m.start(), stmt_end - 1))
        if not _line_overlaps(start_line, end_line, added_lines):
            continue
        if rhs.endswith("?"):
            continue
        if CRITICAL_CALL_RE.search(rhs):
            seen_lines.add(start_line)
            violations.append(
                Violation(
                    rule="R-INV-2",
                    path=path,
                    line=start_line,
                    message="must not discard critical result with `let _ = ...`",
                )
            )
            continue
        if TUPLE_HIDE_RE.match(rhs.strip()):
            seen_lines.add(start_line)
            violations.append(
                Violation(
                    rule="R-INV-2",
                    path=path,
                    line=start_line,
                    message="must not mask unused parameters with `let _ = (...)`",
                )
            )

    for m in OK_CALL_RE.finditer(code_text):
        stmt_start, stmt_end = _statement_bounds(code_text, m.start())
        after_ok = code_text[m.end() : stmt_end].strip()
        if not (after_ok.startswith(";") or after_ok == ""):
            continue
        receiver = code_text[stmt_start : m.start()]
        start_line = _offset_to_line(starts, m.start())
        stmt_start_line = _offset_to_line(starts, stmt_start)
        if not _line_overlaps(stmt_start_line, start_line, added_lines):
            continue
        if start_line in seen_lines:
            continue
        if CRITICAL_CALL_RE.search(receiver):
            seen_lines.add(start_line)
            violations.append(
                Violation(
                    rule="R-INV-2",
                    path=path,
                    line=start_line,
                    message="must not swallow critical Result error with `.ok()`",
                )
            )

    return violations


def _classify_proc_literal(text: str) -> str | None:
    if PROC_LOCK_RE.match(text):
        return "locks"
    if PROC_MOUNTINFO_RE.match(text):
        return "mountinfo"
    if PROC_CGROUP_RE.match(text):
        return "cgroup"
    if PROC_STAT_RE.match(text):
        return "stat"
    if PROC_BOOT_ID_RE.match(text):
        return "boot_id"
    return None


def _check_r_inv_3(
    path: str,
    raw_lines: list[str],
    code_lines: list[str],
    strings: list,
    test_lines: set[int],
    added_lines: set[int] | None,
) -> list[Violation]:
    if _is_test_path(path):
        return []
    violations: list[Violation] = []
    norm_path = path.replace("\\", "/")

    for lit in strings:
        if lit.line in test_lines:
            continue
        if added_lines is not None and lit.line not in added_lines:
            continue
        kind = _classify_proc_literal(lit.text)
        if kind is None:
            continue
        if norm_path in PROC_SSOT_MODULES[kind]:
            continue
        window = "\n".join(code_lines[max(0, lit.line - 2) : min(len(code_lines), lit.line + 1)])
        raw_line = raw_lines[lit.line - 1] if 0 < lit.line <= len(raw_lines) else ""
        if PROC_FS_OP_RE.search(window) or 'c"/proc/' in raw_line:
            violations.append(
                Violation(
                    rule="R-INV-3",
                    path=path,
                    line=lit.line,
                    message=f"direct /proc ({kind}) access outside canonical SSOT module",
                )
            )
    return violations


def _check_r_inv_4(
    path: str,
    content: str,
    code_text: str,
    starts: list[int],
    added_lines: set[int] | None,
) -> list[Violation]:
    violations: list[Violation] = []
    for m in ATTR_START_RE.finditer(code_text):
        bracket_idx = m.end() - 1
        attr_end = _balanced_end(code_text, bracket_idx, "[", "]")
        code_slice = code_text[m.start() : attr_end]
        raw_slice = content[m.start() : attr_end]
        start_line = _offset_to_line(starts, m.start())
        end_line = _offset_to_line(starts, max(m.start(), attr_end - 1))
        if not _line_overlaps(start_line, end_line, added_lines):
            continue
        if ALLOW_IN_ATTR_RE.search(code_slice):
            violations.append(
                Violation(
                    rule="R-INV-4",
                    path=path,
                    line=start_line,
                    message="use `#[expect(..., reason = \"...\")]` instead of `#[allow(...)]`",
                )
            )
            continue
        if EXPECT_IN_ATTR_RE.search(code_slice):
            if DEAD_CODE_RE.search(code_slice):
                violations.append(
                    Violation(
                        rule="R-INV-4",
                        path=path,
                        line=start_line,
                        message="dead_code suppression is forbidden; delete dead code or gate with #[cfg]",
                    )
                )
            elif not REASON_STR_RE.search(raw_slice):
                violations.append(
                    Violation(
                        rule="R-INV-4",
                        path=path,
                        line=start_line,
                        message="`#[expect(...)]` must include `reason = \"...\"`",
                    )
                )
    return violations


def _has_adjacent_safety(line_no: int, comments_by_line: dict[int, str], code_lines: list[str]) -> bool:
    if line_no in comments_by_line and SAFETY_TEXT_RE.search(comments_by_line[line_no]):
        return True

    idx = line_no - 2
    code_steps = 0
    while idx >= 0:
        ln = idx + 1
        comment_text = comments_by_line.get(ln, "")
        code = code_lines[idx].strip()

        if comment_text:
            block_idx = idx
            while block_idx >= 0 and (block_idx + 1) in comments_by_line:
                if SAFETY_TEXT_RE.search(comments_by_line[block_idx + 1]):
                    return True
                if code_lines[block_idx].strip():
                    break
                block_idx -= 1
            if not code:
                idx = block_idx
                continue

        if not code:
            idx -= 1
            continue

        if code.startswith("#[") or code.startswith("#!["):
            idx -= 1
            continue

        if ";" in code or "}" in code or code.endswith("{"):
            break

        code_steps += 1
        if code_steps > 3:
            break
        idx -= 1

    return False


def _check_r_inv_5(
    path: str,
    code_lines: list[str],
    comments: list,
    test_lines: set[int],
    added_lines: set[int] | None,
) -> list[Violation]:
    violations: list[Violation] = []
    comments_by_line = {c.line: c.raw for c in comments}

    for ln, code in enumerate(code_lines, start=1):
        if ln in test_lines:
            continue
        if added_lines is not None and ln not in added_lines:
            continue
        if UNWRAP_RE.search(code):
            violations.append(
                Violation(
                    rule="R-INV-5",
                    path=path,
                    line=ln,
                    message="non-test `.unwrap()` forbidden; propagate error or document invariant",
                )
            )
        if PANIC_MACRO_RE.search(code):
            violations.append(
                Violation(
                    rule="R-INV-5",
                    path=path,
                    line=ln,
                    message="non-test `panic!()` forbidden",
                )
            )
        if UNSAFE_BLOCK_RE.search(code) and not _has_adjacent_safety(ln, comments_by_line, code_lines):
            violations.append(
                Violation(
                    rule="R-INV-5",
                    path=path,
                    line=ln,
                    message="`unsafe` block requires an adjacent `// SAFETY:` invariant comment",
                )
            )

    return violations


def check_file(path: str, content: str, added_lines: set[int] | None) -> list[Violation]:
    lexed = scan_rust_source(content)
    code_lines = lexed.code_lines
    raw_lines = content.splitlines()
    code_text = "\n".join(code_lines)
    starts = _line_starts(code_lines)
    test_lines = _collect_test_lines(path, code_lines)

    violations: list[Violation] = []
    violations.extend(_check_r_inv_1(path, code_text, starts, added_lines))
    violations.extend(_check_r_inv_2(path, code_text, starts, added_lines))
    violations.extend(_check_r_inv_3(path, raw_lines, code_lines, lexed.strings, test_lines, added_lines))
    violations.extend(_check_r_inv_4(path, content, code_text, starts, added_lines))
    violations.extend(_check_r_inv_5(path, code_lines, lexed.comments, test_lines, added_lines))
    return violations


def main(argv: list[str]) -> int:
    parser = build_cli_parser("Check Rust diffs or files for R-INV-1..5 invariants.")
    args = parser.parse_args(argv)
    repo = Path(args.repo)
    mode, diff_spec, files = resolve_mode(args)
    try:
        targets = collect_targets(repo, mode=mode, diff_spec=diff_spec, files=files, exts={".rs"})
    except RuntimeError as err:
        print(f"error: {err}", file=sys.stderr)
        return 2

    violations: list[Violation] = []
    for target in targets:
        violations.extend(check_file(target.path, target.content, target.added_lines))

    for v in violations:
        print(f"{v.path}:{v.line}: [{v.rule}] {v.message}", file=sys.stderr)
    if violations:
        print(f"lint-rust-invariants: {len(violations)} violation(s)", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
