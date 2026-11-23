import hashlib
import os
from pathlib import Path

import pytest

from .test_observe_gate import ENFORCE_COMPATIBILITY_SCENARIOS, _enforce_verify, harness


@pytest.mark.parametrize("scenario", ENFORCE_COMPATIBILITY_SCENARIOS)
def test_enforce_verify_bytes_match_1383c435(tmp_path: Path, scenario: str):
    baseline = os.environ.get("AF_K30_BASELINE_BIN")
    assert baseline, "set AF_K30_BASELINE_BIN to the af binary built from 1383c435"
    old_af = harness._require_executable(baseline, "AF_K30_BASELINE_BIN")
    af = harness.default_af_bin()
    assert hashlib.sha256(old_af.read_bytes()).digest() != hashlib.sha256(af.read_bytes()).digest()
    assert _enforce_verify(tmp_path, scenario, af, "current") == _enforce_verify(tmp_path, scenario, old_af, "legacy")
