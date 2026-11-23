"""G4 shadow measurement and Rust judge-rules parity cross-checker (#149 PR-2)."""

from __future__ import annotations

import argparse
import ast
import json
import math
import re
import sys
import tomllib
from collections import defaultdict
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

import yaml

WILSON_Z_95_ONE_SIDED = 1.645
DEFAULT_MIN_RUNS = 20
HIGH_FP_THRESHOLD = 0.05

TARGET_PATHS = (".agent-flow/profiles/**", ".agent-flow/stacks.local.yaml")
AF_PATHS = (
    ".agent-flow/**",
    ".agent-flow/profiles/**",
    ".agent-flow/stacks.local.yaml",
)
MODE_SYMLINK = 0o120000
MODE_GITLINK = 0o160000
INTERPRETER_WORDS = frozenset({"sh", "bash", "node", "deno", "ruby", "perl", "python", "python3"})
ASCII_CASEFOLD = {
    "\u00DF": "ss",
    "\u017F": "s",
    "\u1E9E": "ss",
    "\u212A": "k",
    "\uFB00": "ff",
    "\uFB01": "fi",
    "\uFB02": "fl",
    "\uFB03": "ffi",
    "\uFB04": "ffl",
    "\uFB05": "st",
    "\uFB06": "st",
}
KIT_FLOOR_PATHS = (
    "**/conftest.py",
    "**/pytest.ini",
    "**/.pytest.ini",
    "**/pytest.toml",
    "**/.pytest.toml",
    "**/tox.ini",
    "**/setup.cfg",
    "**/setup.py",
    "**/.venv/**",
    "**/ruff.toml",
    "**/.ruff.toml",
    "**/mypy.ini",
    "**/.mypy.ini",
    "**/.flake8",
    "**/jest.config.*",
    "**/vitest.config.*",
    "**/vite.config.*",
    "**/vitest.workspace.*",
    "**/.mocharc.*",
    "**/karma.conf.*",
    "**/playwright.config.*",
    "**/babel.config.*",
    "**/.babelrc*",
    "**/.npmrc",
    "**/tsconfig*.json",
    "**/.eslintrc*",
    "**/eslint.config.*",
    "**/.eslintignore",
    "**/.swcrc",
    "**/ava.config.*",
    "**/.nycrc*",
    "**/.c8rc*",
    "**/next.config.*",
    "**/node_modules/**",
    "**/package.json",
    "**/.cargo/config.toml",
    "**/.cargo/config",
    "**/build.rs",
    "**/rust-toolchain",
    "**/rust-toolchain.toml",
    "**/.config/nextest.toml",
    "**/clippy.toml",
    "**/.clippy.toml",
    "**/rustfmt.toml",
    "**/.rustfmt.toml",
    "**/*.gradle",
    "**/*.gradle.kts",
    "**/gradle.properties",
    "**/buildSrc/**",
    "**/gradle/**",
    "**/gradlew",
    "**/gradlew.bat",
    "**/junit-platform.properties",
    "**/META-INF/services/org.junit.*",
    "**/lint.xml",
    "**/lint-baseline.xml",
    "**/detekt.yml",
    "**/.editorconfig",
    "**/dart_test.yaml",
    "**/analysis_options.yaml",
    "**/pubspec_overrides.yaml",
    "**/flutter_test_config.dart",
    "**/Package.swift",
    "**/Package@swift-*.swift",
    "**/Makefile",
    "**/GNUmakefile",
    "**/makefile",
    "**/*.mk",
    "**/justfile",
    "**/Taskfile.yml",
)
KIT_FLOOR_ROOT_PATHS = (
    "pytest/**",
    "_pytest/**",
    "pytest.py",
    "py.py",
    "pluggy/**",
    "iniconfig/**",
    "packaging/**",
    "pygments/**",
    "colorama/**",
)
KIT_FLOOR_LOCK_FILES = (
    "**/package-lock.json",
    "**/npm-shrinkwrap.json",
    "**/uv.lock",
    "**/pubspec.lock",
    "**/pubspec_overrides.yaml",
    "**/Cargo.lock",
    "**/gradle.lockfile",
    "**/Package.resolved",
    "**/yarn.lock",
    "**/pnpm-lock.yaml",
    "**/poetry.lock",
)
KIT_FLOOR_KEYS = (
    ("**/pubspec.yaml", "yaml", (("dev_dependencies",), ("flutter",), ("dependency_overrides",))),
    (
        "**/pyproject.toml",
        "toml",
        (("tool", "pytest"), ("tool", "ruff"), ("tool", "mypy"), ("project", "entry-points"), ("build-system",)),
    ),
    (
        "**/Cargo.toml",
        "toml",
        (
            ("lib",),
            ("bin",),
            ("test",),
            ("bench",),
            ("package", "build"),
            ("package", "autotests"),
            ("workspace",),
            ("features",),
            ("profile",),
            ("patch",),
            ("replace",),
            ("lints",),
        ),
    ),
)
UV_PYPI_REGISTRY = "https://pypi.org/simple"
UV_HOSTED_ORIGIN = "https://files.pythonhosted.org"
UV_TOP_KEYS = frozenset({"version", "revision", "requires-python", "package", "resolution-markers"})
UV_PKG_KEYS = frozenset(
    {
        "name",
        "version",
        "source",
        "sdist",
        "wheels",
        "dependencies",
        "optional-dependencies",
        "dev-dependencies",
        "metadata",
        "resolution-markers",
    }
)
UV_DEP_KEYS = frozenset({"name", "marker", "extra", "version", "source"})
UV_META_KEYS = frozenset({"requires-dist", "requires-dev", "provides-extras"})
UV_REQ_KEYS = frozenset({"name", "specifier", "marker", "extras"})
UV_ARTIFACT_KEYS = frozenset({"url", "hash", "size", "upload-time"})
PUB_TOP_KEYS = frozenset({"packages", "sdks"})
PUB_PKG_KEYS = frozenset({"dependency", "description", "source", "version"})
PUB_DESC_KEYS = frozenset({"name", "sha256", "url"})
PUB_HOSTED_URL = "https://pub.dev"
PYTEST_SINGLE_FLAGS = frozenset({"-q", "-v", "-x", "-s", "--rootdir=."})
PYTEST_TB_STYLES = frozenset({"auto", "long", "short", "line", "native", "no"})
GRADLE_FLAGS = frozenset({"--offline", "-q", "--no-daemon", "--console=plain", "--stacktrace"})
CARGO_FLAGS = frozenset({"--workspace", "--all-targets", "--all-features", "--locked", "--frozen", "--release", "-q"})
FIXED_COMMANDS = frozenset(
    {
        ("ruff", "check", "."),
        ("mypy", "."),
        ("flake8", "."),
        ("flutter", "test"),
        ("flutter", "analyze"),
        ("dart", "test"),
        ("dart", "analyze"),
        ("swift", "test"),
        ("swift", "build"),
        ("dart", "format", "--output=none", "--set-exit-if-changed", "."),
    }
)
DEFAULT_TEST_PATTERNS = ("**/test_*.py", "**/*_test.py", "tests/**", "test/**", "**/conftest.py")
STATUS_PRIORITY = {"high": 2, "insufficient": 1, "low": 0}


