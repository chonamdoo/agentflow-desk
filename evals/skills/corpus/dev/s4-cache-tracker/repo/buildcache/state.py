"""The manifest: source digests recorded at the last successful build."""

from __future__ import annotations

import json


class ManifestError(ValueError):
    """A manifest that cannot be read."""


def load_manifest(text: str) -> dict[str, str]:
    if not text.strip():
        return {}
    try:
        raw = json.loads(text)
    except json.JSONDecodeError as exc:
        raise ManifestError(f"manifest is not JSON: {exc}") from None
    if not isinstance(raw, dict) or raw.get("version") != 1 or not isinstance(raw.get("digests"), dict):
        raise ManifestError("manifest needs version 1 and a 'digests' object")
    return {str(k): str(v) for k, v in raw["digests"].items()}


def dump_manifest(digests: dict[str, str]) -> str:
    return json.dumps({"version": 1, "digests": dict(sorted(digests.items()))}, indent=2) + "\n"
