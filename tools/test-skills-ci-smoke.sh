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

CLEAN_ROOT="${TMP_DIR}/clean-skills"
mkdir -p "${CLEAN_ROOT}/alpha-check/1.9.0" "${CLEAN_ROOT}/alpha-check/1.10.0"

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

echo "==> [smoke 1/3] Clean multi-version fixture passes (even with dummy OPENAI_API_KEY set)"
OPENAI_API_KEY="sk-dummy-must-never-trigger-tier2" \
  bash "${CI_SCRIPT}" --skills-root "${CLEAN_ROOT}/" --skip-cargo-tests

DUP_ROOT="${TMP_DIR}/dup-skills"
cp -R "${CLEAN_ROOT}" "${DUP_ROOT}"
mkdir -p "${DUP_ROOT}/alpha-copy/1.0.0"
sed 's/^name: alpha-check$/name: alpha-copy/' "${CLEAN_ROOT}/alpha-check/1.10.0/SKILL.md" \
  > "${DUP_ROOT}/alpha-copy/1.0.0/SKILL.md"

echo "==> [smoke 2/3] Duplicate/overlapping skill fixture must fail with exit 1"
set +e
bash "${CI_SCRIPT}" --skills-root "${DUP_ROOT}" --skip-cargo-tests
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

echo "==> [smoke 3/3] Colliding MCP server tool fixture must fail with exit 1"
set +e
bash "${CI_SCRIPT}" --skills-root "${CLEAN_ROOT}" --mcp-catalog "${BAD_MCP}" --skip-cargo-tests
MCP_EC=$?
set -e
if [[ "${MCP_EC}" -ne 1 ]]; then
  echo "ERROR: expected exit code 1 for colliding MCP catalog fixture, got ${MCP_EC}" >&2
  exit 1
fi

echo "PASS: check-skills-ci.sh smoke tests succeeded."
