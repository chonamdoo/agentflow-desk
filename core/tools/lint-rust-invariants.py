#!/usr/bin/env python3
from __future__ import annotations

import bisect
import re
import sys
from pathlib import Path

from lint_diff_lib import (
    Violation,
    build_cli_parser,
    collect_targets,
    report_violations,
    resolve_mode,
)
from lint_rust_lex import scan_rust_source

OFLAGS_OPEN_RE = re.compile(r"\bOFlags::(?:RDONLY|WRONLY|RDWR|DIRECTORY|CREATE|PATH)\b")
OFLAGS_CLOEXEC_RE = re.compile(r"\bOFlags::CLOEXEC\b")
LIBC_OPEN_FLAGS_RE = re.compile(r"\blibc::O_(?:RDONLY|WRONLY|RDWR|DIRECTORY|CREAT|PATH)\b")
LIBC_CLOEXEC_RE = re.compile(r"\blibc::O_CLOEXEC\b")
OPEN_CALL_RE = re.compile(r"(?<!\.)\b(?:rustix::fs::|libc::)?(?:open|openat)\s*\(")
OFLAGS_QUERY_RE = re.compile(r"(?:==|!=|\.(?:contains|intersects)\s*\()")

CRITICAL_CALL_RE = re.compile(
    r"\b(?:"
    r"seams::fault\w*|"
    r"fsync\w*|"
    r"sync_all\w*|"
    r"write_[A-Za-z0-9_]*atomic[A-Za-z0-9_]*|"
    r"kill_scope\w*|"
    r"reconcile_one_run\w*|"
    r"lock_timeout\w*|"
    r"confirm_durable"
    r")\b"
)
DISCARD_ASSIGN_RE = re.compile(r"(?:^|[;{}])\s*(?:let\s+)?(_[A-Za-z0-9_]*)(?:\s*:\s*[^=]+)?\s*=(?!>)")
TUPLE_HIDE_RE = re.compile(r"^\(\s*[A-Za-z_]\w*(?:\s*,\s*[A-Za-z_]\w*)+\s*,?\s*\)$")
OK_CALL_RE = re.compile(r"\.ok\s*\(\s*\)")

PROC_LOCK_RE = re.compile(r"^/proc/locks$")
PROC_MOUNTINFO_RE = re.compile(r"^/proc/self/mountinfo$")
PROC_CGROUP_RE = re.compile(r"^/proc/(?:self|\{[^}]*\}|\d+|<pid>)/cgroup$")
PROC_STAT_RE = re.compile(r"^/proc/(?:self|\{[^}]*\}|\d+|<pid>)/stat$")
PROC_BOOT_ID_RE = re.compile(r"^/proc/sys/kernel/random/boot_id$")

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
    "stat": frozenset({"crates/af-sandbox/src/supervise.rs", "crates/af-cli/src/managed.rs"}),
    "boot_id": frozenset({"crates/af-sandbox/src/epoch.rs"}),
}

ATTR_START_RE = re.compile(r"#!?\[")
ALLOW_IN_ATTR_RE = re.compile(r"\ballow\s*\(")
EXPECT_IN_ATTR_RE = re.compile(r"\bexpect\s*\(")
REASON_STR_RE = re.compile(r'\breason\s*=\s*"[^"]*\S[^"]*"')
BANNED_SUPPRESS_LINTS = (
    "dead_code",
    "unused",
    "warnings",
    "unsafe_op_in_unsafe_fn",
    "unused_must_use",
    "unfulfilled_lint_expectations",
    "clippy::all",
    "clippy::correctness",
    "clippy::suspicious",
    "clippy::restriction",
    "clippy::unwrap_used",
    "clippy::expect_used",
    "clippy::undocumented_unsafe_blocks",
    "clippy::panic",
    "clippy::todo",
    "clippy::unimplemented",
    "clippy::dbg_macro",
    "clippy::let_underscore_must_use",
    "clippy::disallowed_methods",
    "clippy::wildcard_imports",
)
BANNED_SUPPRESS_RE = re.compile(
    r"(?<![A-Za-z0-9_:])(?:" + "|".join(re.escape(x) for x in BANNED_SUPPRESS_LINTS) + r")(?![A-Za-z0-9_])"
)

