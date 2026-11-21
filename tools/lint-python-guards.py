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
    LintTarget,
    build_cli_parser,
    collect_subdir_python_files,
    collect_targets,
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
    ".agent-flow/control.jsonl",
    ".agent-flow/bindings",
    ".agent-flow/claims",
    ".agent-flow/scopes",
    ".agent-flow/ledger.jsonl",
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
P6_OS_WRITE_FLAGS = frozenset({"O_WRONLY", "O_RDWR", "O_CREAT", "O_TRUNC", "O_APPEND"})

SHELL_MUTATE_RE = re.compile(
    r"(?:>>?|\b(?:rm|mv|cp|touch|chmod|ln|mkdir|rmdir|truncate|tee)\b)"
)
PY_WRITE_SNIPPET_RE = re.compile(
    r"\b(?:open|os\.open|write_text|write_bytes|unlink|rmdir|mkdir|rename|replace|rmtree)\b"
)

NOQA_DIRECTIVE_RE = re.compile(r"^#\s*noqa\b", re.IGNORECASE)
NOQA_VALID_RE = re.compile(
    r"^#\s*noqa:\s*[A-Z]{1,4}\d+(?:\s*,\s*[A-Z]{1,4}\d+)*\s+(?:\u2014|--|-|:)\s+\S"
)
TYPE_IGNORE_DIRECTIVE_RE = re.compile(r"^#\s*type:\s*ignore\b", re.IGNORECASE)
TYPE_IGNORE_VALID_RE = re.compile(
    r"^#\s*type:\s*ignore\[[A-Za-z0-9_,-]+\]\s+(?:\u2014|--|-|:)\s+\S"
)
PRAGMA_DIRECTIVE_RE = re.compile(r"^#\s*pragma:\s*no\s+cover\b", re.IGNORECASE)
PRAGMA_VALID_RE = re.compile(r"^#\s*pragma:\s*no\s+cover\s+(?:\u2014|--|-|:)\s+\S")


@dataclass(frozen=True)
class Violation:
    rule: str
    path: str
    line: int
    message: str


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
    imported_pytest_skip: set[str] = set()
    imported_unittest_skip: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.ImportFrom):
            if node.module == "pytest":
                for alias in node.names:
                    if alias.name in {"skip", "xfail", "importorskip"}:
                        imported_pytest_skip.add(alias.asname or alias.name)
            elif node.module == "unittest":
                for alias in node.names:
                    if alias.name in {"skip", "skipIf", "skipUnless"}:
                        imported_unittest_skip.add(alias.asname or alias.name)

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
            if node.attr in {"skip", "skipif", "xfail"}:
                base = node.value
                if (isinstance(base, ast.Attribute) and base.attr == "mark") or (
                    isinstance(base, ast.Name) and base.id == "mark"
                ):
                    add_violation(node, f"pytest.mark.{node.attr} is forbidden")
            elif isinstance(node.value, ast.Name) and node.value.id == "unittest" and node.attr.startswith("skip"):
                add_violation(node, f"unittest.{node.attr} is forbidden")
        elif isinstance(node, ast.Call):
            fn = node.func
            if isinstance(fn, ast.Attribute) and isinstance(fn.value, ast.Name):
                if fn.value.id == "pytest" and fn.attr in {"skip", "xfail", "importorskip"}:
                    add_violation(node, f"pytest.{fn.attr}() is forbidden")
                elif fn.value.id == "unittest" and fn.attr.startswith("skip"):
                    add_violation(node, f"unittest.{fn.attr}() is forbidden")
            elif isinstance(fn, ast.Attribute) and fn.attr == "skipTest":
                add_violation(node, "skipTest() is forbidden")
            elif isinstance(fn, ast.Name):
                if fn.id in imported_pytest_skip or fn.id in imported_unittest_skip:
                    add_violation(node, f"{fn.id}() skip/xfail helper is forbidden")

    return violations


def _literal_join_text(node: ast.AST) -> str | None:
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return node.value
    if isinstance(node, ast.JoinedStr):
        parts: list[str] = []
        for val in node.values:
            if isinstance(val, ast.Constant) and isinstance(val.value, str):
                parts.append(val.value)
            else:
                parts.append("{_}")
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
    for tok in P6_FORBIDDEN_TOKENS:
        if tok in text:
            return tok
    if text == "active":
        return "active"
    return None


def _expr_contains_forbidden(node: ast.AST, tainted: set[str]) -> str | None:
    joined = _literal_join_text(node)
    if joined is not None:
        hit = _match_forbidden_token(joined)
        if hit is not None:
            return hit

    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return _match_forbidden_token(node.value)
    if isinstance(node, ast.Name):
        return node.id if node.id in tainted else None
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


def _is_python_argv_head(node: ast.AST) -> bool:
    if isinstance(node, ast.Attribute) and isinstance(node.value, ast.Name):
        return node.value.id == "sys" and node.attr == "executable"
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        base = Path(node.value).name
        return base.startswith("python")
    if isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and node.func.id == "str":
        return bool(node.args) and _is_python_argv_head(node.args[0])
    return False


def _is_shell_argv_head(node: ast.AST) -> bool:
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return Path(node.value).name in {"sh", "bash", "dash", "zsh"}
    return False


