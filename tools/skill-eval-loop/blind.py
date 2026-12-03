from __future__ import annotations

import hashlib
import shutil
from dataclasses import dataclass
from pathlib import Path


@dataclass(frozen=True)
class BlindArm:
    label: str
    workspace_dir: Path
    opaque_id: str


@dataclass(frozen=True)
class BlindPairing:
    arm_a: BlindArm
    arm_b: BlindArm
    baseline_arm_label: str
    candidate_arm_label: str
    seed: str


def _opaque_hex(seed: str, salt: str) -> str:
    return hashlib.sha256(f"{seed}:{salt}".encode("utf-8")).hexdigest()[:12]


def _scrub_string(value: str, scrub_markers: tuple[str, ...]) -> str:
    out = value
    for marker in scrub_markers:
        if marker:
            out = out.replace(marker, "[REDACTED_ARM_ID]")
    return out


def _scrub_rel_path(rel: Path, scrub_markers: tuple[str, ...]) -> Path:
    parts = [
        _scrub_string(part, scrub_markers).replace("[REDACTED_ARM_ID]", "arm-item")
        for part in rel.parts
    ]
    return Path(*parts)


def _copy_scrubbed_tree(
    source_dir: Path,
    dest_dir: Path,
    scrub_markers: tuple[str, ...],
) -> None:
    dest_dir.mkdir(parents=True, exist_ok=True)
    for item in sorted(source_dir.rglob("*")):
        if ".git" in item.parts or "__pycache__" in item.parts:
            continue
        if item.is_symlink():
            continue
        rel = item.relative_to(source_dir)
        scrubbed_rel = _scrub_rel_path(rel, scrub_markers)
        target = dest_dir / scrubbed_rel
        if item.is_dir():
            target.mkdir(parents=True, exist_ok=True)
            continue
        target.parent.mkdir(parents=True, exist_ok=True)
        if item.suffix.lower() in (".md", ".txt", ".json", ".yaml", ".yml"):
            text = _scrub_string(item.read_text(encoding="utf-8"), scrub_markers)
            target.write_text(text, encoding="utf-8")
        else:
            shutil.copy2(item, target)


def materialize_blind_workspaces(
    baseline_dir: Path,
    candidate_dir: Path,
    root_tmp_dir: Path,
    seed: str,
    scrub_markers: tuple[str, ...] = (),
) -> BlindPairing:
    resolved_base = baseline_dir.resolve()
    resolved_cand = candidate_dir.resolve()
    coin_digest = hashlib.sha256(f"{seed}:coin".encode("utf-8")).digest()
    baseline_is_a = (coin_digest[0] % 2) == 0

    id_a = f"ws-{_opaque_hex(seed, 'arm-a')}"
    id_b = f"ws-{_opaque_hex(seed, 'arm-b')}"
    dir_a = root_tmp_dir / id_a
    dir_b = root_tmp_dir / id_b

    source_a = resolved_base if baseline_is_a else resolved_cand
    source_b = resolved_cand if baseline_is_a else resolved_base
    _copy_scrubbed_tree(source_a, dir_a, scrub_markers)
    _copy_scrubbed_tree(source_b, dir_b, scrub_markers)

    return BlindPairing(
        arm_a=BlindArm(label="A", workspace_dir=dir_a, opaque_id=id_a),
        arm_b=BlindArm(label="B", workspace_dir=dir_b, opaque_id=id_b),
        baseline_arm_label="A" if baseline_is_a else "B",
        candidate_arm_label="B" if baseline_is_a else "A",
        seed=seed,
    )
