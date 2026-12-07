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
    *) echo "Unknown argument: $1" >&2; usage >&2; exit 2; ;;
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

function tokenizeShellLine(line) {
  const tokens = [];
  let cur = "";
  let inTok = false;
  let quote = null;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (quote === "'") {
      if (ch === "'") {
        quote = null;
      } else {
        cur += ch;
      }
      continue;
    }
    if (quote === '"') {
      if (ch === '"') {
        quote = null;
      } else if (ch === "`") {
        return null;
      } else if (ch === "$") {
        if (line.slice(i).startsWith("$REPO_ROOT") && !/[A-Za-z0-9_]/.test(line[i + 10] || "")) {
          cur += "$REPO_ROOT";
          i += 9;
        } else if (line.slice(i).startsWith("${REPO_ROOT}")) {
          cur += "${REPO_ROOT}";
          i += 11;
        } else {
          return null;
        }
      } else if (ch === "\\" && i + 1 < line.length && "\"\\$`".includes(line[i + 1])) {
        cur += line[++i];
      } else {
        cur += ch;
      }
      continue;
    }
    if (/\s/.test(ch)) {
      if (inTok) {
        tokens.push(cur);
        cur = "";
        inTok = false;
      }
      continue;
    }
    if ("|&;<>()`$*?[{".includes(ch)) {
      return null;
    }
    inTok = true;
    if (ch === "'" || ch === '"') {
      quote = ch;
    } else if (ch === "\\") {
      if (i + 1 >= line.length) return null;
      cur += line[++i];
    } else {
      cur += ch;
    }
  }
  if (quote !== null) return null;
  if (inTok) tokens.push(cur);
  return tokens;
}

const boolCargoFlags = new Set([
  "--locked",
  "--offline",
  "--frozen",
  "--quiet",
  "-q",
  "--verbose",
  "-v",
  "--release",
  "--no-fail-fast",
  "--all-targets",
  "--tests",
]);
const valueCargoFlags = new Set([
  "--manifest-path",
  "-p",
  "--package",
  "--test",
  "--target-dir",
  "--features",
  "--color",
  "--jobs",
  "-j",
  "--profile",
]);
const boolHarnessFlags = new Set(["--nocapture", "--show-output", "--quiet", "-q"]);
const valueHarnessFlags = new Set(["--color", "--format", "--test-threads"]);

function normalizeManifestArg(raw) {
  return raw.replace(/^(?:\$\{?REPO_ROOT\}?\/|\.\/)/, "");
}

