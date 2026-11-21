#!/usr/bin/env python3
from __future__ import annotations

import ast
import io
import re
import sys
import tokenize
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

HARMLESS_DEVNULL_RE = re.compile(r"\b\d*>\s*/dev/null\b")
SHELL_MUTATE_RE = re.compile(
    r"(?:>>?|\b(?:rm|mv|cp|touch|chmod|ln|mkdir|rmdir|truncate|tee)\b)"
)
PY_WRITE_SNIPPET_RE = re.compile(
    r"\b(?:open|os\.open|write_text|write_bytes|unlink|rmdir|mkdir|rename|replace|rmtree)\b"
)
SUBPROCESS_CALLS = frozenset({"run", "Popen", "call", "check_call", "check_output"})
TRY_STAR_TYPE = getattr(ast, "TryStar", ())
COMPOUND_STMT_TYPES = (
    ast.If,
    ast.For,
    ast.AsyncFor,
    ast.While,
    ast.With,
    ast.AsyncWith,
    ast.Try,
    ast.Match,
    *((TRY_STAR_TYPE,) if TRY_STAR_TYPE else ()),
)


def _is_afdesk_path(path: str) -> bool:
    norm = path.replace("\\", "/")
    return norm.startswith("tests/afdesk/") or "/tests/afdesk/" in norm


def _node_overlaps(node: ast.AST, added_lines: set[int] | None) -> bool:
    if added_lines is None:
        return True
    start = getattr(node, "lineno", 0)
    end = getattr(node, "end_lineno", start) or start
    return any(ln in added_lines for ln in range(start, end + 1))


def _check_py_guard_1(path: str, tree: ast.AST, added_lines: set[int] | None) -> list[Violation]:
    effective_added = None if _is_afdesk_path(path) else added_lines
    pytest_aliases = {"pytest"}
    unittest_aliases = {"unittest"}
    imported_skip_fns: set[str] = set()
    imported_skip_attrs: set[str] = set()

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
                    if alias.name in {"skip", "xfail", "importorskip", "Failed"}:
                        imported_skip_fns.add(alias.asname or alias.name)
            elif node.module == "unittest":
                for alias in node.names:
                    if alias.name in {"skip", "skipIf", "skipUnless", "expectedFailure", "SkipTest"}:
                        imported_skip_fns.add(alias.asname or alias.name)
            elif node.module == "pytest.mark":
                for alias in node.names:
                    if alias.name in {"skip", "skipif", "xfail"}:
                        imported_skip_attrs.add(alias.asname or alias.name)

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
                    isinstance(base, ast.Name) and base.id == "mark"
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
        elif isinstance(node, ast.Name) and node.id in imported_skip_attrs:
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


def _expr_contains_forbidden(node: ast.AST, tainted: set[str]) -> str | None:
    joined = _literal_join_text(node)
    if joined is not None:
        return _match_forbidden_token(joined)
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return _match_forbidden_token(node.value)
    if isinstance(node, ast.Name):
        return node.id if node.id in tainted else None
    if isinstance(node, ast.Attribute):
        return _expr_contains_forbidden(node.value, tainted)
    if isinstance(node, ast.Subscript):
        return _expr_contains_forbidden(node.value, tainted) or _expr_contains_forbidden(
            node.slice, tainted
        )
    if isinstance(node, ast.JoinedStr):
        for val in node.values:
            hit = _expr_contains_forbidden(val, tainted)
            if hit:
                return hit
        return None
    if isinstance(node, ast.FormattedValue):
        return _expr_contains_forbidden(node.value, tainted)
    if isinstance(node, ast.BinOp):
        return _expr_contains_forbidden(node.left, tainted) or _expr_contains_forbidden(
            node.right, tainted
        )
    if isinstance(node, ast.Call):
        for arg in node.args:
            hit = _expr_contains_forbidden(arg, tainted)
            if hit:
                return hit
        for kw in node.keywords:
            hit = _expr_contains_forbidden(kw.value, tainted)
            if hit:
                return hit
        if isinstance(node.func, ast.Attribute):
            return _expr_contains_forbidden(node.func.value, tainted)
    return None


def _is_write_mode_expr(node: ast.AST | None, write_modes: set[str]) -> bool:
    if node is None:
        return False
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return any(ch in node.value for ch in ("w", "a", "x", "+"))
    if isinstance(node, ast.Name):
        return node.id in write_modes
    return False


