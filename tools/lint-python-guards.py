#!/usr/bin/env python3
from __future__ import annotations

import ast
import io
import re
import sys
import tokenize
from dataclasses import dataclass
from pathlib import Path

from lint_diff_lib import (
    NOQA_DIRECTIVE_RE,
    NOQA_VALID_RE,
    PRAGMA_DIRECTIVE_RE,
    PRAGMA_VALID_RE,
    TYPE_IGNORE_DIRECTIVE_RE,
    TYPE_IGNORE_VALID_RE,
    LintTarget,
    Violation,
    build_cli_parser,
    collect_subdir_python_files,
    collect_targets,
    report_violations,
    resolve_mode,
)

P6_FORBIDDEN_TOKENS = (
    "ledger.jsonl",
    "control.jsonl",
    "abort.intent",
    "aborted.json",
    "leader_ff.pending",
    "commit.gate",
    "scope.json",
    "guard.pid",
    "guard.lock",
    "timer.unit",
    ".agent-flow/runs",
    "agent-flow/runs",
    "agent-flow/control.jsonl",
    ".agent-flow",
    ".owner",
    "claims",
    "scopes",
    "pause.request",
    "project.json",
    "tools.lock.json",
    "requests.guard",
    "cgroup.procs",
    "cgroup.kill",
    "cgroup.freeze",
    "cgroup.events",
    "cgroup.subtree_control",
    "run-",
    "worker-",
    "verify-",
    "control-",
    "start-",
)

SAFE_AGENT_FLOW_RE = re.compile(
    r"(?:^|/)\.agent-flow-scratch(?:/|$)|(?:^|/)\.agent-flow/(?:profiles|bin|skills|spec\.md)(?:/|$)"
)

P6_WRITE_METHODS = frozenset(
    {
        "write_text",
        "write_bytes",
        "unlink",
        "rmdir",
        "mkdir",
        "chmod",
        "lchmod",
        "rename",
        "replace",
        "symlink_to",
        "hardlink_to",
        "touch",
    }
)
P6_OS_WRITE_FUNCS = frozenset(
    {
        "unlink",
        "remove",
        "rmdir",
        "removedirs",
        "mkdir",
        "makedirs",
        "chmod",
        "lchmod",
        "rename",
        "replace",
        "link",
        "symlink",
        "rmtree",
        "copy",
        "copy2",
        "copyfile",
        "copytree",
        "move",
        "truncate",
        "utime",
        "mkfifo",
        "mknod",
        "renames",
        "chown",
    }
)
P6_CLI_MUTATE_CMDS = frozenset(
    {"rm", "mv", "cp", "touch", "chmod", "truncate", "ln", "mkdir", "rmdir", "tee"}
)
P6_OS_WRITE_FLAGS = frozenset({"O_WRONLY", "O_RDWR", "O_CREAT", "O_TRUNC", "O_APPEND"})

HARMLESS_DEVNULL_RE = re.compile(r"(?:\d*|&)>>?\s*/dev/null\b|\d*>&(?:\d+|-)")
SHELL_MUTATE_RE = re.compile(
    r"(?:>>?|\b(?:rm|mv|cp|touch|chmod|ln|mkdir|rmdir|truncate|tee)\b)"
)
PY_WRITE_SNIPPET_RE = re.compile(
    r"\b(?:open|os\.open|write_text|write_bytes|unlink|rmdir|mkdir|rename|replace|rmtree)\b"
)
SUBPROCESS_CALLS = frozenset({"run", "Popen", "call", "check_call", "check_output"})
NON_PATH_RESULT_METHODS = frozenset(
    {
        "read_text",
        "read_bytes",
        "read",
        "readline",
        "readlines",
        "decode",
        "encode",
        "strip",
        "lstrip",
        "rstrip",
        "lower",
        "upper",
        "casefold",
        "title",
        "splitlines",
        "split",
        "rsplit",
        "partition",
        "rpartition",
        "format",
    }
)
TRY_STAR_TYPE = getattr(ast, "TryStar", ())
MATCH_TYPE = getattr(ast, "Match", ())
MATCH_AS_TYPE = getattr(ast, "MatchAs", ())
COMPOUND_STMT_TYPES = (
    ast.If,
    ast.For,
    ast.AsyncFor,
    ast.While,
    ast.With,
    ast.AsyncWith,
    ast.Try,
    *((MATCH_TYPE,) if MATCH_TYPE else ()),
    *((TRY_STAR_TYPE,) if TRY_STAR_TYPE else ()),
)


@dataclass(frozen=True)
class P6Finding:
    violation: Violation
    affected_lines: frozenset[int]


@dataclass
class P6State:
    taint: dict[str, set[int]]
    write_flags: dict[str, set[int]]
    write_modes: dict[str, set[int]]


def _is_afdesk_path(path: str) -> bool:
    norm = path.replace("\\", "/")
    return norm.startswith("tests/afdesk/") or "/tests/afdesk/" in norm


def _node_overlaps(node: ast.AST, added_lines: set[int] | None) -> bool:
    if added_lines is None:
        return True
    start = getattr(node, "lineno", 0)
    end = getattr(node, "end_lineno", start) or start
    return any(ln in added_lines for ln in range(start, end + 1))


