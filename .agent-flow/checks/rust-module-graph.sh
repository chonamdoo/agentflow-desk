#!/bin/sh
set -eu
export LC_ALL=C
if [ -n "${AF_ARCH_LINT_BIN:-}" ] && [ -x "$AF_ARCH_LINT_BIN" ]; then
  exec "$AF_ARCH_LINT_BIN" rust-module-graph "$@"
fi
exec python3 -I - "$@" <<'PYEOF'
import bisect
import json
import os
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Set, Tuple

CRATE_ROOT_PARENTS = (
    "server-rs/crates",
    "experiments/desk-gpui/crates",
    "crates",
)

WS_CRATE_PREFIXES = ("af_", "desk_")
CARGO_PKG_NAME_RE = re.compile(r'^\s*name\s*=\s*"([^"]+)"')
CARGO_DEP_LINE_RE = re.compile(r'^\s*([A-Za-z0-9_-]+)\s*=')
SECTION_RE = re.compile(r'^\s*\[([^\]]+)\]\s*$')
LEX_INTEREST_RE = re.compile(
    r"//|/\*|(?:(?<![A-Za-z0-9_])[bc])?r#*(?=\")|(?:(?<![A-Za-z0-9_])[bc])?\"|'"
)
USE_STMT_RE = re.compile(
    r'(?<![A-Za-z0-9_#.])(?<!::)(?:pub(?:\s*\([^)]*\))?\s+)?\buse\s+([^;]+);',
    re.DOTALL,
)
MOD_DECL_RE = re.compile(
    r'(?<![A-Za-z0-9_#.])(?<!::)(?:pub(?:\s*\([^)]*\))?\s+)?\bmod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;',
)
INLINE_MOD_START_RE = re.compile(
    r'(?<![A-Za-z0-9_#.])(?<!::)(?:pub(?:\s*\([^)]*\))?\s+)?\bmod\s+([A-Za-z_][A-Za-z0-9_]*)\s*\{'
)
INLINE_PATH_RE = re.compile(
    r'(?<![A-Za-z0-9_:])(::)?(crate|super|self|[a-z][a-z0-9_]*)(?:::[A-Za-z_][A-Za-z0-9_]*)+'
)
CFG_TEST_MOD_RE = re.compile(r"mod\s+[A-Za-z_][A-Za-z0-9_]*\s*")
CFG_TEST_USE_RE = re.compile(r"use\b")
CFG_TEST_FN_RE = re.compile(r"(?:async\s+|const\s+|unsafe\s+)*fn\b")
WS_RE = re.compile(r"\s+")
AS_KW_RE = re.compile(r"\bas\b")
IDENT_RE = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")


def is_ident_char(ch: str) -> bool:
    return ch.isalnum() or ch == "_"


def blank_preserving_newlines(segment: str) -> str:
    if "\n" not in segment:
        return " " * len(segment)
    return "\n".join(" " * len(part) for part in segment.split("\n"))


def try_char_lit_end(src: str, pos: int, n: int) -> Optional[int]:
    if pos > 0 and is_ident_char(src[pos - 1]):
        if not (src[pos - 1] == "b" and (pos == 1 or not is_ident_char(src[pos - 2]))):
            return None
    if pos + 2 >= n:
        return None
    c1 = src[pos + 1]
    if c1 == "\\":
        j = pos + 2
        if j >= n:
            return None
        esc = src[j]
        if esc == "u" and j + 1 < n and src[j + 1] == "{":
            j += 2
            while j < n and src[j] != "}" and src[j] != "\n":
                j += 1
            if j + 1 < n and src[j] == "}" and src[j + 1] == "'":
                return j + 2
            return None
        if esc == "x":
            if j + 3 < n and src[j + 3] == "'":
                return j + 4
            return None
        if j + 1 < n and src[j + 1] == "'":
            return j + 2
        return None
    if c1 != "'" and c1 != "\n" and src[pos + 2] == "'":
        return pos + 3
    return None


