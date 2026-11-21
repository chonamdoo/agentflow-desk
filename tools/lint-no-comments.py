#!/usr/bin/env python3
from __future__ import annotations

import io
import re
import sys
import tokenize
from dataclasses import dataclass
from pathlib import Path

from lint_diff_lib import build_cli_parser, collect_targets, resolve_mode
from lint_rust_lex import scan_rust_source

EXT_BY_LANG = {
    "rs": ".rs",
    "py": ".py",
    "sh": ".sh",
    "ts": ".ts",
    "tsx": ".tsx",
    "js": ".js",
    "jsx": ".jsx",
    "mjs": ".mjs",
    "cjs": ".cjs",
    "mts": ".mts",
    "cts": ".cts",
}

TS_LIKE_EXTS = {".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts"}

BANNER_DECOR_RE = re.compile(r"(?:^|\s)[-=_*~]{3,}(?:\s|$)")
BANNER_ONLY_RE = re.compile(r"[-=_*~#/.\s]{4,}")
STEP_BANNER_RE = re.compile(r"^Step\s+\d+(?:\s*[:.\-\u2014]|\s*$)", re.IGNORECASE)
MD_TABLE_SEP_RE = re.compile(r"^\|[\s:|-]+\|$")

LICENSE_RE = re.compile(
    r"SPDX-License-Identifier|Copyright\b|Licensed under|MIT License|Apache License",
    re.IGNORECASE,
)
SPEC_RE = re.compile(
    r"^SPEC\s+(?:CONTRACTS\.md|DESIGN\.md|RFC\s*\d+|Issue\s*#?\d+|M\d+\.md|ADR-\d+)[^:]*:\s+\S",
    re.IGNORECASE,
)
FORMATTER_RE = re.compile(r"^(?:fmt:\s*(?:off|on|skip)|prettier-ignore|rustfmt::skip)\b")
NOQA_REASON_RE = re.compile(
    r"^noqa:\s*[A-Z]{1,4}\d+(?:\s*,\s*[A-Z]{1,4}\d+)*\s+(?:\u2014|--|-|:)\s+\S"
)
TYPE_IGNORE_REASON_RE = re.compile(
    r"^type:\s*ignore\[[A-Za-z0-9_,-]+\]\s+(?:\u2014|--|-|:)\s+\S"
)
BIOME_IGNORE_RE = re.compile(r"^biome-ignore(?:-all)?\s+\S+:\s+\S")

CODE_DECL_RE = re.compile(
    r"^(?:"
    r"let\s+(?:mut\s+)?[A-Za-z_(\[]\S*(?:\s*:\s*[^=]+)?\s*=|"
    r"let\s+mut\s+[A-Za-z_]\w*|"
    r"fn\s+[A-Za-z_]\w*\s*[<(]|"
    r"async\s+fn\s+[A-Za-z_]\w*\s*[<(]|"
    r"pub\s+(?:fn|struct|enum|trait|type|const|mod|use)\s+[A-Za-z_]\w*|"
    r"def\s+[A-Za-z_]\w*\s*\(|"
    r"async\s+def\s+[A-Za-z_]\w*\s*\(|"
    r"class\s+[A-Za-z_]\w*\s*[:(]|"
    r"struct\s+[A-Za-z_]\w*\s*[{<(;]|"
    r"enum\s+[A-Za-z_]\w*\s*[{<]|"
    r"impl(?:\s*<[^>]*>)?\s+[A-Za-z_]\w*"
    r")"
)
CODE_CTRL_RE = re.compile(
    r"^(?:if|elif|else\s+if|while|for|match|switch)\b.*(?:\{\s*$|:\s*$|\)\s*\{)"
)
CODE_IMPORT_RE = re.compile(
    r"^(?:use\s+[A-Za-z_][\w:]*::|from\s+[A-Za-z_.]+\s+import\s+[A-Za-z_*]|import\s+\{)"
)
CODE_ASSERT_RE = re.compile(r"^assert(?:_eq|_ne|_matches)?[!(\s]")
CODE_STMT_RE = re.compile(
    r"^(?:return\s+.*[;)\]}]$|[A-Za-z_][\w.:<>]*\([^)]*\)\s*;$|[A-Za-z_][\w.]*\s*=\s*[^=].*;$)"
)
JSX_CODE_RE = re.compile(r"^\{/\*\s*<[A-Za-z/>]")

