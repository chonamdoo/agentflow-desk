#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)

exec node -e '
const fs = require("node:fs");
const path = require("node:path");

const repoRoot = path.resolve(process.argv[1]);
const mode = process.argv[2] || "";

class CheckFailure extends Error {}
const failCheck = (msg) => {
  throw new CheckFailure(msg);
};
class SmokeFailure extends Error {}
const failSmoke = (msg) => {
  throw new SmokeFailure(msg);
};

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
  "core/AGENTS.md",
  "server-rs/AGENTS.md",
  "app/AGENTS.md",
  "experiments/desk-gpui/AGENTS.md",
  "mobile/AGENTS.md",
  "docs/design/nara/AGENTS.md",
  "design/SPEC/IMPLEMENTER-GUIDE.md",
  "design/SPEC/CONTRACTS.md",
  "M<n>.md",
  "design/DESIGN.md",
];

const claudeFiles = [
  "CLAUDE.md",
  "app/CLAUDE.md",
  "server-rs/CLAUDE.md",
  "experiments/desk-gpui/CLAUDE.md",
  "mobile/CLAUDE.md",
  "docs/design/nara/CLAUDE.md",
];

const subdirAgents = [
  { rel: "docs/design/nara/AGENTS.md", mustInclude: ["template-slot.html", "design/tokens/shared-parts.json", "tools/export-nara-preview.mjs", "check-feature-links.mjs all"] },
  { rel: "server-rs/AGENTS.md", mustInclude: ["../AGENTS.md", "cargo test --locked --manifest-path server-rs/Cargo.toml", "sh tools/lint-diff.sh --staged", "bash tools/check-adr-ci.sh"] },
  { rel: "experiments/desk-gpui/AGENTS.md", mustInclude: ["../../AGENTS.md", "experiments/desk-gpui/Cargo.toml", "sh tools/lint-diff.sh --staged"] },
  { rel: "mobile/AGENTS.md", mustInclude: ["../AGENTS.md", "./gradlew testDebugUnitTest", "mobile/ios/Packages/AgentFlowKit", "mobile/ios/AgentFlow.xcodeproj", "sh tools/lint-diff.sh --staged"] },
  { rel: "app/AGENTS.md", mustInclude: ["pnpm", "AGENTS.md"] },
];

