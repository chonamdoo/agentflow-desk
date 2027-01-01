"""npm package dry run (design §32.x feat/1b-packaging). Not distributed.

    python3 -I tools/npm-pack-dry-run.py --bin TARGET=PATH [--bin ...] --out DIR [--allow-partial]

Builds the npm tarballs a release would publish — one platform package
``agent-flow-kit-<os>-<cpu>`` per given binary and the wrapper
``agent-flow-kit`` whose ``manifest.json`` pins each binary's sha256 — with
``npm pack --ignore-scripts`` from the sources under ``npm/``. Publishes
nothing and talks to no registry. Every package version is the
Cargo workspace version. Without ``--allow-partial`` every target in
``PLATFORMS`` must be given; a partial set (local smoke only) narrows the
wrapper's optionalDependencies to the platforms that were packed.

Outputs in ``DIR`` (empty or missing): the tarballs and ``SHA256SUMS``.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NPM = ROOT / "npm"
WRAPPER = "agent-flow-kit"
LIFECYCLE_KEYS = ("scripts", "gypfile")

# Rust target -> (npm platform key, ELF/Mach-O check). The key is
# `${process.platform}-${process.arch}` as Node reports it.
PLATFORMS = {
    "x86_64-unknown-linux-musl": "linux-x64",
    "aarch64-unknown-linux-musl": "linux-arm64",
    "aarch64-apple-darwin": "darwin-arm64",
}


class Refused(Exception):
    pass


def workspace_version() -> str:
    cargo = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))
    return cargo["workspace"]["package"]["version"]


def machine_of(data: bytes) -> str | None:
    """The Rust target a binary was linked for, from its header (no file(1))."""
    if data[:4] == b"\x7fELF" and len(data) >= 20 and data[4] == 2 and data[5] == 1:
        machine = int.from_bytes(data[18:20], "little")
        return {0x3E: "x86_64-unknown-linux-musl", 0xB7: "aarch64-unknown-linux-musl"}.get(machine)
    if data[:4] == b"\xcf\xfa\xed\xfe" and len(data) >= 8:
        cputype = int.from_bytes(data[4:8], "little")
        return {0x0100000C: "aarch64-apple-darwin"}.get(cputype)
    return None


def load_json(path: Path) -> dict:
    try:
        value = json.loads(path.read_text("utf-8"))
    except (OSError, ValueError) as error:
        raise Refused(f"{path.relative_to(ROOT)}: {error}") from None
    if not isinstance(value, dict):
        raise Refused(f"{path.relative_to(ROOT)}: not a JSON object")
    return value


def check_sources(version: str) -> tuple[dict, dict[str, dict]]:
    """The committed package.json files agree with Cargo and carry no scripts."""
    wrapper = load_json(NPM / WRAPPER / "package.json")
    platforms = {key: load_json(NPM / "platforms" / key / "package.json") for key in PLATFORMS.values()}
    for name, manifest in [(WRAPPER, wrapper), *platforms.items()]:
        for key in LIFECYCLE_KEYS:
            if key in manifest:
                raise Refused(f"{name}: package.json must not declare {key!r}")
        if manifest.get("version") != version:
            raise Refused(f"{name}: version {manifest.get('version')!r} != Cargo.toml {version}")
    expected = {f"{WRAPPER}-{key}": version for key in PLATFORMS.values()}
    if wrapper.get("optionalDependencies") != expected:
        raise Refused(f"{WRAPPER}: optionalDependencies must be exactly {expected}")
    for key, manifest in platforms.items():
        if manifest.get("name") != f"{WRAPPER}-{key}":
            raise Refused(f"platforms/{key}: name must be {WRAPPER}-{key}")
    return wrapper, platforms


def write_json(path: Path, value: dict) -> None:
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def npm_pack(directory: Path, destination: Path, cache: Path) -> str:
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(cache),
        "LC_ALL": "C",
        "npm_config_cache": str(cache / "npm-cache"),
        "npm_config_update_notifier": "false",
        "npm_config_fund": "false",
        "npm_config_audit": "false",
        "npm_config_userconfig": str(cache / "npmrc"),
        "npm_config_globalconfig": str(cache / "npmrc-global"),
    }
    result = subprocess.run(
        ["npm", "pack", "--ignore-scripts", "--json", "--pack-destination", str(destination), str(directory)],
        env=env,
        capture_output=True,
        text=True,
        check=False,
        timeout=120,
    )
    if result.returncode != 0:
        raise Refused(f"npm pack {directory.name} failed: {result.stderr.strip()}")
    return json.loads(result.stdout)[0]["filename"]


def check_tarball(path: Path, expected: dict[str, bytes], executable: set[str]) -> None:
    """The packed tarball holds exactly the staged files, no scripts, right modes."""
    with tarfile.open(path, "r:gz") as archive:
        members = {m.name: m for m in archive.getmembers()}
        names = {name.removeprefix("package/") for name in members}
        if names != set(expected):
            raise Refused(f"{path.name}: members {sorted(names)} != {sorted(expected)}")
        for name, data in expected.items():
            member = members[f"package/{name}"]
            if not member.isfile():
                raise Refused(f"{path.name}: {name} is not a regular file")
            if archive.extractfile(member).read() != data:
                raise Refused(f"{path.name}: {name} differs from the staged file")
            if name in executable and member.mode & 0o111 != 0o111:
                raise Refused(f"{path.name}: {name} lost its executable mode ({oct(member.mode)})")
    manifest = json.loads(expected["package.json"])
    for key in LIFECYCLE_KEYS:
        if key in manifest:
            raise Refused(f"{path.name}: package.json declares {key!r}")


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="npm-pack-dry-run.py")
    parser.add_argument("--bin", action="append", default=[], metavar="TARGET=PATH")
    parser.add_argument("--out", required=True)
    parser.add_argument("--allow-partial", action="store_true")
    args = parser.parse_args(argv)

    version = workspace_version()
    wrapper, platforms = check_sources(version)

    binaries: dict[str, Path] = {}
    for spec in args.bin:
        target, sep, raw = spec.partition("=")
        if not sep or target not in PLATFORMS:
            raise Refused(f"--bin wants TARGET=PATH with TARGET in {sorted(PLATFORMS)}: {spec}")
        if target in binaries:
            raise Refused(f"--bin {target} given twice")
        path = Path(raw)
        if path.is_symlink() or not path.is_file():
            raise Refused(f"not a regular file: {raw}")
        binaries[target] = path
    if not binaries:
        raise Refused("at least one --bin is required")
    missing = sorted(set(PLATFORMS) - set(binaries))
    if missing and not args.allow_partial:
        raise Refused(f"a release packs every platform; missing {missing} (--allow-partial for a local smoke)")

    out = Path(args.out)
    if out.exists() and (not out.is_dir() or any(out.iterdir())):
        raise Refused(f"output must be an empty or missing directory: {out}")

    license_bytes = (ROOT / "LICENSE").read_bytes()
    entries: dict[str, dict] = {}
    with tempfile.TemporaryDirectory() as raw_stage:
        stage = Path(raw_stage)
        packed = stage / "packed"
        packed.mkdir()
        cache = stage / "cache"
        cache.mkdir()
        tarballs: list[tuple[Path, dict[str, bytes], set[str]]] = []
        for target in sorted(binaries):
            key = PLATFORMS[target]
            data = binaries[target].read_bytes()
            if machine_of(data) != target:
                raise Refused(f"{binaries[target]} is not a {target} executable")
            directory = stage / key
            (directory / "bin").mkdir(parents=True)
            package = dict(platforms[key])
            write_json(directory / "package.json", package)
            (directory / "LICENSE").write_bytes(license_bytes)
            (directory / "bin" / "af").write_bytes(data)
            (directory / "bin" / "af").chmod(0o755)
            entries[key] = {
                "package": package["name"],
                "target": target,
                "path": "bin/af",
                "sha256": hashlib.sha256(data).hexdigest(),
            }
            name = npm_pack(directory, packed, cache)
            files = {
                "package.json": (directory / "package.json").read_bytes(),
                "LICENSE": license_bytes,
                "bin/af": data,
            }
            tarballs.append((packed / name, files, {"bin/af"}))

        directory = stage / WRAPPER
        (directory / "bin").mkdir(parents=True)
        package = dict(wrapper)
        package["optionalDependencies"] = {
            entry["package"]: version for entry in sorted(entries.values(), key=lambda e: e["package"])
        }
        write_json(directory / "package.json", package)
        launcher = (NPM / WRAPPER / "bin" / "agent-flow-kit.js").read_bytes()
        (directory / "bin" / "agent-flow-kit.js").write_bytes(launcher)
        (directory / "bin" / "agent-flow-kit.js").chmod(0o755)
        (directory / "LICENSE").write_bytes(license_bytes)
        manifest = {"schema": 1, "version": version, "platforms": dict(sorted(entries.items()))}
        write_json(directory / "manifest.json", manifest)
        name = npm_pack(directory, packed, cache)
        files = {
            "package.json": (directory / "package.json").read_bytes(),
            "LICENSE": license_bytes,
            "bin/agent-flow-kit.js": launcher,
            "manifest.json": (directory / "manifest.json").read_bytes(),
        }
        tarballs.append((packed / name, files, {"bin/agent-flow-kit.js"}))

        for path, files, executable in tarballs:
            check_tarball(path, files, executable)
        sums = "".join(
            f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}\n"
            for path, _, _ in sorted(tarballs, key=lambda t: t[0].name)
        )
        (packed / "SHA256SUMS").write_text(sums, encoding="utf-8")
        out.parent.mkdir(parents=True, exist_ok=True)
        if out.exists():
            out.rmdir()
        shutil.copytree(packed, out)

    names = ", ".join(sorted(p.name for p, _, _ in tarballs))
    print(f"npm pack dry run: {out}: {names}, SHA256SUMS")
    if missing:
        print(f"partial: not packed {missing}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except Refused as error:
        print(f"npm-pack-dry-run: {error}", file=sys.stderr)
        sys.exit(1)