UNWRAP_RE = re.compile(r"\.\s*unwrap\s*\(")
PANIC_MACRO_RE = re.compile(r"\bpanic!\s*\(")
UNSAFE_BLOCK_RE = re.compile(r"\bunsafe\s*\{")
UNSAFE_IMPL_RE = re.compile(r"\bunsafe\s+impl\b")
TEST_PATH_ATTR_RE = re.compile(r"^(?:[A-Za-z_]\w*::)*test(?:\s*\(.*\))?$")
SAFETY_TEXT_RE = re.compile(r"\bSAFETY\s*:", re.IGNORECASE)
ITEM_DECL_RE = re.compile(
    r"(?:pub(?:\s*\([^)]*\))?\s+)?(?:default\s+)?(?:const\s+)?(?:async\s+)?"
    r"(?:unsafe\s+)?(?:extern\s+)?(?:fn|struct|enum|union|trait|impl|mod)\b"
)


def _starts_item_decl(code_text: str, pos: int) -> bool:
    n = len(code_text)
    k = pos
    while k < n:
        if code_text[k].isspace():
            k += 1
        elif code_text.startswith("#[", k):
            k = _balanced_end(code_text, k + 1, "[", "]")
        else:
            break
    return bool(ITEM_DECL_RE.match(code_text, k))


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


def _split_top_level_commas(text: str) -> list[str]:
    parts: list[str] = []
    depth = 0
    start = 0
    for idx, ch in enumerate(text):
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            depth = max(0, depth - 1)
        elif ch == "," and depth == 0:
            part = text[start:idx].strip()
            if part:
                parts.append(part)
            start = idx + 1
    tail = text[start:].strip()
    if tail:
        parts.append(tail)
    return parts


def _cfg_pred_is_test_only(pred: str) -> bool:
    pred = pred.strip()
    if pred == "test":
        return True
    if pred.startswith("all(") and pred.endswith(")"):
        return any(_cfg_pred_is_test_only(arg) for arg in _split_top_level_commas(pred[4:-1]))
    return False


def _is_test_only_attr(attr_body: str) -> bool:
    body = re.sub(r"\s+", " ", attr_body.strip())
    if TEST_PATH_ATTR_RE.match(body):
        return True
    if body.startswith("cfg(") and body.endswith(")"):
        return _cfg_pred_is_test_only(body[4:-1])
    return False


def _iter_rust_statements(code_text: str) -> list[tuple[int, int]]:
    statements: list[tuple[int, int]] = []
    n = len(code_text)
    paren_depth = 0
    bracket_depth = 0
    stmt_start = 0
    i = 0

    while i < n:
        ch = code_text[i]
        if ch == "(":
            paren_depth += 1
        elif ch == ")":
            paren_depth = max(0, paren_depth - 1)
        elif ch == "[":
            bracket_depth += 1
        elif ch == "]":
            bracket_depth = max(0, bracket_depth - 1)
        elif paren_depth == 0 and bracket_depth == 0:
            if ch == ";":
                statements.append((stmt_start, i + 1))
                stmt_start = i + 1
            elif ch == "{":
                if i > stmt_start and code_text[stmt_start:i].strip():
                    statements.append((stmt_start, i))
                stmt_start = i + 1
            elif ch == "}":
                if i > stmt_start and code_text[stmt_start:i].strip():
                    statements.append((stmt_start, i))
                stmt_start = i + 1
        i += 1

    if stmt_start < n and code_text[stmt_start:n].strip():
        statements.append((stmt_start, n))
    return statements


