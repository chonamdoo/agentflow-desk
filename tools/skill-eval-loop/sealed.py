from __future__ import annotations

import hashlib
import json
import os
import re
import subprocess
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from .constants import RECEIPT_SCHEMA_VERSION
from .skill_bundle import load_skill_bundle

SHA256_HEX_RE = re.compile(r"^[0-9a-f]{64}$")


class BenchmarkTamperedError(RuntimeError):
    def __init__(self, path: Path, expected: str, actual: str, reason: str) -> None:
        self.path = path
        self.expected = expected
        self.actual = actual
        self.reason = reason
        super().__init__(
            f"benchmark_tampered ({reason}): {path} expected={expected} actual={actual}"
        )


class HoldoutBoundaryError(ValueError):
    pass


@dataclass(frozen=True)
class BenchmarkSeal:
    benchmark_path: Path
    manifest_path: Path | None
    digest_sha256: str
    file_digests: tuple[tuple[str, str], ...]
    benchmark_doc: dict[str, Any]


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    hasher = hashlib.sha256()
    with path.open("rb") as handle:
        while True:
            chunk = handle.read(65536)
            if not chunk:
                break
            hasher.update(chunk)
    return hasher.hexdigest()


def default_seal_path(benchmark_path: Path) -> Path:
    return benchmark_path.with_name(f"{benchmark_path.name}.sha256")


def read_seal_file(seal_path: Path) -> str:
    raw = seal_path.read_text(encoding="utf-8").strip()
    if not raw:
        raise BenchmarkTamperedError(seal_path, "non-empty sha256", "", "empty_seal_manifest")
    first_token = raw.splitlines()[0].strip().split()[0].lower()
    if not SHA256_HEX_RE.match(first_token):
        raise BenchmarkTamperedError(
            seal_path, "64-char hex sha256", first_token, "malformed_seal_manifest"
        )
    return first_token


def write_seal_file(benchmark_path: Path, seal_path: Path | None = None) -> tuple[Path, str]:
    resolved_benchmark = benchmark_path.resolve()
    digest = sha256_file(resolved_benchmark)
    target = seal_path.resolve() if seal_path is not None else default_seal_path(resolved_benchmark)
    target.write_text(f"{digest}  {resolved_benchmark.name}\n", encoding="utf-8")
    return (target, digest)


def _resolve_companion_files(benchmark_path: Path, payload: dict[str, Any]) -> list[Path]:
    resolved = benchmark_path.resolve()
    base_dir = resolved.parent
    files = [resolved]
    companion_entries = payload.get("sealed_files", [])
    if isinstance(companion_entries, list):
        for entry in companion_entries:
            if not isinstance(entry, str) or not entry.strip():
                continue
            raw_entry = Path(entry)
            if raw_entry.is_absolute():
                raise BenchmarkTamperedError(
                    resolved, "relative_companion_path", entry, "absolute_companion_path_forbidden"
                )
            candidate = (base_dir / raw_entry).resolve()
            if not is_inside_directory(candidate, base_dir):
                raise BenchmarkTamperedError(
                    resolved, str(base_dir), str(candidate), "companion_path_escapes_benchmark_dir"
                )
            files.append(candidate)
    deduped: list[Path] = []
    seen: set[Path] = set()
    for path in sorted(files):
        if path not in seen:
            seen.add(path)
            deduped.append(path)
    return deduped