def lex_strip_rust(src: str) -> str:
    n = len(src)
    out: List[str] = []
    i = 0
    while i < n:
        m = LEX_INTEREST_RE.search(src, i)
        if m is None:
            out.append(src[i:])
            break
        start = m.start()
        if start > i:
            out.append(src[i:start])
        tok = m.group(0)
        if tok == "//":
            nl = src.find("\n", start + 2)
            if nl == -1:
                out.append(" " * (n - start))
                i = n
            else:
                out.append(" " * (nl - start))
                i = nl
        elif tok == "/*":
            depth = 1
            j = start + 2
            while j < n and depth > 0:
                c = src[j]
                nc = src[j + 1] if j + 1 < n else ""
                if c == "/" and nc == "*":
                    depth += 1
                    j += 2
                elif c == "*" and nc == "/":
                    depth -= 1
                    j += 2
                else:
                    j += 1
            out.append(blank_preserving_newlines(src[start:j]))
            i = j
        elif tok == "'":
            end_pos = try_char_lit_end(src, start, n)
            if end_pos is not None:
                out.append(" " * (end_pos - start))
                i = end_pos
            else:
                out.append("'")
                i = start + 1
        elif tok.endswith('"'):
            j = m.end()
            while j < n:
                c = src[j]
                if c == "\\" and j + 1 < n:
                    j += 2
                    continue
                if c == '"':
                    j += 1
                    break
                j += 1
            out.append(blank_preserving_newlines(src[start:j]))
            i = j
        else:
            hashes = tok.count("#")
            quote_pos = m.end()
            closing = '"' + ("#" * hashes)
            end_idx = src.find(closing, quote_pos + 1)
            if end_idx == -1:
                end_pos = n
            else:
                end_pos = end_idx + len(closing)
            out.append(blank_preserving_newlines(src[start:end_pos]))
            i = end_pos
    return "".join(out)


def find_attr_end(clean: str, hash_pos: int) -> Optional[int]:
    n = len(clean)
    j = hash_pos + 1
    while j < n and clean[j].isspace():
        j += 1
    if j < n and clean[j] == "!":
        return None
    if j >= n or clean[j] != "[":
        return None
    depth = 1
    j += 1
    while j < n and depth > 0:
        if clean[j] == "[":
            depth += 1
        elif clean[j] == "]":
            depth -= 1
        j += 1
    if depth == 0:
        return j
    return None


def split_top_level_paren_commas(text: str) -> List[str]:
    parts: List[str] = []
    depth = 0
    start = 0
    for idx, ch in enumerate(text):
        if ch == "(":
            depth += 1
        elif ch == ")":
            if depth == 0:
                return []
            depth -= 1
        elif ch == "," and depth == 0:
            parts.append(text[start:idx])
            start = idx + 1
    if depth != 0:
        return []
    parts.append(text[start:])
    return parts


def is_cfg_test_attr(attr_text: str) -> bool:
    compact = WS_RE.sub("", attr_text)
    if compact == "#[cfg(test)]":
        return True
    if compact.startswith("#[cfg(all(") and compact.endswith("))]"):
        inner = compact[len("#[cfg(all("):-3]
        parts = [p.strip() for p in split_top_level_paren_commas(inner)]
        return "test" in parts
    return False


def mask_span(chars: List[str], start: int, end: int) -> None:
    for idx in range(start, end):
        if chars[idx] != "\n":
            chars[idx] = " "


def skip_ws_and_attrs(clean: str, pos: int) -> int:
    n = len(clean)
    while pos < n:
        while pos < n and clean[pos].isspace():
            pos += 1
        if pos < n and clean[pos] == "#":
            attr_end = find_attr_end(clean, pos)
            if attr_end is not None:
                pos = attr_end
                continue
        break
    return pos


def skip_visibility(clean: str, pos: int) -> int:
    n = len(clean)
    if clean.startswith("pub", pos) and (pos + 3 >= n or not is_ident_char(clean[pos + 3])):
        j = pos + 3
        while j < n and clean[j].isspace():
            j += 1
        if j < n and clean[j] == "(":
            depth = 1
            j += 1
            while j < n and depth > 0:
                if clean[j] == "(":
                    depth += 1
                elif clean[j] == ")":
                    depth -= 1
                j += 1
            while j < n and clean[j].isspace():
                j += 1
        return j
    return pos


def find_matching_brace(clean: str, open_pos: int) -> int:
    n = len(clean)
    depth = 1
    k = open_pos + 1
    while k < n and depth > 0:
        ch = clean[k]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
        k += 1
    return k


