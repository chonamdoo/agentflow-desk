#!/bin/sh
set -eu
export LC_ALL=C
exec python3 -I - "$@" <<'PYEOF'
import json
import os
import re
import sys
from pathlib import Path

CRATE_ROOT_PARENTS = (
    "server-rs/crates",
    "crates",
    "experiments/desk-gpui/crates",
)

MACOS_TOOLS = (
    "/usr/bin/sips",
    "/usr/bin/caffeinate",
    "/usr/bin/pmset",
    "/usr/bin/osascript",
    "/usr/bin/screencapture",
    "/usr/bin/codesign",
    "/usr/bin/xcrun",
    "/usr/bin/plutil",
    "/usr/bin/pbcopy",
    "/usr/bin/pbpaste",
    "/usr/bin/mdfind",
    "sips",
    "caffeinate",
    "pmset",
    "osascript",
    "screencapture",
    "pbcopy",
    "pbpaste",
    "plutil",
    "mdfind",
    "codesign",
)

MACOS_PATHS = (
    "/System/Library/",
    "/Library/Application Support/",
    "/Applications/",
)

COMMAND_NEW_RE = re.compile(
    r'(?:std::process::|tokio::process::)?(?:Std)?Command::new\(\s*"([^"]+)"\s*\)'
)
PATH_ACCESS_RE = re.compile(
    r'(?:Path::new|PathBuf::from|fs::|tokio::fs::)\s*[a-zA-Z0-9_]*\(\s*"([^"]+)"'
)
ATTR_CFG_RE = re.compile(r'#\[\s*cfg\s*\((.*?)\)\s*\]', re.DOTALL)
MOD_DECL_RE = re.compile(
    r'\b(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*\{'
)
FN_DECL_RE = re.compile(
    r'\b(?:pub(?:\s*\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*(?:<|\()'
)
USE_STMT_RE = re.compile(r'\b(?:pub(?:\s*\([^)]*\))?\s+)?use\s+[^;]+;')


def is_ident_char(ch: str) -> bool:
    return ch.isalnum() or ch == "_"


def blank_newlines(seg: str) -> str:
    if "\n" not in seg:
        return " " * len(seg)
    return "\n".join(" " * len(part) for part in seg.split("\n"))


def scan_rust(src: str):
    n = len(src)
    code_only = []
    no_comments = []
    i = 0
    while i < n:
        ch = src[i]
        nxt = src[i + 1] if i + 1 < n else ""
        if ch == "/" and nxt == "/":
            end = src.find("\n", i)
            if end == -1:
                end = n
            seg = src[i:end]
            blank = " " * len(seg)
            code_only.append(blank)
            no_comments.append(blank)
            i = end
            continue
        if ch == "/" and nxt == "*":
            depth = 1
            j = i + 2
            while j < n and depth > 0:
                if src[j : j + 2] == "/*":
                    depth += 1
                    j += 2
                elif src[j : j + 2] == "*/":
                    depth -= 1
                    j += 2
                else:
                    j += 1
            seg = src[i:j]
            blank = blank_newlines(seg)
            code_only.append(blank)
            no_comments.append(blank)
            i = j
            continue
        if ch in ("r", "b", "c") and (i == 0 or not is_ident_char(src[i - 1])):
            j = i
            if src[j] in ("b", "c"):
                j += 1
            if j < n and src[j] == "r":
                k = j + 1
                hashes = 0
                while k < n and src[k] == "#":
                    hashes += 1
                    k += 1
                if k < n and src[k] == '"':
                    m = k + 1
                    close_tok = '"' + ("#" * hashes)
                    end = src.find(close_tok, m)
                    end = n if end == -1 else end + len(close_tok)
                    seg = src[i:end]
                    code_only.append(blank_newlines(seg))
                    no_comments.append(seg)
                    i = end
                    continue
        if ch == '"' or (ch == "b" and nxt == '"' and (i == 0 or not is_ident_char(src[i - 1]))):
            j = i + (2 if ch == "b" else 1)
            while j < n:
                if src[j] == "\\":
                    j += 2
                elif src[j] == '"':
                    j += 1
                    break
                else:
                    j += 1
            seg = src[i:j]
            code_only.append(blank_newlines(seg))
            no_comments.append(seg)
            i = j
            continue
        code_only.append(ch)
        no_comments.append(ch)
        i += 1
    return "".join(code_only), "".join(no_comments)


