"""Helpers for the managed user-tier skill guards (design §32.x `feat/178-managed-user-skills`).

The signer here is a plain RFC 8032 Ed25519 written from the specification, independent of the
implementation under test: the guards sign releases with it and the binary has to accept (or refuse) them.
"""

from __future__ import annotations

import hashlib
import json
import subprocess
from dataclasses import dataclass, field
from pathlib import Path

import install_helpers as ih

P = 2**255 - 19
Q = 2**252 + 27742317777372353535851937790883648493
D = -121665 * pow(121666, P - 2, P) % P
I = pow(2, (P - 1) // 4, P)

HUMAN = {"CLAUDECODE": "1"}
CI = {"CI": "true"}


def _recover_x(y: int) -> int:
    xx = (y * y - 1) * pow(D * y * y + 1, P - 2, P)
    x = pow(xx, (P + 3) // 8, P)
    if (x * x - xx) % P:
        x = x * I % P
    return P - x if x % 2 else x


_BY = 4 * pow(5, P - 2, P) % P
_BX = _recover_x(_BY)
BASE = (_BX % P, _BY % P, 1, _BX * _BY % P)


def _add(a, b):
    aa = (a[1] - a[0]) * (b[1] - b[0]) % P
    bb = (a[1] + a[0]) * (b[1] + b[0]) % P
    cc = 2 * a[3] * b[3] * D % P
    dd = 2 * a[2] * b[2] % P
    e, f, g, h = bb - aa, dd - cc, dd + cc, bb + aa
    return (e * f % P, g * h % P, f * g % P, e * h % P)


def _mul(s: int, point):
    out = (0, 1, 1, 0)
    while s:
        if s & 1:
            out = _add(out, point)
        point = _add(point, point)
        s >>= 1
    return out


def _encode(point) -> bytes:
    zi = pow(point[2], P - 2, P)
    x, y = point[0] * zi % P, point[1] * zi % P
    return int.to_bytes(y | ((x & 1) << 255), 32, "little")


def _scalar(seed: bytes) -> tuple[int, bytes]:
    digest = hashlib.sha512(seed).digest()
    a = int.from_bytes(digest[:32], "little") & ((1 << 254) - 8) | (1 << 254)
    return a, digest[32:]


def public_key(seed: bytes) -> bytes:
    return _encode(_mul(_scalar(seed)[0], BASE))


def sign(seed: bytes, message: bytes) -> bytes:
    a, prefix = _scalar(seed)
    pub = _encode(_mul(a, BASE))
    r = int.from_bytes(hashlib.sha512(prefix + message).digest(), "little") % Q
    big_r = _encode(_mul(r, BASE))
    k = int.from_bytes(hashlib.sha512(big_r + pub + message).digest(), "little") % Q
    return big_r + int.to_bytes((r + k * a) % Q, 32, "little")


def seed_of(byte: int) -> bytes:
    return bytes([byte]) * 32


def key_id(pub: bytes) -> str:
    return hashlib.sha256(pub).hexdigest()[:16]


def message_of(name: str, version: str, files: list[tuple[str, str, int]]) -> bytes:
    rows = ",".join(f'["{path}","{digest}",{size}]' for path, digest, size in files)
    return f'af-skill-release/1\n["{name}","{version}",[{rows}]]'.encode()


def tree_digest(files: dict[str, bytes]) -> str:
    rows = [[path, hashlib.sha256(data).hexdigest()] for path, data in sorted(files.items())]
    return hashlib.sha256(b"af-skill-tree/1\n" + json.dumps(rows, separators=(",", ":")).encode()).hexdigest()


@dataclass
class Release:
    name: str
    version: str
    directory: Path
    signature: Path
    files: dict[str, bytes]
    envelope: dict = field(default_factory=dict)

    @property
    def digest(self) -> str:
        return tree_digest(self.files)

    @property
    def release(self) -> str:
        return f"{self.name}@{self.version}"

    @property
    def signer(self) -> str:
        return self.envelope["signer"]


def skill_files(name: str, version: str, extra: dict[str, str | bytes] | None = None) -> dict[str, bytes]:
    files: dict[str, bytes] = {
        "SKILL.md": f"---\nname: {name}\ndescription: {name} {version}\n---\n# {name} {version}\n\nBody.\n".encode(),
        "references/note.md": f"note of {name} {version}\n".encode(),
    }
    for path, data in (extra or {}).items():
        files[path] = data.encode() if isinstance(data, str) else data
    return files


def make_release(base: Path, name: str, version: str, *, seed: int = 1,
                 files: dict[str, bytes] | None = None, mutate=None, order: list[str] | None = None,
                 on_disk: dict[str, bytes] | None = None) -> Release:
    """A signed release below ``base``: ``<name>-<version>.d/`` (the files) and ``<name>-<version>.sig``.

    ``order`` lists the manifest paths in another order than sorted (signed as listed); ``on_disk`` is what the
    directory holds when it differs from what was signed; ``mutate`` edits the envelope after it was signed.
    """
    base.mkdir(parents=True, exist_ok=True)
    files = dict(files if files is not None else skill_files(name, version))
    rows = [(path, hashlib.sha256(files[path]).hexdigest(), len(files[path])) for path in (order or sorted(files))]
    pub = public_key(seed_of(seed))
    envelope = {
        "schema": 1,
        "manifest": {
            "name": name,
            "version": version,
            "files": [{"path": p, "sha256": h, "size": s} for p, h, s in rows],
        },
        "signer": key_id(pub),
        "sig": sign(seed_of(seed), message_of(name, version, rows)).hex(),
    }
    if mutate is not None:
        mutate(envelope)
    directory = base / f"{name}-{version}.d"
    for path, data in (on_disk if on_disk is not None else files).items():
        target = directory / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
    signature = base / f"{name}-{version}.sig"
    signature.write_text(json.dumps(envelope, separators=(",", ":")), encoding="utf-8")
    return Release(name, version, directory, signature, files, envelope)


def key_file(base: Path, seed: int = 1, text: str | None = None) -> Path:
    path = base / f"key-{seed}.pub"
    path.write_text(text if text is not None else f"af-skill-key/1 ed25519 {public_key(seed_of(seed)).hex()}\n",
                    encoding="utf-8")
    return path


def user(binary: Path, home: Path, *args: str, cwd: Path | None = None, env: dict | None = None,
         timeout: int = 60) -> subprocess.CompletedProcess[str]:
    return ih.run(binary, "skill", "user", *args, cwd=cwd or home, home=home, extra_env=env, timeout=timeout)


def put(binary: Path, home: Path, release: Release, *, env: dict | None = None,
        cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
    return user(binary, home, "put", release.name, "--from", str(release.directory), "--signature",
                str(release.signature), env=env if env is not None else CI, cwd=cwd)


def state_root(home: Path) -> Path:
    return home / ".local" / "state" / "agent-flow"


def change(result: subprocess.CompletedProcess[str], code: int = 0) -> dict:
    assert result.returncode == code, result.stdout + result.stderr
    lines = result.stdout.splitlines()
    assert len(lines) == 1, result.stdout
    return json.loads(lines[0])


def record(home: Path) -> dict:
    return json.loads((state_root(home) / "skills-managed.json").read_text("utf-8"))


def tree_files(directory: Path) -> dict[str, bytes]:
    return {p.relative_to(directory).as_posix(): p.read_bytes() for p in sorted(directory.rglob("*")) if p.is_file()}


def leftovers(home: Path) -> list[str]:
    tmp = state_root(home) / "skills.tmp"
    return sorted(p.name for p in tmp.iterdir()) if tmp.exists() else []