def _collect_py_guard_1_aliases(
    tree: ast.AST,
) -> tuple[set[str], set[str], set[str], set[str], set[str], set[str]]:
    pytest_aliases = {"pytest"}
    unittest_aliases = {"unittest"}
    mark_aliases = {"mark"}
    skip_fns: set[str] = set()
    skip_attrs: set[str] = set()
    skip_exceptions: set[str] = set()

    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                if alias.name == "pytest":
                    pytest_aliases.add(alias.asname or "pytest")
                elif alias.name == "unittest":
                    unittest_aliases.add(alias.asname or "unittest")
        elif isinstance(node, ast.ImportFrom):
            if node.module in {"pytest", "_pytest.outcomes"}:
                for alias in node.names:
                    local = alias.asname or alias.name
                    if alias.name == "mark" and node.module == "pytest":
                        mark_aliases.add(local)
                    elif alias.name in {"skip", "xfail", "importorskip", "Failed", "Skipped"}:
                        skip_fns.add(local)
                        if alias.name == "Skipped":
                            skip_exceptions.add(local)
            elif node.module == "unittest":
                for alias in node.names:
                    local = alias.asname or alias.name
                    if alias.name in {"skip", "skipIf", "skipUnless", "expectedFailure", "SkipTest"}:
                        skip_fns.add(local)
                        if alias.name == "SkipTest":
                            skip_exceptions.add(local)
            elif node.module == "pytest.mark":
                for alias in node.names:
                    if alias.name in {"skip", "skipif", "xfail"}:
                        skip_attrs.add(alias.asname or alias.name)

    assigns = [n for n in ast.walk(tree) if isinstance(n, (ast.Assign, ast.AnnAssign)) and n.value is not None]
    for _ in range(2):
        for stmt in assigns:
            names = _target_names(stmt.target) if isinstance(stmt, ast.AnnAssign) else [
                n for t in stmt.targets for n in _target_names(t)
            ]
            val = stmt.value
            if isinstance(val, ast.Name):
                if val.id in pytest_aliases:
                    pytest_aliases.update(names)
                if val.id in unittest_aliases:
                    unittest_aliases.update(names)
                if val.id in mark_aliases:
                    mark_aliases.update(names)
                if val.id in skip_fns:
                    skip_fns.update(names)
                if val.id in skip_attrs:
                    skip_attrs.update(names)
                if val.id in skip_exceptions:
                    skip_exceptions.update(names)
            elif isinstance(val, ast.Attribute) and isinstance(val.value, ast.Name):
                base_id = val.value.id
                if base_id in pytest_aliases and val.attr == "mark":
                    mark_aliases.update(names)
                elif base_id in pytest_aliases and val.attr in {"skip", "xfail", "importorskip"}:
                    skip_fns.update(names)
                elif base_id in mark_aliases and val.attr in {"skip", "skipif", "xfail"}:
                    skip_fns.update(names)
                    skip_attrs.update(names)
                elif base_id in unittest_aliases and (
                    val.attr.startswith("skip") or val.attr in {"expectedFailure", "SkipTest"}
                ):
                    skip_fns.update(names)
                    if val.attr == "SkipTest":
                        skip_exceptions.update(names)
            elif (
                isinstance(val, ast.Attribute)
                and val.attr in {"skip", "skipif", "xfail"}
                and isinstance(val.value, ast.Attribute)
                and val.value.attr == "mark"
                and isinstance(val.value.value, ast.Name)
                and val.value.value.id in pytest_aliases
            ):
                skip_fns.update(names)
                skip_attrs.update(names)

    return pytest_aliases, unittest_aliases, mark_aliases, skip_fns, skip_attrs, skip_exceptions


def _check_py_guard_1(path: str, tree: ast.AST, added_lines: set[int] | None) -> list[Violation]:
    effective_added = None if _is_afdesk_path(path) else added_lines
    pytest_aliases, unittest_aliases, mark_aliases, imported_skip_fns, imported_skip_attrs, skip_exceptions = (
        _collect_py_guard_1_aliases(tree)
    )

    violations: list[Violation] = []
    seen: set[tuple[int, str]] = set()

    def add_violation(node: ast.AST, detail: str) -> None:
        if not _node_overlaps(node, effective_added):
            return
        ln = getattr(node, "lineno", 1)
        key = (ln, detail)
        if key not in seen:
            seen.add(key)
            violations.append(Violation(rule="PY-GUARD-1", path=path, line=ln, message=detail))

    for node in ast.walk(tree):
        if isinstance(node, ast.Attribute):
            base = node.value
            if node.attr in {"skip", "skipif", "xfail"}:
                if (isinstance(base, ast.Attribute) and base.attr == "mark") or (
                    isinstance(base, ast.Name) and base.id in mark_aliases
                ):
                    add_violation(node, f"pytest.mark.{node.attr} is forbidden")
            elif isinstance(base, ast.Name) and base.id in unittest_aliases and (
                node.attr.startswith("skip") or node.attr in {"expectedFailure", "SkipTest"}
            ):
                add_violation(node, f"unittest.{node.attr} is forbidden")
            elif (
                isinstance(base, ast.Attribute)
                and isinstance(base.value, ast.Name)
                and base.value.id in pytest_aliases
                and base.attr == "skip"
                and node.attr == "Exception"
            ):
                add_violation(node, "pytest.skip.Exception is forbidden")
        elif isinstance(node, ast.Call):
            fn = node.func
            if isinstance(fn, ast.Attribute) and isinstance(fn.value, ast.Name):
                if fn.value.id in pytest_aliases and fn.attr in {"skip", "xfail", "importorskip"}:
                    add_violation(node, f"pytest.{fn.attr}() is forbidden")
                elif fn.value.id in unittest_aliases and (
                    fn.attr.startswith("skip") or fn.attr in {"expectedFailure", "SkipTest"}
                ):
                    add_violation(node, f"unittest.{fn.attr}() is forbidden")
            elif isinstance(fn, ast.Attribute) and fn.attr == "skipTest":
                add_violation(node, "skipTest() is forbidden")
            elif isinstance(fn, ast.Name) and fn.id in imported_skip_fns:
                add_violation(node, f"{fn.id}() skip/xfail helper is forbidden")
        elif isinstance(node, ast.Raise) and node.exc is not None:
            if isinstance(node.exc, ast.Name) and node.exc.id in skip_exceptions:
                add_violation(node, f"raising {node.exc.id} is forbidden")
        elif (
            isinstance(node, ast.Name)
            and not isinstance(node.ctx, ast.Store)
            and node.id in imported_skip_attrs
        ):
            add_violation(node, f"{node.id} mark is forbidden")

    return violations


