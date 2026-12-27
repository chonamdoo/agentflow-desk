#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
CI_SCRIPT="${REPO_ROOT}/tools/check-skills-ci.sh"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/af-skills-ci-smoke.XXXXXX")"
cleanup() {
  rm -rf "${TMP_DIR}"
}
trap cleanup EXIT

echo "==> [skip-build negative 1/2] AF_SKILLS_CI_SKIP_BUILD=invalid must fail with exit 2"
set +e
BAD_ENV_OUT="$(AF_SKILLS_CI_SKIP_BUILD=invalid bash "${CI_SCRIPT}" --skills-root "${REPO_ROOT}/skills/desk" --skip-cargo-tests --no-base 2>&1)"
BAD_ENV_EC=$?
set -e
if [[ "${BAD_ENV_EC}" -ne 2 ]]; then
  echo "ERROR: expected exit code 2 for AF_SKILLS_CI_SKIP_BUILD=invalid, got ${BAD_ENV_EC}" >&2
  printf '%s\n' "${BAD_ENV_OUT}" >&2
  exit 1
fi
grep -q "AF_SKILLS_CI_SKIP_BUILD must be 0 or 1" <<< "${BAD_ENV_OUT}" || {
  echo "ERROR: missing AF_SKILLS_CI_SKIP_BUILD diagnostic" >&2
  printf '%s\n' "${BAD_ENV_OUT}" >&2
  exit 1
}

echo "==> [skip-build negative 2/2] --skip-build with empty CARGO_TARGET_DIR must fail with exit 1"
EMPTY_TARGET_DIR="${TMP_DIR}/empty-target"
mkdir -p "${EMPTY_TARGET_DIR}"
set +e
MISSING_BIN_OUT="$(CARGO_TARGET_DIR="${EMPTY_TARGET_DIR}" bash "${CI_SCRIPT}" --skills-root "${REPO_ROOT}/skills/desk" --skip-build --skip-cargo-tests --no-base 2>&1)"
MISSING_BIN_EC=$?
set -e
if [[ "${MISSING_BIN_EC}" -ne 1 ]]; then
  echo "ERROR: expected exit code 1 for --skip-build with empty CARGO_TARGET_DIR, got ${MISSING_BIN_EC}" >&2
  printf '%s\n' "${MISSING_BIN_OUT}" >&2
  exit 1
fi
grep -q "desk-skills binary not found" <<< "${MISSING_BIN_OUT}" || {
  echo "ERROR: missing desk-skills binary not found diagnostic" >&2
  printf '%s\n' "${MISSING_BIN_OUT}" >&2
  exit 1
}

CARGO_MANIFEST="${REPO_ROOT}/server-rs/Cargo.toml"
TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/server-rs/target}"
cargo build --locked --manifest-path "${CARGO_MANIFEST}" \
  -p af-skills-mcp --bin desk-skills \
  -p af-desk-tools --bin af-skills-ci-helper --bin af-feature-map-check \
  -p af-skill-bundle --bin af-skills
cargo build --locked --manifest-path "${CARGO_MANIFEST}" \
  -p af-desk-server --features test-support \
  --bin dump-mcp-catalog --test skill_mcp_bridge_e2e
SKILLS_CI_HELPER_BIN="${TARGET_DIR}/debug/af-skills-ci-helper"
for required_bin in desk-skills dump-mcp-catalog af-skills-ci-helper af-feature-map-check af-skills; do
  if [[ ! -x "${TARGET_DIR}/debug/${required_bin}" ]]; then
    echo "ERROR: ${required_bin} binary not found at ${TARGET_DIR}/debug/${required_bin}" >&2
    exit 1
  fi
done

REPO_LOCK="${REPO_ROOT}/skills/skills.lock.json"
STUB_BIN="${TMP_DIR}/stub-bin"
STUB_LOG="${TMP_DIR}/skillevaluator-calls.log"
mkdir -p "${STUB_BIN}"

cat > "${STUB_BIN}/skillevaluator" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

LOG_FILE="${AF_SKILLEVALUATOR_STUB_LOG:?AF_SKILLEVALUATOR_STUB_LOG must be set}"
HELPER_BIN="${AF_SKILLS_CI_HELPER_BIN:?AF_SKILLS_CI_HELPER_BIN must be set}"
CMD="${1:-}"
TARGET="${2:-}"

