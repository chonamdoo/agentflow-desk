#!/bin/sh
set -eu
export LC_ALL=C
exec python3 -I - "$@" <<'PYEOF'
import hashlib
import json
import os
import re
import sys
from pathlib import Path

ALL_KINDS = ("testid", "gpui-id", "ios-id", "android-tag", "api")
REQUIRED_NON_EMPTY_KINDS = ("testid", "gpui-id", "ios-id", "api")
IDENT_CH = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_")
SELECTOR_CH = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_.:-")
API_CH = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_./-")
WAVE0_CH = API_CH | {":"}
SEG_CH = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-")
GPUI_SOURCE_CRATES = (
    "desk-gpui",
    "desk-ui-kit",
    "desk-pane-bots",
    "desk-pane-chat",
    "desk-pane-ops",
)
GPUI_ID_WRAPPERS = (
    "nara_header_tab",
    "render_work_item_draft_field",
    "render_toolbar_icon_button",
    "render_primary_sidebar_row",
    "render_primary_sidebar_row_with_shortcut",
    "composer_chrome",
    "composer_chrome_with_height",
    "render_bots_composer_chrome",
    "room_send_mode_button",
    "context_menu_container",
    "context_menu_scroll_container",
    "context_menu_item_styled",
    "render_page_button",
)
GPUI_SECOND_ARG_ID_WRAPPERS = (
    "secondary_btn",
    "small_btn",
)
IDENT_START_CH = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_")


def sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def classify_skill_role(rel_path: str) -> str:
    if rel_path == "SKILL.md":
        return "skill_md"
    if rel_path.startswith("references/"):
        return "reference"
    if rel_path.startswith("scripts/"):
        return "script"
    return "asset"


def compute_desk_tree_v1(entries: list) -> str:
    items = sorted(entries, key=lambda x: x[0])
    parts = [
        json.dumps([rel, classify_skill_role(rel), digest, size], separators=(",", ":"))
        for rel, size, digest in items
    ]
    raw = ("[" + ",".join(parts) + "]").encode("utf-8")
    return sha256_hex(raw)


def parse_semver(ver: str):
    base = ver.split("-", 1)[0]
    nums = []
    for part in base.split("."):
        try:
            nums.append(int(part))
        except ValueError:
            nums.append(0)
    while len(nums) < 3:
        nums.append(0)
    is_pre = 0 if "-" in ver else 1
    return (tuple(nums[:3]), is_pre, ver)


def strip_rust_cfg_test(src: str) -> str:
    n = len(src)
    out = []
    copy_from = 0
    pos = 0
    while pos < n:
        if src[pos] == "#" and src.startswith("#[cfg(test)]", pos):
            cur = pos + len("#[cfg(test)]")
            while cur < n and src[cur].isspace():
                cur += 1
            if src.startswith("pub", cur) and cur + 3 < n and src[cur + 3].isspace():
                cur += 3
                while cur < n and src[cur].isspace():
                    cur += 1
            if src.startswith("mod", cur) and cur + 3 < n and src[cur + 3].isspace():
                cur += 3
                while cur < n and src[cur].isspace():
                    cur += 1
                name_start = cur
                while cur < n and (src[cur].isalnum() or src[cur] == "_"):
                    cur += 1
                if cur > name_start:
                    while cur < n and src[cur].isspace():
                        cur += 1
                    if cur < n and src[cur] == "{":
                        out.append(src[copy_from:pos])
                        depth = 0
                        in_str = False
                        esc = False
                        idx = cur
                        while idx < n:
                            ch = src[idx]
                            if in_str:
                                if esc:
                                    esc = False
                                elif ch == "\\":
                                    esc = True
                                elif ch == '"':
                                    in_str = False
                            elif ch == '"':
                                in_str = True
                            elif ch == "{":
                                depth += 1
                            elif ch == "}":
                                depth -= 1
                                if depth == 0:
                                    idx += 1
                                    break
                            idx += 1
                        copy_from = idx
                        pos = idx
                        continue
        pos += 1
    out.append(src[copy_from:])
    return "".join(out)


