#!/bin/sh
set -eu
export LC_ALL=C

target="${1:-.}"
rule_id="${AF_ARCH_RULE_ID:-no-test-source-antipattern}"

cd "$target"

python3 -I - "$rule_id" <<'PY'
import hashlib
import json
import posixpath
import re
import sys
from pathlib import Path

rule_id = sys.argv[1]
violations = []

legacy_file = Path(".agent-flow/checks/no-test-source-antipattern-legacy.txt")
legacy_fps = {}
if legacy_file.is_file():
    for line_no, raw in enumerate(legacy_file.read_text("utf-8", errors="ignore").splitlines(), 1):
        s = raw.strip()
        if s:
            legacy_fps[s] = line_no
matched_legacy_fps = set()

SRC_EXTS = (".rs", ".ts", ".tsx", ".js", ".jsx", ".kt", ".kts", ".swift", ".py", ".css")
FIXTURE_DIR_NAMES = ("fixtures", "testdata", "golden")
UPPER_CONST_RE = re.compile(r"^(?:[A-Za-z_][A-Za-z0-9_]*::)*[A-Z][A-Z0-9]*_[A-Z0-9_]+$")
WEB_COUNT_RE = re.compile(r"(?:expect\(\s*totalVarRefs\s*\)\s*\.toBe\(\s*[1-9]\d*\s*,?\s*\)|totalVarRefs\s*===\s*[1-9]\d*)")
MACRO_OPEN_RE = re.compile(r"\s*!\s*[(\[{]")
RUST_CHAR_LIT_RE = re.compile(r"b?'(?:\\(?:x[0-9A-Fa-f]{2}|u\{[0-9A-Fa-f_]+\}|.)|[^'\\\n])'")

def is_fixture_path_literal(s: str) -> bool:
    norm = posixpath.normpath(s.replace("\\", "/")).lower()
    parts = norm.split("/")[:-1]
    return any(part in FIXTURE_DIR_NAMES for part in parts)

def strip_ts_comments_and_strings(src: str) -> str:
    out = []
    i, n = 0, len(src)
    while i < n:
        c = src[i]
        if c == "/" and i + 1 < n and src[i + 1] == "/":
            while i < n and src[i] != "\n":
                out.append(" ")
                i += 1
            continue
        if c == "/" and i + 1 < n and src[i + 1] == "*":
            out.append("  ")
            i += 2
            while i < n:
                if src[i] == "*" and i + 1 < n and src[i + 1] == "/":
                    out.append("  ")
                    i += 2
                    break
                out.append("\n" if src[i] == "\n" else " ")
                i += 1
            continue
        if c in ("'", '"'):
            quote = c
            out.append(c)
            i += 1
            while i < n and src[i] != "\n":
                ch = src[i]
                if ch == "\\" and i + 1 < n:
                    out.append(" \n" if src[i + 1] == "\n" else "  ")
                    i += 2
                    continue
                if ch == quote:
                    out.append(ch)
                    i += 1
                    break
                out.append(" ")
                i += 1
            continue
        if c == "`":
            out.append(c)
            i += 1
            while i < n:
                ch = src[i]
                if ch == "\\" and i + 1 < n:
                    out.append(" \n" if src[i + 1] == "\n" else "  ")
                    i += 2
                    continue
                if ch == "`":
                    out.append(ch)
                    i += 1
                    break
                out.append("\n" if ch == "\n" else " ")
                i += 1
            continue
        out.append(c)
        i += 1
    return "".join(out)

def match_rust_char_literal(src: str, i: int) -> int:
    c = src[i]
    if c == "b" and i + 1 < len(src) and src[i + 1] == "'" and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_")):
        m = RUST_CHAR_LIT_RE.match(src, i)
        return m.end() if m else -1
    if c == "'":
        m = RUST_CHAR_LIT_RE.match(src, i)
        return m.end() if m else -1
    return -1

def strip_rust_comments_keep_lines(src: str) -> str:
    out = []
    i, n = 0, len(src)
    while i < n:
        c = src[i]
        if c == "/" and i + 1 < n and src[i + 1] == "/":
            while i < n and src[i] != "\n":
                out.append(" ")
                i += 1
            continue
        if c == "/" and i + 1 < n and src[i + 1] == "*":
            depth = 1
            out.append("  ")
            i += 2
            while i < n and depth > 0:
                if src[i] == "/" and i + 1 < n and src[i + 1] == "*":
                    depth += 1
                    out.append("  ")
                    i += 2
                elif src[i] == "*" and i + 1 < n and src[i + 1] == "/":
                    depth -= 1
                    out.append("  ")
                    i += 2
                else:
                    out.append("\n" if src[i] == "\n" else " ")
                    i += 1
            continue
        char_end = match_rust_char_literal(src, i)
        if char_end != -1:
            out.append(src[i:char_end])
            i = char_end
            continue
        if c in ("r", "b", "c") and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_")):
            j = i + 1 if c == "r" else (i + 2 if i + 1 < n and src[i + 1] == "r" else -1)
            if j != -1 and j < n:
                hashes = 0
                while j < n and src[j] == "#":
                    hashes += 1
                    j += 1
                if j < n and src[j] == '"':
                    end_delim = '"' + "#" * hashes
                    k = src.find(end_delim, j + 1)
                    if k == -1:
                        out.append(src[i:])
                        break
                    out.append(src[i : k + len(end_delim)])
                    i = k + len(end_delim)
                    continue
        if c == '"':
            out.append(c)
            i += 1
            while i < n:
                ch = src[i]
                out.append(ch)
                i += 1
                if ch == "\\" and i < n:
                    out.append(src[i])
                    i += 1
                elif ch == '"':
                    break
            continue
        out.append(c)
        i += 1
    return "".join(out)