def line_at(text: str, pos: int) -> int:
    return text.count("\n", 0, pos) + 1


def find_matching_brace(text: str, open_pos: int) -> int:
    depth = 0
    i = open_pos
    n = len(text)
    while i < n:
        ch = text[i]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return n - 1


def preceding_attrs(no_comments: str, item_start: int) -> list:
    pos = item_start
    attrs = []
    while True:
        j = pos - 1
        while j >= 0 and no_comments[j].isspace():
            j -= 1
        if j < 0 or no_comments[j] != "]":
            break
        depth = 0
        k = j
        found_start = -1
        while k >= 0:
            if no_comments[k] == "]":
                depth += 1
            elif no_comments[k] == "[":
                depth -= 1
                if depth == 0:
                    if k > 0 and no_comments[k - 1] == "#":
                        found_start = k - 1
                    break
            k -= 1
        if found_start == -1:
            break
        attrs.append((found_start, no_comments[found_start : j + 1]))
        pos = found_start
    attrs.reverse()
    return attrs


def has_macos_cfg(attr_texts: list) -> bool:
    for _, attr in attr_texts:
        m = ATTR_CFG_RE.search(attr)
        if not m:
            continue
        body = m.group(1)
        if re.search(r'\bnot\s*\([^)]*target_os\s*=\s*"macos"', body):
            continue
        if re.search(r'\btarget_os\s*=\s*"macos"', body):
            return True
    return False


def has_cfg_test(attr_texts: list) -> bool:
    for _, attr in attr_texts:
        m = ATTR_CFG_RE.search(attr)
        if m and re.search(r'\btest\b', m.group(1)):
            return True
    return False


def has_test_attr(attr_texts: list) -> bool:
    for _, attr in attr_texts:
        if re.search(r'#\[\s*(?:tokio::)?test(?:\s*\([^)]*\))?\s*\]', attr) or re.search(
            r'#\[\s*rstest\s*\]', attr
        ):
            return True
    return False


def module_scope_has_use(code_only: str, mod_open: int, mod_close: int) -> bool:
    buf = []
    depth = 0
    for i in range(mod_open + 1, mod_close):
        ch = code_only[i]
        if ch == "{":
            depth += 1
            buf.append(" ")
        elif ch == "}":
            depth = max(0, depth - 1)
            buf.append(" ")
        elif depth == 0:
            buf.append(ch)
        else:
            buf.append(" ")
    top_level = "".join(buf)
    return bool(USE_STMT_RE.search(top_level))


def check_macos_tool_or_path(body_nc: str, body_start: int, no_comments: str) -> str:
    if re.search(r'cfg!\s*\([^)]*target_os\s*=\s*"macos"', body_nc) or (
        "target_os" in body_nc and '"macos"' in body_nc and "#[" in body_nc
    ):
        return ""
    for m in COMMAND_NEW_RE.finditer(body_nc):
        bin_name = m.group(1)
        if bin_name in MACOS_TOOLS:
            short = bin_name.rsplit("/", 1)[-1]
            mocked = (
                f'"{short}"' in body_nc.replace(m.group(0), "")
                and ("write" in body_nc or "set_permissions" in body_nc or "set_mode" in body_nc)
            )
            if not mocked:
                return f"un-gated macOS tool Command::new(\"{bin_name}\") in test"
    for m in PATH_ACCESS_RE.finditer(body_nc):
        p = m.group(1)
        for prefix in MACOS_PATHS:
            if p.startswith(prefix):
                return f"un-gated macOS path \"{p}\" in test"
    if "MACOS_TCC_PROTECTED_HOME_DIRS" in body_nc:
        return "un-gated MACOS_TCC_PROTECTED_HOME_DIRS usage in test"
    return ""


def may_trigger(rel_path: str, src: str) -> bool:
    has_test = "test" in src or "/tests/" in f"/{rel_path}"
    if not has_test:
        return False
    if "macos" in src:
        return True
    if "MACOS_TCC_PROTECTED_HOME_DIRS" in src:
        return True
    for tok in MACOS_TOOLS:
        if tok in src:
            return True
    for tok in MACOS_PATHS:
        if tok in src:
            return True
    return False