def is_rust_test_file(rel_posix: str) -> bool:
    name = rel_posix.rsplit("/", 1)[-1]
    return (
        name == "tests.rs"
        or name.endswith("_tests.rs")
        or name.endswith("_test.rs")
        or "/tests/" in f"/{rel_posix}"
    )


def walk_ext(root: Path, ext: str) -> list:
    if not root.is_dir():
        return []
    out = []
    for cur, dirs, files in os.walk(root):
        dirs[:] = sorted(d for d in dirs if d not in ("target", ".git"))
        for f in sorted(files):
            if f.endswith(f".{ext}"):
                out.append(Path(cur) / f)
    return sorted(out)


def extract_quoted_after(text: str, prefix: str, allow_ws_q: bool, suffix: str, allow_ws_s: bool, allowed: set) -> list:
    out = []
    pos = 0
    n = len(text)
    plen = len(prefix)
    slen = len(suffix)
    while pos + plen <= n:
        idx = text.find(prefix, pos)
        if idx == -1:
            break
        cur = idx + plen
        if allow_ws_q:
            while cur < n and text[cur].isspace():
                cur += 1
        if cur < n and text[cur] == '"':
            cur += 1
            val_start = cur
            while cur < n and text[cur] in allowed:
                cur += 1
            if cur > val_start and cur < n and text[cur] == '"':
                val_end = cur
                cur += 1
                if allow_ws_s:
                    while cur < n and text[cur].isspace():
                        cur += 1
                if text.startswith(suffix, cur):
                    out.append(text[val_start:val_end])
                    pos = cur + slen
                    continue
        pos = idx + 1
    return out


def component_test_id_props(text: str) -> set:
    tag_re = re.compile(r"<([A-Za-z][A-Za-z0-9_.]*)")
    found = set()
    for m in re.finditer(r'(?<![A-Za-z0-9_:-])testId="([A-Za-z0-9_.:-]+)"', text):
        tags = tag_re.findall(text, 0, m.start())
        if tags and tags[-1].rsplit(".", 1)[-1][:1].isupper():
            found.add(m.group(1))
    return found


def skip_quoted(text: str, open_idx: int) -> int:
    quote = text[open_idx]
    cur = open_idx + 1
    n = len(text)
    while cur < n:
        ch = text[cur]
        if ch == "\\":
            cur += 2
        elif ch == "\n":
            return cur
        elif ch == quote:
            return cur + 1
        else:
            cur += 1
    return n


def skip_comment(text: str, start: int) -> int:
    if text.startswith("//", start):
        end = text.find("\n", start + 2)
        return len(text) if end == -1 else end
    end = text.find("*/", start + 2)
    return len(text) if end == -1 else end + 2


def skip_template(text: str, open_idx: int):
    cur = open_idx + 1
    n = len(text)
    while cur < n:
        ch = text[cur]
        if ch == "\\":
            cur += 2
        elif ch == "`":
            return cur + 1
        elif text.startswith("${", cur):
            cur = skip_braced(text, cur + 1)
            if cur is None:
                return None
        else:
            cur += 1
    return None


def skip_braced(text: str, open_idx: int):
    depth = 0
    cur = open_idx
    n = len(text)
    while cur < n:
        ch = text[cur]
        if ch == "{":
            depth += 1
            cur += 1
        elif ch == "}":
            depth -= 1
            cur += 1
            if depth == 0:
                return cur
        elif ch in ('"', "'"):
            cur = skip_quoted(text, cur)
        elif ch == "`":
            cur = skip_template(text, cur)
            if cur is None:
                return None
        elif text.startswith("//", cur) or text.startswith("/*", cur):
            cur = skip_comment(text, cur)
        else:
            cur += 1
    return None