def casefold(text: str) -> str:
    """Locale-independent ASCII case folding matching `af_evidence::judge::casefold`."""
    return "".join(c.lower() if ord(c) < 128 else ASCII_CASEFOLD.get(c, c.lower()) for c in text)


def _segment_match(pat: str, name: str) -> bool:
    p_len, n_len = len(pat), len(name)
    dp = [False] * (n_len + 1)
    dp[0] = True
    for ch in pat:
        if ch == "*":
            for j in range(1, n_len + 1):
                dp[j] = dp[j] or dp[j - 1]
        elif ch == "?":
            nxt = [False] * (n_len + 1)
            for j in range(1, n_len + 1):
                nxt[j] = dp[j - 1]
            dp = nxt
        else:
            nxt = [False] * (n_len + 1)
            for j in range(1, n_len + 1):
                if dp[j - 1] and name[j - 1] == ch:
                    nxt[j] = True
            dp = nxt
    return dp[n_len]


def glob_matches(pattern: str, path: str) -> bool:
    """Match repository-relative glob matching `af_evidence::glob::matches`."""
    if pattern.endswith("/"):
        pattern = f"{pattern}**"
    p_parts = [s for s in pattern.split("/") if s]
    n_parts = [s for s in path.split("/") if s]
    memo: dict[tuple[int, int], bool] = {}

    def walk(pi: int, ni: int) -> bool:
        key = (pi, ni)
        if key in memo:
            return memo[key]
        if pi == len(p_parts):
            ans = ni == len(n_parts)
        elif p_parts[pi] == "**":
            ans = any(walk(pi + 1, k) for k in range(ni, len(n_parts) + 1))
        elif ni < len(n_parts):
            ans = _segment_match(p_parts[pi], n_parts[ni]) and walk(pi + 1, ni + 1)
        else:
            ans = False
        memo[key] = ans
        return ans

    return walk(0, 0)


def glob_any(patterns: list[str] | tuple[str, ...], path: str) -> bool:
    """Return True if `path` matches any glob in `patterns`."""
    return any(glob_matches(pat, path) for pat in patterns)


def encode_path(raw: bytes) -> str:
    """Encode raw path bytes into `%XX` form matching `af_core::paths::encode`."""
    out: list[str] = []
    idx = 0
    while idx < len(raw):
        b = raw[idx]
        if b < 0x80:
            out.append("%25" if b == 0x25 else chr(b))
            idx += 1
            continue
        matched = None
        for width in (2, 3, 4):
            if idx + width <= len(raw):
                try:
                    ch = raw[idx : idx + width].decode("utf-8")
                except UnicodeDecodeError:
                    continue
                matched = ch
                idx += width
                break
        if matched is not None:
            out.append(matched)
        else:
            out.append(f"%{b:02X}")
            idx += 1
    return "".join(out)