def check_file(rel_path: str, src: str, rule_id: str, out: list):
    if not may_trigger(rel_path, src):
        return
    code_only, no_comments = scan_rust(src)
    is_integration_test = "/tests/" in f"/{rel_path}"

    mod_spans = []
    for m in MOD_DECL_RE.finditer(code_only):
        attrs = preceding_attrs(no_comments, m.start())
        if not has_cfg_test(attrs) and not has_macos_cfg(attrs):
            continue
        open_brace = m.end() - 1
        close_brace = find_matching_brace(code_only, open_brace)
        mod_attrs_line = line_at(no_comments, attrs[0][0]) if attrs else line_at(no_comments, m.start())
        mod_spans.append(
            {
                "name": m.group(1),
                "start": m.start(),
                "open": open_brace,
                "close": close_brace,
                "line": mod_attrs_line,
                "is_cfg_test": has_cfg_test(attrs),
                "is_macos": has_macos_cfg(attrs),
                "has_use": module_scope_has_use(code_only, open_brace, close_brace),
            }
        )

    all_tests = []
    for m in FN_DECL_RE.finditer(code_only):
        attrs = preceding_attrs(no_comments, m.start())
        if not has_test_attr(attrs):
            continue
        open_brace = code_only.find("{", m.end())
        if open_brace == -1:
            continue
        semi = code_only.find(";", m.end())
        if semi != -1 and semi < open_brace:
            continue
        close_brace = find_matching_brace(code_only, open_brace)
        enclosing_macos = any(
            ms["open"] < m.start() < ms["close"] and ms["is_macos"] for ms in mod_spans
        )
        enclosing_cfg_test = any(
            ms["open"] < m.start() < ms["close"] and ms["is_cfg_test"] for ms in mod_spans
        )
        fn_macos = has_macos_cfg(attrs)
        test_line = line_at(no_comments, attrs[0][0]) if attrs else line_at(no_comments, m.start())
        all_tests.append(
            {
                "name": m.group(1),
                "pos": m.start(),
                "open": open_brace,
                "close": close_brace,
                "line": test_line,
                "macos_gated": fn_macos or enclosing_macos,
                "in_test_scope": is_integration_test or enclosing_cfg_test,
            }
        )

    for ms in mod_spans:
        if not ms["is_cfg_test"] or ms["is_macos"] or not ms["has_use"]:
            continue
        inner_tests = [t for t in all_tests if ms["open"] < t["pos"] < ms["close"]]
        if inner_tests and all(t["macos_gated"] for t in inner_tests):
            msg = (
                f"test module '{ms['name']}' has module-scope imports but all {len(inner_tests)} test(s) "
                f"are gated on target_os = \"macos\"; use #[cfg(all(test, target_os = \"macos\"))] (56e44dba4)"
            )
            out.append(
                {
                    "ruleId": rule_id,
                    "path": rel_path,
                    "line": ms["line"],
                    "fingerprint": f"{rel_path}:{ms['line']}:mod:{ms['name']}",
                    "message": msg,
                }
            )

    for t in all_tests:
        if not t["in_test_scope"] or t["macos_gated"]:
            continue
        body_nc = no_comments[t["open"] : t["close"] + 1]
        reason = check_macos_tool_or_path(body_nc, t["open"], no_comments)
        if reason:
            msg = f"{reason} in fn '{t['name']}' without #[cfg(target_os = \"macos\")]"
            out.append(
                {
                    "ruleId": rule_id,
                    "path": rel_path,
                    "line": t["line"],
                    "fingerprint": f"{rel_path}:{t['line']}:fn:{t['name']}",
                    "message": msg,
                }
            )


def main():
    target = Path(sys.argv[1] if len(sys.argv) > 1 else ".").resolve()
    rule_id = os.environ.get("AF_ARCH_RULE_ID") or "macos-test-gate"
    violations = []

    rs_files = []
    for parent_rel in CRATE_ROOT_PARENTS:
        parent = target / parent_rel
        if not parent.is_dir():
            continue
        for root, dirs, files in os.walk(parent):
            dirs[:] = sorted(d for d in dirs if d not in ("target", ".git"))
            for fname in sorted(files):
                if fname.endswith(".rs"):
                    full = Path(root) / fname
                    rel = full.relative_to(target).as_posix()
                    rs_files.append((rel, full))

    for rel, full in sorted(rs_files, key=lambda x: x[0]):
        try:
            src = full.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        check_file(rel, src, rule_id, violations)

    print(json.dumps({"schemaVersion": "af-arch-check/1", "violations": violations}))


if __name__ == "__main__":
    main()
PYEOF