def _literal_join_text(node: ast.AST) -> str | None:
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return node.value
    if isinstance(node, ast.JoinedStr):
        parts = [
            val.value if (isinstance(val, ast.Constant) and isinstance(val.value, str)) else "{_}"
            for val in node.values
        ]
        return "".join(parts)
    if isinstance(node, ast.BinOp):
        left = _literal_join_text(node.left)
        right = _literal_join_text(node.right)
        if isinstance(node.op, ast.Div):
            if left is not None and right is not None:
                return f"{left.rstrip('/')}/{right.lstrip('/')}"
            return right if left is None else left
        if isinstance(node.op, ast.Add):
            if left is not None and right is not None:
                return left + right
            return right if left is None else left
    if isinstance(node, ast.Call):
        is_join = (
            isinstance(node.func, ast.Attribute)
            and node.func.attr == "join"
            and isinstance(node.func.value, ast.Attribute)
            and node.func.value.attr == "path"
        ) or (isinstance(node.func, ast.Name) and node.func.id == "Path")
        if is_join:
            segs = [_literal_join_text(a) for a in node.args]
            kept = [s.strip("/") for s in segs if s is not None]
            if kept:
                return "/".join(kept)
    return None


def _match_forbidden_token(text: str) -> str | None:
    cleaned = SAFE_AGENT_FLOW_RE.sub("", text)
    for tok in P6_FORBIDDEN_TOKENS:
        if tok in cleaned:
            return tok
    if text == "active":
        return "active"
    return None


def _node_lines(node: ast.AST, line_offset: int) -> set[int]:
    start = getattr(node, "lineno", 1)
    end = getattr(node, "end_lineno", start) or start
    return set(range(line_offset + start, line_offset + end + 1))


def _has_tainted_name(node: ast.AST, taint: dict[str, set[int]]) -> bool:
    return any(isinstance(sub, ast.Name) and sub.id in taint for sub in ast.walk(node))


def _tainted_var_lines(node: ast.AST, taint: dict[str, set[int]]) -> set[int]:
    lines: set[int] = set()
    for sub in ast.walk(node):
        if isinstance(sub, ast.Name) and sub.id in taint:
            lines.update(taint[sub.id])
    return lines


def _expr_taint_info(node: ast.AST, taint: dict[str, set[int]]) -> tuple[str | None, set[int]]:
    joined = _literal_join_text(node)
    if joined is not None:
        tok = _match_forbidden_token(joined)
        if tok is not None:
            return tok, _tainted_var_lines(node, taint)
        if not _has_tainted_name(node, taint):
            return None, set()
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return _match_forbidden_token(node.value), set()
    if isinstance(node, ast.Name):
        return (node.id, set(taint[node.id])) if node.id in taint else (None, set())
    if isinstance(node, ast.Attribute):
        return _expr_taint_info(node.value, taint)
    if isinstance(node, ast.Subscript):
        return _combine_taint_checks(
            _expr_taint_info(node.value, taint),
            _expr_taint_info(node.slice, taint),
        )
    if isinstance(node, ast.JoinedStr):
        return _combine_taint_list([_expr_taint_info(v, taint) for v in node.values])
    if isinstance(node, ast.FormattedValue):
        return _expr_taint_info(node.value, taint)
    if isinstance(node, ast.BinOp):
        return _combine_taint_checks(
            _expr_taint_info(node.left, taint),
            _expr_taint_info(node.right, taint),
        )
    if isinstance(node, ast.Call):
        checks = [_expr_taint_info(arg, taint) for arg in node.args]
        checks.extend(_expr_taint_info(kw.value, taint) for kw in node.keywords)
        if isinstance(node.func, ast.Attribute):
            checks.append(_expr_taint_info(node.func.value, taint))
        return _combine_taint_list(checks)
    return None, set()


def _combine_taint_checks(
    first: tuple[str | None, set[int]],
    second: tuple[str | None, set[int]],
) -> tuple[str | None, set[int]]:
    return _combine_taint_list([first, second])


def _combine_taint_list(items: list[tuple[str | None, set[int]]]) -> tuple[str | None, set[int]]:
    hit: str | None = None
    lines: set[int] = set()
    for tok, src in items:
        if tok is not None:
            if hit is None:
                hit = tok
            lines.update(src)
    return hit, lines


def _is_write_mode_info(
    node: ast.AST | None,
    write_modes: dict[str, set[int]],
) -> tuple[bool, set[int]]:
    if node is None:
        return False, set()
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return any(ch in node.value for ch in ("w", "a", "x", "+")), set()
    if isinstance(node, ast.Name) and node.id in write_modes:
        return True, set(write_modes[node.id])
    return False, set()


def _flags_write_info(node: ast.AST, write_flags: dict[str, set[int]]) -> tuple[bool, set[int]]:
    hit = False
    lines: set[int] = set()
    for sub in ast.walk(node):
        if isinstance(sub, ast.Attribute) and sub.attr in P6_OS_WRITE_FLAGS:
            hit = True
        elif isinstance(sub, ast.Name):
            if sub.id in P6_OS_WRITE_FLAGS:
                hit = True
            if sub.id in write_flags:
                hit = True
                lines.update(write_flags[sub.id])
    return hit, lines


def _target_names(target: ast.AST) -> list[str]:
    if isinstance(target, ast.Name):
        return [target.id]
    if isinstance(target, (ast.Tuple, ast.List)):
        out: list[str] = []
        for elt in target.elts:
            out.extend(_target_names(elt))
        return out
    return []