def _collect_test_lines(path: str, code_lines: list[str]) -> set[int]:
    if _is_test_path(path):
        return set(range(1, len(code_lines) + 1))

    test_lines: set[int] = set()
    code_text = "\n".join(code_lines)
    starts = _line_starts(code_lines)
    n = len(code_text)
    i = 0
    brace_depth = 0
    inner_test_depths: list[int] = []
    pending_test: tuple[int, int, int, int] | None = None
    pending_is_item = False
    paren_depth = 0
    bracket_depth = 0

    while i < n:
        if code_text.startswith("#![", i):
            attr_start_line = _offset_to_line(starts, i)
            attr_end = _balanced_end(code_text, i + 2, "[", "]")
            if _is_test_only_attr(code_text[i + 3 : attr_end - 1]):
                if brace_depth == 0:
                    test_lines.update(range(attr_start_line, len(code_lines) + 1))
                    return test_lines
                inner_test_depths.append(brace_depth)
            i = attr_end
            continue

        if code_text.startswith("#[", i):
            attr_start_line = _offset_to_line(starts, i)
            attr_end = _balanced_end(code_text, i + 1, "[", "]")
            if _is_test_only_attr(code_text[i + 2 : attr_end - 1]) and pending_test is None:
                pending_test = (attr_start_line, paren_depth, bracket_depth, brace_depth)
                pending_is_item = _starts_item_decl(code_text, attr_end)
            i = attr_end
            continue

        ch = code_text[i]
        if inner_test_depths and brace_depth >= inner_test_depths[-1]:
            test_lines.add(_offset_to_line(starts, i))

        if ch == "(":
            paren_depth += 1
        elif ch == ")":
            if pending_test is not None and paren_depth <= pending_test[1] and bracket_depth <= pending_test[2] and brace_depth == pending_test[3]:
                end_line = _offset_to_line(starts, i)
                test_lines.update(range(pending_test[0], end_line + 1))
                pending_test = None
                pending_is_item = False
            paren_depth = max(0, paren_depth - 1)
        elif ch == "[":
            bracket_depth += 1
        elif ch == "]":
            if pending_test is not None and bracket_depth <= pending_test[2] and paren_depth <= pending_test[1] and brace_depth == pending_test[3]:
                end_line = _offset_to_line(starts, i)
                test_lines.update(range(pending_test[0], end_line + 1))
                pending_test = None
                pending_is_item = False
            bracket_depth = max(0, bracket_depth - 1)
        elif ch == "{":
            brace_depth += 1
            if pending_test is not None and (paren_depth, bracket_depth, brace_depth - 1) == pending_test[1:]:
                block_end = _balanced_end(code_text, i, "{", "}")
                end_line = _offset_to_line(starts, max(0, block_end - 1))
                test_lines.update(range(pending_test[0], end_line + 1))
                pending_test = None
                pending_is_item = False
                brace_depth -= 1
                i = block_end
                continue
        elif ch == "}":
            if pending_test is not None and brace_depth <= pending_test[3]:
                end_line = _offset_to_line(starts, i)
                if end_line > pending_test[0]:
                    test_lines.update(range(pending_test[0], end_line))
                else:
                    test_lines.add(pending_test[0])
                pending_test = None
                pending_is_item = False
            if inner_test_depths and brace_depth == inner_test_depths[-1]:
                inner_test_depths.pop()
            brace_depth = max(0, brace_depth - 1)
        elif (
            (ch == ";" or (ch == "," and not pending_is_item))
            and pending_test is not None
            and (paren_depth, bracket_depth, brace_depth) == pending_test[1:]
        ):
            end_line = _offset_to_line(starts, i)
            test_lines.update(range(pending_test[0], end_line + 1))
            pending_test = None
            pending_is_item = False

        i += 1

    return test_lines