def _check_inline_subprocess_node(
    seq: ast.List | ast.Tuple,
    path: str,
    tainted: set[str],
    line_offset: int,
) -> list[Violation]:
    elts = seq.elts
    if len(elts) < 3:
        return []
    violations: list[Violation] = []
    for idx in range(len(elts) - 1):
        flag = elts[idx]
        if not (isinstance(flag, ast.Constant) and flag.value == "-c"):
            continue
        code_node = elts[idx + 1]
        snippet, expr_tainted = _extract_inline_source(code_node, tainted)
        if snippet is None:
            continue
        lineno = line_offset + getattr(code_node, "lineno", getattr(seq, "lineno", 1))
        if _is_python_argv_head(elts[0]):
            init_tainted = {"_p6_expr"} if expr_tainted else set()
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
                if (tok or expr_tainted) and PY_WRITE_SNIPPET_RE.search(snippet):
                    violations.append(
                        Violation(
                            rule="PY-GUARD-2",
                            path=path,
                            line=lineno,
                            message=f"P6 inline python -c write on {tok or 'tainted expr'!r}",
                        )
                    )
        elif _is_shell_argv_head(elts[0]):
            tok = _match_forbidden_token(snippet)
            if (tok or expr_tainted) and SHELL_MUTATE_RE.search(snippet):
                violations.append(
                    Violation(
                        rule="PY-GUARD-2",
                        path=path,
                        line=lineno,
                        message=f"P6 inline shell -c mutation on {tok or 'tainted expr'!r}",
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
        if mod == "io":
            path_arg = _call_arg(call, 0, "file")
            mode_arg = _call_arg(call, 1, "mode")
            if path_arg is not None and _is_write_mode_expr(mode_arg, write_modes):
                hit = _expr_contains_forbidden(path_arg, tainted)
                if hit:
                    return [Violation(rule="PY-GUARD-2", path=path, line=ln, message=f"P6 io.open(write) on {hit!r}")]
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


def _check_p6_call(
    call: ast.Call,
    path: str,
    line_offset: int,
    tainted: set[str],
    write_flags: set[str],
    write_modes: set[str],
) -> list[Violation]:
    ln = line_offset + call.lineno
    if isinstance(call.func, ast.Attribute):
        method = call.func.attr
        if method in P6_OS_WRITE_FUNCS or method in P6_WRITE_METHODS:
            out: list[Violation] = []
            if method in P6_WRITE_METHODS:
                hit = _expr_contains_forbidden(call.func.value, tainted)
                if hit:
                    out.append(Violation(rule="PY-GUARD-2", path=path, line=ln, message=f"P6 direct .{method}() on {hit!r}"))
            if method not in {"write_text", "write_bytes", "touch"}:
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
        local_tainted = set(tainted)
        local_flags = set(write_flags)
        local_modes = set(write_modes)
        for stmt in stmts:
            if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                walk_block(stmt.body, local_tainted, local_flags, local_modes)
                continue
            _update_taint_for_stmt(stmt, local_tainted, local_flags, local_modes)
            for sub in ast.walk(stmt):
                if isinstance(sub, (ast.List, ast.Tuple)):
                    violations.extend(_check_inline_subprocess_node(sub, path, local_tainted, line_offset))
                elif isinstance(sub, ast.Call):
                    violations.extend(
                        _check_p6_call(sub, path, line_offset, local_tainted, local_flags, local_modes)
                    )
            for child_attr in ("body", "orelse", "finalbody"):
                child_body = getattr(stmt, child_attr, None)
                if isinstance(child_body, list):
                    walk_block(child_body, local_tainted, local_flags, local_modes)
            if isinstance(stmt, ast.Try):
                for handler in stmt.handlers:
                    walk_block(handler.body, local_tainted, local_flags, local_modes)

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
                    message="silent `except Exception: pass` is forbidden",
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
            comment = tok.string.strip()
            if NOQA_DIRECTIVE_RE.match(comment) and not NOQA_VALID_RE.match(comment):
                violations.append(
                    Violation(
                        rule="PY-GUARD-3",
                        path=path,
                        line=ln,
                        message="`# noqa` requires rule code and explicit reason (`# noqa: <CODE> — <reason>`)",
                    )
                )
            elif TYPE_IGNORE_DIRECTIVE_RE.match(comment) and not TYPE_IGNORE_VALID_RE.match(comment):
                violations.append(
                    Violation(
                        rule="PY-GUARD-3",
                        path=path,
                        line=ln,
                        message="`# type: ignore` requires `[code]` and explicit reason",
                    )
                )
            elif PRAGMA_DIRECTIVE_RE.match(comment) and not PRAGMA_VALID_RE.match(comment):
                violations.append(
                    Violation(
                        rule="PY-GUARD-3",
                        path=path,
                        line=ln,
                        message="`# pragma: no cover` requires explicit reason",
                    )
                )
    except tokenize.TokenError:
        pass

    return violations


def check_target(target: LintTarget, *, force_p6: bool) -> list[Violation]:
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
    if force_p6 or _is_afdesk_path(target.path):
        violations.extend(_check_p6_ast(target.content, target.path))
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
    force_p6 = mode == "files"
    for path in sorted(target_by_path):
        violations.extend(check_target(target_by_path[path], force_p6=force_p6))

    for v in violations:
        print(f"{v.path}:{v.line}: [{v.rule}] {v.message}", file=sys.stderr)
    if violations:
        print(f"lint-python-guards: {len(violations)} violation(s)", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
