#!/bin/sh
set -eu
export LC_ALL=C

target="${1:-.}"
rule_id="${AF_ARCH_RULE_ID:-execution-sites-require-policy}"

exec python3 -I - "$target" "$rule_id" <<'PY'
import json
import os
import re
import sys

root, rule = sys.argv[1], sys.argv[2]
src_rel = "server-rs/crates/af-desk-server/src"
exempt_files = {
    src_rel + "/providers/drivers.rs",
    src_rel + "/agy_acp.rs",
    src_rel + "/factory/af_port.rs",
    src_rel + "/policy_shadow.rs",
}

direct_launch_tokens = (
    "run_turn(",
    "run_turn_with_evidence(",
    "run_turn_with_evidence_and_approval(",
    "run_legacy_readonly_subagent_one_shot(",
    "generate_codex_test_image(",
    "generate_openai_test_image(",
    "generate_gemini_test_image(",
    "ports.af.start(",
    "start_bot_workflow_run(",
    "complete_workflow_handoff_and_advance(",
    "create_automation_run_with_details(",
)

af_invoke_token = "invoke_af_with_options("
af_start_indicators = (
    "build_af_op_argv(\"start\"",
    "op == \"start\"",
    "apply_af_start_worker_pin(",
    "with_exec_args(",
)

gate_tokens = (
    "enforce_stop_policy(",
    "enforce_stop_with_input(",
    "effective_policy(",
)

cfg_test_re = re.compile(r"#\s*\[\s*cfg\s*\(\s*(?:test|all\s*\(\s*test\b[^\]]*)\)\s*\]")
fn_re = re.compile(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)")


def strip_code(text, keep_strings=False):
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
            if not keep_strings:
                wipe(m.end() - 1, j)
            i = j
            continue
        if c == "\"":
            j = i + 1
            while j < n and text[j] != "\"":
                j += 2 if text[j] == "\\" else 1
            j = min(j + 1, n)
            if not keep_strings:
                wipe(i + 1, j - 1)
            i = j
            continue
        if c == "'":
            m = re.compile(r"'(?:\\(?:u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|.)|[^'\\\n])'").match(text, i)
            if m:
                if not keep_strings:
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
        prev = code[pos - 1] if pos > 0 else " "
        if not (prev.isalnum() or prev == "_"):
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
            if rel in exempt_files:
                continue
            with open(full, encoding="utf-8", errors="replace") as fh:
                raw = fh.read()
            code = strip_code(raw, keep_strings=False)
            code_with_str = strip_code(raw, keep_strings=True)
            skips = test_spans(code)

            def live(pos):
                return not any(a <= pos < b for a, b in skips)

            def line_of(pos):
                return code.count("\n", 0, pos) + 1

            fns = [f for f in fn_spans(code) if live(f[0])]
            by_fn = {}
            for token in direct_launch_tokens:
                for pos in find_all(code, token):
                    if not live(pos):
                        continue
                    inner = [f for f in fns if f[0] <= pos < f[1]]
                    if not inner:
                        continue
                    f = min(inner, key=lambda s: s[1] - s[0])
                    by_fn.setdefault(f, []).append((pos, token))

            for pos in find_all(code, af_invoke_token):
                if not live(pos):
                    continue
                inner = [f for f in fns if f[0] <= pos < f[1]]
                if not inner:
                    continue
                f = min(inner, key=lambda s: s[1] - s[0])
                body_str = code_with_str[f[0]:f[1]]
                if any(ind in body_str for ind in af_start_indicators):
                    by_fn.setdefault(f, []).append((pos, af_invoke_token))

            if rel == src_rel + "/schedule.rs":
                for pos in find_all(code, "create_bot_run("):
                    if not live(pos):
                        continue
                    inner = [f for f in fns if f[0] <= pos < f[1]]
                    if not inner:
                        continue
                    f = min(inner, key=lambda s: s[1] - s[0])
                    by_fn.setdefault(f, []).append((pos, "create_bot_run("))

            if rel == src_rel + "/orchestration/role_wake.rs":
                for pos in find_all(code, "deliver_wake("):
                    if not live(pos):
                        continue
                    inner = [f for f in fns if f[0] <= pos < f[1]]
                    if not inner:
                        continue
                    f = min(inner, key=lambda s: s[1] - s[0])
                    by_fn.setdefault(f, []).append((pos, "deliver_wake("))

            for f, calls in by_fn.items():
                body = code[f[0]:f[1]]
                has_gate = any(gt in body for gt in gate_tokens)
                if not has_gate:
                    first_pos, tok = min(calls, key=lambda item: item[0])
                    violations.append((
                        rel,
                        line_of(first_pos),
                        "fn:" + f[2],
                        "execution site " + f[2] + " invokes " + tok + " without enforcing policy gate (enforce_stop_policy / effective_policy)",
                    ))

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