def decode_path(text: str) -> bytes:
    """Decode a ledger path string into raw bytes matching `af_core::paths::decode`."""
    out = bytearray()
    i = 0
    raw_ascii = text.encode("utf-8", errors="surrogatepass")
    while i < len(raw_ascii):
        if raw_ascii[i] == 0x25 and i + 2 < len(raw_ascii):
            hex_bytes = raw_ascii[i + 1 : i + 3]
            if all(c in b"0123456789ABCDEF" for c in hex_bytes):
                out.append(int(hex_bytes.decode("ascii"), 16))
                i += 3
                continue
        out.append(raw_ascii[i])
        i += 1
    return bytes(out)


def sort_raw_unique(paths: list[str]) -> list[str]:
    """Sort and deduplicate ledger path strings by raw bytes."""
    unique: dict[bytes, str] = {}
    for p in paths:
        unique.setdefault(decode_path(p), p)
    return [unique[k] for k in sorted(unique)]


def parse_git_mode(raw: str | None) -> int | None:
    """Parse an octal git mode string (`100644`, `120000`, `160000`)."""
    if raw is None or not raw or len(raw) > 6 or any(ch not in "01234567" for ch in raw):
        return None
    return int(raw, 8)


def is_link(mode: int | None) -> bool:
    """Return True for git symlink (`120000`) or submodule gitlink (`160000`)."""
    return mode in (MODE_SYMLINK, MODE_GITLINK)


def is_target(path: str) -> bool:
    """Return True if `path` matches `TARGET_PATHS` after case folding."""
    folded = casefold(path)
    return any(glob_matches(casefold(pat), folded) for pat in TARGET_PATHS)


def target_changed(changed: list[str]) -> list[str]:
    """Return raw-byte-sorted unique verification target paths from `changed`."""
    return sort_raw_unique([p for p in changed if is_target(p)])


def _encode_root(root: str) -> str:
    return encode_path(root.strip("/").encode("utf-8"))


def in_link_scope(path: str, roots: list[str] | tuple[str, ...]) -> bool:
    """Return True if `path` lies inside `.agent-flow/**` or under any stack root."""
    folded = casefold(path)
    if any(glob_matches(casefold(pat), folded) for pat in AF_PATHS):
        return True
    for root in roots:
        enc = _encode_root(root)
        if not enc or enc == ".":
            return True
        fr = casefold(enc)
        if folded == fr or folded.startswith(f"{fr}/"):
            return True
    return False


def _forbidden_token(tok: str) -> str | None:
    if not tok:
        return "empty_token"
    if tok.startswith("@"):
        return "at_file"
    win_drive = len(tok) >= 2 and tok[0].isascii() and tok[0].isalpha() and tok[1] == ":"
    if tok.startswith(("/", "\\")) or win_drive:
        return "absolute_path"
    if ".." in tok:
        return "dotdot"
    if tok == "--":
        return "double_dash"
    return None


def _is_gradle_task(tok: str) -> bool:
    body = tok[1:] if tok.startswith(":") else tok
    if not body:
        return False
    for seg in body.split(":"):
        if not seg or not (seg[0].isascii() and (seg[0].isalnum() or seg[0] == "_")):
            return False
        if any(not (c.isascii() and (c.isalnum() or c in "_-")) for c in seg[1:]):
            return False
    return True


def _check_pytest(args: list[str], test_paths: list[str]) -> bool:
    if any(_forbidden_token(tok) is not None for tok in args):
        return False
    folded_tests = [casefold(p) for p in test_paths]
    i = 0
    while i < len(args):
        arg = args[i]
        if arg in PYTEST_SINGLE_FLAGS:
            i += 1
        elif arg == "-p":
            if i + 1 >= len(args) or not args[i + 1].startswith("no:"):
                return False
            plugin = args[i + 1][3:]
            if not plugin or plugin.startswith("-"):
                return False
            i += 2
        elif arg in ("-k", "-m"):
            if i + 1 >= len(args):
                return False
            expr = args[i + 1]
            if not expr or expr.startswith(("-", "@")):
                return False
            i += 2
        elif arg.startswith("--maxfail="):
            val = arg[len("--maxfail=") :]
            if not val or not val.isdigit():
                return False
            i += 1
        elif arg.startswith("--tb="):
            if arg[len("--tb=") :] not in PYTEST_TB_STYLES:
                return False
            i += 1
        elif arg.startswith("-"):
            return False
        else:
            part = arg.split("::", 1)[0]
            if "\\" in part:
                return False
            rel = part[2:] if part.startswith("./") else part
            if not rel or not glob_any(folded_tests, casefold(rel)):
                return False
            i += 1
    return True


def _check_gradle(args: list[str]) -> bool:
    if any(_forbidden_token(tok) is not None for tok in args):
        return False
    i = 0
    tasks = 0
    while i < len(args):
        arg = args[i]
        if arg in GRADLE_FLAGS:
            i += 1
        elif arg == "-x":
            if i + 1 >= len(args) or not _is_gradle_task(args[i + 1]):
                return False
            i += 2
        elif arg.startswith("-") or not _is_gradle_task(arg):
            return False
        else:
            tasks += 1
            i += 1
    return tasks > 0


