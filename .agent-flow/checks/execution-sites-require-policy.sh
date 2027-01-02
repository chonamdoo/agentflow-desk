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

exempt_provider_cmd_files = exempt_files | {
    src_rel + "/providers/codex.rs",
    src_rel + "/providers/claude.rs",
    src_rel + "/providers/agy.rs",
    src_rel + "/providers/agy_sandbox_profile.rs",
    src_rel + "/routes_batch2/smalls_history.rs",
    src_rel + "/routes_batch2/providers_secrets.rs",
    src_rel + "/setup_status.rs",
    src_rel + "/config.rs",
}

exempt_wrapper_fns = {
    (src_rel + "/bot_chat_runner.rs", "run_legacy_readonly_subagent_one_shot"),
    (src_rel + "/routes_batch2/smalls.rs", "generate_codex_test_image"),
}

direct_launch_tokens = (
    "run_turn(",
    "run_turn_with_evidence(",
    "run_turn_with_evidence_and_approval(",
    "run_one_shot(",
    "execute_managed_one_shot(",
    "run_legacy_readonly_subagent_one_shot(",
    "generate_codex_test_image(",
    "generate_openai_test_image(",
    "generate_gemini_test_image(",
    "ports.af.start(",
    "start_bot_workflow_run(",
    "complete_workflow_handoff_and_advance(",
    "create_automation_run_with_details(",
    "create_automation_run(",
    "create_bot_run(",
)

af_invoke_token = "invoke_af_with_options("
af_start_indicators = (
    "build_af_op_argv(\"start\"",
    "op == \"start\"",
    "apply_af_start_worker_pin(",
    "with_exec_args(",
)

provider_cmd_literal_re = re.compile(
    r'Command::new\s*\(\s*"(?:claude|codex|gemini|agy)"\s*\)'
)
provider_cmd_fn_indicators = (
    "SupportedProvider::",
    "\"app-server\"",
)

gate_tokens = (
    "enforce_stop_policy(",
    "enforce_stop_with_input(",
    "enforce_provider_policy(",
    "enforce_provider_policy_with_stop(",
    "enforce_af_start_policy(",
    "enforce_af_start_policy_with_autonomy(",
    "effective_policy(",
)

cfg_test_re = re.compile(r"#\s*\[\s*cfg\s*\(\s*(?:test|all\s*\(\s*test\b[^\]]*)\)\s*\]")
fn_re = re.compile(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)")
discard_head = (
    r"(?:let\s+_[A-Za-z0-9_]*\s*(?::[^=;{}]*)?="
    r"|(?:::\s*)?(?:[A-Za-z_][A-Za-z0-9_]*\s*::\s*)*drop\s*\()"
)
discard_stmt_re = re.compile(r"(?:^|[;{}])\s*" + discard_head + r"\s*[^;{}]*$")
discard_run_db_brace_re = re.compile(
    r"(?:^|[;{}])\s*" + discard_head + r"[^;{}]*\brun_db\s*\([^;{}]*$"
)
discard_run_db_paren_re = re.compile(
    r"(?:^|[;{}])\s*" + discard_head + r"[^;{}]*\brun_db\s*$"
)
swallow_suffix_re = re.compile(r"^\s*(?:\.\s*await\b)?\s*\.\s*unwrap_or_default\s*\(\s*\)")
bare_path_prefix_re = re.compile(r"^(?:[A-Za-z_][A-Za-z0-9_]*::|[A-Za-z_][A-Za-z0-9_]*\.)*$")
discard_suffix_re = re.compile(
    r"^\s*(?:\.\s*await\b)?\s*(?:\.\s*(?:ok|err|is_ok|is_err|unwrap_or_default)\s*\(\s*\))?\s*;"
)
attr_open_re = re.compile(r"\s*#\s*\[")
run_db_brace_tail_re = re.compile(r"\brun_db\s*\([^;{}]*$")
run_db_paren_tail_re = re.compile(r"\brun_db\s*$")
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


