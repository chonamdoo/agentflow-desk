#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

SKILLS_ROOT="${REPO_ROOT}/skills/desk"
THRESHOLD="0.55"
ALLOWLIST_PATH=""
REQUIRE_SKILLEVALUATOR=0
REQUIRE_TIER2_EMBEDDINGS=0
SKIP_CARGO_TESTS=0
EXTRA_MCP_CATALOGS=()

usage() {
  cat <<'EOF'
Usage: tools/check-skills-ci.sh [OPTIONS]

Options:
  --skills-root <dir>          Skills directory to inspect (default: skills/desk)
  --threshold <float>          Description similarity threshold in (0, 1] (default: 0.55)
  --allowlist <file>           Optional overlap allowlist JSON (default: skills/overlap-allowlist.json if present)
  --mcp-catalog <file>         Additional MCP tool catalog JSON to check (repeatable)
  --require-skillevaluator     Fail if skillevaluator CLI is not installed
  --require-tier2-embeddings   Fail if skillevaluator Tier 2 embeddings extra/provider is unavailable
  --skip-cargo-tests           Skip cargo test -p af-skill-bundle -p af-skills-mcp (for fixture smoke tests)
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
    --require-tier2-embeddings)
      REQUIRE_TIER2_EMBEDDINGS=1
      shift
      ;;
    --skip-cargo-tests)
      SKIP_CARGO_TESTS=1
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

if [[ ! -d "${SKILLS_ROOT}" ]]; then
  echo "ERROR: skills root does not exist: ${SKILLS_ROOT}" >&2
  exit 1
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/af-skills-ci.XXXXXX")"
cleanup() {
  rm -rf "${TMP_DIR}"
}
trap cleanup EXIT

CARGO_MANIFEST="${REPO_ROOT}/server-rs/Cargo.toml"

echo "==> [1/4] Building desk-skills and verifying skill bundle + catalog overlap"
if [[ "${SKIP_CARGO_TESTS}" -eq 0 ]]; then
  cargo test --manifest-path "${CARGO_MANIFEST}" -p af-skill-bundle -p af-skills-mcp
fi
cargo build --manifest-path "${CARGO_MANIFEST}" -p af-skills-mcp --bin desk-skills

DESK_SKILLS_BIN="${REPO_ROOT}/server-rs/target/debug/desk-skills"
if [[ ! -x "${DESK_SKILLS_BIN}" ]]; then
  echo "ERROR: desk-skills binary not found at ${DESK_SKILLS_BIN}" >&2
  exit 1
fi

ALLOWLIST_ARGS=()
if [[ -n "${ALLOWLIST_PATH}" ]]; then
  ALLOWLIST_ARGS=(--allowlist "${ALLOWLIST_PATH}")
elif [[ -f "${REPO_ROOT}/skills/overlap-allowlist.json" ]]; then
  ALLOWLIST_ARGS=(--allowlist "${REPO_ROOT}/skills/overlap-allowlist.json")
fi

"${DESK_SKILLS_BIN}" check-overlap \
  --skills-root "${SKILLS_ROOT}" \
  --threshold "${THRESHOLD}" \
  ${ALLOWLIST_ARGS[@]+"${ALLOWLIST_ARGS[@]}"}

echo "==> [2/4] Extracting Desk MCP server tool catalog and checking cross-server + skill overlap"
EXTRACTED_MCP_CATALOG="${TMP_DIR}/desk-mcp-catalog.json"
python3 - "${REPO_ROOT}" "${EXTRACTED_MCP_CATALOG}" <<'PY'
import json
import pathlib
import re
import sys

repo_root = pathlib.Path(sys.argv[1])
out_path = pathlib.Path(sys.argv[2])

mcp_endpoint_src = (
    repo_root / "server-rs/crates/af-desk-server/src/routes_batch4/mcp_endpoint.rs"
).read_text(encoding="utf-8")
tools_list_match = re.search(
    r'"tools/list"\s*=>\s*jsonrpc_ok\((.*?)"tools/call"\s*=>',
    mcp_endpoint_src,
    re.DOTALL,
)
if not tools_list_match:
    raise SystemExit("Failed to locate tools/list block in mcp_endpoint.rs")

desk_tools = [
    {"name": name, "description": desc}
    for name, desc in re.findall(
        r'"name"\s*:\s*"([^"]+)"\s*,\s*"description"\s*:\s*"([^"]+)"',
        tools_list_match.group(1),
    )
]
if not desk_tools:
    raise SystemExit("Extracted zero MCP tools from mcp_endpoint.rs")

