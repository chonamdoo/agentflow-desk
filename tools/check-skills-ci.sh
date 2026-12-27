#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

SKILLS_ROOT="${REPO_ROOT}/skills/desk"
SKILLS_LOCK="${REPO_ROOT}/skills/skills.lock.json"
BASE_REF="origin/main"
BASE_LOCK=""
NO_BASE=0
THRESHOLD="0.55"
ALLOWLIST_PATH=""
REQUIRE_SKILLEVALUATOR=0
ENABLE_TIER2_EMBEDDINGS=0
REQUIRE_TIER2_EMBEDDINGS=0
SKIP_CARGO_TESTS=0
SKIP_BUILD=0
if [[ "${AF_SKILLS_CI_SKIP_BUILD:-0}" == "1" ]]; then
  SKIP_BUILD=1
elif [[ "${AF_SKILLS_CI_SKIP_BUILD:-0}" != "0" ]]; then
  echo "ERROR: AF_SKILLS_CI_SKIP_BUILD must be 0 or 1, got '${AF_SKILLS_CI_SKIP_BUILD}'" >&2
  exit 2
fi
EXTRA_MCP_CATALOGS=()

usage() {
  cat <<'EOF'
Usage: tools/check-skills-ci.sh [OPTIONS]

Options:
  --skills-root <dir>          Skills directory to inspect (default: skills/desk)
  --skills-lock <file>         Skills lock whose revoked releases leave overlap pairs and skip tier1 (default: skills/skills.lock.json)
  --base-ref <rev>             Git revision whose skills/skills.lock.json is the base lock (default: origin/main);
                               a revision that resolves to HEAD counts as no base
  --base-lock <file>           Base lock file; overrides --base-ref
  --no-base                    No base lock: skip the base comparison and run tier1 on every revoked release
  --threshold <float>          Description similarity threshold in (0, 1] (default: 0.55)
  --allowlist <file>           Optional overlap allowlist JSON (default: skills/overlap-allowlist.json if present)
  --mcp-catalog <file>         Additional MCP tool catalog JSON to check (repeatable)
  --require-skillevaluator     Fail if skillevaluator CLI is not installed
  --enable-tier2-embeddings    Opt in to running embedding-backed skillevaluator Tier 2 checks when available
  --require-tier2-embeddings   Opt in and fail if skillevaluator Tier 2 embeddings extra/provider is unavailable
  --skip-cargo-tests           Skip cargo tests for skill bundles, MCP, and server routing (for fixture smoke tests)
  --skip-build                 Skip cargo build when all 5 required binaries already exist and are executable
  -h, --help                   Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skills-root)
      [[ $# -ge 2 ]] || { echo "Missing value for --skills-root" >&2; exit 2; }
      SKILLS_ROOT="$2"
      shift 2
      ;;
    --skills-lock)
      [[ $# -ge 2 ]] || { echo "Missing value for --skills-lock" >&2; exit 2; }
      SKILLS_LOCK="$2"
      shift 2
      ;;
    --base-ref)
      [[ $# -ge 2 ]] || { echo "Missing value for --base-ref" >&2; exit 2; }
      BASE_REF="$2"
      shift 2
      ;;
    --base-lock)
      [[ $# -ge 2 ]] || { echo "Missing value for --base-lock" >&2; exit 2; }
      BASE_LOCK="$2"
      shift 2
      ;;
    --no-base)
      NO_BASE=1
      shift
      ;;
    --threshold)
      [[ $# -ge 2 ]] || { echo "Missing value for --threshold" >&2; exit 2; }
      THRESHOLD="$2"
      shift 2
      ;;
    --allowlist)
      [[ $# -ge 2 ]] || { echo "Missing value for --allowlist" >&2; exit 2; }
      ALLOWLIST_PATH="$2"
      shift 2
      ;;
    --mcp-catalog)
      [[ $# -ge 2 ]] || { echo "Missing value for --mcp-catalog" >&2; exit 2; }
      EXTRA_MCP_CATALOGS+=("$2")
      shift 2
      ;;
    --require-skillevaluator)
      REQUIRE_SKILLEVALUATOR=1
      shift
      ;;
    --enable-tier2-embeddings)
      ENABLE_TIER2_EMBEDDINGS=1
      shift
      ;;
    --require-tier2-embeddings)
      ENABLE_TIER2_EMBEDDINGS=1
      REQUIRE_TIER2_EMBEDDINGS=1
      shift
      ;;
    --skip-cargo-tests)
      SKIP_CARGO_TESTS=1
      shift
      ;;
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unsupported argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

SKILLS_ROOT="${SKILLS_ROOT%/}"
if [[ -z "${SKILLS_ROOT}" || ! -d "${SKILLS_ROOT}" ]]; then
  echo "ERROR: skills root does not exist: ${SKILLS_ROOT}" >&2
  exit 1
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/af-skills-ci.XXXXXX")"
cleanup() {
  rm -rf "${TMP_DIR}"
}
trap cleanup EXIT

CARGO_MANIFEST="${REPO_ROOT}/server-rs/Cargo.toml"
TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/server-rs/target}"

echo "==> [1/4] Verifying skill bundle tests and building overlap & MCP catalog binaries"
if [[ "${SKIP_CARGO_TESTS}" -eq 0 ]]; then
  cargo test --locked --manifest-path "${CARGO_MANIFEST}" -p af-skill-bundle -p af-skills-mcp
  cargo test --locked --manifest-path "${CARGO_MANIFEST}" \
    -p af-desk-providers -p af-desk-sessions -p af-desk-server \
    --features af-desk-server/test-support \
    --lib -- skill_mcp:: prompt_compaction::
  E2E_ARGS=(
    --manifest-path "${CARGO_MANIFEST}"
    -p af-desk-server --features test-support
    --test skill_mcp_bridge_e2e --test skills_auto_loader_e2e --test history_paging
  )
  BUNDLE_E2E_ARGS=(
    --manifest-path "${CARGO_MANIFEST}"
    -p af-desk-server --features test-support
    --test s8_bundle_4 -- room_skill_mcp_e2e:: bot_resume_reseed_e2e:: response_style_redelivery_e2e::
  )
  if [[ "${AF_NO_NEXTEST:-0}" != "1" ]] && command -v cargo-nextest >/dev/null 2>&1; then
    cargo nextest run --locked --config-file "${REPO_ROOT}/server-rs/.config/nextest.toml" "${E2E_ARGS[@]}"
    cargo nextest run --locked --config-file "${REPO_ROOT}/server-rs/.config/nextest.toml" "${BUNDLE_E2E_ARGS[@]}"
  else
    cargo test --locked "${E2E_ARGS[@]}"
    cargo test --locked "${BUNDLE_E2E_ARGS[@]}"
  fi
fi
if [[ "${SKIP_BUILD}" -eq 0 ]]; then
  cargo build --locked --manifest-path "${CARGO_MANIFEST}" \
    -p af-skills-mcp --bin desk-skills \
    -p af-desk-tools --bin af-skills-ci-helper --bin af-feature-map-check \
    -p af-skill-bundle --bin af-skills
  cargo build --locked --manifest-path "${CARGO_MANIFEST}" \
    -p af-desk-server --features test-support \
    --bin dump-mcp-catalog --test skill_mcp_bridge_e2e
fi

DESK_SKILLS_BIN="${TARGET_DIR}/debug/desk-skills"
DUMP_MCP_BIN="${TARGET_DIR}/debug/dump-mcp-catalog"
SKILLS_CI_HELPER_BIN="${TARGET_DIR}/debug/af-skills-ci-helper"
FEATURE_MAP_CHECK_BIN="${TARGET_DIR}/debug/af-feature-map-check"
AF_SKILLS_BIN="${TARGET_DIR}/debug/af-skills"
if [[ ! -x "${DESK_SKILLS_BIN}" ]]; then
  echo "ERROR: desk-skills binary not found at ${DESK_SKILLS_BIN}" >&2
  exit 1
fi
if [[ ! -x "${DUMP_MCP_BIN}" ]]; then
  echo "ERROR: dump-mcp-catalog binary not found at ${DUMP_MCP_BIN}" >&2
  exit 1
fi
if [[ ! -x "${SKILLS_CI_HELPER_BIN}" ]]; then
  echo "ERROR: af-skills-ci-helper binary not found at ${SKILLS_CI_HELPER_BIN}" >&2
  exit 1
fi
if [[ ! -x "${FEATURE_MAP_CHECK_BIN}" ]]; then
  echo "ERROR: af-feature-map-check binary not found at ${FEATURE_MAP_CHECK_BIN}" >&2
  exit 1
fi
if [[ ! -x "${AF_SKILLS_BIN}" ]]; then
  echo "ERROR: af-skills binary not found at ${AF_SKILLS_BIN}" >&2
  exit 1
fi

if [[ "${NO_BASE}" -eq 0 && -z "${BASE_LOCK}" ]]; then
  BASE_COMMIT="$(git -C "${REPO_ROOT}" rev-parse --verify -q "${BASE_REF}^{commit}" || true)"
  if [[ -z "${BASE_COMMIT}" ]]; then
    git -C "${REPO_ROOT}" fetch --no-tags origin "${BASE_REF#origin/}" || true
    BASE_COMMIT="$(git -C "${REPO_ROOT}" rev-parse --verify -q "${BASE_REF}^{commit}" || true)"
  fi
  if [[ -z "${BASE_COMMIT}" ]]; then
    echo "ERROR: cannot resolve base ref ${BASE_REF}" >&2
    exit 1
  fi
  if [[ "${BASE_COMMIT}" == "$(git -C "${REPO_ROOT}" rev-parse HEAD)" ]]; then
    echo "==> Base ref ${BASE_REF} resolves to HEAD; treating it as no base"
    NO_BASE=1
  else
    BASE_LOCK="${TMP_DIR}/base-skills.lock.json"
    if ! git -C "${REPO_ROOT}" show "${BASE_COMMIT}:skills/skills.lock.json" > "${BASE_LOCK}"; then
      echo "ERROR: cannot read skills/skills.lock.json at base ref ${BASE_REF} (${BASE_COMMIT})" >&2
      exit 1
    fi
  fi
fi
if [[ "${NO_BASE}" -eq 1 ]]; then
  BASE_LOCK="${TMP_DIR}/empty-base-skills.lock.json"
  printf '{"schema":1,"skills":[]}\n' > "${BASE_LOCK}"
  echo "==> [1.5/4] No base lock: verifying skills lock digests only; tier1 skips no revoked release"
  "${AF_SKILLS_BIN}" verify --repo-root "${REPO_ROOT}" --lock "${SKILLS_LOCK}"
else
  echo "==> [1.5/4] Verifying skills lock against base lock (${BASE_LOCK})"
  "${AF_SKILLS_BIN}" verify --repo-root "${REPO_ROOT}" --lock "${SKILLS_LOCK}" --base-lock "${BASE_LOCK}"
fi

ALLOWLIST_ARGS=()
if [[ -n "${ALLOWLIST_PATH}" ]]; then
  ALLOWLIST_ARGS=(--allowlist "${ALLOWLIST_PATH}")
elif [[ -f "${REPO_ROOT}/skills/overlap-allowlist.json" ]]; then
  ALLOWLIST_ARGS=(--allowlist "${REPO_ROOT}/skills/overlap-allowlist.json")
fi

echo "==> [2/4] Dumping live Desk MCP catalog and checking skills + cross-server MCP overlap"
EXTRACTED_MCP_CATALOG="${TMP_DIR}/desk-mcp-catalog.json"
"${DUMP_MCP_BIN}" > "${EXTRACTED_MCP_CATALOG}"

MCP_CATALOG_ARGS=(--mcp-catalog "${EXTRACTED_MCP_CATALOG}")
for extra_cat in ${EXTRA_MCP_CATALOGS[@]+"${EXTRA_MCP_CATALOGS[@]}"}; do
  MCP_CATALOG_ARGS+=(--mcp-catalog "${extra_cat}")
done

OVERLAP_REPORT_JSON="${TMP_DIR}/overlap-report.json"
set +e
"${DESK_SKILLS_BIN}" check-overlap \
  --skills-root "${SKILLS_ROOT}" \
  --skills-lock "${SKILLS_LOCK}" \
  --threshold "${THRESHOLD}" \
  "${MCP_CATALOG_ARGS[@]}" \
  ${ALLOWLIST_ARGS[@]+"${ALLOWLIST_ARGS[@]}"} \
  --format json > "${OVERLAP_REPORT_JSON}"
OVERLAP_EC=$?
set -e

if [[ ! -s "${OVERLAP_REPORT_JSON}" ]]; then
  exit "${OVERLAP_EC:-1}"
fi

ALL_RELEASES_TSV="${TMP_DIR}/all-releases.tsv"
LATEST_RELEASES_TSV="${TMP_DIR}/latest-releases.tsv"

"${SKILLS_CI_HELPER_BIN}" format-overlap \
  "${OVERLAP_REPORT_JSON}" \
  "${SKILLS_ROOT}" \
  "${ALL_RELEASES_TSV}" \
  "${LATEST_RELEASES_TSV}"

if [[ "${OVERLAP_EC}" -ne 0 ]]; then
  exit "${OVERLAP_EC}"
fi

echo "==> [2.5/4] Verifying Desk Feature Map selector and route integrity"
if [[ -n "${BASE_COMMIT:-}" ]]; then
  "${FEATURE_MAP_CHECK_BIN}" --repo-root "${REPO_ROOT}" --base "${BASE_COMMIT}"
else
  "${FEATURE_MAP_CHECK_BIN}" --repo-root "${REPO_ROOT}"
fi
"${FEATURE_MAP_CHECK_BIN}" --repo-root "${REPO_ROOT}" --feature-map "skills/desk/control-desk/1.0.5/references/desk-feature-map.md"
"${FEATURE_MAP_CHECK_BIN}" --repo-root "${REPO_ROOT}" --self-test

SKILLEVALUATOR_BIN=""
if command -v skillevaluator >/dev/null 2>&1; then
  SKILLEVALUATOR_BIN="$(command -v skillevaluator)"
elif [[ -x "${HOME}/.local/bin/skillevaluator" ]]; then
  SKILLEVALUATOR_BIN="${HOME}/.local/bin/skillevaluator"
fi

if [[ -z "${SKILLEVALUATOR_BIN}" ]]; then
  if [[ "${REQUIRE_SKILLEVALUATOR}" -eq 1 ]]; then
    echo "ERROR: skillevaluator CLI is required (--require-skillevaluator) but was not found on PATH or ~/.local/bin" >&2
    exit 1
  fi
  echo "==> [3/4] Skipping skillevaluator tier1 (CLI not installed; pass --require-skillevaluator in strict CI)"
  echo "==> [4/4] Skipping skillevaluator tier2 (CLI not installed)"
  echo "PASS: Skills & MCP overlap CI checks succeeded (offline Rust gate)."
  exit 0
fi

if [[ ! -s "${ALL_RELEASES_TSV}" ]]; then
  echo "ERROR: No SKILL.md releases reported under ${SKILLS_ROOT}" >&2
  exit 1
fi

echo "==> [3/4] Running skillevaluator tier1 (--no-llm) on every non-revoked release from Rust catalog SSOT"
TIER1_RELEASES_TSV="${TMP_DIR}/tier1-releases.tsv"
"${SKILLS_CI_HELPER_BIN}" tier1-releases "${ALL_RELEASES_TSV}" "${SKILLS_LOCK}" "${BASE_LOCK}" "${TIER1_RELEASES_TSV}"
RELEASE_INDEX=0
while IFS=$'\t' read -r skill_id skill_ver release_dir; do
  [[ -n "${skill_id}" ]] || continue
  RELEASE_INDEX=$((RELEASE_INDEX + 1))
  staged_release_dir="${TMP_DIR}/staged-tier1/${RELEASE_INDEX}/skills/${skill_id}"
  report_dir="${TMP_DIR}/tier1-reports/${RELEASE_INDEX}-${skill_id}-${skill_ver}"
  mkdir -p "${staged_release_dir}" "${report_dir}"
  cp -R "${release_dir}/." "${staged_release_dir}/"

  echo "    tier1: ${skill_id}@${skill_ver}"
  "${SKILLEVALUATOR_BIN}" tier1 "${staged_release_dir}" --no-llm -r cli -o "${report_dir}"
done < "${TIER1_RELEASES_TSV}"

echo "==> [4/4] Checking skillevaluator tier2 embedding deduplication"
if [[ "${ENABLE_TIER2_EMBEDDINGS}" -eq 0 ]]; then
  echo "    tier2: disabled by default (pass --enable-tier2-embeddings or --require-tier2-embeddings to opt in; offline overlap already enforced by desk-skills check-overlap)"
  echo "PASS: All Skills & MCP overlap CI checks succeeded."
  exit 0
fi

STAGED_COLLECTION_ROOT="${TMP_DIR}/staged-collection/skills"
mkdir -p "${STAGED_COLLECTION_ROOT}"
STAGED_SKILLS=()
while IFS=$'\t' read -r skill_id _skill_ver release_dir; do
  [[ -n "${skill_id}" ]] || continue
  staged_dir="${STAGED_COLLECTION_ROOT}/${skill_id}"
  mkdir -p "${staged_dir}"
  cp -R "${release_dir}/." "${staged_dir}/"
  STAGED_SKILLS+=("${staged_dir}")
done < "${LATEST_RELEASES_TSV}"

HAS_EMBEDDING_CONFIG=0
if [[ -n "${SKILL_EVAL_EMBEDDING_PROVIDER:-}" || -n "${SKILL_EVAL_EMBEDDING_BASE_URL:-}" || -n "${NVIDIA_API_KEY:-}" || -n "${OPENAI_API_KEY:-}" ]]; then
  HAS_EMBEDDING_CONFIG=1
fi

TIER2_READY=0
if [[ "${HAS_EMBEDDING_CONFIG}" -eq 1 ]] && "${SKILLEVALUATOR_BIN}" doctor --tier 2 >/dev/null 2>&1; then
  TIER2_READY=1
fi

if [[ "${TIER2_READY}" -eq 1 ]]; then
  if [[ "${#STAGED_SKILLS[@]}" -lt 2 ]]; then
    echo "    tier2: only ${#STAGED_SKILLS[@]} skill staged; inter-skill embedding catalog comparison activates once >= 2 skills exist"
  else
    TIER2_CATALOG="${TMP_DIR}/tier2-catalog.json"
    "${SKILLEVALUATOR_BIN}" similarity-check "${STAGED_COLLECTION_ROOT}" \
      --type skill \
      --save-catalog "${TIER2_CATALOG}" \
      -r cli,json \
      -o "${TMP_DIR}/tier2-collection"
    for staged_skill_dir in "${STAGED_SKILLS[@]}"; do
      skill_name="$(basename "${staged_skill_dir}")"
      "${SKILLEVALUATOR_BIN}" similarity-check "${staged_skill_dir}" \
        --catalog "${TIER2_CATALOG}" \
        -r cli \
        -o "${TMP_DIR}/tier2-screen/${skill_name}"
    done
  fi
else
  if [[ "${REQUIRE_TIER2_EMBEDDINGS}" -eq 1 ]]; then
    echo "ERROR: --require-tier2-embeddings set, but skillevaluator Tier 2 extra or embedding provider config is unavailable." >&2
    echo "       Install skillevaluator[tier2] and configure SKILL_EVAL_EMBEDDING_PROVIDER / SKILL_EVAL_EMBEDDING_BASE_URL." >&2
    exit 1
  fi
  echo "    tier2: opted in via --enable-tier2-embeddings, but Tier 2 extra or embedding provider is unavailable; skipping"
fi

echo "PASS: All Skills & MCP overlap CI checks succeeded."