def iter_rust_macro_calls(cleaned: str, macro_names):
    n = len(cleaned)
    i = 0
    while i < n:
        c = cleaned[i]
        char_end = match_rust_char_literal(cleaned, i)
        if char_end != -1:
            i = char_end
            continue
        if c in ("r", "b", "c") and (i == 0 or not (cleaned[i - 1].isalnum() or cleaned[i - 1] == "_")):
            j = i + 1 if c == "r" else (i + 2 if i + 1 < n and cleaned[i + 1] == "r" else -1)
            if j != -1 and j < n:
                hashes = 0
                while j < n and cleaned[j] == "#":
                    hashes += 1
                    j += 1
                if j < n and cleaned[j] == '"':
                    end_delim = '"' + "#" * hashes
                    k = cleaned.find(end_delim, j + 1)
                    i = n if k == -1 else k + len(end_delim)
                    continue
        if c == '"':
            i += 1
            while i < n:
                ch = cleaned[i]
                i += 1
                if ch == "\\" and i < n:
                    i += 1
                elif ch == '"':
                    break
            continue
        matched = None
        if i == 0 or not (cleaned[i - 1].isalnum() or cleaned[i - 1] == "_"):
            for name in macro_names:
                if cleaned.startswith(name, i):
                    opened = MACRO_OPEN_RE.match(cleaned, i + len(name))
                    if opened:
                        matched = (name, opened.end())
                        break
        if matched is not None:
            name, start = matched
            depth = 1
            j = start
            while j < n and depth > 0:
                ch = cleaned[j]
                inner_char_end = match_rust_char_literal(cleaned, j)
                if inner_char_end != -1:
                    j = inner_char_end
                    continue
                if ch in ("r", "b", "c") and (j == 0 or not (cleaned[j - 1].isalnum() or cleaned[j - 1] == "_")):
                    k = j + 1 if ch == "r" else (j + 2 if j + 1 < n and cleaned[j + 1] == "r" else -1)
                    if k != -1 and k < n:
                        hashes = 0
                        while k < n and cleaned[k] == "#":
                            hashes += 1
                            k += 1
                        if k < n and cleaned[k] == '"':
                            end_delim = '"' + "#" * hashes
                            m = cleaned.find(end_delim, k + 1)
                            j = n if m == -1 else m + len(end_delim)
                            continue
                if ch == '"':
                    j += 1
                    while j < n:
                        sc = cleaned[j]
                        j += 1
                        if sc == "\\" and j < n:
                            j += 1
                        elif sc == '"':
                            break
                    continue
                if ch in "([{":
                    depth += 1
                elif ch in ")]}":
                    depth -= 1
                j += 1
            if depth == 0:
                line_no = cleaned.count("\n", 0, i) + 1
                yield name, line_no, cleaned[start : j - 1]
                i = j
                continue
        i += 1

def extract_rust_string_literals(expr: str):
    lits = []
    i, n = 0, len(expr)
    while i < n:
        c = expr[i]
        char_end = match_rust_char_literal(expr, i)
        if char_end != -1:
            i = char_end
            continue
        if c == "r" and (i == 0 or not (expr[i - 1].isalnum() or expr[i - 1] == "_")):
            j = i + 1
            hashes = 0
            while j < n and expr[j] == "#":
                hashes += 1
                j += 1
            if j < n and expr[j] == '"':
                end_delim = '"' + "#" * hashes
                k = expr.find(end_delim, j + 1)
                if k == -1:
                    break
                lits.append(expr[j + 1 : k])
                i = k + len(end_delim)
                continue
        if c == '"':
            j = i + 1
            buf = []
            while j < n:
                ch = expr[j]
                j += 1
                if ch == "\\" and j < n:
                    buf.append(expr[j])
                    j += 1
                elif ch == '"':
                    lits.append("".join(buf))
                    break
                else:
                    buf.append(ch)
            i = j
            continue
        i += 1
    return lits