def _check_r_inv_1(
    path: str,
    code_text: str,
    starts: list[int],
    statements: list[tuple[int, int]],
    added_lines: set[int] | None,
) -> list[Violation]:
    violations: list[Violation] = []
    seen_lines: set[int] = set()

    for m in OPEN_CALL_RE.finditer(code_text):
        open_paren = m.end() - 1
        call_end = _balanced_end(code_text, open_paren, "(", ")")
        call_expr = code_text[m.start() : call_end]
        start_line = _offset_to_line(starts, m.start())
        end_line = _offset_to_line(starts, max(m.start(), call_end - 1))
        if not _line_overlaps(start_line, end_line, added_lines):
            continue
        is_rustix_open = OFLAGS_OPEN_RE.search(call_expr) and not OFLAGS_CLOEXEC_RE.search(call_expr)
        is_libc_open = LIBC_OPEN_FLAGS_RE.search(call_expr) and not LIBC_CLOEXEC_RE.search(call_expr)
        if is_rustix_open or is_libc_open:
            seen_lines.add(start_line)
            violations.append(
                Violation(
                    rule="R-INV-1",
                    path=path,
                    line=start_line,
                    message="open mode must include OFlags::CLOEXEC / O_CLOEXEC",
                )
            )

    for stmt_start, stmt_end in statements:
        stmt = code_text[stmt_start:stmt_end]
        m = OFLAGS_OPEN_RE.search(stmt)
        if m is None or OFLAGS_QUERY_RE.search(stmt):
            continue
        stmt_start_line = _offset_to_line(starts, stmt_start)
        stmt_end_line = _offset_to_line(starts, max(stmt_start, stmt_end - 1))
        if not _line_overlaps(stmt_start_line, stmt_end_line, added_lines):
            continue
        flag_line = _offset_to_line(starts, stmt_start + m.start())
        if flag_line in seen_lines or stmt_start_line in seen_lines:
            continue
        if not OFLAGS_CLOEXEC_RE.search(stmt):
            seen_lines.add(flag_line)
            violations.append(
                Violation(
                    rule="R-INV-1",
                    path=path,
                    line=flag_line,
                    message="OFlags open mode constant/expression must include OFlags::CLOEXEC",
                )
            )

    return violations