def strip_code(text, keep_strings=False):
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
            if keep_strings:
                out.append(text[start:j])
            else:
                out.append(text[start:qpos])
                out.append(_blank_keep_nl(text[qpos:j]))
            pos = j
        elif tok.startswith("\""):
            if keep_strings:
                out.append(tok)
            else:
                inner_end = m.end() - 1 if tok.endswith("\"") and len(tok) > 1 else m.end()
                out.append("\"")
                out.append(_blank_keep_nl(text[start + 1 : inner_end]))
                if inner_end < m.end():
                    out.append("\"")
            pos = m.end()
        else:
            if keep_strings:
                out.append(tok)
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
        prev = code[pos - 1] if pos > 0 else " "
        if not (prev.isalnum() or prev == "_"):
            yield pos
        pos = code.find(token, pos + 1)


def match_paren(code, open_idx):
    depth = 0
    for k in range(open_idx, len(code)):
        ch = code[k]
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
            if depth == 0:
                return k + 1
    return len(code)


def is_bare_stmt_discarded(code, call_start, open_paren_idx):
    stmt_start = max(
        code.rfind(";", 0, call_start),
        code.rfind("{", 0, call_start),
        code.rfind("}", 0, call_start),
    )
    stmt_prefix = code[stmt_start + 1 : call_start].strip()
    if not bare_path_prefix_re.match(stmt_prefix):
        return False
    close_idx = match_paren(code, open_paren_idx)
    return bool(discard_suffix_re.match(code[close_idx:]))


def is_discarded_gate(body, rel_pos):
    prefix = body[:rel_pos]
    if discard_stmt_re.search(prefix):
        return True
    open_paren = body.find("(", rel_pos)
    if open_paren >= 0 and is_bare_stmt_discarded(body, rel_pos, open_paren):
        return True
    if open_paren >= 0 and swallow_suffix_re.match(body[match_paren(body, open_paren):]):
        return True
    idx = len(prefix) - 1
    brace_depth = 0
    paren_depth = 0
    while idx >= 0:
        ch = prefix[idx]
        if ch == "}":
            brace_depth += 1
        elif ch == "{":
            if brace_depth == 0:
                before_brace = prefix[:idx]
                if discard_run_db_brace_re.search(before_brace):
                    return True
                m_run = run_db_brace_tail_re.search(before_brace)
                if m_run:
                    run_paren = before_brace.find("(", m_run.start())
                    if run_paren >= 0 and is_bare_stmt_discarded(body, m_run.start(), run_paren):
                        return True
                break
            brace_depth -= 1
        elif ch == ")":
            paren_depth += 1
        elif ch == "(":
            if paren_depth == 0:
                before_paren = prefix[:idx]
                if discard_run_db_paren_re.search(before_paren):
                    return True
                m_run = run_db_paren_tail_re.search(before_paren)
                if m_run and is_bare_stmt_discarded(body, m_run.start(), idx):
                    return True
            else:
                paren_depth -= 1
        idx -= 1
    return False