def capture_benchmark_seal(
    benchmark_path: Path,
    manifest_path: Path | None = None,
    *,
    require_manifest: bool = True,
) -> BenchmarkSeal:
    resolved_benchmark = benchmark_path.resolve()
    if not resolved_benchmark.is_file():
        raise BenchmarkTamperedError(
            resolved_benchmark, "existing_file", "missing", "benchmark_file_missing"
        )
    raw_bytes = resolved_benchmark.read_bytes()
    digest = sha256_bytes(raw_bytes)

    resolved_manifest: Path | None = None
    if manifest_path is not None:
        resolved_manifest = manifest_path.resolve()
        if not resolved_manifest.is_file():
            raise BenchmarkTamperedError(
                resolved_manifest, "existing_seal_manifest", "missing", "seal_manifest_missing"
            )
    else:
        candidate_manifest = default_seal_path(resolved_benchmark)
        if candidate_manifest.is_file():
            resolved_manifest = candidate_manifest
        elif require_manifest:
            raise BenchmarkTamperedError(
                candidate_manifest, "existing_seal_manifest", "missing", "seal_manifest_missing"
            )

    if resolved_manifest is not None:
        expected = read_seal_file(resolved_manifest)
        if expected != digest:
            raise BenchmarkTamperedError(
                resolved_benchmark, expected, digest, "seal_manifest_mismatch"
            )

    try:
        parsed_doc = json.loads(raw_bytes.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise BenchmarkTamperedError(
            resolved_benchmark, "valid_json_object", str(exc), "benchmark_malformed_json"
        ) from exc
    if not isinstance(parsed_doc, dict):
        raise BenchmarkTamperedError(
            resolved_benchmark, "json_object", type(parsed_doc).__name__, "benchmark_not_object"
        )

    companions = _resolve_companion_files(resolved_benchmark, parsed_doc)
    file_digests: list[tuple[str, str]] = []
    for path in companions:
        if path == resolved_benchmark:
            file_digests.append((str(path), digest))
            continue
        if not path.is_file():
            raise BenchmarkTamperedError(
                path, "existing_companion_file", "missing", "sealed_companion_missing"
            )
        file_digests.append((str(path), sha256_file(path)))

    return BenchmarkSeal(
        benchmark_path=resolved_benchmark,
        manifest_path=resolved_manifest,
        digest_sha256=digest,
        file_digests=tuple(file_digests),
        benchmark_doc=parsed_doc,
    )


def verify_benchmark_seal(seal: BenchmarkSeal) -> str:
    if not seal.benchmark_path.is_file():
        raise BenchmarkTamperedError(
            seal.benchmark_path, seal.digest_sha256, "missing", "benchmark_deleted_mid_loop"
        )
    current_digest = sha256_file(seal.benchmark_path)
    if current_digest != seal.digest_sha256:
        raise BenchmarkTamperedError(
            seal.benchmark_path, seal.digest_sha256, current_digest, "benchmark_modified_mid_loop"
        )
    if seal.manifest_path is not None:
        if not seal.manifest_path.is_file():
            raise BenchmarkTamperedError(
                seal.manifest_path,
                seal.digest_sha256,
                "missing",
                "seal_manifest_deleted_mid_loop",
            )
        manifest_digest = read_seal_file(seal.manifest_path)
        if manifest_digest != seal.digest_sha256:
            raise BenchmarkTamperedError(
                seal.manifest_path,
                seal.digest_sha256,
                manifest_digest,
                "seal_manifest_modified_mid_loop",
            )
    for raw_path, expected_digest in seal.file_digests:
        path = Path(raw_path)
        if not path.is_file():
            raise BenchmarkTamperedError(
                path, expected_digest, "missing", "sealed_companion_deleted_mid_loop"
            )
        actual_digest = sha256_file(path)
        if actual_digest != expected_digest:
            raise BenchmarkTamperedError(
                path, expected_digest, actual_digest, "sealed_companion_modified_mid_loop"
            )
    return current_digest


def is_inside_directory(target_path: Path, directory_path: Path) -> bool:
    resolved_target = target_path.resolve()
    resolved_dir = directory_path.resolve()
    try:
        resolved_target.relative_to(resolved_dir)
        return True
    except ValueError:
        return False


def derive_harness_repo_root() -> Path:
    return Path(__file__).resolve().parent.parent.parent


GIT_ENV_SCRUB_KEYS = (
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_CEILING_DIRECTORIES",
    "GIT_DISCOVERY_ACROSS_FILESYSTEM",
)


def find_git_toplevel(target_path: Path) -> Path | None:
    resolved = target_path.resolve()
    probe_dir = resolved if resolved.is_dir() else resolved.parent
    while not probe_dir.exists() and probe_dir != probe_dir.parent:
        probe_dir = probe_dir.parent
    if not probe_dir.is_dir():
        raise HoldoutBoundaryError(
            f"Unable to locate existing parent directory for holdout boundary check: {target_path}"
        )
    env = {k: v for k, v in os.environ.items() if k not in GIT_ENV_SCRUB_KEYS}
    env["LC_ALL"] = "C"
    try:
        proc = subprocess.run(
            ["git", "-C", str(probe_dir), "rev-parse", "--show-toplevel"],
            env=env,
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise HoldoutBoundaryError(
            f"Fail-closed git boundary probe error for {target_path}: {exc}"
        ) from exc
    if proc.returncode != 0:
        if "not a git repository" in proc.stderr.lower():
            return None
        raise HoldoutBoundaryError(
            f"Fail-closed git boundary probe failed (rc={proc.returncode}) for {target_path}: {proc.stderr.strip()}"
        )
    top = proc.stdout.strip()
    if not top:
        raise HoldoutBoundaryError(
            f"Fail-closed git boundary probe returned empty toplevel for {target_path}"
        )
    return Path(top).resolve()


def validate_external_holdout_path(
    holdout_suite_path: Path,
    extra_repo_root: Path | None = None,
) -> None:
    resolved_holdout = holdout_suite_path.resolve()
    canonical_root = derive_harness_repo_root()
    if is_inside_directory(resolved_holdout, canonical_root):
        raise HoldoutBoundaryError(
            f"Layer-2 sealed holdout suite must live outside harness repo root: {resolved_holdout}"
        )
    if extra_repo_root is not None and is_inside_directory(resolved_holdout, extra_repo_root):
        raise HoldoutBoundaryError(
            f"Layer-2 sealed holdout suite must live outside repo root: {resolved_holdout}"
        )
    git_top = find_git_toplevel(resolved_holdout)
    if git_top is not None:
        raise HoldoutBoundaryError(
            f"Layer-2 sealed holdout suite must live outside any git worktree ({git_top}): {resolved_holdout}"
        )


def build_layer2_pass_receipt(
    skill_path: Path,
    holdout_suite_path: Path,
    repo_root: Path | None,
    eval_report: dict[str, Any],
    seal: BenchmarkSeal,
) -> dict[str, Any]:
    validate_external_holdout_path(holdout_suite_path, extra_repo_root=repo_root)
    if seal.manifest_path is None:
        raise BenchmarkTamperedError(
            default_seal_path(holdout_suite_path),
            "existing_seal_manifest",
            "missing",
            "seal_manifest_missing",
        )
    verify_benchmark_seal(seal)
    if not eval_report.get("passed", False):
        raise ValueError("Cannot emit Layer-2 pass receipt when holdout evaluation failed")
    bundle = load_skill_bundle(skill_path)
    return {
        "schemaVersion": RECEIPT_SCHEMA_VERSION,
        "skillId": bundle.name,
        "version": bundle.version,
        "bundleSha256": bundle.bundle_sha256,
        "sealedSuiteSha256": seal.digest_sha256,
        "score": eval_report["score"],
        "totalChecks": eval_report["totalChecks"],
        "passedChecks": eval_report["passedChecks"],
        "passedAt": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }
