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
attr_open_re = re.compile(r"\s*#\s*\[")
block_tok_re = re.compile(r"/\*|\*/")
strip_tok_re = re.compile(
    r"//[^\n]*"
    r"|/\*"
    r"|(?<![A-Za-z0-9_])(?:b|c)?r(#*)\""
    r"|\"(?:\\[\s\S]|[^\"\\])*(?:\"|$)"
    r"|'(?:\\(?:u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|.)|[^'\\\n])'"
)


def _blank_keep_nl(seg):
    if "\n" not in seg:
        return " " * len(seg)
    return "\n".join(" " * len(part) for part in seg.split("\n"))


def strip_code(text):
    out = []
    pos = 0
    n = len(text)
    while pos < n:
        m = strip_tok_re.search(text, pos)
        if m is None:
            out.append(text[pos:])
            break
        start = m.start()
        if start > pos:
            out.append(text[pos:start])
        tok = m.group(0)
        if tok.startswith("//"):
            out.append(" " * len(tok))
            pos = m.end()
        elif tok == "/*":
            depth = 1
            j = m.end()
            while depth > 0:
                bm = block_tok_re.search(text, j)
                if bm is None:
                    j = n
                    break
                if bm.group(0) == "/*":
                    depth += 1
                else:
                    depth -= 1
                j = bm.end()
            out.append(_blank_keep_nl(text[start:j]))
            pos = j
        elif m.group(1) is not None:
            hashes = m.group(1)
            qpos = m.end() - 1
            close = "\"" + hashes
            j = text.find(close, m.end())
            j = n if j < 0 else j + len(close)
            out.append(text[start:qpos])
            out.append(_blank_keep_nl(text[qpos:j]))
            pos = j
        elif tok.startswith("\""):
            inner_end = m.end() - 1 if tok.endswith("\"") and len(tok) > 1 else m.end()
            out.append("\"")
            out.append(_blank_keep_nl(text[start + 1 : inner_end]))
            if inner_end < m.end():
                out.append("\"")
            pos = m.end()
        else:
            out.append("'")
            out.append(" " * (m.end() - start - 2))
            out.append("'")
            pos = m.end()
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
            m2 = attr_open_re.match(code, k)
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
base = os.path.join(root, src_rel)
if os.path.isdir(base):
    for dirpath, dirnames, filenames in os.walk(base):
        dirnames[:] = sorted(d for d in dirnames if d != "tests")
        for name in sorted(filenames):
            if not name.endswith(".rs"):
                continue
            full = os.path.join(dirpath, name)
            rel = os.path.relpath(full, root).replace(os.sep, "/")
            if rel == allowed:
                continue
            with open(full, encoding="utf-8", errors="replace") as fh:
                raw = fh.read()
            has_deliver = deliver_token in raw
            has_role_turn = any(t in raw for t in role_tokens) and any(t in raw for t in turn_tokens)
            if not has_deliver and not has_role_turn:
                continue
            code = strip_code(raw)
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