NC4_UPPER_RE = re.compile(r"\b(?:MUST NOT|CRITICAL|IMPORTANT|DO NOT REMOVE)\b")
NC4_PHRASE_RE = re.compile(r"\b(?:too risky|fine for now|do not remove)\b", re.IGNORECASE)
NC4_KO_RE = re.compile(r"(?:주의\s*:|절대\s)")

NC5_REVIEW_RE = re.compile(r"#\d+\s+[BMmb]\d+(?:/[BMmb]?\d+)*\b")
NC5_ROUND_RE = re.compile(r"\br[1-9]/[1-9]\b|\bpost-r[1-9]\b", re.IGNORECASE)
NC5_EXCUSE_RE = re.compile(r"\bworkaround\b|\bhack\s*:", re.IGNORECASE)

REGEX_PREV_KEYWORDS = {
    "return",
    "throw",
    "case",
    "typeof",
    "await",
    "yield",
    "else",
    "in",
    "of",
    "delete",
    "void",
    "new",
}
PUB_ITEM_RE = re.compile(r"^pub(?:\s*\([^)]*\))?\b")
PUB_SCOPE_RE = re.compile(r"^pub(?:\s*\([^)]*\))?\s+(?:enum|trait)\b")


@dataclass(frozen=True)
class CommentEntry:
    line: int
    raw: str
    text: str
    is_doc: bool = False
    is_inner_doc: bool = False
    is_pub_doc: bool = False
    is_safety: bool = False
    in_doc_fence: bool = False
    is_jsx_code: bool = False


@dataclass(frozen=True)
class Violation:
    rule: str
    path: str
    line: int
    message: str


def _strip_comment_text(raw: str) -> str:
    s = raw.strip()
    if s.startswith("{/*"):
        s = s[3:]
        if s.endswith("*/}"):
            s = s[:-3]
        return s.strip()
    if s.startswith(("/**", "/*!", "/*")):
        s = s[3:] if s.startswith(("/**", "/*!")) else s[2:]
    if s.endswith("*/"):
        s = s[:-2]
    for prefix in ("///", "//!", "//", "###", "##", "#", "*"):
        if s.startswith(prefix):
            s = s[len(prefix) :]
            break
    return s.strip()


def _extract_python_comments(content: str) -> list[CommentEntry]:
    entries: list[CommentEntry] = []
    try:
        tokens = tokenize.generate_tokens(io.StringIO(content).readline)
        for tok in tokens:
            if tok.type == tokenize.COMMENT:
                raw = tok.string
                entries.append(CommentEntry(line=tok.start[0], raw=raw, text=_strip_comment_text(raw)))
    except tokenize.TokenError:
        pass
    return entries


def _is_ident_char(ch: str) -> bool:
    return ch.isalnum() or ch == "_"


def _rust_line_depths(code_lines: list[str]) -> tuple[list[int], list[bool]]:
    depths: list[int] = []
    implicit_pub_at_line: list[bool] = []
    depth = 0
    pub_scope_depths: set[int] = set()
    pending_stmt = ""

    for line in code_lines:
        stripped = line.strip()
        in_pub_scope = depth in pub_scope_depths
        depths.append(depth)
        implicit_pub_at_line.append(in_pub_scope)
        if stripped and not stripped.startswith("#"):
            pending_stmt = f"{pending_stmt} {stripped}".strip()
        for ch in line:
            if ch == "{":
                depth += 1
                if PUB_SCOPE_RE.match(pending_stmt):
                    pub_scope_depths.add(depth)
                pending_stmt = ""
            elif ch == "}":
                pub_scope_depths.discard(depth)
                depth = max(0, depth - 1)
                pending_stmt = ""
            elif ch == ";":
                pending_stmt = ""

    return depths, implicit_pub_at_line


def _skip_rust_attributes(code_lines: list[str], idx: int) -> tuple[int, bool]:
    n = len(code_lines)
    has_macro_export = False
    bracket_depth = 0
    while idx < n:
        stripped = code_lines[idx].strip()
        if bracket_depth > 0:
            bracket_depth += stripped.count("[") - stripped.count("]")
            if "macro_export" in stripped:
                has_macro_export = True
            idx += 1
            continue
        if not stripped:
            idx += 1
            continue
        if stripped.startswith("#["):
            if "macro_export" in stripped:
                has_macro_export = True
            bracket_depth += stripped.count("[") - stripped.count("]")
            idx += 1
            continue
        break
    return idx, has_macro_export