agy_routing_src = (
    repo_root / "server-rs/crates/af-desk-server/src/agy_routing.rs"
).read_text(encoding="utf-8")
const_map = dict(
    re.findall(
        r'pub\(crate\)\s+const\s+([A-Z0-9_]+)\s*:\s*&str\s*=\s*"([^"]+)"',
        agy_routing_src,
    )
)
routing_tools = []
for const_name, desc in re.findall(
    r'"name"\s*:\s*([A-Z0-9_]+)\s*,\s*"description"\s*:\s*"([^"]+)"',
    agy_routing_src,
):
    tool_name = const_map.get(const_name)
    if not tool_name:
        raise SystemExit(f"Unknown routing tool constant: {const_name}")
    routing_tools.append({"name": tool_name, "description": desc})

if not routing_tools:
    raise SystemExit("Extracted zero MCP tools from agy_routing.rs")

payload = {
    "servers": [
        {"server": "agentflow-desk-mcp", "tools": desk_tools},
        {"server": const_map.get("ROUTING_SERVER_NAME", "afdesk"), "tools": routing_tools},
    ]
}
out_path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
print(
    f"Extracted {len(desk_tools)} agentflow-desk-mcp tools and {len(routing_tools)} routing MCP tools"
)
PY

MCP_CATALOG_ARGS=(--mcp-catalog "${EXTRACTED_MCP_CATALOG}")
for extra_cat in ${EXTRA_MCP_CATALOGS[@]+"${EXTRA_MCP_CATALOGS[@]}"}; do
  MCP_CATALOG_ARGS+=(--mcp-catalog "${extra_cat}")
done

"${DESK_SKILLS_BIN}" check-overlap \
  --skills-root "${SKILLS_ROOT}" \
  --threshold "${THRESHOLD}" \
  "${MCP_CATALOG_ARGS[@]}" \
  ${ALLOWLIST_ARGS[@]+"${ALLOWLIST_ARGS[@]}"}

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

echo "==> [3/4] Running skillevaluator tier1 (--no-llm) on every skill under ${SKILLS_ROOT}"
SKILL_FILES=()
while IFS= read -r skill_file; do
  [[ -n "${skill_file}" ]] && SKILL_FILES+=("${skill_file}")
done < <(find "${SKILLS_ROOT}" -type f -name "SKILL.md" | LC_ALL=C sort)

if [[ "${#SKILL_FILES[@]}" -eq 0 ]]; then
  echo "ERROR: No SKILL.md files found under ${SKILLS_ROOT}" >&2
  exit 1
fi

STAGED_COLLECTION_ROOT="${TMP_DIR}/staged-collection/skills"
mkdir -p "${STAGED_COLLECTION_ROOT}"

RELEASE_INDEX=0
for skill_file in "${SKILL_FILES[@]}"; do
  RELEASE_INDEX=$((RELEASE_INDEX + 1))
  release_dir="$(dirname "${skill_file}")"
  rel_path="${skill_file#${SKILLS_ROOT}/}"
  IFS='/' read -r -a parts <<< "${rel_path}"
  if [[ "${#parts[@]}" -ge 3 ]]; then
    skill_id="${parts[0]}"
    skill_ver="${parts[1]}"
  elif [[ "${#parts[@]}" -eq 2 ]]; then
    skill_id="${parts[0]}"
    skill_ver="latest"
  else
    skill_id="$(basename "${release_dir}")"
    skill_ver="latest"
  fi

  staged_release_dir="${TMP_DIR}/staged-tier1/${RELEASE_INDEX}/skills/${skill_id}"
  report_dir="${TMP_DIR}/tier1-reports/${RELEASE_INDEX}-${skill_id}-${skill_ver}"
  mkdir -p "${staged_release_dir}" "${report_dir}"
  cp -R "${release_dir}/." "${staged_release_dir}/"

  echo "    tier1: ${skill_id}@${skill_ver}"
  "${SKILLEVALUATOR_BIN}" tier1 "${staged_release_dir}" --no-llm -r cli -o "${report_dir}"

  rm -rf "${STAGED_COLLECTION_ROOT:?}/${skill_id}"
  mkdir -p "${STAGED_COLLECTION_ROOT}/${skill_id}"
  cp -R "${release_dir}/." "${STAGED_COLLECTION_ROOT}/${skill_id}/"
done

echo "==> [4/4] Checking skillevaluator tier2 embedding deduplication availability"
STAGED_SKILLS=()
while IFS= read -r staged_skill_dir; do
  [[ -n "${staged_skill_dir}" ]] && STAGED_SKILLS+=("${staged_skill_dir}")
done < <(find "${STAGED_COLLECTION_ROOT}" -mindepth 1 -maxdepth 1 -type d | LC_ALL=C sort)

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
  echo "    tier2: skipped embedding-backed scan (offline mode / no embedding provider configured; deterministic offline overlap already verified by desk-skills check-overlap)"
fi

echo "PASS: All Skills & MCP overlap CI checks succeeded."