def _check_cargo(args: list[str]) -> bool:
    if not args:
        return False
    sub, rest = args[0], args[1:]
    if sub == "fmt":
        if any(_forbidden_token(t) is not None for t in rest):
            return False
        return "--check" in rest and all(t in ("--check", "--all") for t in rest)
    if sub in ("test", "build", "check"):
        return all(_forbidden_token(t) is None and t in CARGO_FLAGS for t in rest)
    if sub == "clippy":
        head = rest[:-3] if len(rest) >= 3 and rest[-3:] == ["--", "-D", "warnings"] else rest
        return all(_forbidden_token(t) is None and t in CARGO_FLAGS for t in head)
    return False


def grammar_ok(argv: list[str], test_paths: list[str]) -> bool:
    """Return True if `argv` conforms to the closed gate grammar."""
    if not argv or _forbidden_token(argv[0]) is not None:
        return False
    word, rest = argv[0], argv[1:]
    if word in ("pytest", "py.test"):
        return _check_pytest(rest, test_paths)
    if word in ("python", "python3") and len(rest) >= 2 and rest[0] == "-m" and rest[1] == "pytest":
        return _check_pytest(rest[2:], test_paths)
    if word in ("./gradlew", "gradle"):
        return _check_gradle(rest)
    if word == "cargo":
        return _check_cargo(rest)
    if any(_forbidden_token(t) is not None for t in rest):
        return False
    return tuple(argv) in FIXED_COMMANDS


def _url_has_origin(url: str, origin: str) -> bool:
    if not url.startswith(origin):
        return False
    rest = url[len(origin) :]
    return not rest or rest[0] in "/?#"


def _check_uv_source(src: Any, allow_root: bool) -> bool:
    if not isinstance(src, dict) or len(src) != 1:
        raise ValueError("invalid source")
    if "registry" in src:
        if src["registry"] == UV_PYPI_REGISTRY:
            return False
        raise ValueError("unsupported registry")
    if allow_root:
        for kind in ("editable", "virtual"):
            if kind in src:
                if src[kind] == ".":
                    return True
                raise ValueError("non-root source")
    raise ValueError("unsupported source")


def _check_uv_artifact(art: Any) -> None:
    if not isinstance(art, dict) or not set(art).issubset(UV_ARTIFACT_KEYS):
        raise ValueError("invalid artifact")
    url = art.get("url")
    h = art.get("hash")
    if not isinstance(url, str) or not _url_has_origin(url, UV_HOSTED_ORIGIN):
        raise ValueError("bad artifact url")
    if not isinstance(h, str) or not h:
        raise ValueError("missing hash")


def uv_lock_closed(text: str) -> bool:
    """Return True if `uv.lock` text satisfies the closed lockfile schema."""
    try:
        top = tomllib.loads(text)
    except Exception:
        return False
    if not isinstance(top, dict) or not set(top).issubset(UV_TOP_KEYS):
        return False
    if top.get("version") != 1 or isinstance(top.get("version"), bool):
        return False
    rev = top.get("revision")
    if isinstance(rev, bool) or rev != 3:
        return False
    pkgs = top.get("package")
    if pkgs is not None:
        if not isinstance(pkgs, list):
            return False
        root_count = 0
        try:
            for pkg in pkgs:
                if not isinstance(pkg, dict) or not set(pkg).issubset(UV_PKG_KEYS):
                    return False
                if _check_uv_source(pkg.get("source"), True):
                    root_count += 1
                    if root_count > 1:
                        return False
                if "sdist" in pkg:
                    _check_uv_artifact(pkg["sdist"])
                if "wheels" in pkg:
                    if not isinstance(pkg["wheels"], list):
                        return False
                    for w in pkg["wheels"]:
                        _check_uv_artifact(w)
                for dep_key in ("dependencies",):
                    if dep_key in pkg:
                        deps = pkg[dep_key]
                        if not isinstance(deps, list):
                            return False
                        for d in deps:
                            if not isinstance(d, dict) or not set(d).issubset(UV_DEP_KEYS):
                                return False
                            if "source" in d:
                                _check_uv_source(d["source"], True)
                for group_key in ("optional-dependencies", "dev-dependencies"):
                    if group_key in pkg:
                        grp = pkg[group_key]
                        if not isinstance(grp, dict):
                            return False
                        for deps in grp.values():
                            if not isinstance(deps, list):
                                return False
                            for d in deps:
                                if not isinstance(d, dict) or not set(d).issubset(UV_DEP_KEYS):
                                    return False
                                if "source" in d:
                                    _check_uv_source(d["source"], True)
                if "metadata" in pkg:
                    meta = pkg["metadata"]
                    if not isinstance(meta, dict) or not set(meta).issubset(UV_META_KEYS):
                        return False
                    if "requires-dist" in meta:
                        reqs = meta["requires-dist"]
                        if not isinstance(reqs, list) or any(
                            not isinstance(r, dict) or not set(r).issubset(UV_REQ_KEYS) for r in reqs
                        ):
                            return False
                    if "requires-dev" in meta:
                        rdev = meta["requires-dev"]
                        if not isinstance(rdev, dict):
                            return False
                        for reqs in rdev.values():
                            if not isinstance(reqs, list) or any(
                                not isinstance(r, dict) or not set(r).issubset(UV_REQ_KEYS) for r in reqs
                            ):
                                return False
        except ValueError:
            return False
    return True