def _extract_inline_source(
    node: ast.AST,
    taint: dict[str, set[int]],
    line_offset: int,
) -> tuple[str | None, bool, set[int]]:
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return node.value, False, set()
    if isinstance(node, ast.JoinedStr):
        parts: list[str] = []
        expr_tainted = False
        expr_lines: set[int] = set()
        for val in node.values:
            if isinstance(val, ast.Constant) and isinstance(val.value, str):
                parts.append(val.value)
            elif isinstance(val, ast.FormattedValue):
                hit, src_lines = _expr_taint_info(val.value, taint)
                if hit is not None:
                    expr_tainted = True
                    expr_lines.update(src_lines)
                    expr_lines.update(_node_lines(val.value, line_offset))
                parts.append("_p6_expr")
        return "".join(parts), expr_tainted, expr_lines
    return None, False, set()


def _has_shell_mutation(text: str) -> bool:
    stripped = HARMLESS_DEVNULL_RE.sub("", text)
    return bool(SHELL_MUTATE_RE.search(stripped))


def _argv_cmd_name(node: ast.AST) -> str | None:
    if isinstance(node, ast.Attribute) and isinstance(node.value, ast.Name):
        if node.value.id == "sys" and node.attr == "executable":
            return "python"
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return Path(node.value).name
    if isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and node.func.id == "str":
        return _argv_cmd_name(node.args[0]) if node.args else None
    return None


def _check_inline_cli_mutate(
    seq: ast.List | ast.Tuple,
    args: list[ast.expr],
    cmd_name: str,
    path: str,
    taint: dict[str, set[int]],
    line_offset: int,
) -> list[P6Finding]:
    findings: list[P6Finding] = []
    seq_lines = _node_lines(seq, line_offset)
    for arg in args:
        hit, src_lines = _expr_taint_info(arg, taint)
        if hit is not None:
            ln = line_offset + getattr(arg, "lineno", getattr(seq, "lineno", 1))
            findings.append(
                P6Finding(
                    violation=Violation(
                        rule="PY-GUARD-2",
                        path=path,
                        line=ln,
                        message=f"P6 CLI {cmd_name} on {hit!r}",
                    ),
                    affected_lines=frozenset(seq_lines | src_lines),
                )
            )
    return findings


def _check_inline_python_c(
    snippet: str,
    path: str,
    lineno: int,
    init_taint: dict[str, set[int]],
    prefix_lines: set[int],
    fallback_lines: set[int],
) -> list[P6Finding]:
    try:
        inner = _check_p6_ast(
            snippet,
            path,
            initial_taint=init_taint,
            line_offset=lineno - 1,
        )
        return [
            P6Finding(
                violation=f.violation,
                affected_lines=frozenset(f.affected_lines | prefix_lines),
            )
            for f in inner
        ]
    except SyntaxError:
        tok = _match_forbidden_token(snippet)
        if (tok or init_taint) and PY_WRITE_SNIPPET_RE.search(snippet):
            return [
                P6Finding(
                    violation=Violation(
                        rule="PY-GUARD-2",
                        path=path,
                        line=lineno,
                        message=f"P6 inline python -c write on {tok or 'tainted expr'!r}",
                    ),
                    affected_lines=frozenset(fallback_lines),
                )
            ]
        return []


def _check_inline_subprocess_node(
    seq: ast.List | ast.Tuple,
    path: str,
    taint: dict[str, set[int]],
    line_offset: int,
) -> list[P6Finding]:
    elts = seq.elts
    if len(elts) < 2:
        return []
    findings: list[P6Finding] = []
    cmd_idx = 1 if (_argv_cmd_name(elts[0]) == "env" and len(elts) >= 3) else 0
    cmd_name = _argv_cmd_name(elts[cmd_idx])

    if cmd_name in P6_CLI_MUTATE_CMDS:
        return _check_inline_cli_mutate(seq, elts[cmd_idx + 1 :], cmd_name, path, taint, line_offset)

    is_python = bool(cmd_name and cmd_name.startswith("python"))
    is_shell = cmd_name in {"sh", "bash", "dash", "zsh"}
    if not (is_python or is_shell):
        return []

    for idx in range(cmd_idx + 1, len(elts) - 1):
        flag = elts[idx]
        if not (
            isinstance(flag, ast.Constant)
            and isinstance(flag.value, str)
            and flag.value.startswith("-")
            and "c" in flag.value
        ):
            continue
        code_node = elts[idx + 1]
        snippet, expr_tainted, expr_lines = _extract_inline_source(code_node, taint, line_offset)
        if snippet is None:
            continue
        extra_hits: list[tuple[str, set[int]]] = []
        extra_src_lines: set[int] = set()
        for extra_arg in elts[idx + 2 :]:
            arg_hit, arg_src = _expr_taint_info(extra_arg, taint)
            if arg_hit is not None:
                lines = arg_src | _node_lines(extra_arg, line_offset)
                extra_hits.append((arg_hit, lines))
                extra_src_lines.update(lines)
        code_lines = _node_lines(code_node, line_offset)
        prefix_lines = (
            _node_lines(elts[cmd_idx], line_offset) | _node_lines(flag, line_offset) | code_lines
        )
        fallback_lines = prefix_lines | expr_lines | extra_src_lines
        lineno = line_offset + getattr(code_node, "lineno", getattr(seq, "lineno", 1))
        if is_python:
            init_taint: dict[str, set[int]] = {}
            if expr_tainted:
                init_taint["_p6_expr"] = set(expr_lines)
            if extra_hits:
                init_taint["sys"] = set(extra_src_lines)
                init_taint["argv"] = set(extra_src_lines)
            findings.extend(
                _check_inline_python_c(snippet, path, lineno, init_taint, prefix_lines, fallback_lines)
            )
        elif is_shell:
            tok = _match_forbidden_token(snippet)
            if (tok or expr_tainted or extra_hits) and _has_shell_mutation(snippet):
                label = tok or (extra_hits[0][0] if extra_hits else "tainted expr")
                findings.append(
                    P6Finding(
                        violation=Violation(
                            rule="PY-GUARD-2",
                            path=path,
                            line=lineno,
                            message=f"P6 inline shell -c mutation on {label!r}",
                        ),
                        affected_lines=frozenset(fallback_lines),
                    )
                )
    return findings


