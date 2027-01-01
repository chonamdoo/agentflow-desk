"""The af-core purity policy (design §4.3 INV-1, packaging r1 §6.2).

af-core is ``#![no_std]`` + ``alloc``: std (filesystem, environment, clock,
process, network, streams) is not in scope, so the compiler rejects IO. This
module checks the conditions that keep that true and returns every violation
it finds, so the guards can also prove that each known bypass is caught.
"""

from __future__ import annotations

import re
import tomllib
from pathlib import Path

ALLOWED_DEPENDENCIES = frozenset({"serde", "serde_json", "sha2", "hex", "hmac"})
FORBIDDEN_DEPENDENCY_TABLES = ("build-dependencies",)

FORBIDDEN_SOURCE = (
    (re.compile(r"\bstd\s*::"), "path through std"),
    (re.compile(r"\bextern\s+crate\s+(?!alloc\s*;)"), "extern crate other than `extern crate alloc;`"),
    (re.compile(r"\binclude(_str|_bytes)?\s*!"), "include macro reads files at build time"),
    (re.compile(r"\b(option_)?env\s*!"), "env macro reads the build environment"),
    (re.compile(r"#\s*!?\s*\[\s*path\b"), "#[path] can pull modules from outside src/"),
    (re.compile(r"\bcfg_attr\s*\([^)]*no_std"), "conditional no_std"),
)


def _dependency_tables(manifest: dict) -> list[tuple[str, dict]]:
    tables = [("dependencies", manifest.get("dependencies", {}))]
    for target, spec in (manifest.get("target") or {}).items():
        tables.append((f"target.{target}.dependencies", spec.get("dependencies", {})))
    return tables


def _forbidden_tables(manifest: dict) -> list[str]:
    found = [name for name in FORBIDDEN_DEPENDENCY_TABLES if name in manifest]
    for target, spec in (manifest.get("target") or {}).items():
        found.extend(
            f"target.{target}.{name}" for name in FORBIDDEN_DEPENDENCY_TABLES if name in spec
        )
    return found


def _resolve(key: str, spec, workspace_deps: dict) -> tuple[str, bool]:
    """(package name, default features disabled) of one dependency entry."""
    if isinstance(spec, str):
        return key, False
    spec = dict(spec)
    if spec.get("workspace") is True:
        base = workspace_deps.get(key, {})
        base = {"version": base} if isinstance(base, str) else dict(base)
        merged = {**base, **{k: v for k, v in spec.items() if k != "workspace"}}
        spec = merged
    return spec.get("package", key), spec.get("default-features", True) is False


def violations(crate: Path, workspace_manifest: Path) -> list[str]:
    found: list[str] = []
    manifest = tomllib.loads((crate / "Cargo.toml").read_text("utf-8"))
    workspace = tomllib.loads(workspace_manifest.read_text("utf-8"))
    workspace_deps = workspace.get("workspace", {}).get("dependencies", {})

    for table, deps in _dependency_tables(manifest):
        for key, spec in deps.items():
            package, no_defaults = _resolve(key, spec, workspace_deps)
            if package not in ALLOWED_DEPENDENCIES:
                found.append(f"{table}: {package} is not an allowed pure dependency")
            elif not no_defaults:
                found.append(f"{table}: {package} must set default-features = false")
    found.extend(f"{name}: not allowed" for name in _forbidden_tables(manifest))

    package = manifest.get("package", {})
    if "build" in package or (crate / "build.rs").exists():
        found.append("build script: not allowed")
    lib_path = manifest.get("lib", {}).get("path", "src/lib.rs")
    if lib_path != "src/lib.rs":
        found.append(f"lib.path: {lib_path} must be src/lib.rs")

    lib = crate / "src" / "lib.rs"
    lines = [line.strip() for line in lib.read_text("utf-8").splitlines()] if lib.exists() else []
    if "#![no_std]" not in lines:
        found.append("src/lib.rs: missing unconditional #![no_std]")
    if "#![forbid(unsafe_code)]" not in lines:
        found.append("src/lib.rs: missing #![forbid(unsafe_code)]")

    for source in sorted(crate.rglob("*.rs")):
        if "target" in source.relative_to(crate).parts:
            continue
        rel = source.relative_to(crate).as_posix()
        if not rel.startswith("src/"):
            found.append(f"{rel}: Rust source outside src/")
        text = source.read_text("utf-8")
        for pattern, why in FORBIDDEN_SOURCE:
            match = pattern.search(text)
            if match:
                found.append(f"{rel}: {why}: {match.group(0)!r}")
    return found
