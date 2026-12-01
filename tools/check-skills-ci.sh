#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

SKILLS_ROOT="${REPO_ROOT}/skills/desk"
THRESHOLD="0.55"
ALLOWLIST_PATH=""
REQUIRE_SKILLEVALUATOR=0
ENABLE_TIER2_EMBEDDINGS=0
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
  --enable-tier2-embeddings    Opt in to running embedding-backed skillevaluator Tier 2 checks when available
  --require-tier2-embeddings   Opt in and fail if skillevaluator Tier 2 embeddings extra/provider is unavailable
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
  cargo test --manifest-path "${CARGO_MANIFEST}" -p af-skill-bundle -p af-skills-mcp
fi
cargo build --manifest-path "${CARGO_MANIFEST}" \
  -p af-skills-mcp --bin desk-skills \
  -p af-desk-server --bin dump-mcp-catalog

DESK_SKILLS_BIN="${TARGET_DIR}/debug/desk-skills"
DUMP_MCP_BIN="${TARGET_DIR}/debug/dump-mcp-catalog"
if [[ ! -x "${DESK_SKILLS_BIN}" ]]; then
  echo "ERROR: desk-skills binary not found at ${DESK_SKILLS_BIN}" >&2
  exit 1
fi
if [[ ! -x "${DUMP_MCP_BIN}" ]]; then
  echo "ERROR: dump-mcp-catalog binary not found at ${DUMP_MCP_BIN}" >&2
  exit 1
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

echo "==> [3/4] Selecting highest SemVer release per skill and running skillevaluator tier1 (--no-llm)"
STAGED_COLLECTION_ROOT="${TMP_DIR}/staged-collection/skills"
mkdir -p "${STAGED_COLLECTION_ROOT}"

SELECTED_RELEASES_FILE="${TMP_DIR}/selected-releases.tsv"
python3 - "${SKILLS_ROOT}" "${SELECTED_RELEASES_FILE}" <<'PY'
import pathlib
import re
import sys

skills_root = pathlib.Path(sys.argv[1])
out_file = pathlib.Path(sys.argv[2])

SEMVER_RE = re.compile(
    r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$"
)


def semver_key(version: str):
    match = SEMVER_RE.match(version)
    if not match:
        return (0, 0, 0, 0, 0, (), version)
    major, minor, patch = int(match.group(1)), int(match.group(2)), int(match.group(3))
    pre_raw = match.group(4)
    if pre_raw is None:
        return (1, major, minor, patch, 1, (), version)
    pre_parts = []
    for part in pre_raw.split("."):
        if part.isdigit():
            pre_parts.append((0, int(part), ""))
        else:
            pre_parts.append((1, 0, part))
    return (1, major, minor, patch, 0, tuple(pre_parts), version)


best_by_id = {}
for skill_md in sorted(skills_root.rglob("SKILL.md")):
    if skill_md.is_symlink():
        raise SystemExit(f"Symlink is not allowed inside skills root: {skill_md}")
    rel_parts = skill_md.relative_to(skills_root).parts
    if len(rel_parts) >= 3:
        skill_id, version = rel_parts[0], rel_parts[1]
    elif len(rel_parts) == 2:
        skill_id, version = rel_parts[0], "0.0.0"
    else:
        skill_id, version = skill_md.parent.name, "0.0.0"
    release_dir = skill_md.parent
    candidate = (semver_key(version), version, str(release_dir))
    current = best_by_id.get(skill_id)
    if current is None or candidate[0] > current[0]:
        best_by_id[skill_id] = candidate

if not best_by_id:
    raise SystemExit(f"No SKILL.md files found under {skills_root}")

lines = [
    f"{skill_id}\t{entry[1]}\t{entry[2]}"
    for skill_id, entry in sorted(best_by_id.items())
]
out_file.write_text("\n".join(lines) + "\n", encoding="utf-8")
PY

STAGED_SKILLS=()
while IFS=$'\t' read -r skill_id skill_ver release_dir; do
  [[ -n "${skill_id}" ]] || continue
  staged_dir="${STAGED_COLLECTION_ROOT}/${skill_id}"
  report_dir="${TMP_DIR}/tier1-reports/${skill_id}-${skill_ver}"
  mkdir -p "${staged_dir}" "${report_dir}"
  cp -R "${release_dir}/." "${staged_dir}/"
  STAGED_SKILLS+=("${staged_dir}")

  echo "    tier1: ${skill_id}@${skill_ver}"
  "${SKILLEVALUATOR_BIN}" tier1 "${staged_dir}" --no-llm -r cli -o "${report_dir}"
done < "${SELECTED_RELEASES_FILE}"

echo "==> [4/4] Checking skillevaluator tier2 embedding deduplication"
if [[ "${ENABLE_TIER2_EMBEDDINGS}" -eq 0 ]]; then
  echo "    tier2: disabled by default (pass --enable-tier2-embeddings or --require-tier2-embeddings to opt in; offline overlap already enforced by desk-skills check-overlap)"
  echo "PASS: All Skills & MCP overlap CI checks succeeded."
  exit 0
fi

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