def _check_r_inv_2(
    path: str,
    code_text: str,
    starts: list[int],
    statements: list[tuple[int, int]],
    added_lines: set[int] | None,
) -> list[Violation]:
    violations: list[Violation] = []
    seen_lines: set[int] = set()

    for stmt_start, stmt_end in statements:
        stmt = code_text[stmt_start:stmt_end]
        stmt_start_line = _offset_to_line(starts, stmt_start)
        stmt_end_line = _offset_to_line(starts, max(stmt_start, stmt_end - 1))
        if not _line_overlaps(stmt_start_line, stmt_end_line, added_lines):
            continue

        dm = DISCARD_ASSIGN_RE.match(stmt)
        if dm is not None:
            rhs = stmt[dm.end() :].rstrip()
            if rhs.endswith(";"):
                rhs = rhs[:-1].rstrip()
            assign_line = _offset_to_line(starts, stmt_start + dm.start(1))
            if not rhs.endswith("?"):
                if dm.group(1) != "_" and rhs.lstrip().startswith("match "):
                    continue
                if CRITICAL_CALL_RE.search(rhs):
                    seen_lines.add(assign_line)
                    violations.append(
                        Violation(
                            rule="R-INV-2",
                            path=path,
                            line=assign_line,
                            message="must not discard critical result with `_` binding",
                        )
                    )
                    continue
                if dm.group(1) == "_" and TUPLE_HIDE_RE.match(rhs.strip()):
                    seen_lines.add(assign_line)
                    violations.append(
                        Violation(
                            rule="R-INV-2",
                            path=path,
                            line=assign_line,
                            message="must not mask unused parameters with `let _ = (...)`",
                        )
                    )
                    continue

        for om in OK_CALL_RE.finditer(stmt):
            after_ok = stmt[om.end() :].strip()
            if not (after_ok.startswith(";") or after_ok == ""):
                continue
            receiver = stmt[: om.start()]
            ok_line = _offset_to_line(starts, stmt_start + om.start())
            if ok_line in seen_lines:
                continue
            if CRITICAL_CALL_RE.search(receiver):
                seen_lines.add(ok_line)
                violations.append(
                    Violation(
                        rule="R-INV-2",
                        path=path,
                        line=ok_line,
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
        if kind is None or norm_path in PROC_SSOT_MODULES[kind]:
            continue
        violations.append(
            Violation(
                rule="R-INV-3",
                path=path,
                line=lit.line,
                message=f"direct /proc ({kind}) access/literal outside canonical SSOT module",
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
            banned = BANNED_SUPPRESS_RE.search(code_slice)
            if banned is not None:
                violations.append(
                    Violation(
                        rule="R-INV-4",
                        path=path,
                        line=start_line,
                        message=f"suppressing safety/correctness lint `{banned.group(0)}` is forbidden",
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
        if ";" not in code_lines[line_no - 1] and "}" not in code_lines[line_no - 1]:
            return True

    idx = line_no - 2
    code_steps = 0
    blank_streak = 0
    while idx >= 0:
        ln = idx + 1
        comment_text = comments_by_line.get(ln, "")
        code = code_lines[idx].strip()

        if ";" in code or "}" in code or code.endswith("{"):
            break

        if comment_text:
            block_idx = idx
            while block_idx >= 0 and (block_idx + 1) in comments_by_line:
                blk_code = code_lines[block_idx].strip()
                if ";" in blk_code or "}" in blk_code or blk_code.endswith("{"):
                    return False
                if SAFETY_TEXT_RE.search(comments_by_line[block_idx + 1]):
                    return True
                if blk_code:
                    break
                block_idx -= 1
            if not code:
                idx = block_idx
                blank_streak = 0
                continue

        if not code:
            blank_streak += 1
            if blank_streak > 1:
                break
            idx -= 1
            continue

        blank_streak = 0
        if code.startswith("#[") or code.startswith("#!["):
            idx -= 1
            continue

        code_steps += 1
        if code_steps > 3:
            break
        idx -= 1

    return False


def _check_r_inv_5(
    path: str,
    code_lines: list[str],
    code_text: str,
    starts: list[int],
    comments: list,
    test_lines: set[int],
    added_lines: set[int] | None,
) -> list[Violation]:
    violations: list[Violation] = []
    comments_by_line = {c.line: c.raw for c in comments}

    for ln, code in enumerate(code_lines, start=1):
        if ln in test_lines or (added_lines is not None and ln not in added_lines):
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

    seen_unsafe_lines: set[int] = set()
    for regex, kind in ((UNSAFE_BLOCK_RE, "`unsafe` block"), (UNSAFE_IMPL_RE, "`unsafe impl`")):
        for m in regex.finditer(code_text):
            ln = _offset_to_line(starts, m.start())
            end_ln = _offset_to_line(starts, max(m.start(), m.end() - 1))
            if ln in test_lines or not _line_overlaps(ln, end_ln, added_lines):
                continue
            if ln in seen_unsafe_lines:
                continue
            if not _has_adjacent_safety(ln, comments_by_line, code_lines):
                seen_unsafe_lines.add(ln)
                violations.append(
                    Violation(
                        rule="R-INV-5",
                        path=path,
                        line=ln,
                        message=f"{kind} requires an adjacent `// SAFETY:` invariant comment",
                    )
                )

    return violations


def check_file(path: str, content: str, added_lines: set[int] | None) -> list[Violation]:
    content = content.replace("\r\n", "\n")
    lexed = scan_rust_source(content)
    code_lines = lexed.code_lines
    code_text = "\n".join(code_lines)
    starts = _line_starts(code_lines)
    statements = _iter_rust_statements(code_text)
    test_lines = _collect_test_lines(path, code_lines)

    violations: list[Violation] = []
    violations.extend(_check_r_inv_1(path, code_text, starts, statements, added_lines))
    violations.extend(_check_r_inv_2(path, code_text, starts, statements, added_lines))
    violations.extend(_check_r_inv_3(path, lexed.strings, test_lines, added_lines))
    violations.extend(_check_r_inv_4(path, content, code_text, starts, added_lines))
    violations.extend(_check_r_inv_5(path, code_lines, code_text, starts, lexed.comments, test_lines, added_lines))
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

    return report_violations("lint-rust-invariants", violations)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