def _has_rust_pub_attachment(
    code_lines: list[str],
    comment_by_line: dict[int, tuple[str, bool, bool]],
    implicit_pub_at_line: list[bool],
    start_line: int,
) -> bool:
    idx = start_line - 1
    n = len(code_lines)
    while idx < n:
        ln = idx + 1
        if ln in comment_by_line and comment_by_line[ln][1]:
            idx += 1
            continue
        if not code_lines[idx].strip():
            idx += 1
            continue
        break
    target_idx, has_macro_export = _skip_rust_attributes(code_lines, idx)
    if target_idx >= n:
        return False
    target_line = code_lines[target_idx].strip()
    if has_macro_export:
        return True
    if PUB_ITEM_RE.match(target_line):
        return True
    if implicit_pub_at_line[target_idx] and not target_line.startswith("}"):
        return True
    return False


def _has_rust_unsafe_adjacent(
    code_lines: list[str],
    comment_by_line: dict[int, tuple[str, bool, bool]],
    start_line: int,
) -> bool:
    line_code = code_lines[start_line - 1]
    if re.search(r"\bunsafe\b", line_code):
        return True
    idx = start_line
    n = len(code_lines)
    while idx < n and (idx + 1) in comment_by_line:
        idx += 1
    target_idx, _ = _skip_rust_attributes(code_lines, idx)
    lookahead = 0
    while target_idx < n and lookahead < 4:
        text = code_lines[target_idx].strip()
        if re.search(r"\bunsafe\b", text):
            return True
        if not text:
            target_idx += 1
            continue
        if ";" in text or text.startswith("}"):
            break
        lookahead += 1
        target_idx += 1
    return False


def _extract_rust_comments(content: str) -> list[CommentEntry]:
    lexed = scan_rust_source(content)
    raw_comments = lexed.comments
    code_lines = lexed.code_lines
    _, implicit_pub_at_line = _rust_line_depths(code_lines)
    comment_by_line: dict[int, tuple[str, bool, bool]] = {
        c.line: (c.raw, c.is_doc, c.is_inner) for c in raw_comments
    }

    pub_cache: dict[int, bool] = {}
    safety_lines: set[int] = set()
    fence_lines: set[int] = set()

    ordered_lines = sorted(comment_by_line)
    idx = 0
    while idx < len(ordered_lines):
        ln = ordered_lines[idx]
        raw, is_doc, is_inner = comment_by_line[ln]
        text = _strip_comment_text(raw)
        if not is_doc and text.upper().startswith("SAFETY:"):
            block_lines = [ln]
            j = idx + 1
            while j < len(ordered_lines) and ordered_lines[j] == block_lines[-1] + 1:
                next_ln = ordered_lines[j]
                if comment_by_line[next_ln][1] or code_lines[next_ln - 1].strip():
                    break
                block_lines.append(next_ln)
                j += 1
            if _has_rust_unsafe_adjacent(code_lines, comment_by_line, ln):
                safety_lines.update(block_lines)
        idx += 1

    in_fence = False
    prev_doc_ln = -2
    for ln in ordered_lines:
        raw, is_doc, _ = comment_by_line[ln]
        if not is_doc:
            in_fence = False
            continue
        if ln != prev_doc_ln + 1:
            in_fence = False
        text = _strip_comment_text(raw)
        if text.startswith("```"):
            in_fence = not in_fence
            fence_lines.add(ln)
        elif in_fence:
            fence_lines.add(ln)
        prev_doc_ln = ln

    entries: list[CommentEntry] = []
    for c in raw_comments:
        is_pub = False
        if c.is_doc and not c.is_inner:
            if c.line not in pub_cache:
                pub_cache[c.line] = _has_rust_pub_attachment(
                    code_lines, comment_by_line, implicit_pub_at_line, c.line
                )
            is_pub = pub_cache[c.line]
        entries.append(
            CommentEntry(
                line=c.line,
                raw=c.raw,
                text=_strip_comment_text(c.raw),
                is_doc=c.is_doc,
                is_inner_doc=c.is_inner,
                is_pub_doc=is_pub or c.is_inner,
                is_safety=c.line in safety_lines,
                in_doc_fence=c.line in fence_lines,
            )
        )
    return entries


def _prev_ts_token_allows_regex(content: str, pos: int) -> bool:
    j = pos - 1
    while j >= 0 and content[j].isspace():
        j -= 1
    if j < 0:
        return True
    ch = content[j]
    if ch in "=([,{!:?;|&~^+-*%<>":
        return True
    if _is_ident_char(ch):
        k = j
        while k >= 0 and _is_ident_char(content[k]):
            k -= 1
        word = content[k + 1 : j + 1]
        return word in REGEX_PREV_KEYWORDS
    return False


