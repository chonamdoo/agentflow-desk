"""The C-skill manifest (`evals/skills/manifest.json`, design §17 C-skill host·모델).

The manifest pins everything a run's result depends on. A run whose
observed host, model or treatment differs from the pin is `inconclusive`
(never a pass or fail), and no fallback is allowed.
"""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

SCHEMA = 1
REQUIRED = {
    "schema": int,
    "stage": str,                 # "P" (pilot, dev set) | "C" (confirmatory, sealed set)
    "host": dict,                 # {name, version, binary_sha256, auto_update}
    "model": dict,                # {requested, effort, max_turns, permission_mode}
    "treatment_digest": str,      # skills · hooks · composition of the on arm
    "pricing_digest": str,        # pricing.json used for "API list price" estimates
    "budget": dict,               # {job_cap_usd, run_cap_usd, wall_minutes}
    "corpus_digest": str,         # sha256 of the corpus manifest of this stage's set
    "analysis_digest": str,       # sha256 of harness/{stats,decide}.py at registration
    "arms": list,                 # ["on", "native", "off"]
    "strata": list,               # ["S1", "S2", "S3", "S4"]
}
HOST_KEYS = {"name", "version", "binary_sha256", "auto_update"}
MODEL_KEYS = {"requested", "effort", "max_turns", "permission_mode"}
BUDGET_KEYS = {"job_cap_usd", "run_cap_usd", "wall_minutes"}
ARMS = ["on", "native", "off"]


class ManifestError(ValueError):
    pass


def load(path: Path) -> dict:
    data = json.loads(path.read_text(encoding="utf-8"))
    validate(data)
    return data


def validate(data: dict) -> None:
    unknown = set(data) - set(REQUIRED)
    if unknown:
        raise ManifestError(f"unknown keys: {sorted(unknown)}")
    for key, kind in REQUIRED.items():
        if key not in data:
            raise ManifestError(f"missing key: {key}")
        if not isinstance(data[key], kind) or isinstance(data[key], bool) and kind is int:
            raise ManifestError(f"{key} must be {kind.__name__}")
    if data["schema"] != SCHEMA:
        raise ManifestError(f"schema {data['schema']} is not {SCHEMA}")
    if data["stage"] not in ("P", "C"):
        raise ManifestError("stage must be P or C")
    for key, keys in (("host", HOST_KEYS), ("model", MODEL_KEYS), ("budget", BUDGET_KEYS)):
        if set(data[key]) != keys:
            raise ManifestError(f"{key} keys must be exactly {sorted(keys)}")
    if data["host"]["auto_update"] is not False:
        raise ManifestError("host.auto_update must be false (a version drift invalidates the run)")
    if data["arms"] != ARMS:
        raise ManifestError(f"arms must be {ARMS}")
    b = data["budget"]
    if not (0 < b["run_cap_usd"] <= b["job_cap_usd"]) or b["wall_minutes"] <= 0:
        raise ManifestError("budget caps must be positive and run cap ≤ job cap")
    for key in ("treatment_digest", "pricing_digest", "corpus_digest", "analysis_digest"):
        value = data[key]
        if len(value) != 64 or any(ch not in "0123456789abcdef" for ch in value):
            raise ManifestError(f"{key} must be a sha256 hex digest")


def drift(manifest: dict, observed: dict, *, arm: str = "on") -> list[str]:
    """What a run observed that differs from the pin (empty = none).

    `observed` carries `host_version`, `host_binary_sha256`,
    `model_observed`, `treatment_digest` (the digest the on arm's af run
    really pinned; a missing one is drift), `fallback_used`. Only the on
    arm has a treatment to compare."""
    out = []
    if observed.get("host_version") != manifest["host"]["version"]:
        out.append("host_version")
    if observed.get("host_binary_sha256") != manifest["host"]["binary_sha256"]:
        out.append("host_binary_sha256")
    if observed.get("model_observed") != manifest["model"]["requested"]:
        out.append("model_observed")
    # Stage P pins the treatment per task (each task has its own skill): a
    # pin of None leaves the per-run treatment to the result record.
    if arm == "on" and manifest.get("treatment_digest") is not None \
            and observed.get("treatment_digest") != manifest["treatment_digest"]:
        out.append("treatment_digest")
    if observed.get("fallback_used"):
        out.append("fallback_used")
    return out


def analysis_digest(harness_dir: Path) -> str:
    """sha256 over the analysis code that decides the result."""
    h = hashlib.sha256()
    for name in ("stats.py", "decide.py"):
        h.update(name.encode() + b"\0" + (harness_dir / name).read_bytes() + b"\0")
    return h.hexdigest()
