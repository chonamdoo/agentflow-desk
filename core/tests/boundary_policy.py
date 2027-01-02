"""Structural boundary policies (B1-B3 of the no-comments review, DEPS.md).

B1: the ``af-*`` crate graph equals a fixed table, so a new internal edge is a
reviewed change to this file rather than one line in a ``Cargo.toml``.

B2/B3: a handful of source files promise "no IO" (``af-review`` ``prompt.rs``
and ``parse.rs``; ``af-boundary`` ``comment.rs``, which also promises it reads
no binding or ledger). :func:`source_violations` is a TOKEN guard: it lexes
out comments and string/char literals, drops the trailing ``#[cfg(test)]``
module, and looks for IO paths and aliasing forms in what is left. It exists
to catch an accidental ``use std::fs`` and the obvious ways around the plain
grep; an author who controls the whole file and wants to evade a lexical check
still can (a macro defined elsewhere, a re-export through a sibling module).

What it covers, exactly: paths through ``std::{fs,io,process,env,net,os}`` (``use``,
``use std::{..}`` groups, inline, leading ``::``, aliases, ``extern crate std``; ``std::os`` is
forbidden as a whole, so ``std::os::unix::fs::symlink``, ``std::os::fd`` and ``std::os::unix::net`` are
caught, and so would a pure ``std::os::raw`` be: a no-IO file has no use for it), the
``include*!``/``env!``/``option_env!`` macros, ``#[path]``, ``rustix``/``libc``, the stdout/stderr macros
(``print!``, ``println!``, ``eprint!``, ``eprintln!``, ``dbg!``) and the std ``Path`` IO methods BY NAME
(``.exists()``, ``.try_exists()``, ``.metadata()``, ``.symlink_metadata()``, ``.read_dir()``,
``.canonicalize()``, ``.read_link()``, ``.is_file()``, ``.is_dir()``, ``.is_symlink()``) in three call forms:
the method form ``p.exists()``; the path form ``Path::exists(p)`` / ``PathBuf::..``; the path form through an
alias of a std path type that the file itself binds with ``use .. Path as P`` (also inside a ``use`` group, and an
alias of an alias) or ``type P = Path;`` (the right-hand side is exactly ``Path``/``PathBuf``, optionally spelled
``std::path::Path`` or ``::std::path::Path``; ``type P = Wrapper<PathBuf>;`` is not a path alias); raw identifiers
(``r#P``, ``std::r#fs``) are read as the plain name; and the UFCS form ``<..>::exists(p)`` (``<std::path::Path>::``,
``<P>::``, ``<Path as ..>::``). The method and UFCS rules are by name, not by type: a user-defined method or
trait item with one of those names trips them (conservative); a field, a local, a free function or a
non-path alias of that name does not.

What it does NOT cover: a path type reached in a way the file does not spell out as ``use .. as`` or ``type ..
=`` (an alias or associated type re-exported from a sibling module, a generic parameter or trait bound that is
only ever instantiated elsewhere), a macro or build script that generates code, and a ``Path``-typed value
whose method has a name outside the list above.
``tests/test_package.py`` proves each form below is caught by a bypass table,
as it does for ``af_core_policy``.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
from pathlib import Path

# --- B1: the internal crate graph ------------------------------------------------------------------------------

#: Normal and build ``af-*`` dependencies of each workspace crate (DEPS.md; the cargo metadata wins on a mismatch).
INTERNAL_DEPENDENCIES: dict[str, frozenset[str]] = {
    "af-boundary": frozenset({"af-core"}),
    "af-cli": frozenset({
        "af-boundary", "af-core", "af-decl", "af-evidence", "af-git", "af-host", "af-install", "af-review",
        "af-sandbox",
    }),
    "af-core": frozenset(),
    "af-decl": frozenset({"af-core"}),
    "af-evidence": frozenset({"af-core"}),
    "af-git": frozenset({"af-sandbox"}),
    "af-host": frozenset({"af-core"}),
    "af-install": frozenset({"af-boundary", "af-core", "af-git"}),
    "af-review": frozenset({"af-core", "af-host"}),
    "af-sandbox": frozenset(),
}

#: Dev-only ``af-*`` dependencies, fixed separately (a test-only edge is not a runtime edge).
INTERNAL_DEV_DEPENDENCIES: dict[str, frozenset[str]] = {
    **{name: frozenset() for name in INTERNAL_DEPENDENCIES},
    "af-git": frozenset({"af-sandbox"}),
}


def workspace_metadata(root: Path) -> dict:
    """``cargo metadata --no-deps`` of the workspace at ``root`` (offline: no registry access is needed)."""
    cargo = shutil.which("cargo")
    if cargo is None:
        raise AssertionError("cargo is not on PATH: the crate-graph guard needs it (it never skips)")
    result = subprocess.run(
        [cargo, "metadata", "--no-deps", "--format-version", "1", "--offline",
         "--manifest-path", str(root / "Cargo.toml")],
        cwd=root, env=dict(os.environ), capture_output=True, text=True, timeout=120, check=False,
    )
    if result.returncode != 0:
        raise AssertionError(f"cargo metadata failed: {result.stderr}")
    return json.loads(result.stdout)


def internal_edges(metadata: dict) -> tuple[dict[str, set[str]], dict[str, set[str]]]:
    """(normal+build, dev) ``af-*`` dependencies of each ``af-*`` package, by real package name.

    A renamed dependency (``alias = { package = "af-x" }``), a ``workspace = true`` one and a target-specific one
    all appear under the package they resolve to.
    """
    runtime: dict[str, set[str]] = {}
    dev: dict[str, set[str]] = {}
    for package in metadata["packages"]:
        if not package["name"].startswith("af-"):
            continue
        runtime[package["name"]] = set()
        dev[package["name"]] = set()
        for dependency in package["dependencies"]:
            if not dependency["name"].startswith("af-"):
                continue
            (dev if dependency.get("kind") == "dev" else runtime)[package["name"]].add(dependency["name"])
    return runtime, dev


def graph_violations(metadata: dict) -> list[str]:
    runtime, dev = internal_edges(metadata)
    found: list[str] = []
    for label, actual, fixed in (
        ("normal/build", runtime, INTERNAL_DEPENDENCIES),
        ("dev", dev, INTERNAL_DEV_DEPENDENCIES),
    ):
        for name in sorted(set(actual) - set(fixed)):
            found.append(f"{name}: a workspace crate that is not in the fixed graph table")
        for name in sorted(set(fixed) - set(actual)):
            found.append(f"{name}: in the fixed graph table but not in the workspace")
        for name in sorted(set(actual) & set(fixed)):
            if actual[name] != fixed[name]:
                found.append(
                    f"{name}: {label} af-* dependencies {sorted(actual[name])} != fixed {sorted(fixed[name])}"
                )
    return found


def copy_workspace(repo: Path, dest: Path) -> Path:
    """The manifests and sources of the workspace (no build output), enough for ``cargo metadata --no-deps``."""
    dest.mkdir(parents=True)
    for name in ("Cargo.toml", "rust-toolchain.toml"):
        shutil.copy2(repo / name, dest / name)
    shutil.copytree(repo / "crates", dest / "crates", ignore=shutil.ignore_patterns("target"))
    return dest


# --- B2/B3: no-IO token guard --------------------------------------------------------------------------------------

IO_MODULES = frozenset({"fs", "io", "process", "env", "net", "os"})

#: ``prefix::{...}`` groups: the first path segment of an element must not be one of these.
IO_GROUPS: dict[str, frozenset[str]] = {"std": IO_MODULES | {"self"}}
COMMENT_GROUPS: dict[str, frozenset[str]] = {
    **IO_GROUPS,
    "af_core": frozenset({"ledger", "self"}),
    "af_boundary": frozenset({"binding", "self"}),
    **{prefix: frozenset({"binding", "self"}) for prefix in ("crate", "super")},
    "self": frozenset({"binding"}),
}

_PATH_IO_METHODS = (
    "exists|try_exists|metadata|symlink_metadata|read_dir|canonicalize|read_link|is_file|is_dir|is_symlink"
)

_IO_PATHS = (
    (re.compile(r"\bstd::(?:fs|io|process|env|net|os)\b"), "a std IO module"),
    (re.compile(r"::std::"), "a leading-:: std path"),
    (re.compile(r"\bstd::\*"), "a glob import of std"),
    (re.compile(r"\buse (?:::)?std(?: as\b|\s*;)"), "std brought in by name or alias"),
    (re.compile(r"\bextern crate std\b"), "extern crate std"),
    (re.compile(r"\binclude(?:_str|_bytes)? ?!(?!=)"), "an include macro (reads a file at build time)"),
    (re.compile(r"\b(?:option_)?env ?!(?!=)"), "an env macro (reads the build environment)"),
    (re.compile(r"#\s*!?\s*\[\s*path\b"), "#[path] pulls code from another file"),
    (re.compile(r"\b(?:rustix|libc)\b"), "a system-call crate"),
    (re.compile(r"\b(?:e?print|e?println|dbg) ?!(?!=)"), "a stdout/stderr macro"),
    (re.compile(r"\. ?(?:" + _PATH_IO_METHODS + r") ?\("), "a path IO method"),
    (re.compile(r"\b(?:Path|PathBuf)::(?:" + _PATH_IO_METHODS + r")\b"), "a path IO method in call form"),
    (re.compile(r"> ?:: ?(?:" + _PATH_IO_METHODS + r")\b"), "a path IO method in `<..>::` (UFCS) call form"),
)
_COMMENT_PATHS = (
    (re.compile(r"\baf_core::ledger\b"), "af_core::ledger"),
    (re.compile(r"\b(?:crate|super|self|af_boundary)::binding\b"), "the binding module by path"),
    (re.compile(r"\bbinding\b"), "the word binding in code"),
    (re.compile(r"\b(?:af_core|af_boundary|crate|super) as\b"), "a crate alias"),
    (re.compile(r"\bextern crate af_(?:core|boundary)\b"), "extern crate of a sibling"),
)

_PATH_TYPES = ("Path", "PathBuf")


def _path_type_aliases(flat: str) -> set[str]:
    """Names that ``use .. Path as X`` / ``type X = [[::]std::path::]Path;`` bind to a std path type (aliases of aliases too).

    A ``type`` alias counts only when its whole right-hand side is the path type (``Wrapper<PathBuf>``, ``&Path``
    and ``Vec<Path>`` are not path types); ``flat`` has its raw identifiers (``r#P``) already normalised.
    """
    names = set(_PATH_TYPES)
    while True:
        group = "|".join(sorted(names))
        found = {m.group(1) for m in re.finditer(r"\b(?:" + group + r") as (\w+)", flat)}
        found |= {
            m.group(1)
            for m in re.finditer(r"\btype (\w+)(?: ?<[^>=;]*>)? ?= ?(?:::)?(?:std::path::)?(?:" + group + r") ?;", flat)
        }
        found.discard("_")
        if found <= names:
            return names - set(_PATH_TYPES)
        names |= found


_RAW_STRING = re.compile(r"b?r(#*)\"")
_TEST_MODULE = re.compile(r"^#\[cfg\(test\)\]\nmod \w+ \{\n", re.M)


def _blank(text: str) -> str:
    return re.sub(r"[^\n]", " ", text)


def lex_code(text: str) -> str | None:
    """``text`` with comments and the insides of string/char literals blanked; None when a literal is unterminated.

    The result has the length of ``text`` and every newline in place, so offsets and lines still match.

    Line and (nested) block comments, ``"..."`` with escapes, raw strings with any number of ``#``, and char
    literals (told apart from lifetimes) are handled, so a ``//`` or quote inside a literal cannot hide code.
    """
    out: list[str] = []
    i, n = 0, len(text)
    while i < n:
        char = text[i]
        if text.startswith("//", i):
            j = text.find("\n", i)
            j = n if j < 0 else j
            out.append(" " * (j - i))
            i = j
        elif text.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                if text.startswith("/*", j):
                    depth, j = depth + 1, j + 2
                elif text.startswith("*/", j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            if depth:
                return None
            out.append(_blank(text[i:j]))
            i = j
        elif (raw := _RAW_STRING.match(text, i)) and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            closing = '"' + raw.group(1)
            end = text.find(closing, raw.end())
            if end < 0:
                return None
            j = end + len(closing)
            out.append('""' + _blank(text[i + 2 : j]))
            i = j
        elif char == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            if j >= n:
                return None
            out.append('""' + _blank(text[i + 1 : j]))
            i = j + 1
        elif char == "'":
            if i + 1 < n and text[i + 1] == "\\":
                j = text.find("'", i + 3)
                if j < 0:
                    return None
                out.append(" " * (j - i + 1))
                i = j + 1
            elif i + 2 < n and text[i + 2] == "'" and text[i + 1] != "'":
                out.append("   ")
                i += 3
            else:
                out.append(char)
                i += 1
        else:
            out.append(char)
            i += 1
    return "".join(out)


def split_test_module(lexed: str) -> tuple[str, list[str]]:
    """(the code to check, problems): everything outside the trailing ``#[cfg(test)] mod x { ... }``.

    ``lexed`` is :func:`lex_code` output, so a brace, an attribute or a module header inside a comment or a
    string/raw-string/char literal is blank. The module ends where its brace depth returns to zero; anything
    after it is a problem and is still checked.
    """
    matches = list(_TEST_MODULE.finditer(lexed))
    if not matches:
        return lexed, []
    start = matches[-1]
    depth, end = 1, start.end()
    while end < len(lexed) and depth:
        depth += {"{": 1, "}": -1}.get(lexed[end], 0)
        end += 1
    if depth:
        return lexed, ["the #[cfg(test)] module has no closing brace"]
    after = lexed[end:]
    problems = ["the #[cfg(test)] module is not the last item"] if after.strip() else []
    return lexed[: start.start()] + "\n" + after, problems


def _group_violations(code: str, groups: dict[str, frozenset[str]]) -> list[str]:
    found: list[str] = []
    for match in re.finditer(r"\b(" + "|".join(groups) + r")::\{", code):
        forbidden = groups[match.group(1)]
        start, depth, i = match.end(), 1, match.end()
        while i < len(code) and depth:
            depth += {"{": 1, "}": -1}.get(code[i], 0)
            i += 1
        found.extend(_group_elements(code[start : i - 1], forbidden, match.group(1)))
    return found


def _group_elements(body: str, forbidden: frozenset[str], prefix: str) -> list[str]:
    elements, depth, current = [], 0, ""
    for char in body + ",":
        if char == "," and depth == 0:
            elements.append(current.strip())
            current = ""
            continue
        depth += {"{": 1, "}": -1}.get(char, 0)
        current += char
    found = []
    for element in elements:
        if element.startswith("{"):
            found.extend(_group_elements(element[1:-1], forbidden, prefix))
        elif (head := re.match(r"\w+", element)) and head.group(0) in forbidden:
            found.append(f"`{prefix}::{{{head.group(0)}...}}` group import")
    return found


def source_violations(text: str, *, comment_rules: bool = False) -> list[str]:
    """Every IO-token problem of one source file (``comment_rules`` adds the binding/ledger tokens of B3)."""
    lexed = lex_code(text)
    if lexed is None:
        return ["an unterminated comment or literal: the file cannot be checked"]
    code, problems = split_test_module(lexed)
    # `std :: fs` is one path, but `use ::std as s` keeps its leading `::`: protect a `::std` that follows a word and a space.
    protected = re.sub(r"(?<=\w)(\s+)::(?=std\b)", "\\1\0", code)
    flat = re.sub(r"\s+", " ", re.sub(r"(?<=\w)\s*::\s*(?=[\w{*])", "::", protected)).replace("\0", "::")
    # `r#P` is the identifier `P` (also `std::r#fs`): compare raw identifiers by their plain name. Strings are already blanked.
    flat = re.sub(r"\br#(?=[A-Za-z_])", "", flat)
    patterns = _IO_PATHS + (_COMMENT_PATHS if comment_rules else ())
    found = [*problems]
    for pattern, why in patterns:
        match = pattern.search(flat)
        if match:
            found.append(f"{why}: {match.group(0)!r}")
    found.extend(_group_violations(flat, COMMENT_GROUPS if comment_rules else IO_GROUPS))
    if aliases := _path_type_aliases(flat):
        call = re.search(r"\b(?:" + "|".join(sorted(aliases)) + r")::(?:" + _PATH_IO_METHODS + r")\b", flat)
        if call:
            found.append(f"a path IO method called through an alias of a std path type: {call.group(0)!r}")
    return found