def strip_cfg_test_items(clean: str) -> str:
    if "cfg" not in clean or "test" not in clean:
        return clean
    n = len(clean)
    chars: Optional[List[str]] = None
    i = 0
    while True:
        h = clean.find("#", i)
        if h == -1:
            break
        attr_end = find_attr_end(clean, h)
        if attr_end is None:
            i = h + 1
            continue
        if is_cfg_test_attr(clean[h:attr_end]):
            pos = skip_ws_and_attrs(clean, attr_end)
            pos = skip_visibility(clean, pos)
            matched_mod = CFG_TEST_MOD_RE.match(clean, pos)
            if matched_mod is not None:
                after = matched_mod.end()
                if after < n and clean[after] == ";":
                    if chars is None:
                        chars = list(clean)
                    mask_span(chars, h, after + 1)
                    i = after + 1
                    continue
                if after < n and clean[after] == "{":
                    end_pos = find_matching_brace(clean, after)
                    if chars is None:
                        chars = list(clean)
                    mask_span(chars, h, end_pos)
                    i = end_pos
                    continue
            elif CFG_TEST_USE_RE.match(clean, pos) is not None:
                semi = clean.find(";", pos)
                if semi != -1:
                    if chars is None:
                        chars = list(clean)
                    mask_span(chars, h, semi + 1)
                    i = semi + 1
                    continue
            elif CFG_TEST_FN_RE.match(clean, pos) is not None:
                brace = clean.find("{", pos)
                semi = clean.find(";", pos)
                if brace != -1 and (semi == -1 or brace < semi):
                    end_pos = find_matching_brace(clean, brace)
                    if chars is None:
                        chars = list(clean)
                    mask_span(chars, h, end_pos)
                    i = end_pos
                    continue
        i = attr_end
    return clean if chars is None else "".join(chars)


def find_inline_mod_spans(prod: str) -> List[Tuple[int, int, str]]:
    spans: List[Tuple[int, int, str]] = []
    for m in INLINE_MOD_START_RE.finditer(prod):
        brace_pos = m.end() - 1
        end_pos = find_matching_brace(prod, brace_pos)
        spans.append((brace_pos, end_pos, m.group(1)))
    spans.sort(key=lambda item: (item[0], -item[1]))
    return spans


def effective_module_at(
    base_mod: List[str],
    inline_spans: List[Tuple[int, int, str]],
    offset: int,
) -> List[str]:
    if not inline_spans:
        return base_mod
    extra = [name for (start, end, name) in inline_spans if start < offset < end]
    if not extra:
        return base_mod
    return base_mod + extra


def split_top_level_commas(text: str) -> List[str]:
    parts: List[str] = []
    depth = 0
    start = 0
    for idx, ch in enumerate(text):
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth = max(0, depth - 1)
        elif ch == "," and depth == 0:
            parts.append(text[start:idx])
            start = idx + 1
    parts.append(text[start:])
    return parts


def expand_use_tree(
    tree: str,
    prefix: List[str],
    is_abs: bool = False,
) -> List[Tuple[List[str], bool, Optional[str]]]:
    s = tree.strip()
    if not s:
        return []
    if not prefix and s.startswith("::"):
        is_abs = True
        s = s[2:].strip()
    brace_idx = s.find("{")
    if brace_idx != -1 and s.endswith("}"):
        head = s[:brace_idx].strip()
        if head.endswith("::"):
            head = head[:-2].strip()
        head_segs = [seg.strip() for seg in head.split("::") if seg.strip()] if head else []
        inner = s[brace_idx + 1:-1]
        out: List[Tuple[List[str], bool, Optional[str]]] = []
        for item in split_top_level_commas(inner):
            out.extend(expand_use_tree(item, prefix + head_segs, is_abs))
        return out
    alias: Optional[str] = None
    as_idx = AS_KW_RE.search(s)
    if as_idx is not None:
        raw_alias = s[as_idx.end():].strip()
        if IDENT_RE.match(raw_alias) and raw_alias != "_":
            alias = raw_alias
        s = s[:as_idx.start()].strip()
    segs = [seg.strip() for seg in s.split("::") if seg.strip()]
    if not segs:
        return []
    if segs == ["self"]:
        if not prefix:
            return []
        bound = alias if alias is not None else prefix[-1]
        return [(list(prefix), is_abs, bound if IDENT_RE.match(bound) else None)]
    is_glob = segs[-1] == "*"
    if is_glob:
        segs = segs[:-1]
    full = prefix + segs
    if not full:
        return []
    if is_glob:
        bound_name = None
    elif alias is not None:
        bound_name = alias
    else:
        cand = full[-1]
        bound_name = cand if IDENT_RE.match(cand) else None
    return [(full, is_abs, bound_name)]


