#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)

run_checks() {
  root="$1"
  node -e '
const fs = require("node:fs");
const path = require("node:path");

const rootArg = path.resolve(process.argv[1]);
if (!fs.existsSync(rootArg)) {
  console.error("g6-docs-check FAIL: missing root: " + rootArg);
  process.exit(1);
}
const root = fs.realpathSync(rootArg);
const fail = (msg) => {
  console.error("g6-docs-check FAIL: " + msg);
  process.exit(1);
};

const assertContainedRealPath = (relOrAbs, label) => {
  if (!fs.existsSync(relOrAbs)) fail(label + " target does not exist: " + relOrAbs);
  const real = fs.realpathSync(relOrAbs);
  if (real !== root && !real.startsWith(root + path.sep)) {
    fail(label + " escapes repo via symlink or path traversal: " + relOrAbs);
  }
  return real;
};

const read = (rel) => {
  const full = path.resolve(root, rel);
  const real = assertContainedRealPath(full, "file " + rel);
  return fs.readFileSync(real, "utf8");
};

const checkLinks = (rel, txt) => {
  const withoutInlineCode = txt.replace(/`[^`\r\n]*`/g, "");
  const mdLinkRe = /\]\(([^)\r\n]+)\)/g;
  let m;
  while ((m = mdLinkRe.exec(withoutInlineCode)) !== null) {
    let rawTarget = m[1].trim();
    if (rawTarget.startsWith("<")) {
      const endAngle = rawTarget.indexOf(">");
      if (endAngle > 0) rawTarget = rawTarget.slice(1, endAngle).trim();
    } else {
      rawTarget = rawTarget.split(/\s+/)[0];
    }
    rawTarget = rawTarget.split("#")[0];
    if (!rawTarget || rawTarget.startsWith("http://") || rawTarget.startsWith("https://")) continue;
    const resolved = path.resolve(path.dirname(path.join(root, rel)), rawTarget);
    assertContainedRealPath(resolved, rel + " link " + rawTarget);
  }
};

const rootAgents = read("AGENTS.md");
const requiredAnchors = [
  "0001-coding-and-design-principles.md",
  "0002-deletable-harness-working-bots-and-rust-core.md",
  "0008-design-system-ssot-and-shared-components.md",
  "0023-large-codebase-context-scoping-and-harness-boundaries.md",
  "0029-end-to-end-wiring-gates.md",
  "REVIEW.md",
  "MAX_REVIEW_ROUNDS = 3",
  "IMPLEMENTER-GUIDE §5",
  "run.done",
  "sh tools/lint-diff.sh --staged",
  "design/model/Cargo.toml",
  "abort_model",
  "docs/qa/regression-scenarios.md",
  "3~6개월",
  "server-rs/AGENTS.md",
  "app/AGENTS.md",
  "experiments/desk-gpui/AGENTS.md",
  "mobile/AGENTS.md",
  "design/SPEC/IMPLEMENTER-GUIDE.md",
  "design/SPEC/CONTRACTS.md",
  "M<n>.md",
  "design/DESIGN.md",
];
for (const token of requiredAnchors) {
  if (!rootAgents.includes(token)) {
    fail("root AGENTS.md missing mandatory anchor: " + token);
  }
}
checkLinks("AGENTS.md", rootAgents);

const claudeFiles = [
  "CLAUDE.md",
  "app/CLAUDE.md",
  "server-rs/CLAUDE.md",
  "experiments/desk-gpui/CLAUDE.md",
  "mobile/CLAUDE.md",
];
for (const rel of claudeFiles) {
  const body = read(rel).trim();
  if (!body.split(/\r?\n/).some((line) => line.trim() === "@AGENTS.md")) {
    fail(rel + " must delegate via @AGENTS.md");
  }
}

const subdirAgents = [
  { rel: "server-rs/AGENTS.md", mustInclude: ["../AGENTS.md", "cargo test --locked --manifest-path server-rs/Cargo.toml", "sh tools/lint-diff.sh --staged", "bash tools/check-adr-ci.sh"] },
  { rel: "experiments/desk-gpui/AGENTS.md", mustInclude: ["../../AGENTS.md", "experiments/desk-gpui/Cargo.toml", "sh tools/lint-diff.sh --staged"] },
  { rel: "mobile/AGENTS.md", mustInclude: ["../AGENTS.md", "./gradlew testDebugUnitTest", "mobile/ios/Packages/AgentFlowKit", "mobile/ios/AgentFlow.xcodeproj", "sh tools/lint-diff.sh --staged"] },
  { rel: "app/AGENTS.md", mustInclude: ["pnpm", "AGENTS.md"] },
];
for (const spec of subdirAgents) {
  const txt = read(spec.rel);
  for (const tok of spec.mustInclude) {
    if (!txt.includes(tok)) {
      fail(spec.rel + " missing expected pointer/command: " + tok);
    }
  }
  checkLinks(spec.rel, txt);
}

for (const n of ["0", "1", "2", "3", "4", "5", "6"]) {
  read("design/SPEC/M" + n + ".md");
}

const headingNumbers = (rel) => {
  const set = new Set();
  for (const line of read(rel).split(/\r?\n/)) {
    const match = /^#{2,3}\s+([0-9]+(?:\.[0-9]+)?)\b/.exec(line);
    if (match) set.add(match[1]);
  }
  return set;
};

const impSections = headingNumbers("design/SPEC/IMPLEMENTER-GUIDE.md");
const contractsSections = headingNumbers("design/SPEC/CONTRACTS.md");
for (const s of ["3", "4", "5", "6", "8"]) {
  if (!impSections.has(s)) fail("IMPLEMENTER-GUIDE.md missing section §" + s);
}
for (const s of ["0", "1", "2", "3", "4", "5", "6", "7", "7.6", "9", "11", "16", "18", "19", "20", "26", "27", "28"]) {
  if (!contractsSections.has(s)) fail("CONTRACTS.md missing section §" + s);
}

const rootBytes = Buffer.byteLength(rootAgents, "utf8");
console.log("g6-docs-check PASS: root_agents_bytes=" + rootBytes + " claude_delegates=" + claudeFiles.length + " subdirs=" + subdirAgents.length);
' "$root"
}

run_checks "$REPO_ROOT"

if [ "${1:-}" = "--self-test-only" ]; then
  exit 0
fi

TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/af-g6-smoke.XXXXXX")
trap 'rm -rf "$TMP_DIR"' EXIT

BASE_FIXTURE="$TMP_DIR/base"
mkdir -p "$BASE_FIXTURE/app" "$BASE_FIXTURE/server-rs" "$BASE_FIXTURE/experiments/desk-gpui" "$BASE_FIXTURE/mobile" "$BASE_FIXTURE/design/SPEC" "$BASE_FIXTURE/docs/adr" "$BASE_FIXTURE/docs/qa" "$BASE_FIXTURE/tools" "$BASE_FIXTURE/design/model" "$BASE_FIXTURE/crates/af-provider-exec"
for f in \
  AGENTS.md CLAUDE.md REVIEW.md Cargo.toml \
  app/AGENTS.md app/CLAUDE.md \
  server-rs/AGENTS.md server-rs/CLAUDE.md \
  experiments/desk-gpui/AGENTS.md experiments/desk-gpui/CLAUDE.md \
  mobile/AGENTS.md mobile/CLAUDE.md \
  design/SPEC/IMPLEMENTER-GUIDE.md design/SPEC/CONTRACTS.md design/DESIGN.md \
  design/SPEC/M0.md design/SPEC/M1.md design/SPEC/M2.md design/SPEC/M3.md design/SPEC/M4.md design/SPEC/M5.md design/SPEC/M6.md \
  design/model/Cargo.toml tools/check-adr-ci.sh tools/gallery-gate.sh \
  docs/qa/regression-scenarios.md \
  docs/adr/0001-coding-and-design-principles.md \
  docs/adr/0002-deletable-harness-working-bots-and-rust-core.md \
  docs/adr/0008-design-system-ssot-and-shared-components.md \
  docs/adr/0014-declarative-architecture-ci-and-self-improvement-rules.md \
  docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md \
  docs/adr/0026-gpui-screen-gallery-and-layout-gate.md \
  docs/adr/0027-desk-capability-flags-and-fail-closed-gate.md \
  docs/adr/0029-end-to-end-wiring-gates.md; do
  cp "$REPO_ROOT/$f" "$BASE_FIXTURE/$f"
done

if ! run_checks "$BASE_FIXTURE" >/dev/null; then
  echo "FAIL: isolated positive fixture rejected" >&2
  exit 1
fi

prepare_fresh_case() {
  case_dir="$TMP_DIR/case-$1"
  rm -rf "$case_dir"
  cp -R "$BASE_FIXTURE" "$case_dir"
  if ! run_checks "$case_dir" >/dev/null; then
    echo "FAIL: pre-mutation positive check failed for case-$1" >&2
    exit 1
  fi
}

assert_fails_with() {
  case_dir="$1"
  expected_substr="$2"
  label="$3"
  set +e
  OUT=$(run_checks "$case_dir" 2>&1)
  RC=$?
  set -e
  if [ "$RC" -eq 0 ]; then
    echo "FAIL: $label passed unexpectedly" >&2
    exit 1
  fi
  case "$OUT" in
    *"$expected_substr"* ) ;;
    * )
      echo "FAIL: $label failed with unexpected reason: $OUT" >&2
      exit 1
      ;;
  esac
}

prepare_fresh_case anchor
node -e '
const fs = require("node:fs");
const p = process.argv[1];
fs.writeFileSync(p, fs.readFileSync(p, "utf8").replace("run.done", "REMOVED"));
' "$TMP_DIR/case-anchor/AGENTS.md"
assert_fails_with "$TMP_DIR/case-anchor" "missing mandatory anchor: run.done" "missing mandatory anchor"

prepare_fresh_case delegate
printf 'wrong\n' > "$TMP_DIR/case-delegate/server-rs/CLAUDE.md"
assert_fails_with "$TMP_DIR/case-delegate" "server-rs/CLAUDE.md must delegate via @AGENTS.md" "broken CLAUDE.md @AGENTS.md delegation"

prepare_fresh_case section28
node -e '
const fs = require("node:fs");
const p = process.argv[1];
fs.writeFileSync(p, fs.readFileSync(p, "utf8").replace(/^## 28\. /m, "## 999. "));
' "$TMP_DIR/case-section28/design/SPEC/CONTRACTS.md"
assert_fails_with "$TMP_DIR/case-section28" "CONTRACTS.md missing section §28" "missing CONTRACTS section §28"

prepare_fresh_case symlink
printf 'outside\n' > "$TMP_DIR/outside.md"
rm "$TMP_DIR/case-symlink/design/SPEC/M0.md"
ln -s "$TMP_DIR/outside.md" "$TMP_DIR/case-symlink/design/SPEC/M0.md"
assert_fails_with "$TMP_DIR/case-symlink" "escapes repo via symlink or path traversal" "symlink escaping repo"

echo "g6-docs-smoke PASS (positive + 4 isolated disable-to-fail cases)"