def _extract_ts_comments(content: str) -> list[CommentEntry]:
    entries: list[CommentEntry] = []
    n = len(content)
    i = 0
    line = 1
    template_expr_depths: list[int] = []
    in_template = False

    while i < n:
        ch = content[i]
        if in_template:
            if ch == "\n":
                line += 1
                i += 1
            elif ch == "\\":
                if i + 1 < n and content[i + 1] == "\n":
                    line += 1
                i += 2
            elif content.startswith("${", i):
                template_expr_depths.append(1)
                in_template = False
                i += 2
            elif ch == "`":
                in_template = False
                i += 1
            else:
                i += 1
            continue

        if ch == "\n":
            line += 1
            i += 1
            continue

        if ch in ("'", '"'):
            q = ch
            j = i + 1
            escaped = False
            while j < n:
                c = content[j]
                if c == "\n":
                    line += 1
                    if not escaped:
                        j += 1
                        break
                    escaped = False
                elif escaped:
                    escaped = False
                elif c == "\\":
                    escaped = True
                elif c == q:
                    j += 1
                    break
                j += 1
            i = j
            continue

        if ch == "`":
            in_template = True
            i += 1
            continue

        if template_expr_depths:
            if ch == "{":
                template_expr_depths[-1] += 1
                i += 1
                continue
            if ch == "}":
                template_expr_depths[-1] -= 1
                if template_expr_depths[-1] == 0:
                    template_expr_depths.pop()
                    in_template = True
                i += 1
                continue

        if content.startswith("//", i):
            end = content.find("\n", i)
            if end == -1:
                end = n
            raw = content[i:end]
            entries.append(CommentEntry(line=line, raw=raw, text=_strip_comment_text(raw)))
            i = end
            continue

        if content.startswith("/*", i):
            is_jsx = i > 0 and content[:i].rstrip(" \t").endswith("{")
            end = content.find("*/", i + 2)
            end = n if end == -1 else end + 2
            raw_block = content[i:end]
            if is_jsx and end < n and content[end:].lstrip(" \t").startswith("}"):
                close_brace = content.find("}", end) + 1
                raw_block = "{" + content[i:close_brace]
                end = close_brace
            is_jsx_code = is_jsx and bool(JSX_CODE_RE.match(raw_block.strip()))
            for offset, part in enumerate(raw_block.splitlines()):
                entries.append(
                    CommentEntry(
                        line=line + offset,
                        raw=part,
                        text=_strip_comment_text(part),
                        is_jsx_code=is_jsx_code,
                    )
                )
            line += raw_block.count("\n")
            i = end
            continue

        if ch == "/" and _prev_ts_token_allows_regex(content, i):
            j = i + 1
            escaped = False
            in_class = False
            while j < n and content[j] != "\n":
                c = content[j]
                if escaped:
                    escaped = False
                elif c == "\\":
                    escaped = True
                elif c == "[" and not in_class:
                    in_class = True
                elif c == "]" and in_class:
                    in_class = False
                elif c == "/" and not in_class:
                    j += 1
                    break
                j += 1
            i = j
            continue

        i += 1

    return entries


def _extract_sh_comments(content: str) -> list[CommentEntry]:
    entries: list[CommentEntry] = []
    n = len(content)
    i = 0
    line = 1
    in_single = False
    in_double = False
    escaped = False

    while i < n:
        ch = content[i]
        if ch == "\n":
            line += 1
            escaped = False
            i += 1
            continue
        if in_single:
            if ch == "'":
                in_single = False
            i += 1
            continue
        if in_double:
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == '"':
                in_double = False
            i += 1
            continue
        if escaped:
            escaped = False
            i += 1
            continue
        if ch == "\\":
            escaped = True
            i += 1
            continue
        if ch == "'":
            in_single = True
            i += 1
            continue
        if ch == '"':
            in_double = True
            i += 1
            continue
        if ch == "#":
            prev = content[i - 1] if i > 0 else "\n"
            if i == 0 or prev.isspace() or prev in ";|&()":
                end = content.find("\n", i)
                if end == -1:
                    end = n
                raw = content[i:end]
                entries.append(CommentEntry(line=line, raw=raw, text=_strip_comment_text(raw)))
                i = end
                continue
        i += 1

    return entries