def _clone_p6_state(state: P6State) -> P6State:
    return P6State(
        taint={k: set(v) for k, v in state.taint.items()},
        write_flags={k: set(v) for k, v in state.write_flags.items()},
        write_modes={k: set(v) for k, v in state.write_modes.items()},
    )


def _merge_line_maps(maps: list[dict[str, set[int]]]) -> dict[str, set[int]]:
    merged: dict[str, set[int]] = {}
    for m in maps:
        for k, lines in m.items():
            if k in merged:
                merged[k].update(lines)
            else:
                merged[k] = set(lines)
    return merged


def _merge_p6_states(states: list[P6State]) -> P6State:
    return P6State(
        taint=_merge_line_maps([s.taint for s in states]),
        write_flags=_merge_line_maps([s.write_flags for s in states]),
        write_modes=_merge_line_maps([s.write_modes for s in states]),
    )


def _assign_p6_state(target: P6State, source: P6State) -> None:
    target.taint = source.taint
    target.write_flags = source.write_flags
    target.write_modes = source.write_modes


def _apply_binding(
    names: list[str],
    value: ast.AST | None,
    state: P6State,
    stmt_lines: set[int],
) -> None:
    hit, hit_lines = _expr_taint_info(value, state.taint) if value is not None else (None, set())
    is_wf, wf_lines = _flags_write_info(value, state.write_flags) if value is not None else (False, set())
    is_wm, wm_lines = _is_write_mode_info(value, state.write_modes) if value is not None else (False, set())
    for name in names:
        if hit is not None:
            state.taint[name] = set(stmt_lines | hit_lines)
        else:
            state.taint.pop(name, None)
        if is_wf:
            state.write_flags[name] = set(stmt_lines | wf_lines)
        else:
            state.write_flags.pop(name, None)
        if is_wm:
            state.write_modes[name] = set(stmt_lines | wm_lines)
        else:
            state.write_modes.pop(name, None)


def _update_taint_for_stmt(stmt: ast.stmt, state: P6State, line_offset: int) -> None:
    if isinstance(stmt, ast.Assign):
        names = [n for t in stmt.targets for n in _target_names(t)]
        _apply_binding(names, stmt.value, state, _node_lines(stmt, line_offset))
    elif isinstance(stmt, ast.AnnAssign) and isinstance(stmt.target, ast.Name):
        _apply_binding([stmt.target.id], stmt.value, state, _node_lines(stmt, line_offset))
    elif isinstance(stmt, ast.AugAssign):
        names = _target_names(stmt.target)
        stmt_lines = _node_lines(stmt, line_offset)
        val_hit, val_lines = _expr_taint_info(stmt.value, state.taint)
        for name in names:
            if name in state.taint or val_hit is not None:
                combined = set(state.taint.get(name, set()))
                combined.update(stmt_lines)
                combined.update(val_lines)
                state.taint[name] = combined
    elif isinstance(stmt, (ast.For, ast.AsyncFor)):
        hit, src_lines = _expr_taint_info(stmt.iter, state.taint)
        if hit is not None:
            bind_lines = _node_lines(stmt.iter, line_offset) | src_lines
            for name in _target_names(stmt.target):
                state.taint.setdefault(name, set()).update(bind_lines)
    elif isinstance(stmt, (ast.With, ast.AsyncWith)):
        for item in stmt.items:
            if item.optional_vars is None:
                continue
            hit, src_lines = _expr_taint_info(item.context_expr, state.taint)
            if hit is not None:
                bind_lines = _node_lines(item.context_expr, line_offset) | src_lines
                for name in _target_names(item.optional_vars):
                    state.taint.setdefault(name, set()).update(bind_lines)


def _call_arg(call: ast.Call, pos: int, kw_name: str) -> ast.AST | None:
    if len(call.args) > pos:
        return call.args[pos]
    return next((k.value for k in call.keywords if k.arg == kw_name), None)


def _check_call_args_p6(
    call: ast.Call,
    label: str,
    path: str,
    line_offset: int,
    taint: dict[str, set[int]],
) -> list[P6Finding]:
    out: list[P6Finding] = []
    ln = line_offset + call.lineno
    call_lines = _node_lines(call, line_offset)
    for arg in call.args:
        hit, src_lines = _expr_taint_info(arg, taint)
        if hit is not None:
            out.append(
                P6Finding(
                    violation=Violation(rule="PY-GUARD-2", path=path, line=ln, message=f"P6 {label} on {hit!r}"),
                    affected_lines=frozenset(call_lines | src_lines),
                )
            )
    for kw in call.keywords:
        hit, src_lines = _expr_taint_info(kw.value, taint)
        if hit is not None:
            out.append(
                P6Finding(
                    violation=Violation(rule="PY-GUARD-2", path=path, line=ln, message=f"P6 {label} kw on {hit!r}"),
                    affected_lines=frozenset(call_lines | src_lines),
                )
            )
    return out


def _open_finding(
    path: str,
    ln: int,
    label: str,
    hit: str,
    affected: set[int],
) -> list[P6Finding]:
    return [
        P6Finding(
            violation=Violation(rule="PY-GUARD-2", path=path, line=ln, message=f"P6 {label} on {hit!r}"),
            affected_lines=frozenset(affected),
        )
    ]