def strip_outer_parens(expr: str) -> str:
    while True:
        trimmed = expr.strip()
        if not (trimmed.startswith("(") and trimmed.endswith(")")):
            return trimmed
        depth = 0
        wraps = True
        cur = 0
        n = len(trimmed)
        while cur < n:
            ch = trimmed[cur]
            if ch in ('"', "'"):
                cur = skip_quoted(trimmed, cur)
            elif ch == "`":
                end = skip_template(trimmed, cur)
                if end is None:
                    return trimmed
                cur = end
            elif ch == "(":
                depth += 1
                cur += 1
            elif ch == ")":
                depth -= 1
                if depth == 0 and cur + 1 < n:
                    wraps = False
                    break
                cur += 1
            else:
                cur += 1
        if wraps and depth == 0:
            expr = trimmed[1:-1]
        else:
            return trimmed


def is_ternary_qmark(text: str, idx: int) -> bool:
    return text[idx] == "?" and (idx + 1 >= len(text) or text[idx + 1] not in ("?", "."))


def find_top_level_ternary(expr: str):
    n = len(expr)
    paren = brace = bracket = 0
    cur = 0
    qmark = None
    while cur < n:
        ch = expr[cur]
        if ch in ('"', "'"):
            cur = skip_quoted(expr, cur)
        elif ch == "`":
            cur = skip_template(expr, cur)
            if cur is None:
                return None
        elif ch == "(":
            paren += 1
            cur += 1
        elif ch == ")":
            paren -= 1
            if paren < 0:
                return None
            cur += 1
        elif ch == "{":
            brace += 1
            cur += 1
        elif ch == "}":
            brace -= 1
            if brace < 0:
                return None
            cur += 1
        elif ch == "[":
            bracket += 1
            cur += 1
        elif ch == "]":
            bracket -= 1
            if bracket < 0:
                return None
            cur += 1
        elif paren == 0 and brace == 0 and bracket == 0 and is_ternary_qmark(expr, cur):
            qmark = cur
            break
        elif expr.startswith("??", cur):
            cur += 2
        else:
            cur += 1
    if qmark is None:
        return None
    start = qmark + 1
    nested = 0
    paren = brace = bracket = 0
    cur = start
    while cur < n:
        ch = expr[cur]
        if ch in ('"', "'"):
            cur = skip_quoted(expr, cur)
        elif ch == "`":
            cur = skip_template(expr, cur)
            if cur is None:
                return None
        elif ch == "(":
            paren += 1
            cur += 1
        elif ch == ")":
            paren -= 1
            if paren < 0:
                return None
            cur += 1
        elif ch == "{":
            brace += 1
            cur += 1
        elif ch == "}":
            brace -= 1
            if brace < 0:
                return None
            cur += 1
        elif ch == "[":
            bracket += 1
            cur += 1
        elif ch == "]":
            bracket -= 1
            if bracket < 0:
                return None
            cur += 1
        elif paren == 0 and brace == 0 and bracket == 0 and is_ternary_qmark(expr, cur):
            nested += 1
            cur += 1
        elif expr.startswith("??", cur):
            cur += 2
        elif paren == 0 and brace == 0 and bracket == 0 and ch == ":":
            if nested == 0:
                return expr[start:cur], expr[cur + 1 :]
            nested -= 1
            cur += 1
        else:
            cur += 1
    return None


def template_testid_expr(expr: str):
    trimmed = expr.strip()
    if not trimmed.startswith("`"):
        return None
    cur = 1
    n = len(trimmed)
    pattern = []
    while cur < n:
        ch = trimmed[cur]
        if ch == "`":
            break
        if trimmed.startswith("${", cur) and pattern:
            end = skip_braced(trimmed, cur + 1)
            if end is None:
                return None
            pattern.append("*")
            cur = end
        elif ch in SELECTOR_CH:
            pattern.append(ch)
            cur += 1
        else:
            return None
    if cur + 1 == n and "*" in pattern:
        return "".join(pattern)
    return None


def parse_quoted_selector(expr: str):
    trimmed = expr.strip()
    if len(trimmed) >= 2 and trimmed[0] in ('"', "'") and trimmed[-1] == trimmed[0]:
        val = trimmed[1:-1]
        if val and all(ch in SELECTOR_CH for ch in val):
            return val
    return None