const inlineCodeRe = /`[^`\r\n]*`/g;
const mdLinkRe = /\]\(([^)\r\n]+)\)/g;
const headingRe = /^#{2,3}\s+([0-9]+(?:\.[0-9]+)?)\b/;

const runChecks = (rootArg) => {
  const resolvedRoot = path.resolve(rootArg);
  let root;
  try {
    root = fs.realpathSync(resolvedRoot);
  } catch (err) {
    if (err && (err.code === "ENOENT" || err.code === "ENOTDIR")) {
      failCheck("missing root: " + resolvedRoot);
    }
    throw err;
  }
  const rootPrefix = root + path.sep;
  const realCache = new Map();

  const assertContainedRealPath = (relOrAbs, label) => {
    let real = realCache.get(relOrAbs);
    if (real === undefined) {
      try {
        real = fs.realpathSync(relOrAbs);
      } catch (err) {
        if (err && (err.code === "ENOENT" || err.code === "ENOTDIR")) {
          failCheck(label + " target does not exist: " + relOrAbs);
        }
        throw err;
      }
      realCache.set(relOrAbs, real);
    }
    if (real !== root && !real.startsWith(rootPrefix)) {
      failCheck(label + " escapes repo via symlink or path traversal: " + relOrAbs);
    }
    return real;
  };

  const read = (rel) => {
    const full = path.resolve(root, rel);
    const real = assertContainedRealPath(full, "file " + rel);
    return fs.readFileSync(real, "utf8");
  };

  const checkLinks = (rel, txt) => {
    const withoutInlineCode = txt.replace(inlineCodeRe, "");
    const baseDir = path.dirname(path.join(root, rel));
    mdLinkRe.lastIndex = 0;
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
      assertContainedRealPath(path.resolve(baseDir, rawTarget), rel + " link " + rawTarget);
    }
  };

  const rootAgents = read("AGENTS.md");
  for (const token of requiredAnchors) {
    if (!rootAgents.includes(token)) {
      failCheck("root AGENTS.md missing mandatory anchor: " + token);
    }
  }
  checkLinks("AGENTS.md", rootAgents);

  for (const rel of claudeFiles) {
    const body = read(rel).trim();
    if (!body.split(/\r?\n/).some((line) => line.trim() === "@AGENTS.md")) {
      failCheck(rel + " must delegate via @AGENTS.md");
    }
  }

  for (const spec of subdirAgents) {
    const txt = read(spec.rel);
    for (const tok of spec.mustInclude) {
      if (!txt.includes(tok)) {
        failCheck(spec.rel + " missing expected pointer/command: " + tok);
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
      const match = headingRe.exec(line);
      if (match) set.add(match[1]);
    }
    return set;
  };

  const impSections = headingNumbers("design/SPEC/IMPLEMENTER-GUIDE.md");
  const contractsSections = headingNumbers("design/SPEC/CONTRACTS.md");
  for (const s of ["3", "4", "5", "6", "8"]) {
    if (!impSections.has(s)) failCheck("IMPLEMENTER-GUIDE.md missing section §" + s);
  }
  for (const s of ["0", "1", "2", "3", "4", "5", "6", "7", "7.6", "9", "11", "16", "18", "19", "20", "26", "27", "28"]) {
    if (!contractsSections.has(s)) failCheck("CONTRACTS.md missing section §" + s);
  }

  const rootBytes = Buffer.byteLength(rootAgents, "utf8");
  return "g6-docs-check PASS: root_agents_bytes=" + rootBytes + " claude_delegates=" + claudeFiles.length + " subdirs=" + subdirAgents.length;
};

try {
  console.log(runChecks(repoRoot));
} catch (err) {
  if (err instanceof CheckFailure) {
    console.error("g6-docs-check FAIL: " + err.message);
    process.exit(1);
  }
  throw err;
}

if (mode === "--self-test-only") {
  process.exit(0);
}

const fixtureDirs = [
  "core",
  "app",
  "server-rs",
  "experiments/desk-gpui",
  "mobile",
  "docs/design/nara",
  "design/SPEC",
  "docs/adr",
  "docs/qa",
  "tools",
  "design/model",
];

const fixtureFiles = [
  "AGENTS.md", "CLAUDE.md", "README.md", "REVIEW.md",
  "core/AGENTS.md",
  "app/AGENTS.md", "app/CLAUDE.md",
  "server-rs/AGENTS.md", "server-rs/CLAUDE.md",
  "experiments/desk-gpui/AGENTS.md", "experiments/desk-gpui/CLAUDE.md",
  "mobile/AGENTS.md", "mobile/CLAUDE.md",
  "docs/design/nara/AGENTS.md", "docs/design/nara/CLAUDE.md",
  "design/SPEC/IMPLEMENTER-GUIDE.md", "design/SPEC/CONTRACTS.md", "design/DESIGN.md",
  "design/SPEC/M0.md", "design/SPEC/M1.md", "design/SPEC/M2.md", "design/SPEC/M3.md", "design/SPEC/M4.md", "design/SPEC/M5.md", "design/SPEC/M6.md",
  "design/model/Cargo.toml", "tools/check-adr-ci.sh", "tools/gallery-gate.sh",
  "docs/qa/regression-scenarios.md",
  "docs/adr/0001-coding-and-design-principles.md",
  "docs/adr/0002-deletable-harness-working-bots-and-rust-core.md",
  "docs/adr/0008-design-system-ssot-and-shared-components.md",
  "docs/adr/0014-declarative-architecture-ci-and-self-improvement-rules.md",
  "docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md",
  "docs/adr/0026-gpui-screen-gallery-and-layout-gate.md",
  "docs/adr/0027-desk-capability-flags-and-fail-closed-gate.md",
  "docs/adr/0029-end-to-end-wiring-gates.md",
];

const fixtureContents = new Map(fixtureFiles.map((rel) => [rel, fs.readFileSync(path.join(repoRoot, rel))]));
const tmpBase = process.env.TMPDIR || "/tmp";
const tmpDir = fs.mkdtempSync(path.join(tmpBase, "af-g6-smoke."));

const assertFailsWith = (caseDir, expectedSubstr, label) => {
  try {
    runChecks(caseDir);
  } catch (err) {
    if (err instanceof CheckFailure) {
      if (!err.message.includes(expectedSubstr)) {
        failSmoke(label + " failed with unexpected reason: g6-docs-check FAIL: " + err.message);
      }
      return;
    }
    throw err;
  }
  failSmoke(label + " passed unexpectedly");
};

const runMutationCase = (baseDir, name, rel, mutateFn, expectedSubstr, label) => {
  try {
    runChecks(baseDir);
  } catch (err) {
    if (err instanceof CheckFailure) {
      failSmoke("pre-mutation positive check failed for case-" + name + ": " + err.message);
    }
    throw err;
  }
  const target = path.join(baseDir, rel);
  const original = fixtureContents.get(rel);
  try {
    mutateFn(target, original);
    assertFailsWith(baseDir, expectedSubstr, label);
  } finally {
    fs.rmSync(target, { force: true });
    fs.writeFileSync(target, original);
  }
};

try {
  const baseFixture = path.join(tmpDir, "base");
  for (const dir of fixtureDirs) {
    fs.mkdirSync(path.join(baseFixture, dir), { recursive: true });
  }
  for (const [rel, buf] of fixtureContents) {
    fs.writeFileSync(path.join(baseFixture, rel), buf);
  }
  try {
    runChecks(baseFixture);
  } catch (err) {
    if (err instanceof CheckFailure) {
      failSmoke("isolated positive fixture rejected: " + err.message);
    }
    throw err;
  }

  runMutationCase(
    baseFixture,
    "anchor",
    "AGENTS.md",
    (target, orig) => fs.writeFileSync(target, orig.toString("utf8").replace("run.done", "REMOVED")),
    "missing mandatory anchor: run.done",
    "missing mandatory anchor"
  );

  runMutationCase(
    baseFixture,
    "delegate",
    "server-rs/CLAUDE.md",
    (target) => fs.writeFileSync(target, "wrong\n"),
    "server-rs/CLAUDE.md must delegate via @AGENTS.md",
    "broken CLAUDE.md @AGENTS.md delegation"
  );

  runMutationCase(
    baseFixture,
    "section28",
    "design/SPEC/CONTRACTS.md",
    (target, orig) => fs.writeFileSync(target, orig.toString("utf8").replace(/^## 28\. /m, "## 999. ")),
    "CONTRACTS.md missing section §28",
    "missing CONTRACTS section §28"
  );

  const outsideFile = path.join(tmpDir, "outside.md");
  fs.writeFileSync(outsideFile, "outside\n");
  runMutationCase(
    baseFixture,
    "symlink",
    "design/SPEC/M0.md",
    (target) => {
      fs.rmSync(target);
      fs.symlinkSync(outsideFile, target);
    },
    "escapes repo via symlink or path traversal",
    "symlink escaping repo"
  );

  console.log("g6-docs-smoke PASS (positive + 4 isolated disable-to-fail cases)");
} catch (err) {
  if (err instanceof SmokeFailure) {
    console.error("FAIL: " + err.message);
    process.exitCode = 1;
  } else {
    throw err;
  }
} finally {
  fs.rmSync(tmpDir, { recursive: true, force: true });
}
' "$REPO_ROOT" "${1:-}"