def _flags_include_write(node: ast.AST, write_flags: set[str]) -> bool:
    for sub in ast.walk(node):
        if isinstance(sub, ast.Attribute) and sub.attr in P6_OS_WRITE_FLAGS:
            return True
        if isinstance(sub, ast.Name) and (sub.id in P6_OS_WRITE_FLAGS or sub.id in write_flags):
            return True
    return False


def _target_names(target: ast.AST) -> list[str]:
    if isinstance(target, ast.Name):
        return [target.id]
    if isinstance(target, (ast.Tuple, ast.List)):
        out: list[str] = []
        for elt in target.elts:
            out.extend(_target_names(elt))
        return out
    return []


def _extract_inline_source(node: ast.AST, tainted: set[str]) -> tuple[str | None, bool]:
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return node.value, False
    if isinstance(node, ast.JoinedStr):
        parts: list[str] = []
        expr_tainted = False
        for val in node.values:
            if isinstance(val, ast.Constant) and isinstance(val.value, str):
                parts.append(val.value)
            elif isinstance(val, ast.FormattedValue):
                if _expr_contains_forbidden(val.value, tainted):
                    expr_tainted = True
                parts.append("_p6_expr")
        return "".join(parts), expr_tainted
    return None, False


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


def _check_inline_subprocess_node(
    seq: ast.List | ast.Tuple,
    path: str,
    tainted: set[str],
    line_offset: int,
) -> list[Violation]:
    elts = seq.elts
    if len(elts) < 2:
        return []
    violations: list[Violation] = []
    cmd_idx = 1 if (_argv_cmd_name(elts[0]) == "env" and len(elts) >= 3) else 0
    cmd_name = _argv_cmd_name(elts[cmd_idx])

    if cmd_name in P6_CLI_MUTATE_CMDS:
        for arg in elts[cmd_idx + 1 :]:
            hit = _expr_contains_forbidden(arg, tainted)
            if hit:
                ln = line_offset + getattr(arg, "lineno", getattr(seq, "lineno", 1))
                violations.append(
                    Violation(
                        rule="PY-GUARD-2",
                        path=path,
                        line=ln,
                        message=f"P6 CLI {cmd_name} on {hit!r}",
                    )
                )
        return violations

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
        snippet, expr_tainted = _extract_inline_source(code_node, tainted)
        if snippet is None:
            continue
        extra_taint_hits = [
            hit for a in elts[idx + 2 :] if (hit := _expr_contains_forbidden(a, tainted)) is not None
        ]
        lineno = line_offset + getattr(code_node, "lineno", getattr(seq, "lineno", 1))
        if is_python:
            init_tainted = set()
            if expr_tainted:
                init_tainted.add("_p6_expr")
            if extra_taint_hits:
                init_tainted.update({"sys", "argv"})
            try:
                violations.extend(
                    _check_p6_ast(
                        snippet,
                        path,
                        initial_tainted=init_tainted,
                        line_offset=lineno - 1,
                    )
                )
            except SyntaxError:
                tok = _match_forbidden_token(snippet)
                if (tok or expr_tainted or extra_taint_hits) and PY_WRITE_SNIPPET_RE.search(snippet):
                    violations.append(
                        Violation(
                            rule="PY-GUARD-2",
                            path=path,
                            line=lineno,
                            message=f"P6 inline python -c write on {tok or 'tainted expr'!r}",
                        )
                    )
        elif is_shell:
            tok = _match_forbidden_token(snippet)
            if (tok or expr_tainted or extra_taint_hits) and _has_shell_mutation(snippet):
                label = tok or (extra_taint_hits[0] if extra_taint_hits else "tainted expr")
                violations.append(
                    Violation(
                        rule="PY-GUARD-2",
                        path=path,
                        line=lineno,
                        message=f"P6 inline shell -c mutation on {label!r}",
                    )
                )
    return violations


def _apply_binding(
    names: list[str],
    value: ast.AST | None,
    tainted: set[str],
    write_flags: set[str],
    write_modes: set[str],
) -> None:
    hit = value is not None and _expr_contains_forbidden(value, tainted)
    is_wf = value is not None and _flags_include_write(value, write_flags)
    is_wm = value is not None and _is_write_mode_expr(value, write_modes)
    for name in names:
        tainted.add(name) if hit else tainted.discard(name)
        write_flags.add(name) if is_wf else write_flags.discard(name)
        write_modes.add(name) if is_wm else write_modes.discard(name)