def split_top_level_args(expr: str):
    args = []
    cur = []
    depth = 0
    i, n = 0, len(expr)
    while i < n:
        c = expr[i]
        char_end = match_rust_char_literal(expr, i)
        if char_end != -1:
            cur.append(expr[i:char_end])
            i = char_end
            continue
        if c == "r" and (i == 0 or not (expr[i - 1].isalnum() or expr[i - 1] == "_")):
            j = i + 1
            hashes = 0
            while j < n and expr[j] == "#":
                hashes += 1
                j += 1
            if j < n and expr[j] == '"':
                end_delim = '"' + "#" * hashes
                k = expr.find(end_delim, j + 1)
                end_pos = n if k == -1 else k + len(end_delim)
                cur.append(expr[i:end_pos])
                i = end_pos
                continue
        if c == '"':
            j = i + 1
            while j < n:
                ch = expr[j]
                j += 1
                if ch == "\\" and j < n:
                    j += 1
                elif ch == '"':
                    break
            cur.append(expr[i:j])
            i = j
            continue
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth = max(0, depth - 1)
        elif c == "," and depth == 0:
            args.append("".join(cur).strip())
            cur = []
            i += 1
            continue
        cur.append(c)
        i += 1
    tail = "".join(cur).strip()
    if tail:
        args.append(tail)
    return args

def is_rust_string_literal_expr(token: str) -> bool:
    t = token.strip()
    if len(t) >= 2 and t[0] == '"' and t[-1] == '"':
        i = 1
        while i < len(t) - 1:
            if t[i] == "\\":
                i += 2
            elif t[i] == '"':
                return False
            else:
                i += 1
        return i == len(t) - 1
    if t.startswith("r"):
        j = 1
        hashes = 0
        while j < len(t) and t[j] == "#":
            hashes += 1
            j += 1
        end_delim = '"' + "#" * hashes
        if j < len(t) and t[j] == '"' and t.endswith(end_delim) and len(t) >= j + 1 + len(end_delim):
            return t.find(end_delim, j + 1) == len(t) - len(end_delim)
    return False

def add(rel_path: str, line_no: int, code: str, norm_sig: str, message: str):
    digest = hashlib.sha256(norm_sig.encode("utf-8")).hexdigest()[:16]
    fp = f"{rule_id}:{code}:{rel_path}:{digest}"
    if fp in legacy_fps:
        matched_legacy_fps.add(fp)
        return
    violations.append({
        "ruleId": rule_id,
        "path": rel_path,
        "line": line_no,
        "fingerprint": fp,
        "message": message,
    })

for root_rel in ("server-rs/crates", "experiments/desk-gpui/crates"):
    root = Path(root_rel)
    if not root.is_dir():
        continue
    for path in sorted(root.rglob("*.rs")):
        rel = path.as_posix()
        if "/tests/" not in rel:
            continue
        raw = path.read_text("utf-8", errors="ignore")
        if "include_str" not in raw and "assert_eq" not in raw:
            continue
        cleaned = strip_rust_comments_keep_lines(raw)
        for name, line_no, inner in iter_rust_macro_calls(cleaned, ("include_str", "assert_eq")):
            if name == "include_str":
                lits = extract_rust_string_literals(inner)
                joined = "".join(lits)
                if any(lit.endswith(SRC_EXTS) for lit in lits) and not is_fixture_path_literal(joined):
                    norm = " ".join(inner.split())
                    add(
                        rel,
                        line_no,
                        "include-str-source",
                        norm,
                        "source-file include_str! in test belongs in af-arch-lint rather than a unit/integration test",
                    )
            else:
                args = split_top_level_args(inner)
                if len(args) < 2:
                    continue
                lhs, rhs = args[0], args[1]
                if (UPPER_CONST_RE.match(lhs) and is_rust_string_literal_expr(rhs)) or (
                    is_rust_string_literal_expr(lhs) and UPPER_CONST_RE.match(rhs)
                ):
                    norm = f"{lhs}=={rhs}"
                    add(
                        rel,
                        line_no,
                        "const-self-mirror",
                        norm,
                        'constant literal self-mirror assert_eq!(CONST, "...") does not verify external behavior',
                    )

web_root = Path("app/apps/web")
if web_root.is_dir():
    for ext in ("*.ts", "*.tsx"):
        for path in sorted(web_root.rglob(ext)):
            rel = path.as_posix()
            if "/test/" not in rel and "/e2e/" not in rel and not rel.endswith((".test.ts", ".test.tsx", ".spec.ts")):
                continue
            raw = path.read_text("utf-8", errors="ignore")
            if "totalVarRefs" not in raw:
                continue
            code = strip_ts_comments_and_strings(raw)
            for m in WEB_COUNT_RE.finditer(code):
                add(
                    rel,
                    code.count("\n", 0, m.start()) + 1,
                    "total-var-refs",
                    " ".join(m.group(0).split()),
                    "brittle totalVarRefs exact-count snapshot is forbidden",
                )

for fp, line_no in legacy_fps.items():
    if fp not in matched_legacy_fps:
        violations.append({
            "ruleId": rule_id,
            "path": legacy_file.as_posix(),
            "line": line_no,
            "fingerprint": f"{rule_id}:dead-legacy:{fp}",
            "message": "legacy fingerprint matches no code; delete this line so the removed test cannot come back",
        })

print(json.dumps({"schemaVersion": "af-arch-check/1", "violations": violations}))
PY