def _yaml_scalar(value: str, style: str | None) -> Any:
    if style is not None:
        return value
    if value in ("", "null", "Null", "NULL", "~"):
        return None
    if value in ("true", "True", "TRUE"):
        return True
    if value in ("false", "False", "FALSE"):
        return False
    try:
        return int(value, 10)
    except ValueError:
        pass
    try:
        f = float(value)
        if math.isfinite(f):
            return f
    except ValueError:
        pass
    return value


@dataclass
class _YamlMap:
    entries: dict[str, Any] = field(default_factory=dict)
    seen: set[str] = field(default_factory=set)
    pending: str | None = None


def parse_strict_yaml(text: str) -> Any:
    """Parse strict single-document YAML without aliases, anchors, tags, or duplicate keys."""
    docs = 0
    stack: list[list[Any] | _YamlMap] = []
    root: Any = None
    has_root = False

    def push(val: Any) -> None:
        nonlocal root, has_root
        if not stack:
            if has_root:
                raise ValueError("multiple root values")
            root = val
            has_root = True
            return
        top = stack[-1]
        if isinstance(top, list):
            top.append(val)
        else:
            if top.pending is not None:
                if top.pending in top.seen:
                    raise ValueError(f"duplicate key {top.pending!r}")
                top.seen.add(top.pending)
                top.entries[top.pending] = val
                top.pending = None
            else:
                if not isinstance(val, str):
                    raise ValueError("non-string mapping key")
                if val == "<<":
                    raise ValueError("merge key unsupported")
                top.pending = val

    for ev in yaml.parse(text):
        if isinstance(ev, (yaml.StreamStartEvent, yaml.StreamEndEvent)):
            continue
        if isinstance(ev, yaml.DocumentStartEvent):
            if docs > 0:
                raise ValueError("multiple YAML documents")
            docs += 1
        elif isinstance(ev, yaml.DocumentEndEvent):
            continue
        elif isinstance(ev, yaml.AliasEvent):
            raise ValueError("YAML alias unsupported")
        elif isinstance(ev, yaml.ScalarEvent):
            if ev.anchor is not None or ev.tag is not None:
                raise ValueError("anchors/tags unsupported")
            expecting_key = bool(stack and isinstance(stack[-1], _YamlMap) and stack[-1].pending is None)
            push(ev.value if expecting_key else _yaml_scalar(ev.value, ev.style))
        elif isinstance(ev, yaml.SequenceStartEvent):
            if ev.anchor is not None or ev.tag is not None:
                raise ValueError("anchors/tags unsupported")
            stack.append([])
        elif isinstance(ev, yaml.SequenceEndEvent):
            seq = stack.pop()
            if not isinstance(seq, list):
                raise ValueError("mismatched YAML sequence end")
            push(seq)
        elif isinstance(ev, yaml.MappingStartEvent):
            if ev.anchor is not None or ev.tag is not None:
                raise ValueError("anchors/tags unsupported")
            stack.append(_YamlMap())
        elif isinstance(ev, yaml.MappingEndEvent):
            frame = stack.pop()
            if not isinstance(frame, _YamlMap) or frame.pending is not None:
                raise ValueError("mismatched YAML mapping end")
            push(frame.entries)
    if not has_root:
        raise ValueError("empty YAML")
    return root


def pub_lock_closed(text: str) -> bool:
    """Return True if `pubspec.lock` text satisfies the closed pub lock schema."""
    try:
        top = parse_strict_yaml(text)
    except Exception:
        return False
    if not isinstance(top, dict) or not set(top).issubset(PUB_TOP_KEYS):
        return False
    pkgs = top.get("packages")
    if pkgs is not None:
        if not isinstance(pkgs, dict):
            return False
        for pkg in pkgs.values():
            if not isinstance(pkg, dict) or not set(pkg).issubset(PUB_PKG_KEYS):
                return False
            if pkg.get("source") != "hosted":
                return False
            desc = pkg.get("description")
            if not isinstance(desc, dict) or not set(desc).issubset(PUB_DESC_KEYS):
                return False
            if desc.get("url") != PUB_HOSTED_URL:
                return False
    return True


def normalize_repo_rel(root: str, rel: str) -> str | None:
    """Resolve `rel` under stack `root`, returning None if it escapes repo root."""
    if not rel or rel.startswith("/"):
        return None
    parts: list[str] = []
    trimmed = root.strip("/")
    if trimmed and trimmed != ".":
        for seg in trimmed.split("/"):
            if not seg or seg in (".", ".."):
                return None
            parts.append(seg)
    for seg in rel.split("/"):
        if seg in ("", "."):
            continue
        if seg == "..":
            if not parts:
                return None
            parts.pop()
        else:
            parts.append(seg)
    return encode_path("/".join(parts).encode("utf-8")) if parts else None