def _check_open_call_p6(
    call: ast.Call,
    path: str,
    line_offset: int,
    state: P6State,
) -> list[P6Finding]:
    ln = line_offset + call.lineno
    call_lines = _node_lines(call, line_offset)
    if isinstance(call.func, ast.Attribute) and isinstance(call.func.value, ast.Name):
        mod = call.func.value.id
        if mod == "os":
            path_arg = _call_arg(call, 0, "path")
            flags_arg = _call_arg(call, 1, "flags")
            if flags_arg is not None and path_arg is not None:
                is_wf, wf_lines = _flags_write_info(flags_arg, state.write_flags)
                if is_wf:
                    hit, src_lines = _expr_taint_info(path_arg, state.taint)
                    if hit is not None:
                        return _open_finding(path, ln, "os.open(write)", hit, call_lines | wf_lines | src_lines)
            return []
        if mod in {"io", "builtins", "Path"}:
            path_arg = _call_arg(call, 0, "file")
            mode_arg = _call_arg(call, 1, "mode")
            is_wm, wm_lines = _is_write_mode_info(mode_arg, state.write_modes)
            if path_arg is not None and is_wm:
                hit, src_lines = _expr_taint_info(path_arg, state.taint)
                if hit is not None:
                    return _open_finding(path, ln, f"{mod}.open(write)", hit, call_lines | wm_lines | src_lines)
            return []
    if isinstance(call.func, ast.Name):
        path_arg = _call_arg(call, 0, "file")
        mode_arg = _call_arg(call, 1, "mode")
        is_wm, wm_lines = _is_write_mode_info(mode_arg, state.write_modes)
        if path_arg is not None and is_wm:
            hit, src_lines = _expr_taint_info(path_arg, state.taint)
            if hit is not None:
                return _open_finding(path, ln, "open(write)", hit, call_lines | wm_lines | src_lines)
        return []
    assert isinstance(call.func, ast.Attribute)
    mode_arg = _call_arg(call, 0, "mode")
    is_wm, wm_lines = _is_write_mode_info(mode_arg, state.write_modes)
    if is_wm:
        hit, src_lines = _expr_taint_info(call.func.value, state.taint)
        if hit is not None:
            return _open_finding(path, ln, ".open(write)", hit, call_lines | wm_lines | src_lines)
    return []


def _is_non_path_literal(node: ast.AST) -> bool:
    return isinstance(node, (ast.Constant, ast.JoinedStr, ast.List, ast.Tuple, ast.Dict, ast.Set))


def _is_non_path_receiver(node: ast.AST) -> bool:
    if _is_non_path_literal(node):
        return True
    if isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute):
        attr = node.func.attr
        if attr in NON_PATH_RESULT_METHODS:
            return True
        if attr == "replace":
            return (len(node.args) + len(node.keywords)) >= 2 or _is_non_path_receiver(node.func.value)
    return False


def _check_shell_call_p6(
    call: ast.Call,
    path: str,
    line_offset: int,
    taint: dict[str, set[int]],
) -> list[P6Finding]:
    is_os_system = (
        isinstance(call.func, ast.Attribute)
        and isinstance(call.func.value, ast.Name)
        and call.func.value.id == "os"
        and call.func.attr == "system"
    )
    is_subprocess_shell = (
        isinstance(call.func, ast.Attribute)
        and isinstance(call.func.value, ast.Name)
        and call.func.value.id == "subprocess"
        and call.func.attr in SUBPROCESS_CALLS
        and any(
            k.arg == "shell" and isinstance(k.value, ast.Constant) and k.value.value is True
            for k in call.keywords
        )
    )
    if not (is_os_system or is_subprocess_shell):
        return []
    cmd_arg = _call_arg(call, 0, "args")
    if cmd_arg is None:
        return []
    snippet, expr_tainted, expr_lines = _extract_inline_source(cmd_arg, taint, line_offset)
    hit, src_lines = _expr_taint_info(cmd_arg, taint)
    ln = line_offset + call.lineno
    affected = frozenset(_node_lines(call, line_offset) | expr_lines | src_lines)
    if snippet is not None:
        if (hit is not None or expr_tainted) and _has_shell_mutation(snippet):
            return [
                P6Finding(
                    violation=Violation(
                        rule="PY-GUARD-2",
                        path=path,
                        line=ln,
                        message=f"P6 shell command on {hit or 'tainted expr'!r}",
                    ),
                    affected_lines=affected,
                )
            ]
        return []
    if hit is not None:
        return [
            P6Finding(
                violation=Violation(rule="PY-GUARD-2", path=path, line=ln, message=f"P6 shell command on {hit!r}"),
                affected_lines=affected,
            )
        ]
    return []


def _check_p6_call(
    call: ast.Call,
    path: str,
    line_offset: int,
    state: P6State,
) -> list[P6Finding]:
    ln = line_offset + call.lineno
    call_lines = _node_lines(call, line_offset)
    shell_hits = _check_shell_call_p6(call, path, line_offset, state.taint)
    if shell_hits:
        return shell_hits
    if isinstance(call.func, ast.Attribute):
        method = call.func.attr
        is_os_or_shutil = isinstance(call.func.value, ast.Name) and call.func.value.id in {"os", "shutil"}
        if is_os_or_shutil and method in P6_OS_WRITE_FUNCS:
            return _check_call_args_p6(call, f"{call.func.value.id}.{method}()", path, line_offset, state.taint)
        is_str_replace = method == "replace" and (len(call.args) + len(call.keywords)) >= 2
        if method in P6_WRITE_METHODS and not is_str_replace and not _is_non_path_receiver(call.func.value):
            out: list[P6Finding] = []
            hit, src_lines = _expr_taint_info(call.func.value, state.taint)
            if hit is not None:
                out.append(
                    P6Finding(
                        violation=Violation(
                            rule="PY-GUARD-2",
                            path=path,
                            line=ln,
                            message=f"P6 direct .{method}() on {hit!r}",
                        ),
                        affected_lines=frozenset(call_lines | src_lines),
                    )
                )
            if method in {"rename", "replace", "symlink_to", "hardlink_to"} and len(call.args) <= 1:
                out.extend(_check_call_args_p6(call, f".{method}()", path, line_offset, state.taint))
            return out
        if method == "open":
            return _check_open_call_p6(call, path, line_offset, state)
    elif isinstance(call.func, ast.Name):
        fname = call.func.id
        if fname == "open":
            return _check_open_call_p6(call, path, line_offset, state)
        if fname in P6_OS_WRITE_FUNCS:
            return _check_call_args_p6(call, f"{fname}()", path, line_offset, state.taint)
    return []


