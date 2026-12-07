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
    --check-only) MODE="check-only"; shift ;;
    --run) MODE="run"; shift ;;
    --shard) [[ $# -ge 2 ]] || { echo "Missing --shard value" >&2; exit 2; }; SHARD="$2"; shift 2 ;;
    --shards-file) [[ $# -ge 2 ]] || { echo "Missing --shards-file value" >&2; exit 2; }; SHARDS_FILE="$2"; shift 2 ;;
    --adr-ci-script) [[ $# -ge 2 ]] || { echo "Missing --adr-ci-script value" >&2; exit 2; }; ADR_CI_SCRIPT="$2"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done

case "${SHARD}" in
  1|2|3|all) ;;
  *) echo "Invalid --shard '${SHARD}' (expected 1, 2, 3, or all)" >&2; exit 2 ;;
esac

command -v node >/dev/null 2>&1 || { echo "ERROR: node is required" >&2; exit 1; }
[[ -f "${SHARDS_FILE}" ]] || { echo "ERROR: missing shards file ${SHARDS_FILE}" >&2; exit 1; }
[[ -f "${ADR_CI_SCRIPT}" ]] || { echo "ERROR: missing ADR CI script ${ADR_CI_SCRIPT}" >&2; exit 1; }

TARGET_LIST="$(node - "${REPO_ROOT}" "${SHARDS_FILE}" "${ADR_CI_SCRIPT}" "${SHARD}" <<'NODE'
const fs = require("fs");
const path = require("path");
const { execFileSync } = require("child_process");

const [repoRoot, shardsFile, adrCiScript, shardArg] = process.argv.slice(2);

function readMeta(manifestRel) {
  const raw = execFileSync(
    "cargo",
    ["metadata", "--no-deps", "--locked", "--format-version", "1", "--manifest-path", path.join(repoRoot, manifestRel)],
    { encoding: "utf8" }
  );
  const map = new Map();
  for (const pkg of JSON.parse(raw).packages) {
    for (const target of pkg.targets) {
      if (Array.isArray(target.kind) && target.kind.includes("test")) {
        map.set(`${manifestRel}\t${pkg.name}\t${target.name}`, (target["required-features"] || []).slice().sort());
      }
    }
  }
  return map;
}

const live = new Map([...readMeta("Cargo.toml"), ...readMeta("server-rs/Cargo.toml")]);

const adrLines = fs.readFileSync(adrCiScript, "utf8")
  .replace(/\\\r?\n/g, " ")
  .split(/\r?\n/)
  .map((l) => l.trim())
  .filter((l) => l && !l.startsWith("#") && /^cargo\s+test\b/.test(l) && !/(^|\s)(--lib|--bins?|--doc|--examples?|--bench(es)?|--no-run)(\s|=|$)/.test(l));

function hasCi1Command(manifest, pkg, testName) {
  const esc = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const mRx = new RegExp(`(?:^|\\s)--manifest-path\\s+["']?(?:\\$\\{?REPO_ROOT\\}?/|\\./)?${esc(manifest)}["']?(?:\\s|$)`);
  const pRx = new RegExp(`(?:^|\\s)-p\\s+["']?${esc(pkg)}["']?(?:\\s|$)`);
  const tRx = testName ? new RegExp(`(?:^|\\s)--test\\s+["']?${esc(testName)}["']?(?:\\s|$)`) : null;
  return adrLines.some((l) => mRx.test(l) && pRx.test(l) && (tRx ? tRx.test(l) : !/(^|\s)--test(\s|=|$)/.test(l)));
}

const ci1Allowed = new Map([
  ["Cargo.toml\taf-provider-exec", null],
  ["server-rs/Cargo.toml\taf-adr-lint", null],
  ["server-rs/Cargo.toml\taf-desk-tools", null],
  ["server-rs/Cargo.toml\taf-desk-server\tprovider_conformance", "provider_conformance"],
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
  const declaredFeatures = featuresCol === "-" ? [] : featuresCol.split(",").filter(Boolean).sort();
  for (const rf of live.get(key)) {
    if (!declaredFeatures.includes(rf)) {
      errors.push(`target '${key}' requires feature '${rf}' not declared in ${shardsFile}:${i + 1}`);
    }
  }
  if (bucket === "ci-1") {
    const pkgKey = `${manifest}\t${pkg}`;
    const hasExact = ci1Allowed.has(key);
    const hasPkg = ci1Allowed.has(pkgKey);
    const testReq = hasExact ? ci1Allowed.get(key) : null;
    if ((!hasExact && !hasPkg) || !hasCi1Command(manifest, pkg, testReq)) {
      errors.push(`ci-1 target '${key}' is not executed by an active integration cargo test command in ${adrCiScript}`);
    }
  }
  seen.set(key, bucket);
  counts[bucket] += 1;
  if ((shardArg === "all" && bucket !== "ci-1") || bucket === `shard-${shardArg}`) {
    selected.push(`${manifest}\t${pkg}\t${testName}\t${featuresCol}`);
  }
}

for (const key of live.keys()) {
  if (!seen.has(key)) {
    errors.push(`unlisted integration test target '${key}' missing from CI-1 U shard-1 U shard-2 U shard-3`);
  }
}
for (const b of ["ci-1", "shard-1", "shard-2", "shard-3"]) {
  if (counts[b] === 0) errors.push(`empty shard bucket '${b}' is not allowed`);
}

if (errors.length > 0) {
  console.error("server-integration-ci FAIL: completeness/disjointness violations:");
  for (const err of errors) console.error(`  - ${err}`);
  process.exit(1);
}

console.error(`server-integration-ci CHECK_OK: total=${live.size} ci-1=${counts["ci-1"]} shard-1=${counts["shard-1"]} shard-2=${counts["shard-2"]} shard-3=${counts["shard-3"]}`);
process.stdout.write(selected.join("\n"));
NODE
)"

[[ "${MODE}" == "check-only" ]] && exit 0

EXECUTED=0
while IFS=$'\t' read -r manifest pkg test_name features_col; do
  [[ -n "${manifest}" ]] || continue
  cmd=(cargo test --locked --manifest-path "${REPO_ROOT}/${manifest}" -p "${pkg}")
  [[ "${features_col}" == "-" ]] || cmd+=(--features "${features_col}")
  cmd+=(--test "${test_name}")
  OUT="$("${cmd[@]}" 2>&1)" || {
    echo "server-integration-ci FAIL: ${manifest} ${pkg} --test ${test_name}" >&2
    printf '%s\n' "${OUT}" >&2
    exit 1
  }
  if ! grep -Eq 'test result: ok\. [1-9][0-9]* passed; 0 failed;' <<<"${OUT}"; then
    echo "server-integration-ci FAIL: ${manifest} ${pkg} --test ${test_name} did not report >=1 passed test" >&2
    printf '%s\n' "${OUT}" >&2
    exit 1
  fi
  EXECUTED=$((EXECUTED + 1))
done <<EOF
${TARGET_LIST}
EOF

[[ "${EXECUTED}" -gt 0 ]] || { echo "server-integration-ci FAIL: zero integration targets executed for shard=${SHARD}" >&2; exit 1; }
echo "server-integration-ci RUN_OK: shard=${SHARD} executed=${EXECUTED}"