def build_line_starts(text: str) -> List[int]:
    starts = [0]
    pos = text.find("\n")
    while pos != -1:
        starts.append(pos + 1)
        pos = text.find("\n", pos + 1)
    return starts


def line_number_at(line_starts: List[int], offset: int) -> int:
    return bisect.bisect_right(line_starts, offset)


def normalize_crate_ident(name: str) -> str:
    return name.strip().replace("-", "_")


def read_cargo_crate_ident(crate_dir: Path) -> str:
    cargo_toml = crate_dir / "Cargo.toml"
    if cargo_toml.is_file():
        in_package = False
        try:
            for raw_line in cargo_toml.read_text(encoding="utf-8", errors="replace").splitlines():
                sec = SECTION_RE.match(raw_line)
                if sec is not None:
                    in_package = sec.group(1).strip() == "package"
                    continue
                if in_package:
                    m = CARGO_PKG_NAME_RE.match(raw_line)
                    if m is not None:
                        return normalize_crate_ident(m.group(1))
        except OSError:
            pass
    return normalize_crate_ident(crate_dir.name)


def discover_crates(target_dir: Path, extra_roots: List[str]) -> Dict[str, Path]:
    crates: Dict[str, Path] = {}
    search_parents: List[Path] = []
    if extra_roots:
        for rel in extra_roots:
            cand = target_dir / rel
            if (cand / "src").is_dir():
                ident = read_cargo_crate_ident(cand)
                crates[ident] = cand
            elif cand.is_dir():
                search_parents.append(cand)
    else:
        for rel in CRATE_ROOT_PARENTS:
            cand = target_dir / rel
            if cand.is_dir():
                search_parents.append(cand)
        if not search_parents and (target_dir / "src").is_dir():
            ident = read_cargo_crate_ident(target_dir)
            crates[ident] = target_dir

    for parent in search_parents:
        try:
            entries = sorted(parent.iterdir(), key=lambda p: p.name)
        except OSError:
            continue
        for entry in entries:
            if entry.is_symlink() or not entry.is_dir():
                continue
            if (entry / "src").is_dir():
                ident = read_cargo_crate_ident(entry)
                crates[ident] = entry
    return crates


def module_segments_for_file(crate_ident: str, src_dir: Path, rs_file: Path) -> List[str]:
    rel = rs_file.relative_to(src_dir)
    parts = list(rel.parts)
    if parts in (["lib.rs"], ["main.rs"]):
        return [crate_ident]
    if len(parts) >= 2 and parts[0] == "bin":
        stem = normalize_crate_ident(Path(parts[-1]).stem)
        return [crate_ident, "bin", stem]
    if parts[-1] == "mod.rs":
        return [crate_ident] + parts[:-1]
    stem = Path(parts[-1]).stem
    return [crate_ident] + parts[:-1] + [stem]


def lookup_alias(
    head: str,
    eff_mod: List[str],
    local_aliases: Dict[Tuple[str, ...], Dict[str, List[str]]],
) -> Optional[List[str]]:
    scope_aliases = local_aliases.get(tuple(eff_mod))
    if scope_aliases is not None and head in scope_aliases:
        return scope_aliases[head]
    return None


def resolve_path_segments(
    segs: List[str],
    is_abs: bool,
    cur_mod: List[str],
    crate_ident: str,
    known_crates: Set[str],
    known_modules: Set[str],
    declared_mods: Dict[Tuple[str, ...], Set[str]],
    local_aliases: Dict[Tuple[str, ...], Dict[str, List[str]]],
) -> Optional[List[str]]:
    if not segs:
        return None
    head = segs[0]
    if head == "crate":
        return [crate_ident] + segs[1:]
    if head == "self":
        return list(cur_mod) + segs[1:]
    if head == "super":
        base = list(cur_mod)
        idx = 0
        while idx < len(segs) and segs[idx] == "super":
            if len(base) > 1:
                base.pop()
            idx += 1
        return base + segs[idx:]

    if not is_abs:
        scope_key = tuple(cur_mod)
        local_children = declared_mods.get(scope_key)
        if (local_children is not None and head in local_children) or (
            "::".join(cur_mod + [head]) in known_modules
        ):
            return list(cur_mod) + segs
        aliased = lookup_alias(head, cur_mod, local_aliases)
        if aliased is not None:
            return list(aliased) + segs[1:]

    if head in known_crates or head.startswith(WS_CRATE_PREFIXES):
        return list(segs)
    return None