def _update_taint_for_stmt(
    stmt: ast.stmt,
    tainted: set[str],
    write_flags: set[str],
    write_modes: set[str],
) -> None:
    if isinstance(stmt, ast.Assign):
        names = [n for t in stmt.targets for n in _target_names(t)]
        _apply_binding(names, stmt.value, tainted, write_flags, write_modes)
    elif isinstance(stmt, ast.AnnAssign) and isinstance(stmt.target, ast.Name):
        _apply_binding([stmt.target.id], stmt.value, tainted, write_flags, write_modes)
    elif isinstance(stmt, (ast.For, ast.AsyncFor)):
        if _expr_contains_forbidden(stmt.iter, tainted):
            tainted.update(_target_names(stmt.target))
    elif isinstance(stmt, (ast.With, ast.AsyncWith)):
        for item in stmt.items:
            if item.optional_vars is not None and _expr_contains_forbidden(item.context_expr, tainted):
                tainted.update(_target_names(item.optional_vars))


def _call_arg(call: ast.Call, pos: int, kw_name: str) -> ast.AST | None:
    if len(call.args) > pos:
        return call.args[pos]
    return next((k.value for k in call.keywords if k.arg == kw_name), None)


def _check_call_args_p6(
    call: ast.Call,
    label: str,
    path: str,
    ln: int,
    tainted: set[str],
) -> list[Violation]:
    out: list[Violation] = []
    for arg in call.args:
        hit = _expr_contains_forbidden(arg, tainted)
        if hit:
            out.append(Violation(rule="PY-GUARD-2", path=path, line=ln, message=f"P6 {label} on {hit!r}"))
    for kw in call.keywords:
        hit = _expr_contains_forbidden(kw.value, tainted)
        if hit:
            out.append(Violation(rule="PY-GUARD-2", path=path, line=ln, message=f"P6 {label} kw on {hit!r}"))
    return out


def _check_open_call_p6(
    call: ast.Call,
    path: str,
    ln: int,
    tainted: set[str],
    write_flags: set[str],
    write_modes: set[str],
) -> list[Violation]:
    if isinstance(call.func, ast.Attribute) and isinstance(call.func.value, ast.Name):
        mod = call.func.value.id
        if mod == "os":
            path_arg = _call_arg(call, 0, "path")
            flags_arg = _call_arg(call, 1, "flags")
            if flags_arg is not None and path_arg is not None and _flags_include_write(flags_arg, write_flags):
                hit = _expr_contains_forbidden(path_arg, tainted)
                if hit:
                    return [Violation(rule="PY-GUARD-2", path=path, line=ln, message=f"P6 os.open(write) on {hit!r}")]
            return []
        if mod in {"io", "builtins", "Path"}:
            path_arg = _call_arg(call, 0, "file")
            mode_arg = _call_arg(call, 1, "mode")
            if path_arg is not None and _is_write_mode_expr(mode_arg, write_modes):
                hit = _expr_contains_forbidden(path_arg, tainted)
                if hit:
                    return [Violation(rule="PY-GUARD-2", path=path, line=ln, message=f"P6 {mod}.open(write) on {hit!r}")]
            return []
    if isinstance(call.func, ast.Name):
        path_arg = _call_arg(call, 0, "file")
        mode_arg = _call_arg(call, 1, "mode")
        if path_arg is not None and _is_write_mode_expr(mode_arg, write_modes):
            hit = _expr_contains_forbidden(path_arg, tainted)
            if hit:
                return [Violation(rule="PY-GUARD-2", path=path, line=ln, message=f"P6 open(write) on {hit!r}")]
        return []
    assert isinstance(call.func, ast.Attribute)
    mode_arg = _call_arg(call, 0, "mode")
    if _is_write_mode_expr(mode_arg, write_modes):
        hit = _expr_contains_forbidden(call.func.value, tainted)
        if hit:
            return [Violation(rule="PY-GUARD-2", path=path, line=ln, message=f"P6 .open(write) on {hit!r}")]
    return []


def _is_non_path_literal(node: ast.AST) -> bool:
    return isinstance(node, (ast.Constant, ast.JoinedStr, ast.List, ast.Tuple, ast.Dict, ast.Set))


def _check_shell_call_p6(call: ast.Call, path: str, ln: int, tainted: set[str]) -> list[Violation]:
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
    snippet, expr_tainted = _extract_inline_source(cmd_arg, tainted)
    hit = _expr_contains_forbidden(cmd_arg, tainted)
    if snippet is not None:
        if (hit or expr_tainted) and _has_shell_mutation(snippet):
            return [Violation(rule="PY-GUARD-2", path=path, line=ln, message=f"P6 shell command on {hit or 'tainted expr'!r}")]
        return []
    if hit:
        return [Violation(rule="PY-GUARD-2", path=path, line=ln, message=f"P6 shell command on {hit!r}")]
    return []


