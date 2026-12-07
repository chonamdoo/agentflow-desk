#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
CI_SCRIPT="${REPO_ROOT}/tools/check-server-integration-ci.sh"
SHARDS_FILE="${REPO_ROOT}/tools/server-integration-ci-shards.txt"
ADR_SCRIPT="${REPO_ROOT}/tools/check-adr-ci.sh"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/af-ci76-s3-v2-smoke.XXXXXX")"
trap 'rm -rf "${TMP_DIR}"' EXIT

run_fail() {
  local tag="$1" pattern="$2"
  shift 2
  set +e
  local out rc
  out="$(bash "${CI_SCRIPT}" --check-only "$@" 2>&1)"
  rc=$?
  set -e
  [[ "${rc}" -ne 0 ]] || { echo "ERROR: expected ${tag} mutation to fail" >&2; exit 1; }
  grep -Fq "${pattern}" <<<"${out}" || { echo "ERROR: ${tag} missing '${pattern}'" >&2; exit 1; }
  printf '%s' "${rc}"
}

bash -n "${CI_SCRIPT}"
bash "${CI_SCRIPT}" --check-only

MISSING_SHARDS="${TMP_DIR}/shards-missing.txt"
sed '$d' "${SHARDS_FILE}" > "${MISSING_SHARDS}"
RC_MISSING="$(run_fail missing "unlisted integration test target" --shards-file "${MISSING_SHARDS}")"

DUP_SHARDS="${TMP_DIR}/shards-dup.txt"
cp "${SHARDS_FILE}" "${DUP_SHARDS}"
head -n 1 "${SHARDS_FILE}" >> "${DUP_SHARDS}"
RC_DUP="$(run_fail dup "duplicate target" --shards-file "${DUP_SHARDS}")"

STALE_SHARDS="${TMP_DIR}/shards-stale.txt"
cp "${SHARDS_FILE}" "${STALE_SHARDS}"
printf 'shard-3\tserver-rs/Cargo.toml\taf-desk-server\tci76_nonexistent_test_bin\t-\n' >> "${STALE_SHARDS}"
RC_STALE="$(run_fail stale "stale target" --shards-file "${STALE_SHARDS}")"

NOFEAT_SHARDS="${TMP_DIR}/shards-nofeat.txt"
sed 's/\tskills-sync$/\t-/' "${SHARDS_FILE}" > "${NOFEAT_SHARDS}"
RC_NOFEAT="$(run_fail nofeat "requires features 'skills-sync'" --shards-file "${NOFEAT_SHARDS}")"

BOGUS_FEAT_SHARDS="${TMP_DIR}/shards-bogusfeat.txt"
sed 's/\thost_cli\t-$/\thost_cli\tnonexistent-bogus-feature/' "${SHARDS_FILE}" > "${BOGUS_FEAT_SHARDS}"
RC_BOGUS_FEAT="$(run_fail bogus_feat "requires features '-'" --shards-file "${BOGUS_FEAT_SHARDS}")"

EMPTY_SHARDS="${TMP_DIR}/shards-empty.txt"
sed 's/^shard-2\t/shard-1\t/' "${SHARDS_FILE}" > "${EMPTY_SHARDS}"
RC_EMPTY="$(run_fail empty "empty shard bucket 'shard-2'" --shards-file "${EMPTY_SHARDS}")"

CI1_DROPPED="${TMP_DIR}/adr-ci-dropped.sh"
sed '/cargo test.*af-provider-exec/d' "${ADR_SCRIPT}" > "${CI1_DROPPED}"
RC_CI1_DROP="$(run_fail ci1_drop "not executed by an active integration cargo test" --adr-ci-script "${CI1_DROPPED}")"

CI1_LIBONLY="${TMP_DIR}/adr-ci-libonly.sh"
sed 's/\(cargo test.*-p af-adr-lint\)/\1 --lib/' "${ADR_SCRIPT}" > "${CI1_LIBONLY}"
RC_CI1_LIB="$(run_fail ci1_lib "not executed by an active integration cargo test" --adr-ci-script "${CI1_LIBONLY}")"

CI1_MANIFEST="${TMP_DIR}/adr-ci-manifest.sh"
sed '/-p af-provider-exec/s|REPO_ROOT/Cargo\.toml|REPO_ROOT/server-rs/Cargo.toml|' "${ADR_SCRIPT}" > "${CI1_MANIFEST}"
RC_CI1_MANIFEST="$(run_fail ci1_manifest "not executed by an active integration cargo test" --adr-ci-script "${CI1_MANIFEST}")"

CI1_NARROW="${TMP_DIR}/adr-ci-narrow.sh"
sed 's/\(cargo test.*-p af-adr-lint\)/\1 --test adr_lint/' "${ADR_SCRIPT}" > "${CI1_NARROW}"
RC_CI1_NARROW="$(run_fail ci1_narrow "not executed by an active integration cargo test" --adr-ci-script "${CI1_NARROW}")"