def parse_branch_testids(expr: str) -> list:
    trimmed = strip_outer_parens(expr)
    if trimmed in ("undefined", "null"):
        return []
    ternary = find_top_level_ternary(trimmed)
    if ternary is not None:
        return parse_branch_testids(ternary[0]) + parse_branch_testids(ternary[1])
    quoted = parse_quoted_selector(trimmed)
    if quoted is not None:
        return [quoted]
    tmpl = template_testid_expr(trimmed)
    return [tmpl] if tmpl is not None else []


def dynamic_testids(text: str) -> set:
    found = set()
    marker = "data-testid={"
    pos = 0
    while True:
        idx = text.find(marker, pos)
        if idx == -1:
            break
        open_brace = idx + len(marker) - 1
        end = skip_braced(text, open_brace)
        pos = idx + len(marker)
        if end is None:
            continue
        expr = strip_outer_parens(text[open_brace + 1 : end - 1])
        ternary = find_top_level_ternary(expr)
        if ternary is not None:
            found.update(parse_branch_testids(ternary[0]))
            found.update(parse_branch_testids(ternary[1]))
        else:
            tmpl = template_testid_expr(expr)
            if tmpl is not None:
                found.add(tmpl)
    return found


def collect_web_testids(root: Path) -> set:
    found = set()
    for p in walk_ext(root / "app/apps/web/src", "tsx"):
        txt = p.read_text(encoding="utf-8", errors="replace")
        found.update(extract_quoted_after(txt, "data-testid=", False, "", False, SELECTOR_CH))
        found.update(component_test_id_props(txt))
        found.update(dynamic_testids(txt))
    return found


def extract_first_quoted_arg(text: str, fn_name: str, allowed: set) -> list:
    out = []
    pos = 0
    n = len(text)
    flen = len(fn_name)
    while pos + flen <= n:
        idx = text.find(fn_name, pos)
        if idx == -1:
            break
        if idx == 0 or text[idx - 1] not in IDENT_CH:
            cur = idx + flen
            while cur < n and text[cur].isspace():
                cur += 1
            if cur < n and text[cur] == "(":
                cur += 1
                while cur < n and text[cur].isspace():
                    cur += 1
                if cur < n and text[cur] == '"':
                    cur += 1
                    val_start = cur
                    while cur < n and text[cur] in allowed:
                        cur += 1
                    if cur > val_start and cur < n and text[cur] == '"':
                        val_end = cur
                        cur += 1
                        while cur < n and text[cur].isspace():
                            cur += 1
                        if cur < n and text[cur] == ",":
                            out.append(text[val_start:val_end])
                            pos = cur + 1
                            continue
        pos = idx + 1
    return out


def extract_second_quoted_arg_after_ident(text: str, fn_name: str, allowed: set) -> list:
    out = []
    pos = 0
    n = len(text)
    flen = len(fn_name)
    while pos + flen <= n:
        idx = text.find(fn_name, pos)
        if idx == -1:
            break
        if idx == 0 or text[idx - 1] not in IDENT_CH:
            cur = idx + flen
            while cur < n and text[cur].isspace():
                cur += 1
            if cur < n and text[cur] == "(":
                cur += 1
                while cur < n and text[cur].isspace():
                    cur += 1
                if cur < n and text[cur] in IDENT_START_CH:
                    cur += 1
                    while cur < n and text[cur] in IDENT_CH:
                        cur += 1
                    while cur < n and text[cur].isspace():
                        cur += 1
                    if cur < n and text[cur] == ",":
                        cur += 1
                        while cur < n and text[cur].isspace():
                            cur += 1
                        if cur < n and text[cur] == '"':
                            cur += 1
                            val_start = cur
                            while cur < n and text[cur] in allowed:
                                cur += 1
                            if cur > val_start and cur < n and text[cur] == '"':
                                val_end = cur
                                cur += 1
                                while cur < n and text[cur].isspace():
                                    cur += 1
                                if cur < n and text[cur] == ",":
                                    out.append(text[val_start:val_end])
                                    pos = cur + 1
                                    continue
        pos = idx + 1
    return out