versions=""
if [[ -n "${TARGET}" && -d "${TARGET}" ]]; then
  versions="$("${HELPER_BIN}" list-skill-versions "${TARGET}")"
fi

echo "${CMD}|${versions}|$*" >> "${LOG_FILE}"

args=("$@")
for ((i = 0; i < ${#args[@]}; i++)); do
  if [[ "${args[$i]}" == "--save-catalog" && $((i + 1)) -lt ${#args[@]} ]]; then
    printf '{"catalog":"stub"}\n' > "${args[$((i + 1))]}"
  fi
done
exit 0
EOF
chmod +x "${STUB_BIN}/skillevaluator"

CLEAN_ROOT="${TMP_DIR}/clean-skills"
mkdir -p \
  "${CLEAN_ROOT}/alpha-check/1.9.0" \
  "${CLEAN_ROOT}/alpha-check/1.10.0" \
  "${CLEAN_ROOT}/beta-check/1.0.0"

cat > "${CLEAN_ROOT}/alpha-check/1.9.0/SKILL.md" <<'EOF'
---
name: alpha-check
description: Verify Kubernetes manifests before cluster rollouts.
license: MIT
metadata:
  version: "1.9.0"
---

# Alpha Check 1.9.0

Inspect deployment replica counts and readiness probes.
EOF

cat > "${CLEAN_ROOT}/alpha-check/1.10.0/SKILL.md" <<'EOF'
---
name: alpha-check
description: Verify Kubernetes manifests and pod disruption budgets before cluster rollouts.
license: MIT
metadata:
  version: "1.10.0"
---

# Alpha Check 1.10.0

Inspect deployment replica counts, readiness probes, and pod disruption budgets.
EOF

cat > "${CLEAN_ROOT}/beta-check/1.0.0/SKILL.md" <<'EOF'
---
name: beta-check
description: Audit PostgreSQL migration files for locking table rewrites.
license: MIT
metadata:
  version: "1.0.0"
---

# Beta Check 1.0.0

Verify ALTER TABLE statements avoid full table locks.
EOF

echo "==> [smoke 1/16] Clean multi-version fixture runs tier1 on ALL releases and keeps tier2 disabled even with OPENAI_API_KEY"
: > "${STUB_LOG}"
OUT_1="${TMP_DIR}/smoke1.out"
PATH="${STUB_BIN}:${PATH}" \
  AF_SKILLEVALUATOR_STUB_LOG="${STUB_LOG}" \
  AF_SKILLS_CI_HELPER_BIN="${SKILLS_CI_HELPER_BIN}" \
  OPENAI_API_KEY="sk-dummy-must-never-trigger-tier2" \
  bash "${CI_SCRIPT}" --skills-root "${CLEAN_ROOT}/" --base-lock "${REPO_LOCK}" --require-skillevaluator --skip-cargo-tests --skip-build \
  | tee "${OUT_1}"

grep -q "tier2: disabled by default" "${OUT_1}" || {
  echo "ERROR: expected 'tier2: disabled by default' in smoke 1 output" >&2
  exit 1
}
grep -q "^tier1|alpha-check@1.9.0|" "${STUB_LOG}" || {
  echo "ERROR: expected tier1 to run on alpha-check@1.9.0; stub log:" >&2
  cat "${STUB_LOG}" >&2
  exit 1
}
grep -q "^tier1|alpha-check@1.10.0|" "${STUB_LOG}" || {
  echo "ERROR: expected tier1 to run on alpha-check@1.10.0; stub log:" >&2
  cat "${STUB_LOG}" >&2
  exit 1
}
grep -q "^tier1|beta-check@1.0.0|" "${STUB_LOG}" || {
  echo "ERROR: expected tier1 to run on beta-check@1.0.0; stub log:" >&2
  cat "${STUB_LOG}" >&2
  exit 1
}
if grep -qE "^(doctor|similarity-check)\|" "${STUB_LOG}"; then
  echo "ERROR: tier2 doctor/similarity-check must NOT run without --enable-tier2-embeddings; stub log:" >&2
  cat "${STUB_LOG}" >&2
  exit 1
fi

echo "==> [smoke 2/16] Opting in with --enable-tier2-embeddings stages ONLY highest SemVer (1.10.0, not 1.9.0) for similarity-check"
: > "${STUB_LOG}"
PATH="${STUB_BIN}:${PATH}" \
  AF_SKILLEVALUATOR_STUB_LOG="${STUB_LOG}" \
  AF_SKILLS_CI_HELPER_BIN="${SKILLS_CI_HELPER_BIN}" \
  SKILL_EVAL_EMBEDDING_PROVIDER="openai-compatible" \
  SKILL_EVAL_EMBEDDING_BASE_URL="http://127.0.0.1:11434/v1" \
  bash "${CI_SCRIPT}" \
    --skills-root "${CLEAN_ROOT}" \
    --base-lock "${REPO_LOCK}" \
    --require-skillevaluator \
    --enable-tier2-embeddings \
    --skip-cargo-tests \
    --skip-build

grep -q "^similarity-check|alpha-check@1.10.0,beta-check@1.0.0|" "${STUB_LOG}" || {
  echo "ERROR: expected similarity-check collection to contain alpha-check@1.10.0 and beta-check@1.0.0; stub log:" >&2
  cat "${STUB_LOG}" >&2
  exit 1
}
if grep -q "^similarity-check|.*alpha-check@1.9.0" "${STUB_LOG}"; then
  echo "ERROR: similarity-check must NOT include superseded alpha-check@1.9.0; stub log:" >&2
  cat "${STUB_LOG}" >&2
  exit 1
fi

DUP_ROOT="${TMP_DIR}/dup-skills"
cp -R "${CLEAN_ROOT}" "${DUP_ROOT}"
mkdir -p "${DUP_ROOT}/alpha-copy/1.0.0"
sed 's/^name: alpha-check$/name: alpha-copy/' "${CLEAN_ROOT}/alpha-check/1.10.0/SKILL.md" \
  > "${DUP_ROOT}/alpha-copy/1.0.0/SKILL.md"

echo "==> [smoke 3/16] Duplicate/overlapping skill fixture must fail with exit 1"
set +e
PATH="${STUB_BIN}:${PATH}" \
  AF_SKILLEVALUATOR_STUB_LOG="${STUB_LOG}" \
  AF_SKILLS_CI_HELPER_BIN="${SKILLS_CI_HELPER_BIN}" \
  bash "${CI_SCRIPT}" --skills-root "${DUP_ROOT}" --base-lock "${REPO_LOCK}" --require-skillevaluator --skip-cargo-tests --skip-build
DUP_EC=$?
set -e
if [[ "${DUP_EC}" -ne 1 ]]; then
  echo "ERROR: expected exit code 1 for overlapping skill fixture, got ${DUP_EC}" >&2
  exit 1
fi

BAD_MCP="${TMP_DIR}/colliding-mcp.json"
cat > "${BAD_MCP}" <<'EOF'
{
  "servers": [
    {
      "server": "candidate-mcp",
      "tools": [
        {
          "name": "desk_projects_list",
          "description": "List active projects in the desk workspace."
        }
      ]
    }
  ]
}
EOF

echo "==> [smoke 4/16] Colliding MCP server tool fixture must fail with exit 1"
set +e
PATH="${STUB_BIN}:${PATH}" \
  AF_SKILLEVALUATOR_STUB_LOG="${STUB_LOG}" \
  AF_SKILLS_CI_HELPER_BIN="${SKILLS_CI_HELPER_BIN}" \
  bash "${CI_SCRIPT}" --skills-root "${CLEAN_ROOT}" --mcp-catalog "${BAD_MCP}" --base-lock "${REPO_LOCK}" --require-skillevaluator --skip-cargo-tests --skip-build
MCP_EC=$?
set -e
if [[ "${MCP_EC}" -ne 1 ]]; then
  echo "ERROR: expected exit code 1 for colliding MCP catalog fixture, got ${MCP_EC}" >&2
  exit 1
fi

command -v jq >/dev/null 2>&1 || {
  echo "ERROR: jq is required to build the skills lock fixtures for smoke steps 5-8; install jq and rerun" >&2
  exit 1
}

MPUD='.skills[] | select(.id == "multi-platform-ui-design") | .releases[]'
UNREVOKED_BASE="${TMP_DIR}/unrevoked-base.lock.json"
jq "(${MPUD} | select(.version == \"1.0.0\") | .revoked) = false" "${REPO_LOCK}" > "${UNREVOKED_BASE}"

echo "==> [smoke 5/16] Revoked multi-platform-ui-design@1.0.0, unchanged since the base lock, skips tier1 but stays in the overlap release set"
: > "${STUB_LOG}"
OUT_5="${TMP_DIR}/smoke5.out"
PATH="${STUB_BIN}:${PATH}" \
  AF_SKILLEVALUATOR_STUB_LOG="${STUB_LOG}" \
  AF_SKILLS_CI_HELPER_BIN="${SKILLS_CI_HELPER_BIN}" \
  bash "${CI_SCRIPT}" --skills-root "${REPO_ROOT}/skills/desk" --base-lock "${UNREVOKED_BASE}" --require-skillevaluator --skip-cargo-tests --skip-build \
  | tee "${OUT_5}"

SKILL_MD_COUNT="$(find "${REPO_ROOT}/skills/desk" -name SKILL.md | wc -l | tr -d ' ')"
grep -q "releases=${SKILL_MD_COUNT}," "${OUT_5}" || {
  echo "ERROR: expected the overlap check to count all ${SKILL_MD_COUNT} releases including the revoked one" >&2
  exit 1
}
grep -q "tier1: skip multi-platform-ui-design@1.0.0 (revoked in skills lock, unchanged since base lock)" "${OUT_5}" || {
  echo "ERROR: expected tier1 skip notice for revoked multi-platform-ui-design@1.0.0" >&2
  exit 1
}
if grep -q "^tier1|multi-platform-ui-design@1.0.0|" "${STUB_LOG}"; then
  echo "ERROR: tier1 must NOT run on revoked multi-platform-ui-design@1.0.0; stub log:" >&2
  cat "${STUB_LOG}" >&2
  exit 1
fi
grep -q "^tier1|multi-platform-ui-design@1.0.1|" "${STUB_LOG}" || {
  echo "ERROR: expected tier1 to run on multi-platform-ui-design@1.0.1; stub log:" >&2
  cat "${STUB_LOG}" >&2
  exit 1
}

expect_ci_exit_1() {
  local label="$1"
  local expected_code="$2"
  shift 2
  local out="${TMP_DIR}/expect-exit-1.out"
  set +e
  PATH="${STUB_BIN}:${PATH}" \
    AF_SKILLEVALUATOR_STUB_LOG="${STUB_LOG}" \
    AF_SKILLS_CI_HELPER_BIN="${SKILLS_CI_HELPER_BIN}" \
    bash "${CI_SCRIPT}" --skills-root "${CLEAN_ROOT}" --require-skillevaluator --skip-cargo-tests --skip-build "$@" \
    > "${out}" 2>&1
  local ec=$?
  set -e
  cat "${out}"
  if [[ "${ec}" -ne 1 ]]; then
    echo "ERROR: expected exit code 1 for ${label}, got ${ec}" >&2
    exit 1
  fi
  grep -q "^${expected_code}: " "${out}" || {
    echo "ERROR: expected ${expected_code} in the output for ${label}" >&2
    exit 1
  }
}

UNREVOKED_LOCK="${TMP_DIR}/unrevoked.lock.json"
cp "${UNREVOKED_BASE}" "${UNREVOKED_LOCK}"
echo "==> [smoke 6/16] Unrevoking multi-platform-ui-design@1.0.0 against the base lock must fail with exit 1"
expect_ci_exit_1 "unrevoked release" release_unrevoked --skills-lock "${UNREVOKED_LOCK}" --base-lock "${REPO_LOCK}"

BORN_LOCK="${TMP_DIR}/born-revoked.lock.json"
BORN_BASE="${TMP_DIR}/born-revoked-base.lock.json"
jq "(${MPUD} | select(.version == \"1.0.1\") | .revoked) = true" "${REPO_LOCK}" > "${BORN_LOCK}"
jq '(.skills[] | select(.id == "multi-platform-ui-design") | .releases) |= map(select(.version != "1.0.1"))' "${REPO_LOCK}" > "${BORN_BASE}"
echo "==> [smoke 7/16] A release added already revoked must fail with exit 1"
expect_ci_exit_1 "born-revoked release" release_born_revoked --skills-lock "${BORN_LOCK}" --base-lock "${BORN_BASE}"

MODIFIED_BASE="${TMP_DIR}/modified-base.lock.json"
jq "(${MPUD} | select(.version == \"1.0.0\")) |= (.revoked = false | .tree.sha256 = \"$(printf '0%.0s' {1..64})\")" "${REPO_LOCK}" > "${MODIFIED_BASE}"
echo "==> [smoke 8/16] Revoking and modifying a release in one change must fail with exit 1"
expect_ci_exit_1 "revoked and modified release" release_rewritten --base-lock "${MODIFIED_BASE}"

echo "==> [smoke 9/16] A base ref that resolves to HEAD counts as no base, so tier1 also runs on revoked releases"
: > "${STUB_LOG}"
OUT_9="${TMP_DIR}/smoke9.out"
PATH="${STUB_BIN}:${PATH}" \
  AF_SKILLEVALUATOR_STUB_LOG="${STUB_LOG}" \
  AF_SKILLS_CI_HELPER_BIN="${SKILLS_CI_HELPER_BIN}" \
  bash "${CI_SCRIPT}" --skills-root "${REPO_ROOT}/skills/desk" --base-ref HEAD --require-skillevaluator --skip-cargo-tests --skip-build \
  | tee "${OUT_9}"

grep -q "Base ref HEAD resolves to HEAD; treating it as no base" "${OUT_9}" || {
  echo "ERROR: expected the HEAD base ref to be treated as no base" >&2
  exit 1
}
if grep -q "tier1: skip " "${OUT_9}"; then
  echo "ERROR: tier1 must not skip any release without a base lock" >&2
  exit 1
fi
grep -q "^tier1|multi-platform-ui-design@1.0.0|" "${STUB_LOG}" || {
  echo "ERROR: expected tier1 to run on revoked multi-platform-ui-design@1.0.0 without a base lock; stub log:" >&2
  cat "${STUB_LOG}" >&2
  exit 1
}

echo "==> [smoke 10/16] A workflow_dispatch run uses HEAD^1 as the base ref, so the revoked release unchanged there skips tier1"
: > "${STUB_LOG}"
OUT_10="${TMP_DIR}/smoke10.out"
PATH="${STUB_BIN}:${PATH}" \
  AF_SKILLEVALUATOR_STUB_LOG="${STUB_LOG}" \
  AF_SKILLS_CI_HELPER_BIN="${SKILLS_CI_HELPER_BIN}" \
  bash "${CI_SCRIPT}" --skills-root "${REPO_ROOT}/skills/desk" --base-ref HEAD^1 --require-skillevaluator --skip-cargo-tests --skip-build \
  | tee "${OUT_10}"

grep -q "Verifying skills lock against base lock" "${OUT_10}" || {
  echo "ERROR: expected the HEAD^1 base ref to be verified as a base lock" >&2
  exit 1
}
grep -q "tier1: skip multi-platform-ui-design@1.0.0 (revoked in skills lock, unchanged since base lock)" "${OUT_10}" || {
  echo "ERROR: expected tier1 skip notice for revoked multi-platform-ui-design@1.0.0 with the HEAD^1 base ref" >&2
  exit 1
}
if grep -q "^tier1|multi-platform-ui-design@1.0.0|" "${STUB_LOG}"; then
  echo "ERROR: tier1 must NOT run on revoked multi-platform-ui-design@1.0.0 with the HEAD^1 base ref; stub log:" >&2
  cat "${STUB_LOG}" >&2
  exit 1
fi

SECAUD='.skills[] | select(.id == "security-audit") | .releases[]'

UNPURGED_LOCK="${TMP_DIR}/unpurged.lock.json"
jq "(${SECAUD} | select(.version == \"1.0.0\") | .purged) = false" "${REPO_LOCK}" > "${UNPURGED_LOCK}"
echo "==> [smoke 11/16] Unpurging security-audit@1.0.0 against the base lock must fail with exit 1"
expect_ci_exit_1 "unpurged release" release_unpurged --skills-lock "${UNPURGED_LOCK}" --base-lock "${REPO_LOCK}"

NO_SUCC_LOCK="${TMP_DIR}/no-successor.lock.json"
jq "(${SECAUD} | select(.version == \"1.1.0\") | .revoked) = true" "${REPO_LOCK}" > "${NO_SUCC_LOCK}"
echo "==> [smoke 12/16] A purged release without an active non-revoked successor must fail with exit 1"
expect_ci_exit_1 "purged without active successor" purged_without_active_successor --skills-lock "${NO_SUCC_LOCK}" --base-lock "${REPO_LOCK}"

BORN_PURGED_LOCK="${TMP_DIR}/born-purged.lock.json"
jq '(.skills[] | select(.id == "security-audit") | .releases) |= (. + [(.[1] | .version = "1.2.0" | .source.path = "skills/desk/security-audit/1.2.0" | .revoked = true | .purged = true)])' "${REPO_LOCK}" > "${BORN_PURGED_LOCK}"
echo "==> [smoke 13/16] A new release added already purged must fail with release_born_purged"
expect_ci_exit_1 "born-purged release" release_born_purged --skills-lock "${BORN_PURGED_LOCK}" --base-lock "${REPO_LOCK}"

PURGED_UNREVOKED_LOCK="${TMP_DIR}/purged-unrevoked.lock.json"
jq "(${SECAUD} | select(.version == \"1.0.0\") | .revoked) = false" "${REPO_LOCK}" > "${PURGED_UNREVOKED_LOCK}"
echo "==> [smoke 14/16] A purged release without revoked=true must fail with purged_requires_revoked"
expect_ci_exit_1 "purged without revoked" purged_requires_revoked --skills-lock "${PURGED_UNREVOKED_LOCK}" --base-lock "${REPO_LOCK}"

PURGED_REWRITTEN_BASE="${TMP_DIR}/purged-rewritten-base.lock.json"
jq "(${SECAUD} | select(.version == \"1.0.0\") | .tree.sha256) = \"$(printf '0%.0s' {1..64})\"" "${REPO_LOCK}" > "${PURGED_REWRITTEN_BASE}"
echo "==> [smoke 15/16] Modifying immutable digests on a purged release must fail with release_rewritten"
expect_ci_exit_1 "purged release rewritten" release_rewritten --skills-lock "${REPO_LOCK}" --base-lock "${PURGED_REWRITTEN_BASE}"

AF_SKILLS_BIN="${TARGET_DIR}/debug/af-skills"
STALE_PURGED_REPO="${TMP_DIR}/stale-purged-repo"
mkdir -p "${STALE_PURGED_REPO}"
cp -R "${REPO_ROOT}/skills" "${STALE_PURGED_REPO}/skills"
mkdir -p "${STALE_PURGED_REPO}/skills/desk/security-audit/1.0.0"
printf 'stale\n' > "${STALE_PURGED_REPO}/skills/desk/security-audit/1.0.0/SKILL.md"
echo "==> [smoke 16/16] A purged release directory still present on disk must fail af-skills verify with purged_release_present_on_disk"
OUT_16="${TMP_DIR}/smoke16.out"
set +e
"${AF_SKILLS_BIN}" verify --repo-root "${STALE_PURGED_REPO}" --lock "${REPO_LOCK}" --base-lock "${REPO_LOCK}" > "${OUT_16}" 2>&1
EC_16=$?
set -e
cat "${OUT_16}"
if [[ "${EC_16}" -ne 1 ]]; then
  echo "ERROR: expected exit code 1 for purged directory present on disk, got ${EC_16}" >&2
  exit 1
fi
grep -q "^purged_release_present_on_disk: " "${OUT_16}" || {
  echo "ERROR: expected purged_release_present_on_disk in smoke 16 output" >&2
  exit 1
}

echo "PASS: check-skills-ci.sh smoke tests succeeded."