def resolve_target_node(
    segs: List[str],
    is_abs: bool,
    cur_mod: List[str],
    crate_ident: str,
    known_crates: Set[str],
    known_modules: Set[str],
    declared_mods: Dict[Tuple[str, ...], Set[str]],
    local_aliases: Dict[Tuple[str, ...], Dict[str, List[str]]],
) -> Tuple[Optional[str], Optional[List[str]]]:
    resolved = resolve_path_segments(
        segs,
        is_abs,
        cur_mod,
        crate_ident,
        known_crates,
        known_modules,
        declared_mods,
        local_aliases,
    )
    if not resolved:
        return (None, None)

    for end in range(len(resolved), 0, -1):
        cand = "::".join(resolved[:end])
        if cand in known_modules:
            return (cand, resolved)

    if resolved[0] in known_crates or resolved[0].startswith(WS_CRATE_PREFIXES):
        return (resolved[0], resolved)
    return (None, resolved)


def parse_cargo_dependencies(
    crate_ident: str,
    crate_dir: Path,
    target_dir: Path,
    known_crates: Set[str],
    edges: Set[Tuple[str, str, str, int]],
    nodes: Set[str],
) -> None:
    cargo_toml = crate_dir / "Cargo.toml"
    if not cargo_toml.is_file():
        return
    try:
        lines = cargo_toml.read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return
    rel_file = cargo_toml.relative_to(target_dir).as_posix()
    in_deps = False
    for idx, raw_line in enumerate(lines, start=1):
        sec = SECTION_RE.match(raw_line)
        if sec is not None:
            sec_name = sec.group(1).strip()
            in_deps = sec_name == "dependencies" or sec_name.endswith(".dependencies")
            table_dep: Optional[str] = None
            if sec_name.startswith("dependencies."):
                table_dep = sec_name[len("dependencies."):].split(".", 1)[0].strip()
            elif ".dependencies." in sec_name:
                table_dep = sec_name.split(".dependencies.", 1)[1].split(".", 1)[0].strip()
            if table_dep:
                dep_ident = normalize_crate_ident(table_dep.strip('"').strip("'"))
                if dep_ident != crate_ident and (
                    dep_ident in known_crates or dep_ident.startswith(WS_CRATE_PREFIXES)
                ):
                    nodes.add(dep_ident)
                    edges.add((crate_ident, dep_ident, rel_file, idx))
            continue
        if not in_deps:
            continue
        m = CARGO_DEP_LINE_RE.match(raw_line)
        if m is None:
            continue
        dep_ident = normalize_crate_ident(m.group(1))
        if dep_ident == crate_ident:
            continue
        if dep_ident in known_crates or dep_ident.startswith(WS_CRATE_PREFIXES):
            nodes.add(dep_ident)
            edges.add((crate_ident, dep_ident, rel_file, idx))