def modal_close_ids(src: str) -> set:
    helper = "render_modal_close_button"
    if helper not in src:
        return set()
    lex = re.compile(
        r'//[^\n]*|/\*|[bc]?r(?P<hash>#{0,255})".*?"(?P=hash)'
        r'|"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\\n])\'|\w+|\S',
        re.DOTALL,
    )
    root = []
    stack = [root]
    pos = 0
    while token := lex.search(src, pos):
        pos = token.end()
        word = token[0]
        if word.startswith("//"):
            continue
        if word == "/*":
            depth = 1
            for mark in re.compile(r'/\*|\*/').finditer(src, pos):
                depth += 1 if mark[0] == "/*" else -1
                if not depth:
                    pos = mark.end()
                    break
            if depth:
                break
        elif word in ("(", "[", "{"):
            group = []
            stack[-1].append((word, group))
            stack.append(group)
        elif word in (")", "]", "}"):
            if len(stack) > 1:
                stack.pop()
        else:
            stack[-1].append(word)

    def cfg(parts):
        if parts == ["test"] or parts == ["feature", "=", '"test-support"']:
            return False
        if len(parts) != 2 or parts[1][0] != "(":
            return None
        terms = [[]]
        for part in parts[1][1]:
            if part == ",":
                terms.append([])
            else:
                terms[-1].append(part)
        values = [cfg(term) for term in terms if term]
        if parts[0] == "not" and len(values) == 1 and values[0] is not None:
            return not values[0]
        if parts[0] == "all":
            return False if False in values else None if None in values else True
        if parts[0] == "any":
            return True if True in values else None if None in values else False
        return None

    def test_only(attr):
        if len(attr) == 2 and attr[0] == "cfg" and attr[1][0] == "(":
            return cfg(attr[1][1]) is False
        path = attr[:-1] if attr and attr[-1][0] == "(" else attr
        return path == ["test"] or path[-3:] == [":", ":", "test"]

    ids = set()
    def visit(items):
        skip = False
        body = False
        for i, item in enumerate(items):
            prev = items[max(0, i - 3):i]
            if item[0] == "[" and (prev[-1:] == ["#"] or prev[-2:] == ["#", "!"]):
                if test_only(item[1]):
                    if prev[-1] == "!":
                        return
                    skip = True
                continue
            if skip:
                if item in ("fn", "impl", "struct", "enum", "trait", "mod"):
                    body = True
                if item[0] == "{" or item == ";" or (item == "," and not body):
                    skip = body = False
                continue
            if not isinstance(item, tuple):
                continue
            if prev[-2:-1] in (["stringify"], ["quote"], ["quote_spanned"]) and prev[-1:] == ["!"]:
                continue
            if prev[:2] == ["macro_rules", "!"]:
                continue
            group, args = item
            if group == "(" and prev[-1:] == [helper] and prev[-2:-1] != ["."]:
                if len(args) >= 2 and args[1] == "," and isinstance(args[0], str) and args[0].startswith('"'):
                    selector = parse_quoted_selector(args[0])
                    if selector:
                        ids.add(selector)
            visit(args)

    visit(root)
    return ids


def collect_gpui_ids(root: Path) -> set:
    crates_root = root / "experiments/desk-gpui/crates"
    found = set()
    for crate_name in GPUI_SOURCE_CRATES:
        base = crates_root / crate_name / "src"
        for p in walk_ext(base, "rs"):
            rel = p.relative_to(base).as_posix()
            if is_rust_test_file(rel):
                continue
            source = p.read_text(encoding="utf-8", errors="replace")
            found.update(modal_close_ids(source))
            prod = strip_rust_cfg_test(source)
            found.update(extract_quoted_after(prod, ".id(", False, ")", False, SELECTOR_CH))
            for wrapper in GPUI_ID_WRAPPERS:
                found.update(extract_first_quoted_arg(prod, wrapper, SELECTOR_CH))
            for wrapper in GPUI_SECOND_ARG_ID_WRAPPERS:
                found.update(extract_second_quoted_arg_after_ident(prod, wrapper, SELECTOR_CH))
    return found


