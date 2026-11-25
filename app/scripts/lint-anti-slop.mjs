import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { extname, join, posix, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const ANTI_SLOP_RULES = Object.freeze([
  "no-static-extension-import",
  "no-inspiration-names",
  "no-primary-ui-forbidden-tokens",
  "hot-path-no-timers",
  "hot-path-no-per-tick-alloc-or-sort",
  "p5-no-slop-comments-or-empty-catch",
  "no-silent-catch",
  "no-stub-ok-true",
  "no-unreferenced-internal-export",
]);

const SKIP_DIRS = new Set([
  "node_modules",
  "dist",
  ".git",
  ".turbo",
  "drizzle",
  "target",
  "__tests__",
  "release",
  "release-test",
  ".stage",
]);

const CODE_EXTS = new Set([".ts", ".tsx", ".mts", ".cts", ".mjs", ".js", ".cjs", ".rs"]);
const TEST_OR_FIXTURE_RE =
  /(?:^|\/)(?:test|tests|e2e|fixtures|parity)(?:\/|$)|\.test\.[cm]?[jt]sx?$/;

const STATIC_EXT_IMPORT_RE =
  /(?:import\s+(?:[\s\S]*?\s+from\s+)?|require\s*\(\s*|export\s+[\s\S]*?\s+from\s+)["'][^"']*extensions\/ext-mcp-[a-z0-9-]+[^"']*["']|\bmod\s+ext_mcp_[a-z0-9_]+\b/g;

const INSPIRATION_NAMES_RE =
  /\b(?:orca|rakazo|hermes|openclaw|nanoclaw|goose|antigravity|paseo)\b/gi;

const PRIMARY_UI_FORBIDDEN_RE =
  /\b(?:L0|L1|L2|L3|Class\s+B|(?:Input)?Arbiter|SOUL\s+SHA-256|native_recipe_v2|Inert)\b/g;

const HOT_TIMER_RE = /\b(?:setInterval|setTimeout|setImmediate)\s*\(/g;

const HOT_ALLOC_OR_SORT_RE =
  /\bnew\s+(?:Set|Map)\s*\(|\[\s*\.\.\.[^\]\n]+\]\.sort\(|\.(?:sort|toSorted)\s*\(/g;

const BANNER_OR_TODO_RE =
  /(?:\/\/\s*(?:={3,}|-{3,}|\*{3,})|\/\*\s*(?:={3,}|-{3,})|\/\/\s*(?:TODO|FIXME|HACK|XXX)\b)/g;

const SUPPRESSION_RE = /(?:#\[allow\(|biome-ignore|eslint-disable|@ts-ignore|@ts-expect-error)/g;

const SILENT_CATCH_RE =
  /\bcatch\s*(?:\(([^)]*)\))?\s*\{\s*(?:(?:void\s+[A-Za-z0-9_$]+|undefined|null)\s*;?\s*)?\}/g;

const STUB_OK_TRUE_RE =
  /\breturn\s*\{\s*ok\s*:\s*true\s*\}\s*;|=>\s*\(\s*\{\s*ok\s*:\s*true\s*\}\s*\)/g;

const INTERNAL_EXPORT_DECL_RE =
  /^\s*export\s+(?:async\s+)?(?:function|const|class)\s+([A-Za-z0-9_$]+)\b/gm;

const P5_SCOPED_PATH_RE =
  /^(?:extensions\/|app\/apps\/server\/src\/bots\/(?:mcp-client|mcp-tasks|subscriptions|board|import|hosts|p45-wiring|af-delegation|backup)\/|app\/apps\/server\/src\/bots\/runtime\/(?:bot-live-run|file-bridge|skill-staging)\.ts$|app\/apps\/server\/src\/extensions\/|app\/apps\/server\/src\/server\.ts$|app\/apps\/server\/src\/db\/schema-p5\.ts$|app\/apps\/server\/src\/routes\/bots(?:-templates|-p45)?\.ts$|app\/apps\/server\/src\/bots\/scenarios\/builtin-template-catalog\.ts$|app\/packages\/contracts\/src\/(?:p5-[^/]+|p45-templates)\.ts$|app\/apps\/web\/src\/routes\/bots\.tsx$|app\/apps\/web\/src\/components\/bots\/[^/]+\.tsx?$)/;

const P5_LEGACY_SILENT_ALLOWLIST = new Set([
  "app/apps/server/src/bots/import/bring-it-over.ts",
  "app/apps/server/src/bots/runtime/file-bridge.ts",
  "app/apps/server/src/bots/runtime/skill-staging.ts",
  "app/apps/server/src/routes/bots-p45.ts",
  "app/apps/web/src/components/bots/bot-workspace.tsx",
  "app/apps/web/src/components/bots/bots-api.ts",
  "app/apps/web/src/components/bots/bot-board-projection.hot.ts",
]);

const ENTRYPOINT_OR_BARREL_RE =
  /(?:^|\/)(?:index|server|app|main)\.[cm]?[jt]sx?$|\.d\.[cm]?ts$|\/routes\/|\/src\/db\/schema[^/]*\.ts$|app\/packages\/contracts\//;

const P5_PRIMARY_UI_PATH_RE =
  /^(?:app\/apps\/web\/src\/components\/bots\/(?!.*diagnostics-drawer).*\.tsx|app\/apps\/web\/src\/routes\/bots\.tsx)$/;

const LEGACY_P4_UI_ALLOWLIST = new Set([
  "app/apps/web/src/components/bots/bot-create-modal.tsx",
  "app/apps/web/src/components/bots/bot-chat-pane.tsx",
  "app/apps/web/src/components/bots/bot-inspector.tsx",
  "app/apps/web/src/components/bots/bot-pack-gallery.tsx",
  "app/apps/web/src/components/bots/p45-pages/BotsNeedsYouCard.tsx",
  "app/apps/web/src/components/bots/p45-pages/BotsWorkspacePage.tsx",
  "app/apps/web/src/components/bots/p45-pages/ScenarioGalleryPage.tsx",
  "app/apps/web/src/components/bots/p45-pages/StudioWorkspacePage.tsx",
]);

const IMPORTER_SOURCE_ALLOWLIST_RE =
  /^app\/apps\/server\/src\/bots\/import\/|^app\/packages\/contracts\/src\/p45-templates\.ts$/;

function toPosix(p) {
  return p.split("\\").join(posix.sep);
}

function lineNumberAt(text, offset) {
  let line = 1;
  for (let i = 0; i < offset && i < text.length; i += 1) {
    if (text.charCodeAt(i) === 10) line += 1;
  }
  return line;
}

function walkFiles(rootDir, baseDir, out) {
  if (!existsSync(rootDir)) return;
  for (const entry of readdirSync(rootDir, { withFileTypes: true })) {
    if (SKIP_DIRS.has(entry.name)) continue;
    const full = join(rootDir, entry.name);
    if (entry.isDirectory()) {
      walkFiles(full, baseDir, out);
      continue;
    }
    if (!entry.isFile()) continue;
    if (!CODE_EXTS.has(extname(entry.name).toLowerCase())) continue;
    const rel = toPosix(relative(baseDir, full));
    out.push({ full, rel });
  }
}

function listGitPaths(repoRoot, args) {
  const stdout = execFileSync("git", args, {
    cwd: repoRoot,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
  return stdout
    .split(/\r?\n/)
    .map((line) => toPosix(line.trim()))
    .filter((line) => line.length > 0);
}

function listStagedFiles(repoRoot) {
  return new Set(listGitPaths(repoRoot, ["diff", "--cached", "--name-only", "--diff-filter=ACMR"]));
}

function resolveGitMergeBase(repoRoot, baseBranch = "main") {
  let out;
  try {
    out = execFileSync("git", ["merge-base", baseBranch, "HEAD"], {
      cwd: repoRoot,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    }).trim();
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    throw new Error(
      `lint-anti-slop: failed to resolve merge-base against "${baseBranch}": ${message}`,
    );
  }
  if (out.length === 0) {
    throw new Error(`lint-anti-slop: empty merge-base against "${baseBranch}"`);
  }
  return out;
}

function listChangedFiles(repoRoot, baseBranch = "main") {
  resolveGitMergeBase(repoRoot, baseBranch);
  const paths = [
    ...listGitPaths(repoRoot, ["diff", "--cached", "--name-only", "--diff-filter=ACMR"]),
    ...listGitPaths(repoRoot, ["diff", "--name-only", "--diff-filter=ACMR"]),
    ...listGitPaths(repoRoot, ["ls-files", "--others", "--exclude-standard"]),
    ...listGitPaths(repoRoot, [
      "diff",
      "--name-only",
      "--diff-filter=ACMR",
      `${baseBranch}...HEAD`,
    ]),
  ];
  return new Set(paths);
}

function stripDiagnosticsDrawerBlocks(source) {
  return source.replace(
    /<[^>]*data-diagnostics-drawer[\s\S]*?<\/(?:details|section|div|aside)>/g,
    "",
  );
}

function readGitFileAtRef(repoRoot, ref, relPath) {
  try {
    return execFileSync("git", ["show", `${ref}:${relPath}`], {
      cwd: repoRoot,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    });
  } catch {
    return null;
  }
}

export function findUnreferencedInternalExports(
  strictSourcesByPath,
  allSourcesByPath,
  baseSourcesByPath = new Map(),
) {
  const violations = [];
  for (const [relPath, source] of strictSourcesByPath.entries()) {
    const rel = toPosix(relPath);
    if (
      TEST_OR_FIXTURE_RE.test(rel) ||
      ENTRYPOINT_OR_BARREL_RE.test(rel) ||
      rel === "app/scripts/lint-anti-slop.mjs" ||
      rel === "app/scripts/lint-anti-slop.test.mjs"
    ) {
      continue;
    }
    const baseSource = baseSourcesByPath.get(relPath) ?? null;
    const baseExports = new Set();
    if (typeof baseSource === "string") {
      INTERNAL_EXPORT_DECL_RE.lastIndex = 0;
      for (const baseMatch of baseSource.matchAll(INTERNAL_EXPORT_DECL_RE)) {
        if (baseMatch[1]) baseExports.add(baseMatch[1]);
      }
    }
    INTERNAL_EXPORT_DECL_RE.lastIndex = 0;
    for (const match of source.matchAll(INTERNAL_EXPORT_DECL_RE)) {
      const symbol = match[1];
      if (!symbol || baseExports.has(symbol)) continue;
      const identRe = new RegExp(`\\b${symbol}\\b`);
      let referencedElsewhere = false;
      for (const [otherPath, otherSource] of allSourcesByPath.entries()) {
        if (toPosix(otherPath) === rel) continue;
        if (identRe.test(otherSource)) {
          referencedElsewhere = true;
          break;
        }
      }
      if (!referencedElsewhere) {
        violations.push({
          rule: "no-unreferenced-internal-export",
          file: rel,
          line: lineNumberAt(source, match.index ?? 0),
          snippet: match[0].trim().slice(0, 120),
        });
      }
    }
  }
  return violations;
}

export function scanSourceForAntiSlop(relPath, source, options = {}) {
  const rel = toPosix(relPath);
  const violations = [];
  const isTest = TEST_OR_FIXTURE_RE.test(rel);
  const isLintSelf =
    rel === "app/scripts/lint-anti-slop.mjs" || rel === "app/scripts/lint-anti-slop.test.mjs";
  if (isLintSelf) return violations;

  if (
    !isTest &&
    (rel.startsWith("app/") || rel.startsWith("crates/")) &&
    !rel.startsWith("extensions/")
  ) {
    STATIC_EXT_IMPORT_RE.lastIndex = 0;
    for (const match of source.matchAll(STATIC_EXT_IMPORT_RE)) {
      violations.push({
        rule: "no-static-extension-import",
        file: rel,
        line: lineNumberAt(source, match.index ?? 0),
        snippet: match[0].trim().slice(0, 120),
      });
    }
  }

  const strictMode = options.strict === true;
  const legacyUnchanged = !strictMode && P5_LEGACY_SILENT_ALLOWLIST.has(rel);
  const enforceHotAlloc =
    !isTest && (rel.endsWith(".hot.ts") || rel.endsWith(".hot.tsx")) && !legacyUnchanged;

  if (rel.endsWith(".hot.ts") || rel.endsWith(".hot.tsx")) {
    HOT_TIMER_RE.lastIndex = 0;
    for (const match of source.matchAll(HOT_TIMER_RE)) {
      violations.push({
        rule: "hot-path-no-timers",
        file: rel,
        line: lineNumberAt(source, match.index ?? 0),
        snippet: match[0].trim(),
      });
    }
    if (enforceHotAlloc) {
      HOT_ALLOC_OR_SORT_RE.lastIndex = 0;
      for (const match of source.matchAll(HOT_ALLOC_OR_SORT_RE)) {
        violations.push({
          rule: "hot-path-no-per-tick-alloc-or-sort",
          file: rel,
          line: lineNumberAt(source, match.index ?? 0),
          snippet: match[0].trim().slice(0, 120),
        });
      }
    }
  }

  const inP5Scope = P5_SCOPED_PATH_RE.test(rel) || strictMode;

  if (
    !isTest &&
    inP5Scope &&
    (rel.startsWith("app/") || rel.startsWith("extensions/")) &&
    !IMPORTER_SOURCE_ALLOWLIST_RE.test(rel)
  ) {
    INSPIRATION_NAMES_RE.lastIndex = 0;
    for (const match of source.matchAll(INSPIRATION_NAMES_RE)) {
      violations.push({
        rule: "no-inspiration-names",
        file: rel,
        line: lineNumberAt(source, match.index ?? 0),
        snippet: match[0],
      });
    }
  }

  if (!isTest && P5_PRIMARY_UI_PATH_RE.test(rel) && !LEGACY_P4_UI_ALLOWLIST.has(rel)) {
    const visibleSource = stripDiagnosticsDrawerBlocks(source);
    PRIMARY_UI_FORBIDDEN_RE.lastIndex = 0;
    for (const match of visibleSource.matchAll(PRIMARY_UI_FORBIDDEN_RE)) {
      violations.push({
        rule: "no-primary-ui-forbidden-tokens",
        file: rel,
        line: lineNumberAt(visibleSource, match.index ?? 0),
        snippet: match[0],
      });
    }
  }

  if (!isTest && inP5Scope) {
    for (const regex of [BANNER_OR_TODO_RE, SUPPRESSION_RE]) {
      regex.lastIndex = 0;
      for (const match of source.matchAll(regex)) {
        violations.push({
          rule: "p5-no-slop-comments-or-empty-catch",
          file: rel,
          line: lineNumberAt(source, match.index ?? 0),
          snippet: match[0].trim().slice(0, 120),
        });
      }
    }
    if (!legacyUnchanged) {
      SILENT_CATCH_RE.lastIndex = 0;
      for (const match of source.matchAll(SILENT_CATCH_RE)) {
        violations.push({
          rule: "no-silent-catch",
          file: rel,
          line: lineNumberAt(source, match.index ?? 0),
          snippet: match[0].trim().slice(0, 120),
        });
      }
      STUB_OK_TRUE_RE.lastIndex = 0;
      for (const match of source.matchAll(STUB_OK_TRUE_RE)) {
        violations.push({
          rule: "no-stub-ok-true",
          file: rel,
          line: lineNumberAt(source, match.index ?? 0),
          snippet: match[0].trim().slice(0, 120),
        });
      }
    }
  }

  return violations;
}

export function runAntiSlopLint(options = {}) {
  const scriptDir = fileURLToPath(new URL(".", import.meta.url));
  const repoRoot = options.repoRoot ?? resolve(scriptDir, "../..");
  const stagedOnly = options.staged === true;
  const baseBranch = options.baseBranch ?? "main";
  const stagedSet = stagedOnly ? listStagedFiles(repoRoot) : new Set();
  const changedSet = stagedOnly ? stagedSet : listChangedFiles(repoRoot, baseBranch);
  const baseRef = stagedOnly ? "HEAD" : resolveGitMergeBase(repoRoot, baseBranch);

  const files = [];
  for (const sub of ["app", "crates", "extensions"]) {
    walkFiles(join(repoRoot, sub), repoRoot, files);
  }

  const violations = [];
  const allSources = new Map();
  const strictSources = new Map();
  const baseSources = new Map();
  let scanned = 0;
  for (const file of files) {
    let stat;
    try {
      stat = statSync(file.full);
    } catch {
      continue;
    }
    if (!stat.isFile()) continue;
    const source = readFileSync(file.full, "utf8");
    allSources.set(file.rel, source);
    if (stagedOnly && !stagedSet.has(file.rel)) continue;
    scanned += 1;
    const strict = changedSet.has(file.rel);
    if (strict) {
      strictSources.set(file.rel, source);
      const baseText = readGitFileAtRef(repoRoot, baseRef, file.rel);
      if (baseText !== null) {
        baseSources.set(file.rel, baseText);
      }
    }
    violations.push(...scanSourceForAntiSlop(file.rel, source, { strict }));
  }

  violations.push(...findUnreferencedInternalExports(strictSources, allSources, baseSources));

  return { scanned, violations };
}

const isMain = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const staged = process.argv.includes("--staged");
  const { scanned, violations } = runAntiSlopLint({ staged });
  if (violations.length > 0) {
    for (const v of violations) {
      console.error(`lint-anti-slop: [${v.rule}] ${v.file}:${v.line}: ${v.snippet}`);
    }
    console.error(`lint-anti-slop: FAILED (${violations.length} violation(s) in ${scanned} files)`);
    process.exit(1);
  }
  console.log(`lint-anti-slop: OK (${scanned} files scanned, 0 violations)`);
}
