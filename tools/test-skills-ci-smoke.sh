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

CARGO_MANIFEST="${REPO_ROOT}/server-rs/Cargo.toml"
TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/server-rs/target}"
cargo build --quiet --manifest-path "${CARGO_MANIFEST}" -p af-desk-tools --bin af-skills-ci-helper
SKILLS_CI_HELPER_BIN="${TARGET_DIR}/debug/af-skills-ci-helper"
if [[ ! -x "${SKILLS_CI_HELPER_BIN}" ]]; then
  echo "ERROR: af-skills-ci-helper binary not found at ${SKILLS_CI_HELPER_BIN}" >&2
  exit 1
fi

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

echo "==> [smoke 1/5] Clean multi-version fixture runs tier1 on ALL releases and keeps tier2 disabled even with OPENAI_API_KEY"
: > "${STUB_LOG}"
OUT_1="${TMP_DIR}/smoke1.out"
PATH="${STUB_BIN}:${PATH}" \
  AF_SKILLEVALUATOR_STUB_LOG="${STUB_LOG}" \
  AF_SKILLS_CI_HELPER_BIN="${SKILLS_CI_HELPER_BIN}" \
  OPENAI_API_KEY="sk-dummy-must-never-trigger-tier2" \
  bash "${CI_SCRIPT}" --skills-root "${CLEAN_ROOT}/" --require-skillevaluator --skip-cargo-tests \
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

echo "==> [smoke 2/5] Opting in with --enable-tier2-embeddings stages ONLY highest SemVer (1.10.0, not 1.9.0) for similarity-check"
: > "${STUB_LOG}"
PATH="${STUB_BIN}:${PATH}" \
  AF_SKILLEVALUATOR_STUB_LOG="${STUB_LOG}" \
  AF_SKILLS_CI_HELPER_BIN="${SKILLS_CI_HELPER_BIN}" \
  SKILL_EVAL_EMBEDDING_PROVIDER="openai-compatible" \
  SKILL_EVAL_EMBEDDING_BASE_URL="http://127.0.0.1:11434/v1" \
  bash "${CI_SCRIPT}" \
    --skills-root "${CLEAN_ROOT}" \
    --require-skillevaluator \
    --enable-tier2-embeddings \
    --skip-cargo-tests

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

echo "==> [smoke 3/5] Duplicate/overlapping skill fixture must fail with exit 1"
set +e
PATH="${STUB_BIN}:${PATH}" \
  AF_SKILLEVALUATOR_STUB_LOG="${STUB_LOG}" \
  AF_SKILLS_CI_HELPER_BIN="${SKILLS_CI_HELPER_BIN}" \
  bash "${CI_SCRIPT}" --skills-root "${DUP_ROOT}" --require-skillevaluator --skip-cargo-tests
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

echo "==> [smoke 4/5] Colliding MCP server tool fixture must fail with exit 1"
set +e
PATH="${STUB_BIN}:${PATH}" \
  AF_SKILLEVALUATOR_STUB_LOG="${STUB_LOG}" \
  AF_SKILLS_CI_HELPER_BIN="${SKILLS_CI_HELPER_BIN}" \
  bash "${CI_SCRIPT}" --skills-root "${CLEAN_ROOT}" --mcp-catalog "${BAD_MCP}" --require-skillevaluator --skip-cargo-tests
MCP_EC=$?
set -e
if [[ "${MCP_EC}" -ne 1 ]]; then
  echo "ERROR: expected exit code 1 for colliding MCP catalog fixture, got ${MCP_EC}" >&2
  exit 1
fi

REVOKED_LOCK="${TMP_DIR}/revoked-skills.lock.json"
cat > "${REVOKED_LOCK}" <<'EOF'
{
  "skills": [
    {
      "id": "alpha-check",
      "releases": [
        { "version": "1.9.0", "revoked": true },
        { "version": "1.10.0", "revoked": false }
      ]
    },
    {
      "id": "beta-check",
      "releases": [{ "version": "1.0.0", "revoked": false }]
    }
  ]
}
EOF

echo "==> [smoke 5/5] Lock-revoked alpha-check@1.9.0 skips tier1 but stays in the overlap release set"
: > "${STUB_LOG}"
OUT_5="${TMP_DIR}/smoke5.out"
PATH="${STUB_BIN}:${PATH}" \
  AF_SKILLEVALUATOR_STUB_LOG="${STUB_LOG}" \
  AF_SKILLS_CI_HELPER_BIN="${SKILLS_CI_HELPER_BIN}" \
  bash "${CI_SCRIPT}" --skills-root "${CLEAN_ROOT}" --skills-lock "${REVOKED_LOCK}" --require-skillevaluator --skip-cargo-tests \
  | tee "${OUT_5}"

grep -q "releases=3," "${OUT_5}" || {
  echo "ERROR: expected the overlap check to count all 3 releases including the revoked one" >&2
  exit 1
}
grep -q "tier1: skip alpha-check@1.9.0 (revoked in skills lock)" "${OUT_5}" || {
  echo "ERROR: expected tier1 skip notice for revoked alpha-check@1.9.0" >&2
  exit 1
}
if grep -q "^tier1|alpha-check@1.9.0|" "${STUB_LOG}"; then
  echo "ERROR: tier1 must NOT run on lock-revoked alpha-check@1.9.0; stub log:" >&2
  cat "${STUB_LOG}" >&2
  exit 1
fi
grep -q "^tier1|alpha-check@1.10.0|" "${STUB_LOG}" && grep -q "^tier1|beta-check@1.0.0|" "${STUB_LOG}" || {
  echo "ERROR: expected tier1 to keep running on non-revoked releases; stub log:" >&2
  cat "${STUB_LOG}" >&2
  exit 1
}

echo "PASS: check-skills-ci.sh smoke tests succeeded."