def collect_ios_ids(root: Path) -> set:
    found = set()
    for p in walk_ext(root / "mobile/ios", "swift"):
        txt = p.read_text(encoding="utf-8", errors="replace")
        found.update(extract_quoted_after(txt, "accessibilityIdentifier(", True, ")", True, SELECTOR_CH))
    return found


def collect_android_tags(root: Path) -> set:
    found = set()
    for p in walk_ext(root / "mobile/android", "kt"):
        txt = p.read_text(encoding="utf-8", errors="replace")
        found.update(extract_quoted_after(txt, "testTag(", True, ")", True, SELECTOR_CH))
    return found


def is_http_dispatch_file(rel: str) -> bool:
    if is_rust_test_file(rel) or rel.startswith("bin/"):
        return False
    if rel in ("routes_wave0.rs", "skills_sync.rs", "qa_browser/routes.rs"):
        return True
    return rel.startswith((
        "routes_batch1/",
        "routes_batch2/",
        "routes_batch3/",
        "routes_batch4/",
        "features/read_api/",
        "features/af_cli/",
        "features/realtime/",
    ))


def normalize_api_subpath(sub: str):
    cleaned = sub.rstrip("/")
    if not cleaned or cleaned == "/api" or cleaned.startswith("/api/"):
        return None
    return f"/api{cleaned}"


def collect_api_routes(root: Path) -> set:
    base = root / "server-rs/crates/af-desk-server/src"
    found = set()
    var_eq_re = re.compile(r'(?<![A-Za-z0-9_])(path|trimmed)\s*==\s*"(/[^"]+)"')
    var_call_re = re.compile(r'(?<![A-Za-z0-9_])(?:path|trimmed)\.(?:strip_prefix|starts_with)\(\s*"(/[^"]+)"\s*\)')
    match_method_re = re.compile(r'\(\s*&?\s*Method::(?:GET|POST|PUT|PATCH|DELETE|HEAD)\s*,\s*"(/[^"]+)"\s*\)')
    qa_tuple_re = re.compile(r'\(\s*&?\s*Method::(?:GET|POST|PUT|PATCH|DELETE)\s*,\s*\[([^\]]+)\]\s*\)')

    for p in walk_ext(base, "rs"):
        rel = p.relative_to(base).as_posix()
        if not is_http_dispatch_file(rel):
            continue
        prod = strip_rust_cfg_test(p.read_text(encoding="utf-8", errors="replace"))
        if rel == "routes_wave0.rs":
            for var, val in var_eq_re.findall(prod):
                if var == "path" and val.startswith("/api/") and len(val) > 5 and all(c in WAVE0_CH for c in val[5:]):
                    found.add(val.rstrip("/"))
            continue
        if rel == "skills_sync.rs" and 'strip_prefix("/skills/sync")' in prod:
            for sub in match_method_re.findall(prod):
                if len(sub) > 1 and all(c in API_CH for c in sub[1:]):
                    found.add(f"/api/skills/sync{sub.rstrip('/')}")
            continue
        if rel == "qa_browser/routes.rs" and 'strip_prefix("/api/qa/")' in prod:
            for inner in qa_tuple_re.findall(prod):
                segs = re.findall(r'"([A-Za-z0-9_-]+)"', inner)
                if segs and all(all(c in SEG_CH for c in s) for s in segs):
                    found.add("/api/qa/" + "/".join(segs))
            continue
        if rel.startswith(("routes_batch1/", "routes_batch2/", "routes_batch3/", "features/read_api/", "features/af_cli/")):
            for _, sub in var_eq_re.findall(prod):
                if len(sub) > 1 and all(c in API_CH for c in sub[1:]):
                    r = normalize_api_subpath(sub)
                    if r:
                        found.add(r)
            for sub in var_call_re.findall(prod):
                if len(sub) > 1 and all(c in API_CH for c in sub[1:]):
                    r = normalize_api_subpath(sub)
                    if r:
                        found.add(r)
        if rel == "routes_batch3/bots_platform.rs":
            for sub in match_method_re.findall(prod):
                if not sub.startswith("/api/") and len(sub) > 1 and all(c in API_CH for c in sub[1:]):
                    found.add(f"/api/bots{sub.rstrip('/')}")
            if 'sub == "/rooms"' in prod:
                found.add("/api/rooms")
                found.add("/api/bots/rooms")
    return found


