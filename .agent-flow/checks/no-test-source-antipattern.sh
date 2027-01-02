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
BLOCK_TOK_RE = re.compile(r"/\*|\*/")
RUST_STRIP_RE = re.compile(
    r"//[^\n]*"
    r"|/\*"
    r"|(?<![A-Za-z0-9_])b?'(?:\\(?:x[0-9A-Fa-f]{2}|u\{[0-9A-Fa-f_]+\}|.)|[^'\\\n])'"
    r"|(?<![A-Za-z0-9_])(?:b|c)?r(#*)\""
    r"|\"(?:\\[\s\S]|[^\"\\])*(?:\"|$)"
)
RUST_MACRO_SCAN_RE = re.compile(
    r"(?<![A-Za-z0-9_])(?:b?'(?:\\(?:x[0-9A-Fa-f]{2}|u\{[0-9A-Fa-f_]+\}|.)|[^'\\\n])'|(?:b|c)?r(#*)\"|(include_str|assert_eq)(?=\s*!\s*[(\[{]))"
    r"|\"(?:\\[\s\S]|[^\"\\])*(?:\"|$)"
)
RUST_INNER_SKIP_RE = re.compile(
    r"(?<![A-Za-z0-9_])(?:b?'(?:\\(?:x[0-9A-Fa-f]{2}|u\{[0-9A-Fa-f_]+\}|.)|[^'\\\n])'|(?:b|c)?r(#*)\")"
    r"|\"(?:\\[\s\S]|[^\"\\])*(?:\"|$)"
    r"|[(\[{)\]}]"
)
JS_COMMENT_RE = re.compile(r"//[^\n\u2028\u2029]*|/\*[\s\S]*?(?:\*/|$)")
LINE_BREAK_RE = re.compile(r"\r\n|[\n\r\v\f\x1c-\x1e\x85\u2028\u2029]")

def _blank_keep_nl(seg: str) -> str:
    if "\n" not in seg:
        return " " * len(seg)
    return "\n".join(" " * len(part) for part in seg.split("\n"))

def is_fixture_path_literal(s: str) -> bool:
    norm = posixpath.normpath(s.replace("\\", "/")).lower()
    parts = norm.split("/")[:-1]
    return any(part in FIXTURE_DIR_NAMES for part in parts)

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
    if "//" not in src and "/*" not in src:
        return src
    out = []
    pos = 0
    n = len(src)
    while pos < n:
        m = RUST_STRIP_RE.search(src, pos)
        if m is None:
            out.append(src[pos:])
            break
        start = m.start()
        if start > pos:
            out.append(src[pos:start])
        tok = m.group(0)
        if tok.startswith("//"):
            out.append(" " * len(tok))
            pos = m.end()
        elif tok == "/*":
            depth = 1
            j = m.end()
            while depth > 0:
                bm = BLOCK_TOK_RE.search(src, j)
                if bm is None:
                    j = n
                    break
                if bm.group(0) == "/*":
                    depth += 1
                else:
                    depth -= 1
                j = bm.end()
            out.append(_blank_keep_nl(src[start:j]))
            pos = j
        elif m.group(1) is not None:
            hashes = m.group(1)
            end_delim = '"' + "#" * len(hashes)
            k = src.find(end_delim, m.end())
            j = n if k == -1 else k + len(end_delim)
            out.append(src[start:j])
            pos = j
        else:
            out.append(tok)
            pos = m.end()
    return "".join(out)

def iter_rust_macro_calls(cleaned: str, macro_names):
    n = len(cleaned)
    pos = 0
    while pos < n:
        m = RUST_MACRO_SCAN_RE.search(cleaned, pos)
        if m is None:
            break
        if m.group(1) is not None:
            end_delim = '"' + "#" * len(m.group(1))
            k = cleaned.find(end_delim, m.end())
            pos = n if k == -1 else k + len(end_delim)
            continue
        name = m.group(2)
        if name is None:
            pos = m.end()
            continue
        opened = MACRO_OPEN_RE.match(cleaned, m.end())
        if opened is None:
            pos = m.end()
            continue
        start = opened.end()
        depth = 1
        j = start
        while j < n and depth > 0:
            im = RUST_INNER_SKIP_RE.search(cleaned, j)
            if im is None:
                j = n
                break
            if im.group(1) is not None:
                end_delim = '"' + "#" * len(im.group(1))
                k = cleaned.find(end_delim, im.end())
                j = n if k == -1 else k + len(end_delim)
                continue
            itok = im.group(0)
            if itok in ("(", "[", "{"):
                depth += 1
            elif itok in (")", "]", "}"):
                depth -= 1
            j = im.end()
        if depth == 0:
            yield name, m.start(), cleaned[start : j - 1]
            pos = j
        else:
            pos = m.end()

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
        for name, macro_pos, inner in iter_rust_macro_calls(cleaned, ("include_str", "assert_eq")):
            if name == "include_str":
                lits = extract_rust_string_literals(inner)
                joined = "".join(lits)
                if any(lit.endswith(SRC_EXTS) for lit in lits) and not is_fixture_path_literal(joined):
                    line_no = cleaned.count("\n", 0, macro_pos) + 1
                    norm = " ".join(inner.split())
                    add(
                        rel,
                        line_no,
                        "include-str-source",
                        norm,
                        "source-file include_str! in test belongs in af-arch-lint rather than a unit/integration test",
                    )
            else:
                if '"' not in inner:
                    continue
                args = split_top_level_args(inner)
                if len(args) < 2:
                    continue
                lhs, rhs = args[0], args[1]
                if (UPPER_CONST_RE.match(lhs) and is_rust_string_literal_expr(rhs)) or (
                    is_rust_string_literal_expr(lhs) and UPPER_CONST_RE.match(rhs)
                ):
                    line_no = cleaned.count("\n", 0, macro_pos) + 1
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
            code = JS_COMMENT_RE.sub(lambda m: "".join(LINE_BREAK_RE.findall(m.group(0))), raw)
            for m in WEB_COUNT_RE.finditer(code):
                add(
                    rel,
                    len(LINE_BREAK_RE.findall(code, 0, m.start())) + 1,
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
