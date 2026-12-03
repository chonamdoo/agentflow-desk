from __future__ import annotations

import hashlib
import json
import re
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


def _resolve_companion_files(benchmark_path: Path) -> list[Path]:
    resolved = benchmark_path.resolve()
    files = [resolved]
    try:
        payload = json.loads(resolved.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return files
    if isinstance(payload, dict):
        companion_entries = payload.get("sealed_files", [])
        if isinstance(companion_entries, list):
            for entry in companion_entries:
                if isinstance(entry, str) and entry.strip():
                    files.append((resolved.parent / entry).resolve())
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
) -> BenchmarkSeal:
    resolved_benchmark = benchmark_path.resolve()
    if not resolved_benchmark.is_file():
        raise BenchmarkTamperedError(
            resolved_benchmark, "existing_file", "missing", "benchmark_file_missing"
        )
    digest = sha256_file(resolved_benchmark)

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

    if resolved_manifest is not None:
        expected = read_seal_file(resolved_manifest)
        if expected != digest:
            raise BenchmarkTamperedError(
                resolved_benchmark, expected, digest, "seal_manifest_mismatch"
            )

    companions = _resolve_companion_files(resolved_benchmark)
    file_digests: list[tuple[str, str]] = []
    for path in companions:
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


def build_layer2_pass_receipt(
    skill_path: Path,
    holdout_suite_path: Path,
    repo_root: Path,
    eval_report: dict[str, Any],
    seal: BenchmarkSeal,
) -> dict[str, Any]:
    if is_inside_directory(holdout_suite_path, repo_root):
        raise HoldoutBoundaryError(
            f"Layer-2 sealed holdout suite must live outside git working tree: {holdout_suite_path}"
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