def extract_comments(path: str, content: str) -> list[CommentEntry]:
    ext = Path(path).suffix
    if ext == ".py":
        return _extract_python_comments(content)
    if ext == ".rs":
        return _extract_rust_comments(content)
    if ext in TS_LIKE_EXTS:
        return _extract_ts_comments(content)
    if ext == ".sh":
        return _extract_sh_comments(content)
    return []


def _is_exempt_general(entry: CommentEntry) -> bool:
    if entry.line == 1 and entry.raw.startswith("#!"):
        return True
    if entry.line <= 8 and LICENSE_RE.search(entry.text):
        return True
    if entry.is_safety:
        return True
    if FORMATTER_RE.match(entry.text):
        return True
    if NOQA_REASON_RE.match(entry.text):
        return True
    if TYPE_IGNORE_REASON_RE.match(entry.text):
        return True
    if BIOME_IGNORE_RE.match(entry.text):
        return True
    if SPEC_RE.match(entry.text):
        return True
    return False


def check_file(path: str, content: str, added_lines: set[int] | None) -> list[Violation]:
    violations: list[Violation] = []
    ext = Path(path).suffix
    for entry in extract_comments(path, content):
        if added_lines is not None and entry.line not in added_lines:
            continue
        if _is_exempt_general(entry):
            continue
        text = entry.text

        if ext == ".rs" and entry.is_doc and not entry.is_pub_doc:
            violations.append(
                Violation(
                    rule="NC-2",
                    path=path,
                    line=entry.line,
                    message="non-pub Rust item must not carry a `///` doc comment (ADR-0001 Exception 4)",
                )
            )
            continue

        if not text:
            continue

        if not (entry.is_pub_doc and MD_TABLE_SEP_RE.match(text)):
            if (
                BANNER_DECOR_RE.search(text)
                or BANNER_ONLY_RE.fullmatch(text)
                or STEP_BANNER_RE.match(text)
            ):
                violations.append(
                    Violation(
                        rule="NC-1",
                        path=path,
                        line=entry.line,
                        message=f"section/step banner comment forbidden: {entry.raw.strip()}",
                    )
                )
                continue

        if not entry.in_doc_fence and (
            entry.is_jsx_code
            or CODE_DECL_RE.match(text)
            or CODE_CTRL_RE.match(text)
            or CODE_IMPORT_RE.match(text)
            or CODE_ASSERT_RE.match(text)
            or CODE_STMT_RE.match(text)
        ):
            violations.append(
                Violation(
                    rule="NC-3",
                    path=path,
                    line=entry.line,
                    message=f"commented-out code forbidden: {entry.raw.strip()}",
                )
            )
            continue

        if NC4_UPPER_RE.search(text) or NC4_PHRASE_RE.search(text) or NC4_KO_RE.search(text):
            violations.append(
                Violation(
                    rule="NC-4",
                    path=path,
                    line=entry.line,
                    message=(
                        "prose constraint warning forbidden; promote to a type invariant, "
                        "static lint, or regression assert (ADR-0001 / comment-sicko)"
                    ),
                )
            )
            continue

        if NC5_REVIEW_RE.search(text) or NC5_ROUND_RE.search(text) or NC5_EXCUSE_RE.search(text):
            violations.append(
                Violation(
                    rule="NC-5",
                    path=path,
                    line=entry.line,
                    message=f"review-round or workaround excuse forbidden: {entry.raw.strip()}",
                )
            )

    return violations


def main(argv: list[str]) -> int:
    parser = build_cli_parser("Check diff or files for ADR-0001 no-comments violations (NC-1..5).", with_lang=True)
    args = parser.parse_args(argv)
    exts: set[str] = set()
    for part in args.lang.split(","):
        key = part.strip().lstrip(".").lower()
        if not key:
            continue
        if key not in EXT_BY_LANG:
            print(f"error: unsupported language token {part!r}", file=sys.stderr)
            return 2
        exts.add(EXT_BY_LANG[key])

    repo = Path(args.repo)
    mode, diff_spec, files = resolve_mode(args)
    try:
        targets = collect_targets(repo, mode=mode, diff_spec=diff_spec, files=files, exts=exts)
    except RuntimeError as err:
        print(f"error: {err}", file=sys.stderr)
        return 2

    violations: list[Violation] = []
    for target in targets:
        violations.extend(check_file(target.path, target.content, target.added_lines))

    for v in violations:
        print(f"{v.path}:{v.line}: [{v.rule}] {v.message}", file=sys.stderr)
    if violations:
        print(f"lint-no-comments: {len(violations)} violation(s)", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