function parseCi1CargoTestLine(line) {
  const tokens = tokenizeShellLine(line);
  if (!tokens || tokens.length < 2 || tokens[0] !== "cargo" || tokens[1] !== "test") {
    return null;
  }
  const rest = tokens.slice(2);
  const sep = rest.indexOf("--");
  const cargoArgs = sep === -1 ? rest : rest.slice(0, sep);
  const harnessArgs = sep === -1 ? [] : rest.slice(sep + 1);

  const manifests = [];
  const packages = [];
  const testTargets = [];
  const features = new Set();

  for (let i = 0; i < cargoArgs.length; i++) {
    const tok = cargoArgs[i];
    if (!tok.startsWith("-")) return null;
    if (boolCargoFlags.has(tok)) continue;

    let flag = tok;
    let val = null;
    const eq = tok.indexOf("=");
    if (eq !== -1) {
      flag = tok.slice(0, eq);
      val = tok.slice(eq + 1);
      if (!valueCargoFlags.has(flag) || !val) return null;
    } else if (valueCargoFlags.has(flag)) {
      if (i + 1 >= cargoArgs.length) return null;
      val = cargoArgs[++i];
      if (!val || val.startsWith("-")) return null;
    } else {
      return null;
    }

    if (flag === "--color" && !["auto", "always", "never"].includes(val)) return null;
    if ((flag === "--jobs" || flag === "-j") && !/^[1-9][0-9]*$/.test(val)) return null;
    if (flag === "--profile" && !/^[A-Za-z0-9_-]+$/.test(val)) return null;
    if (flag === "--target-dir" && /[\s*?\[\]{}$`]/.test(val)) return null;
    if (flag === "--manifest-path") {
      if (/[\s*?\[\]{}`]/.test(val)) return null;
      manifests.push(normalizeManifestArg(val));
    } else if (flag === "-p" || flag === "--package") {
      if (!/^[A-Za-z0-9_-]+$/.test(val)) return null;
      packages.push(val);
    } else if (flag === "--test") {
      if (!/^[A-Za-z0-9_-]+$/.test(val)) return null;
      testTargets.push(val);
    } else if (flag === "--features") {
      const parts = val.split(/[\s,]+/);
      if (parts.some((p) => !/^[A-Za-z0-9_-]+$/.test(p))) return null;
      for (const p of parts) features.add(p);
    }
  }

  for (let i = 0; i < harnessArgs.length; i++) {
    const tok = harnessArgs[i];
    if (!tok.startsWith("-")) return null;
    if (boolHarnessFlags.has(tok)) continue;

    let flag = tok;
    let val = null;
    const eq = tok.indexOf("=");
    if (eq !== -1) {
      flag = tok.slice(0, eq);
      val = tok.slice(eq + 1);
      if (!valueHarnessFlags.has(flag) || !val) return null;
    } else if (valueHarnessFlags.has(flag)) {
      if (i + 1 >= harnessArgs.length) return null;
      val = harnessArgs[++i];
      if (!val || val.startsWith("-")) return null;
    } else {
      return null;
    }

    if (flag === "--format" && !["pretty", "terse", "json"].includes(val)) return null;
    if (flag === "--test-threads" && !/^[1-9][0-9]*$/.test(val)) return null;
    if (flag === "--color" && !["auto", "always", "never"].includes(val)) return null;
  }

  if (manifests.length !== 1 || packages.length !== 1) return null;
  if (testTargets.length > 1) return null;
  return {
    manifest: manifests[0],
    pkg: packages[0],
    testName: testTargets.length === 1 ? testTargets[0] : null,
    features,
  };
}

const live = new Map([...readMeta("Cargo.toml"), ...readMeta("server-rs/Cargo.toml")]);

const ci1Commands = fs.readFileSync(adrCiScript, "utf8")
  .replace(/\\\r?\n/g, " ")
  .split(/\r?\n/)
  .map((l) => l.trim())
  .filter((l) => l && !l.startsWith("#"))
  .map(parseCi1CargoTestLine)
  .filter(Boolean);

function hasCi1Command(manifest, pkg, testName, requiredFeatures) {
  return ci1Commands.some(
    (cmd) =>
      cmd.manifest === manifest &&
      cmd.pkg === pkg &&
      cmd.testName === testName &&
      requiredFeatures.every((rf) => cmd.features.has(rf))
  );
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
  const requiredFeatures = live.get(key);
  let declaredFeatures = [];
  if (featuresCol !== "-") {
    const parts = featuresCol.split(",");
    if (parts.some((p) => !p) || new Set(parts).size !== parts.length) {
      errors.push(`target '${key}' has malformed features column '${featuresCol}' in ${shardsFile}:${i + 1}`);
      continue;
    }
    declaredFeatures = parts.slice().sort();
  }
  const featsExact =
    declaredFeatures.length === requiredFeatures.length &&
    requiredFeatures.every((rf, idx) => rf === declaredFeatures[idx]);
  if (!featsExact) {
    const want = requiredFeatures.length ? requiredFeatures.join(",") : "-";
    errors.push(`target '${key}' requires features '${want}' in ${shardsFile}:${i + 1} (got '${featuresCol}')`);
  }
  if (bucket === "ci-1") {
    const pkgKey = `${manifest}\t${pkg}`;
    const hasExact = ci1Allowed.has(key);
    const hasPkg = ci1Allowed.has(pkgKey);
    const testReq = hasExact ? ci1Allowed.get(key) : null;
    if ((!hasExact && !hasPkg) || !hasCi1Command(manifest, pkg, testReq, requiredFeatures)) {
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