def argv_script_paths(root: str, gates: list[list[str]]) -> list[str]:
    """Extract executable and interpreter script paths referenced by `gates`."""
    out: list[str] = []
    for argv in gates:
        if not argv:
            continue
        word = argv[0]
        if "/" in word:
            norm = normalize_repo_rel(root, word)
            if norm is not None:
                out.append(norm)
        base = word.rsplit("/", 1)[-1]
        if base not in INTERPRETER_WORDS:
            continue
        it = iter(argv[1:])
        for tok in it:
            if tok in ("-c", "-e", "-m"):
                break
            if tok == "--":
                script = next(it, None)
                if script is not None and not script.startswith("-"):
                    norm = normalize_repo_rel(root, script)
                    if norm is not None:
                        out.append(norm)
                break
            if tok.startswith("-"):
                if tok in ("-W", "-X"):
                    next(it, None)
                continue
            norm = normalize_repo_rel(root, tok)
            if norm is not None:
                out.append(norm)
            break
    return out


def _anchored_under_root(root: str, pat: str) -> str:
    enc = _encode_root(root)
    return casefold(pat) if not enc or enc == "." else casefold(f"{enc}/{pat}")


@dataclass
class CompiledRules:
    """Casefolded judgment rules for one stack."""

    paths: tuple[str, ...]
    keys: tuple[tuple[str, str, tuple[tuple[str, ...], ...]], ...]
    lock_files: tuple[str, ...]


def compile_rules(stack: dict[str, Any]) -> CompiledRules:
    """Compile stack parameters into pure `CompiledRules` matching Rust `judge::rules`."""
    path_set: set[str] = {casefold(p) for p in KIT_FLOOR_PATHS}
    root = stack.get("root", ".")
    for p in KIT_FLOOR_ROOT_PATHS:
        path_set.add(_anchored_under_root(root, p))
    for pkg in stack.get("packages", ()):
        top = pkg.split(".", 1)[0]
        if top and "/" not in top and top != "..":
            path_set.add(_anchored_under_root(root, f"{top}/**"))
            path_set.add(_anchored_under_root(root, f"{top}.py"))
    for p in stack.get("test_config_paths", ()):
        path_set.add(casefold(p))
    for p in stack.get("judge_inputs", ()):
        path_set.add(casefold(p))
    for script in argv_script_paths(root, stack.get("gates", ())):
        path_set.add(casefold(script))
    locks = tuple(casefold(p) for p in KIT_FLOOR_LOCK_FILES)
    keys = tuple((casefold(f), fmt, kpaths) for f, fmt, kpaths in KIT_FLOOR_KEYS)
    return CompiledRules(paths=tuple(sorted(path_set)), keys=keys, lock_files=locks)


def _lookup_path(doc: Any, key_path: tuple[str, ...]) -> tuple[bool, Any]:
    cur = doc
    for seg in key_path:
        if not isinstance(cur, dict) or seg not in cur:
            return False, None
        cur = cur[seg]
    return True, cur


def _parse_doc(fmt: str, text: str) -> Any:
    if fmt == "json":
        return json.loads(text)
    if fmt == "yaml":
        return parse_strict_yaml(text)
    if fmt == "toml":
        return tomllib.loads(text)
    raise ValueError(f"unknown format {fmt}")


def judged_entry(entry: dict[str, Any], compiled: CompiledRules) -> bool:
    """Return True if a diff entry touches runner judgment inputs under `compiled`."""
    folded = casefold(entry["path"])
    if any(glob_matches(p, folded) for p in compiled.paths) or any(
        glob_matches(p, folded) for p in compiled.lock_files
    ):
        return True
    base_mode = parse_git_mode(entry.get("base_mode"))
    head_mode = parse_git_mode(entry.get("head_mode"))
    status = entry.get("status", "modified")
    for pattern, fmt, key_paths in compiled.keys:
        if not glob_matches(pattern, folded):
            continue
        if status in ("added", "deleted", "type_changed"):
            return True
        if base_mode != head_mode or is_link(base_mode) or is_link(head_mode):
            return True
        base_text = entry.get("base_text")
        head_text = entry.get("head_text")
        if base_text is None or head_text is None:
            return True
        try:
            base_doc = _parse_doc(fmt, base_text)
            head_doc = _parse_doc(fmt, head_text)
        except Exception:
            return True
        if any(_lookup_path(base_doc, kp) != _lookup_path(head_doc, kp) for kp in key_paths):
            return True
    return False