def collect_gates(body, fn_start):
    valid = []
    discarded = []
    for gt in gate_tokens:
        for rel_pos in find_all(body, gt):
            abs_pos = fn_start + rel_pos
            if is_discarded_gate(body, rel_pos):
                discarded.append(abs_pos)
            else:
                valid.append(abs_pos)
    valid.sort()
    discarded.sort()
    return valid, discarded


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
            has_direct = any(tok in raw for tok in direct_launch_tokens)
            has_af = af_invoke_token in raw
            has_cmd = rel not in exempt_provider_cmd_files and "Command::new(" in raw
            has_wake = rel == src_rel + "/orchestration/role_wake.rs" and "deliver_wake(" in raw
            if not (has_direct or has_af or has_cmd or has_wake):
                continue
            code = strip_code(raw, keep_strings=False)
            need_str = (
                "create_automation_run_with_details(" in raw
                or has_af
                or has_cmd
            )
            code_with_str = strip_code(raw, keep_strings=True) if need_str else ""
            skips = test_spans(code)

            def live(pos):
                return not any(a <= pos < b for a, b in skips)

            def line_of(pos):
                return code.count("\n", 0, pos) + 1

            fns = [f for f in fn_spans(code) if live(f[0])]
            by_fn = {}

            def add_call(pos, token):
                if not live(pos):
                    return
                inner = [f for f in fns if f[0] <= pos < f[1]]
                if not inner:
                    return
                f = min(inner, key=lambda s: s[1] - s[0])
                if (rel, f[2]) in exempt_wrapper_fns:
                    return
                by_fn.setdefault(f, []).append((pos, token))

            for token in direct_launch_tokens:
                for pos in find_all(code, token):
                    if token == "create_automation_run_with_details(":
                        call_snippet = code_with_str[pos:min(len(code_with_str), pos + 260)]
                        if "\"skipped\"" in call_snippet:
                            continue
                    add_call(pos, token)

            for pos in find_all(code, af_invoke_token):
                if not live(pos):
                    continue
                inner = [f for f in fns if f[0] <= pos < f[1]]
                if not inner:
                    continue
                f = min(inner, key=lambda s: s[1] - s[0])
                call_block = code_with_str[pos:min(f[1], pos + 450)]
                if "AfCallKind::Read" in call_block:
                    continue
                prior_ctx = code_with_str[max(f[0], pos - 1200):pos]
                if "op == \"project-remove\"" in prior_ctx:
                    continue
                body_str = code_with_str[f[0]:f[1]]
                if any(ind in body_str for ind in af_start_indicators):
                    add_call(pos, af_invoke_token)

            if rel not in exempt_provider_cmd_files:
                for pos in find_all(code, "Command::new("):
                    if not live(pos):
                        continue
                    inner = [f for f in fns if f[0] <= pos < f[1]]
                    if not inner:
                        continue
                    f = min(inner, key=lambda s: s[1] - s[0])
                    snippet_str = code_with_str[pos:min(f[1], pos + 80)]
                    body_str = code_with_str[f[0]:f[1]]
                    if provider_cmd_literal_re.match(snippet_str) or any(
                        ind in body_str for ind in provider_cmd_fn_indicators
                    ):
                        add_call(pos, "Command::new(")

            if rel == src_rel + "/orchestration/role_wake.rs":
                for pos in find_all(code, "deliver_wake("):
                    add_call(pos, "deliver_wake(")

            for f, calls in by_fn.items():
                body = code[f[0]:f[1]]
                valid_gates, discarded_gates = collect_gates(body, f[0])
                calls.sort(key=lambda item: item[0])
                last_by_token = {}
                for lpos, tok in calls:
                    prev_same = last_by_token.get(tok)
                    last_by_token[tok] = lpos
                    if prev_same is None:
                        has_preceding = any(g < lpos for g in valid_gates)
                        if not has_preceding:
                            if any(g < lpos for g in discarded_gates):
                                msg = (
                                    "execution site "
                                    + f[2]
                                    + " discards policy gate result before invoking "
                                    + tok
                                )
                                key = "fn:" + f[2] + ":discard:" + str(line_of(lpos))
                            elif any(g > lpos for g in valid_gates):
                                msg = (
                                    "execution site "
                                    + f[2]
                                    + " invokes "
                                    + tok
                                    + " before policy gate (gate must precede launch)"
                                )
                                key = "fn:" + f[2] + ":order:" + str(line_of(lpos))
                            else:
                                msg = (
                                    "execution site "
                                    + f[2]
                                    + " invokes "
                                    + tok
                                    + " without enforcing policy gate (enforce_stop_policy / effective_policy)"
                                )
                                key = "fn:" + f[2] + ":missing:" + str(line_of(lpos))
                            violations.append((rel, line_of(lpos), key, msg))
                    else:
                        has_between = any(prev_same < g < lpos for g in valid_gates)
                        if not has_between:
                            msg = (
                                "execution site "
                                + f[2]
                                + " re-invokes "
                                + tok
                                + " without re-enforcing policy gate before retry/fallback"
                            )
                            key = "fn:" + f[2] + ":reinvoke:" + str(line_of(lpos))
                            violations.append((rel, line_of(lpos), key, msg))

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
