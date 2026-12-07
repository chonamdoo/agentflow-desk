#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
SHARDS_FILE="${REPO_ROOT}/tools/server-integration-ci-shards.txt"
ADR_CI_SCRIPT="${REPO_ROOT}/tools/check-adr-ci.sh"
MODE="check-only"
SHARD="all"

usage() {
  cat <<'EOF'
Usage: tools/check-server-integration-ci.sh [OPTIONS]

Options:
  --check-only            Validate completeness and disjointness only (default)
  --run                   Validate completeness, then execute selected shard(s)
  --shard <1|2|3|all>     Shard to run with --run (default: all)
  --shards-file <path>    Override shards manifest path
  --adr-ci-script <path>  Override check-adr-ci.sh path
  -h, --help              Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --check-only)
      MODE="check-only"
      shift
      ;;
    --run)
      MODE="run"
      shift
      ;;
    --shard)
      [[ $# -ge 2 ]] || { echo "Missing value for --shard" >&2; exit 2; }
      SHARD="$2"
      shift 2
      ;;
    --shards-file)
      [[ $# -ge 2 ]] || { echo "Missing value for --shards-file" >&2; exit 2; }
      SHARDS_FILE="$2"
      shift 2
      ;;
    --adr-ci-script)
      [[ $# -ge 2 ]] || { echo "Missing value for --adr-ci-script" >&2; exit 2; }
      ADR_CI_SCRIPT="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

case "${SHARD}" in
  1|2|3|all) ;;
  *)
    echo "Invalid --shard '${SHARD}' (expected 1, 2, 3, or all)" >&2
    exit 2
    ;;
esac

if ! command -v node >/dev/null 2>&1; then
  echo "ERROR: node is required for cargo metadata completeness verification" >&2
  exit 1
fi

[[ -f "${SHARDS_FILE}" ]] || { echo "ERROR: missing shards file ${SHARDS_FILE}" >&2; exit 1; }
[[ -f "${ADR_CI_SCRIPT}" ]] || { echo "ERROR: missing ADR CI script ${ADR_CI_SCRIPT}" >&2; exit 1; }

TARGET_LIST="$(node - "${REPO_ROOT}" "${SHARDS_FILE}" "${ADR_CI_SCRIPT}" "${SHARD}" <<'NODE'
const fs = require("fs");
const path = require("path");
const { execFileSync } = require("child_process");

const [repoRoot, shardsFile, adrCiScript, shardArg] = process.argv.slice(2);

function readMeta(manifestRel) {
  const manifestPath = path.join(repoRoot, manifestRel);
  const raw = execFileSync(
    "cargo",
    ["metadata", "--no-deps", "--locked", "--format-version", "1", "--manifest-path", manifestPath],
    { encoding: "utf8" }
  );
  const meta = JSON.parse(raw);
  const map = new Map();
  for (const pkg of meta.packages) {
    for (const target of pkg.targets) {
      if (Array.isArray(target.kind) && target.kind.includes("test")) {
        const key = `${manifestRel}\t${pkg.name}\t${target.name}`;
        map.set(key, (target["required-features"] || []).slice().sort());
      }
    }
  }
  return map;
}

const live = new Map([
  ...readMeta("Cargo.toml"),
  ...readMeta("server-rs/Cargo.toml"),
]);

const adrSrc = fs.readFileSync(adrCiScript, "utf8");
const ci1RequiredPatterns = new Map([
  ["Cargo.toml\taf-provider-exec", /-p\s+af-provider-exec/],
  ["server-rs/Cargo.toml\taf-adr-lint", /-p\s+af-adr-lint/],
  ["server-rs/Cargo.toml\taf-desk-tools", /-p\s+af-desk-tools/],
  ["server-rs/Cargo.toml\taf-desk-server\tprovider_conformance", /-p\s+af-desk-server\s+--test\s+provider_conformance/],
]);

const validBuckets = new Set(["ci-1", "shard-1", "shard-2", "shard-3"]);
const seen = new Map();
const counts = { "ci-1": 0, "shard-1": 0, "shard-2": 0, "shard-3": 0 };
const selected = [];
const errors = [];

const rawLines = fs.readFileSync(shardsFile, "utf8").split(/\r?\n/);
for (let i = 0; i < rawLines.length; i++) {
  const line = rawLines[i].trim();
  if (!line) continue;
  const cols = line.split(/\s+/);
  if (cols.length !== 5) {
    errors.push(`${shardsFile}:${i + 1}: expected 5 whitespace-separated fields`);
    continue;
  }
  const [bucket, manifest, pkg, testName, featuresCol] = cols;
  if (!validBuckets.has(bucket)) {
    errors.push(`${shardsFile}:${i + 1}: unknown bucket '${bucket}'`);
    continue;
  }
  const key = `${manifest}\t${pkg}\t${testName}`;
  if (seen.has(key)) {
    errors.push(`duplicate target '${key}' (first in ${seen.get(key)}, again in ${bucket})`);
    continue;
  }
  if (!live.has(key)) {
    errors.push(`stale target '${key}' in ${bucket} is absent from cargo metadata`);
    continue;
  }
  const requiredFeatures = live.get(key);
  const declaredFeatures = featuresCol === "-" ? [] : featuresCol.split(",").filter(Boolean).sort();
  if (requiredFeatures.length > 0) {
    for (const rf of requiredFeatures) {
      if (!declaredFeatures.includes(rf)) {
        errors.push(`target '${key}' requires feature '${rf}' not declared in ${shardsFile}:${i + 1}`);
      }
    }
  }
  if (bucket === "ci-1") {
    const pkgKey = `${manifest}\t${pkg}`;
    const rx = ci1RequiredPatterns.get(key) || ci1RequiredPatterns.get(pkgKey);
    if (!rx || !rx.test(adrSrc)) {
      errors.push(`ci-1 target '${key}' is not executed by ${adrCiScript}`);
    }
  }
  seen.set(key, bucket);
  counts[bucket] += 1;
  if (
    (shardArg === "all" && bucket !== "ci-1") ||
    bucket === `shard-${shardArg}`
  ) {
    selected.push(`${manifest}\t${pkg}\t${testName}\t${featuresCol}`);
  }
}

for (const key of live.keys()) {
  if (!seen.has(key)) {
    errors.push(`unlisted integration test target '${key}' missing from CI-1 U shard-1 U shard-2 U shard-3`);
  }
}

if (errors.length > 0) {
  console.error("server-integration-ci FAIL: completeness/disjointness violations:");
  for (const err of errors) {
    console.error(`  - ${err}`);
  }
  process.exit(1);
}

console.error(
  `server-integration-ci CHECK_OK: total=${live.size} ci-1=${counts["ci-1"]} shard-1=${counts["shard-1"]} shard-2=${counts["shard-2"]} shard-3=${counts["shard-3"]}`
);
process.stdout.write(selected.join("\n"));
NODE
)"

if [[ "${MODE}" == "check-only" ]]; then
  exit 0
fi

EXECUTED=0
while IFS=$'\t' read -r manifest pkg test_name features_col; do
  [[ -n "${manifest}" ]] || continue
  cmd=(cargo test --locked --manifest-path "${REPO_ROOT}/${manifest}" -p "${pkg}")
  if [[ "${features_col}" != "-" ]]; then
    cmd+=(--features "${features_col}")
  fi
  cmd+=(--test "${test_name}")
  OUT="$("${cmd[@]}" 2>&1)" || {
    echo "server-integration-ci FAIL: ${manifest} ${pkg} --test ${test_name}" >&2
    printf '%s\n' "${OUT}" >&2
    exit 1
  }
  if ! printf '%s\n' "${OUT}" | grep -q "test result: ok\."; then
    echo "server-integration-ci FAIL: ${manifest} ${pkg} --test ${test_name} did not report test result: ok" >&2
    printf '%s\n' "${OUT}" >&2
    exit 1
  fi
  EXECUTED=$((EXECUTED + 1))
done <<EOF
${TARGET_LIST}
EOF

echo "server-integration-ci RUN_OK: shard=${SHARD} executed=${EXECUTED}"
