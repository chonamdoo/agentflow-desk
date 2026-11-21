from __future__ import annotations

from dataclasses import dataclass

from lint_diff_lib import is_ident_char


@dataclass(frozen=True)
class RustComment:
    line: int
    raw: str
    is_doc: bool
    is_inner: bool


@dataclass(frozen=True)
class RustStringLit:
    line: int
    text: str


@dataclass(frozen=True)
class RustLexResult:
    comments: list[RustComment]
    code_lines: list[str]
    strings: list[RustStringLit]


def _try_rust_raw_string(s: str, i: int) -> tuple[int, str] | None:
    n = len(s)
    if i > 0 and is_ident_char(s[i - 1]):
        return None
    j = i
    if s[j] in ("b", "c") and j + 1 < n and s[j + 1] == "r":
        j += 1
    if s[j] != "r":
        return None
    j += 1
    hashes = 0
    while j < n and s[j] == "#":
        hashes += 1
        j += 1
    if j >= n or s[j] != '"':
        return None
    j += 1
    closing = '"' + "#" * hashes
    end = s.find(closing, j)
    if end == -1:
        return n, s[j:]
    return end + len(closing), s[j:end]


def _try_rust_char_literal(s: str, i: int) -> int | None:
    n = len(s)
    if s[i] != "'" or i + 1 >= n:
        return None
    if s[i + 1] == "\\":
        j = i + 2
        escaped = True
        while j < n and s[j] != "\n":
            if escaped:
                escaped = False
            elif s[j] == "\\":
                escaped = True
            elif s[j] == "'":
                return j + 1
            j += 1
        return None
    if i + 2 < n and s[i + 1] != "'" and s[i + 1] != "\n" and s[i + 2] == "'":
        return i + 3
    return None


def _scan_rust_quoted(content: str, i: int, line: int, code_chars: list[str]) -> tuple[int, int, str]:
    n = len(content)
    ch = content[i]
    j = i + 2 if ch in ("b", "c") else i + 1
    body_start = j
    escaped = False
    while j < n:
        c = content[j]
        if c == "\n":
            code_chars[j] = "\n"
            line += 1
        if escaped:
            escaped = False
        elif c == "\\":
            escaped = True
        elif c == '"':
            return j + 1, line, content[body_start:j]
        j += 1
    return j, line, content[body_start:j]


def _scan_rust_block_comment(
    content: str,
    i: int,
    line: int,
    code_chars: list[str],
    comments: list[RustComment],
) -> tuple[int, int]:
    n = len(content)
    is_inner = content.startswith("/*!", i)
    is_outer = (
        content.startswith("/**", i)
        and not content.startswith("/**/", i)
        and not content.startswith("/***", i)
    )
    depth = 1
    j = i + 2
    start_line = line
    while j < n and depth > 0:
        if content[j] == "\n":
            code_chars[j] = "\n"
            line += 1
            j += 1
        elif content.startswith("/*", j):
            depth += 1
            j += 2
        elif content.startswith("*/", j):
            depth -= 1
            j += 2
        else:
            j += 1
    block = content[i:j]
    for offset, part in enumerate(block.split("\n")):
        comments.append(
            RustComment(
                line=start_line + offset,
                raw=part,
                is_doc=is_outer or is_inner,
                is_inner=is_inner,
            )
        )
    return j, line


def scan_rust_source(content: str) -> RustLexResult:
    content = content.replace("\r\n", "\n")
    comments: list[RustComment] = []
    strings: list[RustStringLit] = []
    code_chars = [" "] * len(content)
    n = len(content)
    i = 0
    line = 1

    while i < n:
        ch = content[i]
        if ch == "\n":
            code_chars[i] = "\n"
            line += 1
            i += 1
            continue

        raw_str = _try_rust_raw_string(content, i)
        if raw_str is not None:
            raw_end, body = raw_str
            strings.append(RustStringLit(line=line, text=body))
            for k in range(i, raw_end):
                if content[k] == "\n":
                    code_chars[k] = "\n"
                    line += 1
            i = raw_end
            continue

        if (ch in ("b", "c") and i + 1 < n and content[i + 1] == '"') or ch == '"':
            start_line = line
            i, line, body = _scan_rust_quoted(content, i, line, code_chars)
            strings.append(RustStringLit(line=start_line, text=body))
            continue

        if ch == "b" and i + 1 < n and content[i + 1] == "'":
            char_end = _try_rust_char_literal(content, i + 1)
            if char_end is not None:
                i = char_end
                continue

        if ch == "'":
            char_end = _try_rust_char_literal(content, i)
            if char_end is not None:
                i = char_end
                continue

        if content.startswith("//", i):
            end = content.find("\n", i)
            if end == -1:
                end = n
            raw = content[i:end]
            is_inner = raw.startswith("//!")
            is_outer = raw.startswith("///") and not raw.startswith("////")
            comments.append(
                RustComment(line=line, raw=raw, is_doc=is_outer or is_inner, is_inner=is_inner)
            )
            i = end
            continue

        if content.startswith("/*", i):
            i, line = _scan_rust_block_comment(content, i, line, code_chars, comments)
            continue

        code_chars[i] = ch
        i += 1

    return RustLexResult(
        comments=comments,
        code_lines="".join(code_chars).split("\n"),
        strings=strings,
    )