def build_graph(target_dir: Path, extra_roots: List[str]) -> Dict[str, object]:
    crates = discover_crates(target_dir, extra_roots)
    known_crates: Set[str] = set(crates.keys())
    nodes: Set[str] = set()
    if "af_policy" in crates:
        known_crates.update(("tokio", "rusqlite", "std"))
        nodes.update(("std::env", "std::fs", "std::io", "std::net", "std::process", "std::thread", "std::time"))
    file_records: List[Tuple[str, List[str], Path]] = []

    for crate_ident in sorted(crates.keys()):
        crate_dir = crates[crate_ident]
        src_dir = crate_dir / "src"
        nodes.add(crate_ident)
        rs_files: List[Path] = []
        for dirpath, dirnames, filenames in os.walk(src_dir):
            dirnames[:] = sorted(d for d in dirnames if not d.startswith("."))
            for fname in sorted(filenames):
                if fname.endswith(".rs"):
                    fpath = Path(dirpath) / fname
                    if not fpath.is_symlink():
                        rs_files.append(fpath)
        for rs_file in sorted(rs_files):
            mod_segs = module_segments_for_file(crate_ident, src_dir, rs_file)
            mod_node = "::".join(mod_segs)
            nodes.add(mod_node)
            for end in range(1, len(mod_segs)):
                nodes.add("::".join(mod_segs[:end]))
            file_records.append((crate_ident, mod_segs, rs_file))

    edges: Set[Tuple[str, str, str, int]] = set()

    for crate_ident in sorted(crates.keys()):
        parse_cargo_dependencies(
            crate_ident,
            crates[crate_ident],
            target_dir,
            known_crates,
            edges,
            nodes,
        )

    for crate_ident, mod_segs, rs_file in file_records:
        from_node = "::".join(mod_segs)
        rel_file = rs_file.relative_to(target_dir).as_posix()
        try:
            raw = rs_file.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        stripped = lex_strip_rust(raw)
        prod = strip_cfg_test_items(stripped)
        line_starts = build_line_starts(prod)
        inline_spans = find_inline_mod_spans(prod)

        declared_mods: Dict[Tuple[str, ...], Set[str]] = {}
        for mod_match in MOD_DECL_RE.finditer(prod):
            child_name = mod_match.group(1)
            eff = effective_module_at(mod_segs, inline_spans, mod_match.start())
            declared_mods.setdefault(tuple(eff), set()).add(child_name)
            nodes.add("::".join(eff + [child_name]))
        for start_pos, _, mod_name in inline_spans:
            parent_eff = effective_module_at(mod_segs, inline_spans, start_pos)
            declared_mods.setdefault(tuple(parent_eff), set()).add(mod_name)
            nodes.add("::".join(parent_eff + [mod_name]))

        local_aliases: Dict[Tuple[str, ...], Dict[str, List[str]]] = {}
        masked_chars = list(prod)
        for use_match in USE_STMT_RE.finditer(prod):
            stmt_line = line_number_at(line_starts, use_match.start())
            eff = effective_module_at(mod_segs, inline_spans, use_match.start())
            tree_text = use_match.group(1)
            for expanded, is_abs, bound_name in expand_use_tree(tree_text, []):
                target, resolved = resolve_target_node(
                    expanded,
                    is_abs,
                    eff,
                    crate_ident,
                    known_crates,
                    nodes,
                    declared_mods,
                    local_aliases,
                )
                if bound_name is not None and resolved is not None:
                    local_aliases.setdefault(tuple(eff), {})[bound_name] = resolved
                if target is not None and target != from_node:
                    nodes.add(target)
                    edges.add((from_node, target, rel_file, stmt_line))
            mask_span(masked_chars, use_match.start(), use_match.end())

        non_use = "".join(masked_chars)
        for path_match in INLINE_PATH_RE.finditer(non_use):
            raw_path = path_match.group(0)
            is_abs = raw_path.startswith("::")
            segs = [seg for seg in raw_path.lstrip(":").split("::") if seg]
            eff = effective_module_at(mod_segs, inline_spans, path_match.start())
            target, _ = resolve_target_node(
                segs,
                is_abs,
                eff,
                crate_ident,
                known_crates,
                nodes,
                declared_mods,
                local_aliases,
            )
            if target is not None and target != from_node:
                nodes.add(target)
                stmt_line = line_number_at(line_starts, path_match.start())
                edges.add((from_node, target, rel_file, stmt_line))

    sorted_edges = [
        {"from": frm, "to": to, "file": fpath, "line": line_no}
        for (frm, to, fpath, line_no) in sorted(edges)
    ]
    return {
        "schemaVersion": "af-arch-graph/1",
        "nodes": sorted(nodes),
        "edges": sorted_edges,
    }


def main() -> int:
    argv = sys.argv[1:]
    if argv:
        target_dir = Path(argv[-1]).resolve()
        extra_roots = argv[:-1]
    else:
        target_dir = Path(os.environ.get("AF_ARCH_TARGET_DIR", ".")).resolve()
        extra_roots = []
    payload = build_graph(target_dir, extra_roots)
    sys.stdout.write(json.dumps(payload, sort_keys=True, separators=(",", ":")) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
PYEOF
