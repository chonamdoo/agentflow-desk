#!/bin/sh
set -eu
export LC_ALL=C

target="${1:-.}"
rule_id="${AF_ARCH_RULE_ID:-no-role-input-outside-wake}"

exec python3 -I - "$target" "$rule_id" <<'PY'
import json
import os
import re
import sys

root, rule = sys.argv[1], sys.argv[2]
src_rel = "server-rs/crates/af-desk-server/src"
scan_rels = (
    src_rel,
    "server-rs/crates/af-lsp-manager/src",
    "server-rs/crates/af-desk-base/src",
)
allowed = src_rel + "/orchestration/role_wake.rs"
role_tokens = (
    "ensure_role_session_with_enabled_provider(",
    "ensure_role_session_with_archived(",
    "ensure_role_session(",
    "active_role_session_id(",
    "role_session_refs(",
    "list_role_session_ids(",
    "RoleTarget::from_session(",
)
turn_tokens = (
    "dispatch_session_turn_action(",
    "dispatch_session_turn_action_inner(",
    "dispatch_session_turn_action_locked(",
    "dispatch_granted_role_turn(",
    "append_session_turn_message(",
    "append_session_turn_with_model(",
    "append_session_turn_guarded(",
    "spawn_session_turn(",
)
gate_tokens = ("authorize_role_wake(", "authorize_session_turn(")
deliver_token = ".deliver_wake("
cfg_test_re = re.compile(r"#\s*\[\s*cfg\s*\(\s*(?:test|all\s*\(\s*test\b[^\]]*)\)\s*\]")
fn_re = re.compile(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)")


def strip_code(text):
    out = list(text)
    n = len(text)
    i = 0

    def wipe(a, b):
        for k in range(a, b):
            if out[k] != "\n":
                out[k] = " "

    while i < n:
        c = text[i]
        nx = text[i + 1] if i + 1 < n else ""
        if c == "/" and nx == "/":
            j = text.find("\n", i)
            j = n if j < 0 else j
            wipe(i, j)
            i = j
            continue
        if c == "/" and nx == "*":
            depth = 1
            j = i + 2
            while j < n and depth > 0:
                if text.startswith("/*", j):
                    depth += 1
                    j += 2
                elif text.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    j += 1
            wipe(i, j)
            i = j
            continue
        m = re.compile(r"(?:b|c)?r(#*)\"").match(text, i)
        if m and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            close = "\"" + m.group(1)
            j = text.find(close, m.end())
            j = n if j < 0 else j + len(close)
            wipe(m.end() - 1, j)
            i = j
            continue
        if c == "\"":
            j = i + 1
            while j < n and text[j] != "\"":
                j += 2 if text[j] == "\\" else 1
            j = min(j + 1, n)
            wipe(i + 1, j - 1)
            i = j
            continue
        if c == "'":
            m = re.compile(r"'(?:\\(?:u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|.)|[^'\\\n])'").match(text, i)
            if m:
                wipe(i + 1, m.end() - 1)
                i = m.end()
                continue
        i += 1
    return "".join(out)


def match_brace(code, open_idx):
    depth = 0
    for k in range(open_idx, len(code)):
        ch = code[k]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return k + 1
    return len(code)


def item_end(code, start):
    paren = 0
    k = start
    while k < len(code):
        ch = code[k]
        if ch in "([":
            paren += 1
        elif ch in ")]":
            paren -= 1
        elif paren <= 0 and ch == ";":
            return k + 1
        elif paren <= 0 and ch == "{":
            return match_brace(code, k)
        k += 1
    return len(code)


def test_spans(code):
    spans = []
    for m in cfg_test_re.finditer(code):
        k = m.end()
        while True:
            m2 = re.compile(r"\s*#\s*\[").match(code, k)
            if not m2:
                break
            depth = 0
            k = m2.end() - 1
            while k < len(code):
                if code[k] == "[":
                    depth += 1
                elif code[k] == "]":
                    depth -= 1
                    if depth == 0:
                        k += 1
                        break
                k += 1
        spans.append((m.start(), item_end(code, k)))
    return spans


def fn_spans(code):
    spans = []
    for m in fn_re.finditer(code):
        paren = 0
        k = m.end()
        body = None
        while k < len(code):
            ch = code[k]
            if ch in "([":
                paren += 1
            elif ch in ")]":
                paren -= 1
            elif paren <= 0 and ch == ";":
                break
            elif paren <= 0 and ch == "{":
                body = k
                break
            k += 1
        if body is not None:
            spans.append((body, match_brace(code, body), m.group(1)))
    return spans


def find_all(code, token):
    pos = code.find(token)
    while pos >= 0:
        yield pos
        pos = code.find(token, pos + 1)


violations = []
for scan_rel in scan_rels:
    for dirpath, dirnames, filenames in os.walk(os.path.join(root, scan_rel)):
        dirnames[:] = sorted(d for d in dirnames if d != "tests")
        for name in sorted(filenames):
            if not name.endswith(".rs"):
                continue
            full = os.path.join(dirpath, name)
            rel = os.path.relpath(full, root).replace(os.sep, "/")
            if rel == allowed:
                continue
            with open(full, encoding="utf-8", errors="replace") as fh:
                code = strip_code(fh.read())
            skips = test_spans(code)

            def live(pos):
                return not any(a <= pos < b for a, b in skips)

            def line_of(pos):
                return code.count("\n", 0, pos) + 1

            for pos in find_all(code, deliver_token):
                if live(pos):
                    violations.append((rel, line_of(pos), "deliver_wake", "deliver_wake outside orchestration/role_wake.rs"))

            fns = [f for f in fn_spans(code) if live(f[0])]
            hits = {}
            for tokens, kind in ((role_tokens, "role"), (turn_tokens, "turn"), (gate_tokens, "gate")):
                for token in tokens:
                    for pos in find_all(code, token):
                        if not live(pos):
                            continue
                        inner = [f for f in fns if f[0] <= pos < f[1]]
                        if not inner:
                            continue
                        f = min(inner, key=lambda s: s[1] - s[0])
                        hits.setdefault(f, {}).setdefault(kind, []).append(pos)
            for f, kinds in hits.items():
                if "role" in kinds and "turn" in kinds and "gate" not in kinds:
                    pos = min(kinds["turn"])
                    violations.append((rel, line_of(pos), "fn:" + f[2], "role session and turn input in one fn body (" + f[2] + ") without authorize_role_wake outside orchestration/role_wake.rs"))

violations.sort()
items = [
    {
        "ruleId": rule,
        "path": p,
        "line": ln,
        "fingerprint": p + ":" + key,
        "message": msg,
    }
    for p, ln, key, msg in violations
]
sys.stdout.write(json.dumps({"schemaVersion": "af-arch-check/1", "violations": items}, ensure_ascii=False, separators=(",", ":")) + "\n")
PY