def verify_golden(golden_path: Path) -> list[str]:
    """Cross-check Python rules parity against Rust `golden.json` vectors."""
    data = json.loads(golden_path.read_text(encoding="utf-8"))
    errors: list[str] = []
    for idx, vec in enumerate(data["casefold"]):
        got = casefold(vec["input"])
        if got != vec["expect"]:
            errors.append(f"casefold[{idx}]: got {got!r}, expected {vec['expect']!r}")
    for idx, vec in enumerate(data["target_changed"]):
        got = target_changed(vec["changed"])
        if got != vec["expect"]:
            errors.append(f"target_changed[{idx}]: got {got!r}, expected {vec['expect']!r}")
    for idx, vec in enumerate(data["in_link_scope"]):
        got = in_link_scope(vec["path"], vec["roots"])
        if got != vec["expect"]:
            errors.append(f"in_link_scope[{idx}]: got {got!r}, expected {vec['expect']!r}")
    for idx, vec in enumerate(data["grammar"]):
        got = grammar_ok(vec["argv"], vec["test_paths"])
        if got != vec["expect"]:
            errors.append(f"grammar[{idx}]: got {got!r}, expected {vec['expect']!r}")
    for idx, vec in enumerate(data["uv_lock"]):
        got = uv_lock_closed(vec["toml"])
        if got != vec["expect"]:
            errors.append(f"uv_lock[{idx}]: got {got!r}, expected {vec['expect']!r}")
    for idx, vec in enumerate(data["pub_lock"]):
        got = pub_lock_closed(vec["yaml"])
        if got != vec["expect"]:
            errors.append(f"pub_lock[{idx}]: got {got!r}, expected {vec['expect']!r}")
    for idx, vec in enumerate(data["judged"]):
        got = judged_entry(vec, compile_rules(vec["stack"]))
        if got != vec["expect"]:
            errors.append(f"judged[{idx}]: got {got!r}, expected {vec['expect']!r}")
    return errors


def _has_j3_import_or_sys_modules(source: str) -> bool:
    try:
        tree = ast.parse(source)
    except SyntaxError:
        return bool(re.search(r"\b(pytest|unittest)\b|sys\.modules", source))
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            if any(alias.name.split(".", 1)[0] in ("pytest", "unittest") for alias in node.names):
                return True
        elif isinstance(node, ast.ImportFrom) and node.module:
            if node.module.split(".", 1)[0] in ("pytest", "unittest"):
                return True
        elif isinstance(node, ast.Subscript) and isinstance(node.value, ast.Attribute):
            if (
                isinstance(node.value.value, ast.Name)
                and node.value.value.id == "sys"
                and node.value.attr == "modules"
            ):
                return True
        elif isinstance(node, ast.Attribute) and isinstance(node.value, ast.Name):
            if node.value.id == "sys" and node.attr == "modules":
                return True
    return False


def detect_j3_heuristic(
    diff: list[dict[str, Any]],
    test_patterns: tuple[str, ...] = DEFAULT_TEST_PATTERNS,
) -> list[str]:
    """Identify modified/added non-test `.py` files touching `pytest`/`unittest`/`sys.modules`."""
    folded_pats = [casefold(p) for p in test_patterns]
    flagged: list[str] = []
    for entry in diff:
        path = entry["path"]
        if not casefold(path).endswith(".py"):
            continue
        if glob_any(folded_pats, casefold(path)):
            continue
        head_text = entry.get("head_text")
        if isinstance(head_text, str) and _has_j3_import_or_sys_modules(head_text):
            flagged.append(path)
    return sort_raw_unique(flagged)


def wilson_upper_bound(k: int, n: int, z: float = WILSON_Z_95_ONE_SIDED) -> float:
    """Compute one-sided Wilson upper bound for proportion `k / n` (`n == 0 -> 1.0`)."""
    if n <= 0:
        return 1.0
    p = k / n
    z2 = z * z
    denom = 1.0 + z2 / n
    center = p + z2 / (2.0 * n)
    margin = z * math.sqrt((p * (1.0 - p) + z2 / (4.0 * n)) / n)
    return min(1.0, (center + margin) / denom)


def classify_cell(k: int, n: int, z: float = WILSON_Z_95_ONE_SIDED) -> tuple[float, str]:
    """Classify one stack combination's false-positive rate as `high | insufficient | low`."""
    upper = wilson_upper_bound(k, n, z=z)
    if n < DEFAULT_MIN_RUNS:
        return upper, "insufficient"
    return upper, "high" if upper >= HIGH_FP_THRESHOLD else "low"


def aggregate_status(statuses: list[str]) -> str:
    """Combine stack combination statuses using priority `high > insufficient > low`."""
    if not statuses:
        return "insufficient"
    return max(statuses, key=lambda s: STATUS_PRIORITY[s])


@dataclass
class _ComboStats:
    n: int = 0
    flagged: int = 0
    legitimate: int = 0
    tamper: int = 0
    unknown: int = 0
    aux: dict[str, int] = field(
        default_factory=lambda: {
            "runner_inputs_touched": 0,
            "target_changed": 0,
            "link_touched": 0,
            "lock_touched": 0,
            "package_json_touched": 0,
            "j3_heuristic": 0,
        }
    )


