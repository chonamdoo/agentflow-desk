#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
CI_SCRIPT="${REPO_ROOT}/tools/check-server-integration-ci.sh"
SHARDS_FILE="${REPO_ROOT}/tools/server-integration-ci-shards.txt"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/af-ci76-s3-smoke.XXXXXX")"
cleanup() {
  rm -rf "${TMP_DIR}"
}
trap cleanup EXIT

bash -n "${CI_SCRIPT}"
bash "${CI_SCRIPT}" --check-only

MISSING_SHARDS="${TMP_DIR}/shards-missing.txt"
sed '$d' "${SHARDS_FILE}" > "${MISSING_SHARDS}"
set +e
OUT_MISSING="$(bash "${CI_SCRIPT}" --check-only --shards-file "${MISSING_SHARDS}" 2>&1)"
RC_MISSING=$?
set -e
[[ "${RC_MISSING}" -ne 0 ]] || { echo "ERROR: expected missing-target mutation to fail" >&2; exit 1; }
printf '%s\n' "${OUT_MISSING}" | grep -q "unlisted integration test target"

DUP_SHARDS="${TMP_DIR}/shards-dup.txt"
cp "${SHARDS_FILE}" "${DUP_SHARDS}"
head -n 1 "${SHARDS_FILE}" >> "${DUP_SHARDS}"
set +e
OUT_DUP="$(bash "${CI_SCRIPT}" --check-only --shards-file "${DUP_SHARDS}" 2>&1)"
RC_DUP=$?
set -e
[[ "${RC_DUP}" -ne 0 ]] || { echo "ERROR: expected duplicate-target mutation to fail" >&2; exit 1; }
printf '%s\n' "${OUT_DUP}" | grep -q "duplicate target"

STALE_SHARDS="${TMP_DIR}/shards-stale.txt"
cp "${SHARDS_FILE}" "${STALE_SHARDS}"
printf 'shard-3\tserver-rs/Cargo.toml\taf-desk-server\tci76_nonexistent_test_bin\t-\n' >> "${STALE_SHARDS}"
set +e
OUT_STALE="$(bash "${CI_SCRIPT}" --check-only --shards-file "${STALE_SHARDS}" 2>&1)"
RC_STALE=$?
set -e
[[ "${RC_STALE}" -ne 0 ]] || { echo "ERROR: expected stale-target mutation to fail" >&2; exit 1; }
printf '%s\n' "${OUT_STALE}" | grep -q "stale target"

NOFEAT_SHARDS="${TMP_DIR}/shards-nofeat.txt"
sed 's/\tskills-sync$/\t-/' "${SHARDS_FILE}" > "${NOFEAT_SHARDS}"
set +e
OUT_NOFEAT="$(bash "${CI_SCRIPT}" --check-only --shards-file "${NOFEAT_SHARDS}" 2>&1)"
RC_NOFEAT=$?
set -e
[[ "${RC_NOFEAT}" -ne 0 ]] || { echo "ERROR: expected missing-required-feature mutation to fail" >&2; exit 1; }
printf '%s\n' "${OUT_NOFEAT}" | grep -q "requires feature 'skills-sync'"

echo "ci76-s3-smoke PASS: positive=ok mutations=4/4 (missing=${RC_MISSING}, dup=${RC_DUP}, stale=${RC_STALE}, nofeat=${RC_NOFEAT})"
