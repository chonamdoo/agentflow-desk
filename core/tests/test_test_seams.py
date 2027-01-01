"""Guard: the default binary has no test-seam reader (proposal `docs/design/proposals/managed-timeout-exit0.md`
§4.2.1, S2).

The managed worker time limit seam `AF_TEST_MANAGED_TIMEOUT_S` is compiled in only by the default-off `test-seams`
feature of af-cli. A default (release/production) build has no reader, so the variable name is not in the binary and an
environment that happens to carry it changes nothing. This test is always on and uses the default ``AF_BIN`` binary
(never ``AF_SEAM_BIN``): it fails when ``AF_BIN`` points at a feature build.
"""
from __future__ import annotations

from pathlib import Path

SEAMS = (
    "AF_TEST_MANAGED_TIMEOUT_S",
    "AF_TEST_FAULT",
    "AF_TEST_FAULT_LOG",
    "AF_TEST_CLOCK",
    "AF_TEST_IDENTITY",
    "AF_TEST_ID_SEED",
    "AF_TEST_LOCK_DEADLINE_S",
    "AF_TEST_DISABLE",
    "AF_TEST_BUDGET_PAUSE",
    "AF_TEST_COMMAND_FAULT",
    "AF_TEST_STALE_OWNER_START_DELTA",
    "AF_TEST_INSTALL_FAIL_AT",
    "AF_TEST_VERIFY_PRE_LOCK_BARRIER",
    "AF_TEST_VERIFY_PRE_INTEGRITY_BARRIER",
    "AF_TEST_VERIFY_RESERVATION_FAULT",
    "AF_TEST_BOOT_ID",
    "AF_TEST_REBOOT_SCOPE",
    "AF_TEST_LOGIN_SHELL_PATH",
    "AF_TEST_DIAG_MAX_RUN_EVENTS",
    "AF_TEST_DIAG_LOCK_TIMEOUT_MS",
    "AF_TEST_DIAG_BUDGET_MS",
    "AF_TEST_DIAG_FAULT",
    "AF_TEST_DIAG_SIGNAL",
)


def test_the_default_binary_has_no_managed_timeout_seam_reader(af_bin: Path):
    data = af_bin.read_bytes()
    found = [name for name in SEAMS if name.encode() in data]
    assert not found, (
        f"the default binary contains the test seam name(s) {found}: AF_BIN points at a feature build "
        "(--features af-cli/test-seams) or the default build has a seam reader. Point AF_BIN at a default build "
        "(`cargo build --release --locked --target x86_64-unknown-linux-musl`, no --features) and pass the feature "
        "build only as AF_SEAM_BIN."
    )
