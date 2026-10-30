"""The dev corpus declarations (design §17 C-skill 코퍼스): `meta.json` per
task names its stratum and small-task label; the Stage P plan is derived
from them alone (no post-hoc task choice, §33.5)."""

from __future__ import annotations

import json
from pathlib import Path

from . import oracle

STRATA = ("S1", "S2", "S3", "S4")


def meta(task: str, split: str = "dev") -> dict:
    return json.loads((oracle.task_dir(task, split) / "meta.json").read_text(encoding="utf-8"))


def tasks(split: str = "dev") -> list[str]:
    root = oracle.root(split) / "corpus" / split
    return sorted(p.name for p in root.iterdir() if p.is_dir()) if root.is_dir() else []


def skill_bytes(task: str, split: str = "dev") -> int:
    skill = oracle.task_dir(task, split) / "skill"
    return sum(p.stat().st_size for p in skill.rglob("*.md") if p.is_file())


def plan(split: str = "dev") -> list[tuple[str, str]]:
    entries = [(t, meta(t, split)["stratum"]) for t in tasks(split)]
    return sorted(((t, s) for t, s in entries if s in STRATA), key=lambda e: (e[1], e[0]))


# --- the sealed set's integrity (design §17 Stage C v2 6·9) -----------------------------

def _tree_digest(root: Path, *dirs: Path) -> str:
    """The per-task digest of the sealing tool (`tools-manifest.py` of the
    private evals repo): sorted (path relative to the sealed root, sha256)
    over the task's corpus and oracle trees, `__pycache__` left out."""
    import hashlib
    h = hashlib.sha256()
    for d in dirs:
        for p in sorted(x for x in d.rglob("*") if x.is_file() and "__pycache__" not in x.parts):
            h.update(p.relative_to(root).as_posix().encode() + b"\0" + hashlib.sha256(p.read_bytes()).digest())
    return h.hexdigest()


def sealed_digest(root: Path) -> dict:
    """`corpus_sha256` recomputed from the sealed root's trees, beside what
    its `MANIFEST.json` states (the two must agree, and agree with the
    registered value)."""
    import hashlib
    corpus_root = root / "corpus" / "sealed"
    per_task = {d.name: _tree_digest(root, d, root / "oracle" / d.name)
                for d in sorted(corpus_root.iterdir()) if d.is_dir()} if corpus_root.is_dir() else {}
    h = hashlib.sha256()
    for task, digest in per_task.items():
        h.update(f"{task}\0{digest}\n".encode())
    manifest_path = root / "MANIFEST.json"
    stated = json.loads(manifest_path.read_text(encoding="utf-8")).get("corpus_sha256") \
        if manifest_path.is_file() else None
    return {"computed": h.hexdigest(), "manifest": stated, "tasks": len(per_task)}


def sealed_commit(root: Path) -> dict:
    """The commit the sealed root is checked out at, and whether its tree is
    clean (an uncommitted change is not the sealed set)."""
    import subprocess
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C", "GIT_CONFIG_NOSYSTEM": "1", "HOME": "/nonexistent"}
    head = subprocess.run(["git", "-C", str(root), "rev-parse", "HEAD"], capture_output=True, text=True, env=env)
    status = subprocess.run(["git", "-C", str(root), "status", "--porcelain", "--", "."], capture_output=True,
                            text=True, env=env)
    return {"commit": head.stdout.strip() if head.returncode == 0 else None,
            "clean": head.returncode == 0 and status.returncode == 0 and not status.stdout.strip()}


def check_sealed(root: Path, pins: dict) -> list[str]:
    """What does not match the registered sealed pins (empty = the set is
    the registered one): `corpus_sha256` (computed and stated) and
    `sealed_commit` with a clean tree."""
    problems = []
    digest = sealed_digest(root)
    if digest["manifest"] != digest["computed"]:
        problems.append(f"corpus_sha256: MANIFEST.json states {digest['manifest']}, the trees give {digest['computed']}")
    if pins.get("corpus_sha256") != digest["computed"]:
        problems.append(f"corpus_sha256: {digest['computed']} is not the registered {pins.get('corpus_sha256')}")
    commit = sealed_commit(root)
    if pins.get("sealed_commit") != commit["commit"]:
        problems.append(f"sealed_commit: {commit['commit']} is not the registered {pins.get('sealed_commit')}")
    if not commit["clean"]:
        problems.append("sealed_commit: the sealed root has uncommitted changes")
    return problems
