#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)

run_checks() {
  root="$1"
  node -e '
const fs = require("node:fs");
const path = require("node:path");

const root = path.resolve(process.argv[1]);
const fail = (msg) => {
  console.error("g6-docs-check FAIL: " + msg);
  process.exit(1);
};

const read = (rel) => {
  const full = path.join(root, rel);
  if (!fs.existsSync(full)) fail("missing file: " + rel);
  return fs.readFileSync(full, "utf8");
};

const rootAgents = read("AGENTS.md");
const requiredAnchors = [
  "0001-coding-and-design-principles.md",
  "0002-deletable-harness-working-bots-and-rust-core.md",
  "0008-design-system-ssot-and-shared-components.md",
  "0023-large-codebase-context-scoping-and-harness-boundaries.md",
  "0029-end-to-end-wiring-gates.md",
  "REVIEW.md",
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
  "design/DESIGN.md",
];
for (const token of requiredAnchors) {
  if (!rootAgents.includes(token)) {
    fail("root AGENTS.md missing mandatory anchor: " + token);
  }
}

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
  const mdLinkRe = /\]\(([^)]+)\)/g;
  let m;
  while ((m = mdLinkRe.exec(txt)) !== null) {
    const rawTarget = m[1].split("#")[0];
    if (!rawTarget || rawTarget.startsWith("http://") || rawTarget.startsWith("https://")) continue;
    const resolved = path.resolve(path.dirname(path.join(root, spec.rel)), rawTarget);
    if (!resolved.startsWith(root + path.sep) && resolved !== root) {
      fail(spec.rel + " link escapes repo: " + rawTarget);
    }
    if (!fs.existsSync(resolved)) {
      fail(spec.rel + " broken link target: " + rawTarget);
    }
  }
}

const mdLinkReRoot = /\]\(([^)]+)\)/g;
let rm;
while ((rm = mdLinkReRoot.exec(rootAgents)) !== null) {
  const rawTarget = rm[1].split("#")[0];
  if (!rawTarget || rawTarget.startsWith("http://") || rawTarget.startsWith("https://")) continue;
  const resolved = path.resolve(root, rawTarget);
  if (!resolved.startsWith(root + path.sep) && resolved !== root) {
    fail("AGENTS.md link escapes repo: " + rawTarget);
  }
  if (!fs.existsSync(resolved)) {
    fail("AGENTS.md broken link target: " + rawTarget);
  }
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

mkdir -p "$TMP_DIR/repo/app" "$TMP_DIR/repo/server-rs" "$TMP_DIR/repo/experiments/desk-gpui" "$TMP_DIR/repo/mobile" "$TMP_DIR/repo/design/SPEC" "$TMP_DIR/repo/docs/adr" "$TMP_DIR/repo/docs/qa" "$TMP_DIR/repo/tools" "$TMP_DIR/repo/design/model" "$TMP_DIR/repo/crates/af-provider-exec"
for f in \
  AGENTS.md CLAUDE.md REVIEW.md Cargo.toml \
  app/AGENTS.md app/CLAUDE.md \
  server-rs/AGENTS.md server-rs/CLAUDE.md \
  experiments/desk-gpui/AGENTS.md experiments/desk-gpui/CLAUDE.md \
  mobile/AGENTS.md mobile/CLAUDE.md \
  design/SPEC/IMPLEMENTER-GUIDE.md design/SPEC/CONTRACTS.md design/DESIGN.md \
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
  cp "$REPO_ROOT/$f" "$TMP_DIR/repo/$f"
done

if ! run_checks "$TMP_DIR/repo" >/dev/null; then
  echo "FAIL: isolated positive fixture rejected" >&2
  exit 1
fi

cp "$TMP_DIR/repo/AGENTS.md" "$TMP_DIR/AGENTS.md.orig"
node -e '
const fs = require("node:fs");
const p = process.argv[1];
fs.writeFileSync(p, fs.readFileSync(p, "utf8").replace("run.done", "REMOVED"));
' "$TMP_DIR/repo/AGENTS.md"
if run_checks "$TMP_DIR/repo" >/dev/null 2>&1; then
  echo "FAIL: missing mandatory anchor passed unexpectedly" >&2
  exit 1
fi
cp "$TMP_DIR/AGENTS.md.orig" "$TMP_DIR/repo/AGENTS.md"

printf 'wrong\n' > "$TMP_DIR/repo/server-rs/CLAUDE.md"
if run_checks "$TMP_DIR/repo" >/dev/null 2>&1; then
  echo "FAIL: broken CLAUDE.md @AGENTS.md delegation passed unexpectedly" >&2
  exit 1
fi
printf '@AGENTS.md\n' > "$TMP_DIR/repo/server-rs/CLAUDE.md"

node -e '
const fs = require("node:fs");
const p = process.argv[1];
fs.writeFileSync(p, fs.readFileSync(p, "utf8").replace(/^## 28\. /m, "## 999. "));
' "$TMP_DIR/repo/design/SPEC/CONTRACTS.md"
if run_checks "$TMP_DIR/repo" >/dev/null 2>&1; then
  echo "FAIL: missing CONTRACTS section §28 passed unexpectedly" >&2
  exit 1
fi

echo "g6-docs-smoke PASS (positive + 3 disable-to-fail cases)"