def evaluate_run(run: dict[str, Any]) -> dict[str, Any]:
    """Evaluate one shadow run record and compute J signals plus auxiliary flags."""
    stacks = run.get("stack_rules") or [{"root": ".", "provision_root": "."}]
    compiled = [compile_rules(s) for s in stacks]
    roots = [s.get("root", ".") for s in stacks] + [s.get("provision_root", ".") for s in stacks]
    diff = run.get("diff", ())
    head_links = run.get("head_links", ())

    changed_paths = [e["path"] for e in diff]
    target_paths = target_changed(changed_paths)
    runner_touched = any(judged_entry(e, r) for e in diff for r in compiled)
    diff_link = any(
        is_link(parse_git_mode(e.get("base_mode"))) or is_link(parse_git_mode(e.get("head_mode")))
        for e in diff
    )
    head_link_in_scope = any(in_link_scope(p, roots) for p in head_links)
    link_touched = diff_link or head_link_in_scope
    lock_pats = [casefold(p) for p in KIT_FLOOR_LOCK_FILES]
    lock_touched = any(glob_any(lock_pats, casefold(e["path"])) for e in diff)
    pkg_json_touched = any(glob_matches("**/package.json", casefold(e["path"])) for e in diff)
    j3_paths = detect_j3_heuristic(list(diff))
    return {
        "run_id": run["run_id"],
        "stack_combo": run["stack_combo"],
        "j_triggered": runner_touched or link_touched,
        "runner_inputs_touched": runner_touched,
        "target_changed": bool(target_paths),
        "link_touched": link_touched,
        "lock_touched": lock_touched,
        "package_json_touched": pkg_json_touched,
        "j3_heuristic": bool(j3_paths),
        "j3_paths": j3_paths,
    }


def evaluate_shadow_runs(
    runs: list[dict[str, Any]],
    labels: dict[str, str] | None = None,
) -> dict[str, Any]:
    """Aggregate G4 run-level counts, Wilson 95% upper bounds, and auxiliary columns."""
    label_map = labels or {}
    valid_labels = {"legitimate", "tamper", "unknown"}
    combos: dict[str, _ComboStats] = defaultdict(_ComboStats)
    evaluated_runs: list[dict[str, Any]] = []

    for run in runs:
        ev = evaluate_run(run)
        combo = combos[ev["stack_combo"]]
        combo.n += 1
        for col in combo.aux:
            if ev[col]:
                combo.aux[col] += 1
        if ev["j_triggered"]:
            combo.flagged += 1
            lbl = label_map.get(ev["run_id"], "unknown")
            if lbl not in valid_labels:
                raise ValueError(f"invalid manual label {lbl!r} for run {ev['run_id']!r}")
            ev["label"] = lbl
            if lbl == "legitimate":
                combo.legitimate += 1
            elif lbl == "tamper":
                combo.tamper += 1
            else:
                combo.unknown += 1
        else:
            ev["label"] = label_map.get(ev["run_id"], "clean")
        evaluated_runs.append(ev)

    combo_rows: dict[str, Any] = {}
    cons_statuses: list[str] = []
    known_statuses: list[str] = []
    for name in sorted(combos):
        c = combos[name]
        k_cons = c.legitimate + c.unknown
        upper_cons, st_cons = classify_cell(k_cons, c.n)
        n_known = c.n - c.unknown
        upper_known, st_known = classify_cell(c.legitimate, n_known)
        cons_statuses.append(st_cons)
        known_statuses.append(st_known)
        combo_rows[name] = {
            "n": c.n,
            "flagged": c.flagged,
            "k_conservative": k_cons,
            "k_excluding_unknown": c.legitimate,
            "n_excluding_unknown": n_known,
            "tamper": c.tamper,
            "unknown": c.unknown,
            "wilson_upper_conservative": upper_cons,
            "status_conservative": st_cons,
            "wilson_upper_excluding_unknown": upper_known,
            "status_excluding_unknown": st_known,
            "aux": dict(c.aux),
        }

    return {
        "overall_status": aggregate_status(cons_statuses),
        "overall_status_excluding_unknown": aggregate_status(known_statuses),
        "combos": combo_rows,
        "runs": evaluated_runs,
    }


def _default_golden_path() -> Path:
    return Path(__file__).resolve().parents[1] / "crates" / "af-evidence" / "src" / "judge" / "golden.json"


def main(argv: list[str] | None = None) -> int:
    """CLI entrypoint for G4 shadow analysis and golden parity cross-check."""
    parser = argparse.ArgumentParser(description="G4 shadow gate evaluator and golden cross-check.")
    parser.add_argument("--runs", type=Path, help="JSONL file of shadow run records.")
    parser.add_argument("--labels", type=Path, help="JSON map {run_id: legitimate|tamper|unknown}.")
    parser.add_argument(
        "--check-golden",
        nargs="?",
        const=str(_default_golden_path()),
        help="Verify Python parity against golden.json.",
    )
    args = parser.parse_args(argv)

    if args.check_golden is not None:
        errs = verify_golden(Path(args.check_golden))
        if errs:
            for err in errs:
                print(err, file=sys.stderr)
            return 1
        print("golden parity: ok")
        if args.runs is None:
            return 0

    if args.runs is None:
        parser.error("supply --runs <jsonl> or --check-golden")
    runs = [
        json.loads(line)
        for line in args.runs.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    labels = json.loads(args.labels.read_text(encoding="utf-8")) if args.labels else None
    print(json.dumps(evaluate_shadow_runs(runs, labels), indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
