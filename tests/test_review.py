from __future__ import annotations

from pathlib import Path

import pytest

from sandbox_helpers import Layout, shell

LIMIT = 1024
FLOOD = "i=0; while [ $i -lt 2000 ]; do printf 'fixture-output-line-%04d-padding-padding\\n' $i; i=$((i+1)); done"


@pytest.fixture
def layout(tmp_path: Path) -> Layout:
    return Layout.create(tmp_path)


@pytest.mark.parametrize("profile", ("reviewer", "verify"))
def test_output_limit_does_not_override_exit_status_or_timeout(af_bin: Path, layout: Layout, profile: str):
    """원장 #186 — 유지(출력 한계 초과 표시는 대기 루프가 판정한 returncode·timed_out을 덮지 않는다; v1 guard 없음 → v2 신규).

    Three runs with the same output limit: flood then exit 3, flood then hang
    past the timeout, and a quiet exit 0. The truncation flag is independent
    of the exit code and of ``timed_out``, captured output never exceeds the
    limit per stream, and a flooding process is not killed for its output.
    """
    flood_exit = shell(af_bin, profile, layout, f"{FLOOD}; {FLOOD} >&2; exit 3", timeout_ms=20000, output_limit=LIMIT)
    assert flood_exit["exit_code"] == 3
    assert flood_exit["signal"] is None
    assert flood_exit["timed_out"] is False
    assert flood_exit["output_truncated"] is True
    assert 0 < len(flood_exit["stdout"].encode()) <= LIMIT
    assert 0 < len(flood_exit["stderr"].encode()) <= LIMIT
    assert flood_exit["stdout"].startswith("fixture-output-line-0000")

    flood_hang = shell(af_bin, profile, layout, f"{FLOOD}; sleep 30", timeout_ms=1500, output_limit=LIMIT)
    assert flood_hang["timed_out"] is True
    assert flood_hang["exit_code"] is None
    assert flood_hang["signal"] == 15
    assert flood_hang["output_truncated"] is True

    quiet = shell(af_bin, profile, layout, "printf fixture-quiet; exit 0", timeout_ms=20000, output_limit=LIMIT)
    assert quiet["exit_code"] == 0
    assert quiet["timed_out"] is False
    assert quiet["output_truncated"] is False
    assert quiet["stdout"] == "fixture-quiet"