def _iter_expr_nodes(root: ast.AST) -> list[ast.AST]:
    out: list[ast.AST] = []
    stack = list(ast.iter_child_nodes(root))
    while stack:
        node = stack.pop(0)
        if isinstance(node, ast.stmt):
            continue
        out.append(node)
        stack.extend(ast.iter_child_nodes(node))
    return out


def _scan_stmt_exprs(
    stmt: ast.stmt,
    path: str,
    line_offset: int,
    state: P6State,
) -> list[P6Finding]:
    roots: list[ast.AST] = []
    if isinstance(stmt, ast.If):
        roots = [stmt.test]
    elif isinstance(stmt, (ast.For, ast.AsyncFor)):
        roots = [stmt.iter, stmt.target]
    elif isinstance(stmt, ast.While):
        roots = [stmt.test]
    elif isinstance(stmt, (ast.With, ast.AsyncWith)):
        roots = [item.context_expr for item in stmt.items]
    elif isinstance(stmt, ast.Try) or (TRY_STAR_TYPE and isinstance(stmt, TRY_STAR_TYPE)):
        roots = [h.type for h in stmt.handlers if h.type is not None]
    elif MATCH_TYPE and isinstance(stmt, MATCH_TYPE):
        roots = [stmt.subject, *(c.guard for c in stmt.cases if c.guard is not None)]
    else:
        roots = [stmt]

    nodes: list[ast.AST] = []
    for r in roots:
        if isinstance(r, ast.stmt):
            nodes.extend(_iter_expr_nodes(r))
        else:
            nodes.append(r)
            nodes.extend(_iter_expr_nodes(r))

    out: list[P6Finding] = []
    for sub in nodes:
        if isinstance(sub, (ast.List, ast.Tuple)):
            out.extend(_check_inline_subprocess_node(sub, path, state.taint, line_offset))
        elif isinstance(sub, ast.Call):
            out.extend(_check_p6_call(sub, path, line_offset, state))
    return out


def _walk_p6_block(
    stmts: list[ast.stmt],
    state: P6State,
    path: str,
    line_offset: int,
    findings: list[P6Finding],
) -> None:
    for stmt in stmts:
        if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            _walk_p6_block(stmt.body, _clone_p6_state(state), path, line_offset, findings)
            continue
        findings.extend(_scan_stmt_exprs(stmt, path, line_offset, state))
        _update_taint_for_stmt(stmt, state, line_offset)
        if not isinstance(stmt, COMPOUND_STMT_TYPES):
            continue
        if isinstance(stmt, ast.If):
            branch_state = _clone_p6_state(state)
            _walk_p6_block(stmt.body, branch_state, path, line_offset, findings)
            orelse_state = _clone_p6_state(state)
            _walk_p6_block(stmt.orelse, orelse_state, path, line_offset, findings)
            _assign_p6_state(state, _merge_p6_states([branch_state, orelse_state]))
        elif MATCH_TYPE and isinstance(stmt, MATCH_TYPE):
            case_states: list[P6State] = []
            has_default = False
            for case in stmt.cases:
                cs = _clone_p6_state(state)
                _walk_p6_block(case.body, cs, path, line_offset, findings)
                case_states.append(cs)
                if (
                    MATCH_AS_TYPE
                    and isinstance(case.pattern, MATCH_AS_TYPE)
                    and case.pattern.name is None
                    and case.pattern.pattern is None
                    and case.guard is None
                ):
                    has_default = True
            if not has_default:
                case_states.append(_clone_p6_state(state))
            _assign_p6_state(state, _merge_p6_states(case_states))
        elif isinstance(stmt, (ast.For, ast.AsyncFor, ast.While)):
            loop_state = _clone_p6_state(state)
            _walk_p6_block(stmt.body, loop_state, path, line_offset, findings)
            orelse_state = _clone_p6_state(state)
            _walk_p6_block(stmt.orelse, orelse_state, path, line_offset, findings)
            _assign_p6_state(state, _merge_p6_states([state, loop_state, orelse_state]))
        elif isinstance(stmt, ast.Try) or (TRY_STAR_TYPE and isinstance(stmt, TRY_STAR_TYPE)):
            try_state = _clone_p6_state(state)
            _walk_p6_block(stmt.body, try_state, path, line_offset, findings)
            handler_in = _merge_p6_states([state, try_state])
            handler_states: list[P6State] = []
            for handler in stmt.handlers:
                hs = _clone_p6_state(handler_in)
                _walk_p6_block(handler.body, hs, path, line_offset, findings)
                handler_states.append(hs)
            _walk_p6_block(stmt.orelse, try_state, path, line_offset, findings)
            merged = _merge_p6_states([try_state, *handler_states])
            _walk_p6_block(stmt.finalbody, merged, path, line_offset, findings)
            _assign_p6_state(state, merged)
        elif isinstance(stmt, (ast.With, ast.AsyncWith)):
            _walk_p6_block(stmt.body, state, path, line_offset, findings)


def _check_p6_ast(
    source: str,
    path: str,
    *,
    initial_taint: dict[str, set[int]] | None = None,
    line_offset: int = 0,
) -> list[P6Finding]:
    tree = ast.parse(source, filename=path)
    findings: list[P6Finding] = []
    init_map = {k: set(v) for k, v in (initial_taint or {}).items()}
    state = P6State(taint=init_map, write_flags={}, write_modes={})
    _walk_p6_block(tree.body, state, path, line_offset, findings)

    merged: dict[tuple[str, str, int, str], tuple[Violation, set[int]]] = {}
    for finding in findings:
        v = finding.violation
        key = (v.rule, v.path, v.line, v.message)
        if key in merged:
            merged[key][1].update(finding.affected_lines)
        else:
            merged[key] = (v, set(finding.affected_lines))
    return [P6Finding(violation=v, affected_lines=frozenset(lines)) for v, lines in merged.values()]