CI1_POS_FILTER="${TMP_DIR}/adr-ci-pos-filter.sh"
sed 's/\(cargo test.*-p af-adr-lint\)/\1 ci76_nonexistent_test_filter/' "${ADR_SCRIPT}" > "${CI1_POS_FILTER}"
RC_CI1_POS_FILTER="$(run_fail ci1_pos_filter "not executed by an active integration cargo test" --adr-ci-script "${CI1_POS_FILTER}")"

CI1_DASH_FILTER="${TMP_DIR}/adr-ci-dash-filter.sh"
sed 's/\(cargo test.*-p af-adr-lint\)/\1 -- ci76_nonexistent_test_filter/' "${ADR_SCRIPT}" > "${CI1_DASH_FILTER}"
RC_CI1_DASH_FILTER="$(run_fail ci1_dash_filter "not executed by an active integration cargo test" --adr-ci-script "${CI1_DASH_FILTER}")"

CI1_SKIP="${TMP_DIR}/adr-ci-skip.sh"
sed 's/\(cargo test.*-p af-adr-lint\)/\1 -- --skip adr/' "${ADR_SCRIPT}" > "${CI1_SKIP}"
RC_CI1_SKIP="$(run_fail ci1_skip "not executed by an active integration cargo test" --adr-ci-script "${CI1_SKIP}")"

CI1_SKIP_EQ="${TMP_DIR}/adr-ci-skip-eq.sh"
sed 's/\(cargo test.*-p af-adr-lint\)/\1 -- --skip=adr/' "${ADR_SCRIPT}" > "${CI1_SKIP_EQ}"
RC_CI1_SKIP_EQ="$(run_fail ci1_skip_eq "not executed by an active integration cargo test" --adr-ci-script "${CI1_SKIP_EQ}")"

CI1_IGNORED="${TMP_DIR}/adr-ci-ignored.sh"
sed 's/\(cargo test.*-p af-adr-lint\)/\1 -- --ignored/' "${ADR_SCRIPT}" > "${CI1_IGNORED}"
RC_CI1_IGNORED="$(run_fail ci1_ignored "not executed by an active integration cargo test" --adr-ci-script "${CI1_IGNORED}")"

CI1_INCLUDE_IGNORED="${TMP_DIR}/adr-ci-include-ignored.sh"
sed 's/\(cargo test.*-p af-adr-lint\)/\1 -- --include-ignored/' "${ADR_SCRIPT}" > "${CI1_INCLUDE_IGNORED}"
RC_CI1_INCLUDE_IGNORED="$(run_fail ci1_include_ignored "not executed by an active integration cargo test" --adr-ci-script "${CI1_INCLUDE_IGNORED}")"

CI1_LIST="${TMP_DIR}/adr-ci-list.sh"
sed 's/\(cargo test.*-p af-adr-lint\)/\1 -- --list/' "${ADR_SCRIPT}" > "${CI1_LIST}"
RC_CI1_LIST="$(run_fail ci1_list "not executed by an active integration cargo test" --adr-ci-script "${CI1_LIST}")"

CI1_EXACT="${TMP_DIR}/adr-ci-exact.sh"
sed 's/\(cargo test.*-p af-adr-lint\)/\1 -- --exact/' "${ADR_SCRIPT}" > "${CI1_EXACT}"
RC_CI1_EXACT="$(run_fail ci1_exact "not executed by an active integration cargo test" --adr-ci-script "${CI1_EXACT}")"

CI1_ENV_EXP="${TMP_DIR}/adr-ci-env-exp.sh"
sed 's/\(cargo test.*-p af-adr-lint\)/\1 --color $EXTRA/' "${ADR_SCRIPT}" > "${CI1_ENV_EXP}"
RC_CI1_ENV_EXP="$(run_fail ci1_env_exp "not executed by an active integration cargo test" --adr-ci-script "${CI1_ENV_EXP}")"

echo "ci76-s3-v2-smoke PASS: positive=ok mutations=19/19 (missing=${RC_MISSING}, dup=${RC_DUP}, stale=${RC_STALE}, nofeat=${RC_NOFEAT}, bogus_feat=${RC_BOGUS_FEAT}, empty=${RC_EMPTY}, ci1_drop=${RC_CI1_DROP}, ci1_lib=${RC_CI1_LIB}, ci1_manifest=${RC_CI1_MANIFEST}, ci1_narrow=${RC_CI1_NARROW}, pos_filter=${RC_CI1_POS_FILTER}, dash_filter=${RC_CI1_DASH_FILTER}, skip=${RC_CI1_SKIP}, skip_eq=${RC_CI1_SKIP_EQ}, ignored=${RC_CI1_IGNORED}, include_ignored=${RC_CI1_INCLUDE_IGNORED}, list=${RC_CI1_LIST}, exact=${RC_CI1_EXACT}, env_exp=${RC_CI1_ENV_EXP})"