def _check_p6_call(
    call: ast.Call,
    path: str,
    line_offset: int,
    tainted: set[str],
    write_flags: set[str],
    write_modes: set[str],
) -> list[Violation]:
    ln = line_offset + call.lineno
    shell_hits = _check_shell_call_p6(call, path, ln, tainted)
    if shell_hits:
        return shell_hits
    if isinstance(call.func, ast.Attribute):
        method = call.func.attr
        is_os_or_shutil = isinstance(call.func.value, ast.Name) and call.func.value.id in {"os", "shutil"}
        if is_os_or_shutil and method in P6_OS_WRITE_FUNCS:
            return _check_call_args_p6(call, f"{call.func.value.id}.{method}()", path, ln, tainted)
        if method in P6_WRITE_METHODS and not _is_non_path_literal(call.func.value):
            out: list[Violation] = []
            hit = _expr_contains_forbidden(call.func.value, tainted)
            if hit:
                out.append(Violation(rule="PY-GUARD-2", path=path, line=ln, message=f"P6 direct .{method}() on {hit!r}"))
            if method in {"rename", "replace", "symlink_to", "hardlink_to"} and len(call.args) <= 1:
                out.extend(_check_call_args_p6(call, f".{method}()", path, ln, tainted))
            return out
        if method == "open":
            return _check_open_call_p6(call, path, ln, tainted, write_flags, write_modes)
    elif isinstance(call.func, ast.Name):
        fname = call.func.id
        if fname == "open":
            return _check_open_call_p6(call, path, ln, tainted, write_flags, write_modes)
        if fname in P6_OS_WRITE_FUNCS:
            return _check_call_args_p6(call, f"{fname}()", path, ln, tainted)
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
    tainted: set[str],
    write_flags: set[str],
    write_modes: set[str],
) -> list[Violation]:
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
    elif isinstance(stmt, ast.Match):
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

    out: list[Violation] = []
    for sub in nodes:
        if isinstance(sub, (ast.List, ast.Tuple)):
            out.extend(_check_inline_subprocess_node(sub, path, tainted, line_offset))
        elif isinstance(sub, ast.Call):
            out.extend(_check_p6_call(sub, path, line_offset, tainted, write_flags, write_modes))
    return out


def _check_p6_ast(
    source: str,
    path: str,
    *,
    initial_tainted: set[str] | None = None,
    line_offset: int = 0,
) -> list[Violation]:
    tree = ast.parse(source, filename=path)
    violations: list[Violation] = []

    def walk_block(
        stmts: list[ast.stmt],
        tainted: set[str],
        write_flags: set[str],
        write_modes: set[str],
    ) -> None:
        for stmt in stmts:
            if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                walk_block(stmt.body, set(tainted), set(write_flags), set(write_modes))
                continue
            violations.extend(_scan_stmt_exprs(stmt, path, line_offset, tainted, write_flags, write_modes))
            _update_taint_for_stmt(stmt, tainted, write_flags, write_modes)
            if isinstance(stmt, COMPOUND_STMT_TYPES):
                if isinstance(stmt, ast.Match):
                    for case in stmt.cases:
                        walk_block(case.body, tainted, write_flags, write_modes)
                    continue
                for child_attr in ("body", "orelse"):
                    child_body = getattr(stmt, child_attr, None)
                    if isinstance(child_body, list):
                        walk_block(child_body, tainted, write_flags, write_modes)
                if isinstance(stmt, ast.Try) or (TRY_STAR_TYPE and isinstance(stmt, TRY_STAR_TYPE)):
                    for handler in stmt.handlers:
                        walk_block(handler.body, tainted, write_flags, write_modes)
                    if stmt.finalbody:
                        walk_block(stmt.finalbody, tainted, write_flags, write_modes)

    walk_block(tree.body, set(initial_tainted or ()), set(), set())
    seen_violations: set[tuple[str, str, int, str]] = set()
    unique: list[Violation] = []
    for v in violations:
        key = (v.rule, v.path, v.line, v.message)
        if key not in seen_violations:
            seen_violations.add(key)
            unique.append(v)
    return unique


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
            if NOQA_DIRECTIVE_RE.match(body) and not NOQA_VALID_RE.match(body):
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
            elif PRAGMA_DIRECTIVE_RE.match(body) and not PRAGMA_VALID_RE.match(body):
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
            violations.extend(p6_all)
        else:
            violations.extend(v for v in p6_all if v.line in target.added_lines)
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