def _is_broad_exception_type(exc_type: ast.AST) -> bool:
    if isinstance(exc_type, ast.Name):
        return exc_type.id in {"Exception", "BaseException"}
    if isinstance(exc_type, ast.Tuple):
        return any(_is_broad_exception_type(elt) for elt in exc_type.elts)
    return False


def _is_silent_body(body: list[ast.stmt]) -> bool:
    if not body:
        return True
    for stmt in body:
        if isinstance(stmt, ast.Pass):
            continue
        if isinstance(stmt, ast.Return):
            if stmt.value is None or (
                isinstance(stmt.value, ast.Constant) and stmt.value.value is None
            ):
                continue
        if isinstance(stmt, ast.Expr) and isinstance(stmt.value, ast.Constant):
            if stmt.value.value is Ellipsis or isinstance(stmt.value.value, str):
                continue
        return False
    return True


def _check_py_guard_3(
    path: str,
    content: str,
    tree: ast.AST,
    added_lines: set[int] | None,
) -> list[Violation]:
    violations: list[Violation] = []

    for node in ast.walk(tree):
        if not isinstance(node, ast.ExceptHandler):
            continue
        if not _node_overlaps(node, added_lines):
            continue
        if node.type is None:
            violations.append(
                Violation(
                    rule="PY-GUARD-3",
                    path=path,
                    line=node.lineno,
                    message="bare `except:` is forbidden; catch a concrete exception",
                )
            )
        elif _is_broad_exception_type(node.type) and _is_silent_body(node.body):
            violations.append(
                Violation(
                    rule="PY-GUARD-3",
                    path=path,
                    line=node.lineno,
                    message="silent `except Exception` swallowing is forbidden",
                )
            )

    try:
        tokens = tokenize.generate_tokens(io.StringIO(content).readline)
        for tok in tokens:
            if tok.type != tokenize.COMMENT:
                continue
            ln = tok.start[0]
            if added_lines is not None and ln not in added_lines:
                continue
            body = tok.string.lstrip("#").strip()
            noqa_match = NOQA_DIRECTIVE_RE.search(body)
            pragma_match = PRAGMA_DIRECTIVE_RE.search(body)
            if noqa_match and (
                noqa_match.start() > 0 or not NOQA_VALID_RE.match(noqa_match.group(1))
            ):
                violations.append(
                    Violation(
                        rule="PY-GUARD-3",
                        path=path,
                        line=ln,
                        message="`# noqa` requires rule code and explicit reason (`# noqa: <CODE> — <reason>`)",
                    )
                )
            elif TYPE_IGNORE_DIRECTIVE_RE.match(body) and not TYPE_IGNORE_VALID_RE.match(body):
                violations.append(
                    Violation(
                        rule="PY-GUARD-3",
                        path=path,
                        line=ln,
                        message="`# type: ignore` requires `[code]` and explicit reason",
                    )
                )
            elif pragma_match and (
                pragma_match.start() > 0 or not PRAGMA_VALID_RE.match(pragma_match.group(1))
            ):
                violations.append(
                    Violation(
                        rule="PY-GUARD-3",
                        path=path,
                        line=ln,
                        message="`# pragma: no cover` requires explicit reason",
                    )
                )
    except (tokenize.TokenError, IndentationError) as err:
        violations.append(
            Violation(
                rule="PY-GUARD-SYNTAX",
                path=path,
                line=1,
                message=f"Python lexing error: {err}",
            )
        )

    return violations


def check_target(target: LintTarget, *, check_p6: bool) -> list[Violation]:
    try:
        tree = ast.parse(target.content, filename=target.path)
    except SyntaxError as err:
        return [
            Violation(
                rule="PY-GUARD-SYNTAX",
                path=target.path,
                line=err.lineno or 1,
                message=f"invalid Python syntax: {err.msg}",
            )
        ]

    violations: list[Violation] = []
    violations.extend(_check_py_guard_1(target.path, tree, target.added_lines))
    if check_p6:
        p6_all = _check_p6_ast(target.content, target.path)
        if target.added_lines is None:
            violations.extend(f.violation for f in p6_all)
        else:
            violations.extend(
                f.violation for f in p6_all if f.affected_lines & target.added_lines
            )
    violations.extend(_check_py_guard_3(target.path, target.content, tree, target.added_lines))
    return violations


def main(argv: list[str]) -> int:
    parser = build_cli_parser("Check Python diffs or files for PY-GUARD-1..3.")
    args = parser.parse_args(argv)
    repo = Path(args.repo)
    mode, diff_spec, files = resolve_mode(args)
    try:
        targets = collect_targets(repo, mode=mode, diff_spec=diff_spec, files=files, exts={".py"})
        afdesk_map: dict[str, str] = {}
        if mode != "files":
            afdesk_map = collect_subdir_python_files(
                repo, "tests/afdesk", mode=mode, diff_spec=diff_spec
            )
    except RuntimeError as err:
        print(f"error: {err}", file=sys.stderr)
        return 2

    target_by_path = {t.path: t for t in targets}
    for rel, content in afdesk_map.items():
        if rel not in target_by_path:
            target_by_path[rel] = LintTarget(path=rel, content=content, added_lines=set())

    violations: list[Violation] = []
    for path in sorted(target_by_path):
        target = target_by_path[path]
        check_p6 = mode == "files" or (_is_afdesk_path(path) and bool(target.added_lines))
        violations.extend(check_target(target, check_p6=check_p6))

    return report_violations("lint-python-guards", violations)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