def parse_cited_tokens(path: Path) -> list:
    tokens = []
    for line_no, line in enumerate(path.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
        for m in re.finditer(r'`([^`\r\n]+)`', line):
            inside = m.group(1)
            if ":" in inside:
                kind, val = inside.split(":", 1)
                if kind in ALL_KINDS and val and not any(ch.isspace() for ch in val):
                    tokens.append((kind, val, line_no))
    return tokens


def emit(violations: list, rule_id: str, path: str, line: int, suffix: str, msg: str):
    violations.append(
        {
            "ruleId": rule_id,
            "path": path,
            "line": max(1, line),
            "fingerprint": f"{path}:{max(1, line)}:{suffix}",
            "message": msg,
        }
    )


def check_feature_map_file(root: Path, rel_path: str, live_sets: dict, rule_id: str, violations: list):
    fm_path = root / rel_path
    if not fm_path.is_file():
        emit(violations, rule_id, rel_path, 1, "missing_map", f"missing feature map file '{rel_path}'")
        return
    cited = parse_cited_tokens(fm_path)
    counts = {k: 0 for k in ALL_KINDS}
    seen_missing = set()
    for kind, val, line_no in cited:
        counts[kind] += 1
        if val not in live_sets[kind] and (kind, val) not in seen_missing:
            seen_missing.add((kind, val))
            emit(
                violations,
                rule_id,
                rel_path,
                line_no,
                f"missing:{kind}:{val}",
                f"cited selector {kind}:{val} not found in repository sources",
            )
    for k in REQUIRED_NON_EMPTY_KINDS:
        if counts[k] == 0:
            emit(
                violations,
                rule_id,
                rel_path,
                1,
                f"empty:{k}",
                f"feature map '{rel_path}' must cite at least one '{k}:' token",
            )


def main():
    target = Path(sys.argv[1] if len(sys.argv) > 1 else ".").resolve()
    rule_id = os.environ.get("AF_ARCH_RULE_ID") or "control-desk-sync"
    violations = []

    lock_rel = "skills/skills.lock.json"
    lock_path = target / lock_rel
    if not lock_path.is_file():
        emit(violations, rule_id, lock_rel, 1, "missing_lock", "skills/skills.lock.json is missing")
        print(json.dumps({"schemaVersion": "af-arch-check/1", "violations": violations}))
        return

    try:
        lock = json.loads(lock_path.read_text(encoding="utf-8"))
    except Exception as exc:
        emit(violations, rule_id, lock_rel, 1, "invalid_lock", f"invalid JSON in skills.lock.json: {exc}")
        print(json.dumps({"schemaVersion": "af-arch-check/1", "violations": violations}))
        return

    entry = next((s for s in lock.get("skills", []) if s.get("id") == "control-desk"), None)
    if entry is None:
        emit(violations, rule_id, lock_rel, 1, "missing_control_desk", "control-desk entry missing in skills.lock.json")
        print(json.dumps({"schemaVersion": "af-arch-check/1", "violations": violations}))
        return

    active_releases = []
    for rel in entry.get("releases", []):
        ver = rel.get("version", "")
        if rel.get("purged"):
            continue
        src_rel = rel.get("source", {}).get("path", "")
        src_dir = target / src_rel
        if not src_rel or not src_dir.is_dir():
            emit(
                violations,
                rule_id,
                src_rel or lock_rel,
                1,
                f"missing_release_dir:{ver}",
                f"control-desk@{ver} source directory '{src_rel}' missing",
            )
            continue

        tree_entries = []
        for fentry in rel.get("files", []):
            fpath_rel = fentry.get("relPath", "")
            expected_sha = fentry.get("sha256", "")
            expected_bytes = fentry.get("bytes", -1)
            full_file = src_dir / fpath_rel
            rel_from_root = f"{src_rel}/{fpath_rel}"
            if full_file.is_symlink() or not full_file.is_file():
                emit(
                    violations,
                    rule_id,
                    rel_from_root,
                    1,
                    f"missing_file:{ver}:{fpath_rel}",
                    f"locked file '{rel_from_root}' missing or symlink",
                )
                continue
            raw_bytes = full_file.read_bytes()
            actual_sha = sha256_hex(raw_bytes)
            actual_bytes = len(raw_bytes)
            tree_entries.append((fpath_rel, actual_bytes, actual_sha))
            if actual_bytes != expected_bytes or actual_sha != expected_sha:
                emit(
                    violations,
                    rule_id,
                    rel_from_root,
                    1,
                    f"digest_mismatch:{ver}:{fpath_rel}",
                    f"file_digest_mismatch for control-desk@{ver} '{rel_from_root}' (680ca6c0e regression)",
                )
            if fpath_rel == "SKILL.md":
                text = raw_bytes.decode("utf-8", errors="replace")
                if text.startswith("---\n") and "\n---\n" in text[4:]:
                    body_md = text[4:].split("\n---\n", 1)[1].strip().encode("utf-8")
                    body_spec = rel.get("body", {})
                    if (
                        len(body_md) != body_spec.get("bytes")
                        or sha256_hex(body_md) != body_spec.get("sha256")
                    ):
                        emit(
                            violations,
                            rule_id,
                            rel_from_root,
                            1,
                            f"body_digest_mismatch:{ver}",
                            f"SKILL.md body digest mismatch for control-desk@{ver}",
                        )

        tree_spec = rel.get("tree", {})
        if tree_entries and compute_desk_tree_v1(tree_entries) != tree_spec.get("sha256"):
            emit(
                violations,
                rule_id,
                lock_rel,
                1,
                f"tree_digest_mismatch:{ver}",
                f"desk-tree-v1 digest mismatch for control-desk@{ver}",
            )

        if not rel.get("revoked", False):
            active_releases.append((parse_semver(ver), ver, src_rel))

    if not active_releases:
        emit(violations, rule_id, lock_rel, 1, "no_active_release", "no active non-revoked control-desk release")
        print(json.dumps({"schemaVersion": "af-arch-check/1", "violations": violations}))
        return

    active_releases.sort(key=lambda x: x[0])
    _, latest_ver, latest_src_rel = active_releases[-1]

    pub_rel = "server-rs/crates/af-skills-mcp/publish.config.json"
    pub_path = target / pub_rel
    if pub_path.is_file():
        try:
            pub = json.loads(pub_path.read_text(encoding="utf-8"))
            releases_list = pub.get("releases", [])
            expected_pin = f"control-desk@{latest_ver}"
            cd_pins = [r for r in releases_list if isinstance(r, str) and r.startswith("control-desk@")]
            if expected_pin not in cd_pins:
                emit(
                    violations,
                    rule_id,
                    pub_rel,
                    1,
                    f"publish_mismatch:{latest_ver}",
                    f"publish.config.json must include '{expected_pin}' (found {cd_pins})",
                )
        except Exception as exc:
            emit(violations, rule_id, pub_rel, 1, "invalid_publish_config", f"invalid publish.config.json: {exc}")

    live_sets = {
        "testid": collect_web_testids(target),
        "gpui-id": collect_gpui_ids(target),
        "ios-id": collect_ios_ids(target),
        "android-tag": collect_android_tags(target),
        "api": collect_api_routes(target),
    }

    check_feature_map_file(target, "docs/qa/desk-feature-map.md", live_sets, rule_id, violations)
    check_feature_map_file(
        target,
        f"{latest_src_rel}/references/desk-feature-map.md",
        live_sets,
        rule_id,
        violations,
    )

    print(json.dumps({"schemaVersion": "af-arch-check/1", "violations": violations}))


if __name__ == "__main__":
    main()
PYEOF
