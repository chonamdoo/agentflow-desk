import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { extname, join, posix, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const ANTI_SLOP_RULES = Object.freeze([
  "no-static-extension-import",
  "no-inspiration-names",
  "no-primary-ui-forbidden-tokens",
  "hot-path-no-timers",
  "p5-no-slop-comments-or-empty-catch",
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
  /\b(?:L0|L1|L2|L3|Class\s+B|Arbiter|SOUL\s+SHA-256|native_recipe_v2|Inert)\b/g;

const HOT_TIMER_RE = /\b(?:setInterval|setTimeout|setImmediate)\s*\(/g;

const BANNER_OR_TODO_RE =
  /(?:\/\/\s*(?:={3,}|-{3,}|\*{3,})|\/\*\s*(?:={3,}|-{3,})|\/\/\s*(?:TODO|FIXME|HACK|XXX)\b)/g;

const SUPPRESSION_RE = /(?:#\[allow\(|biome-ignore|eslint-disable|@ts-ignore|@ts-expect-error)/g;

const EMPTY_CATCH_RE = /\bcatch\s*(?:\([^)]*\))?\s*\{\s*\}/g;

const P5_SCOPED_PATH_RE =
  /^(?:extensions\/|app\/apps\/server\/src\/bots\/(?:mcp-client|mcp-tasks|subscriptions|board|import|hosts)\/|app\/apps\/server\/src\/extensions\/|app\/apps\/server\/src\/db\/schema-p5\.ts$|app\/apps\/server\/src\/routes\/bots-templates\.ts$|app\/apps\/server\/src\/bots\/scenarios\/builtin-template-catalog\.ts$|app\/packages\/contracts\/src\/(?:p5-[^/]+|p45-templates)\.ts$|app\/apps\/web\/src\/components\/bots\/(?:bot-template[^/]*|bot-import[^/]*|bot-create-selectors|work-board[^/]*|bots-sidebar[^/]*)\.tsx?$)/;

const P5_PRIMARY_UI_PATH_RE =
  /^app\/apps\/web\/src\/components\/bots\/(?!.*diagnostics-drawer).*\.tsx$/;

const LEGACY_P4_UI_ALLOWLIST = new Set([
  "app/apps/web/src/components/bots/bot-workspace.tsx",
  "app/apps/web/src/components/bots/bot-create-modal.tsx",
  "app/apps/web/src/components/bots/bot-chat-pane.tsx",
  "app/apps/web/src/components/bots/bot-inspector.tsx",
  "app/apps/web/src/components/bots/bot-pack-gallery.tsx",
  "app/apps/web/src/components/bots/p45-pages/BotPackInstallerModal.tsx",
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

function listStagedFiles(repoRoot) {
  try {
    const stdout = execFileSync("git", ["diff", "--cached", "--name-only", "--diff-filter=ACMR"], {
      cwd: repoRoot,
      encoding: "utf8",
    });
    return new Set(
      stdout
        .split(/\r?\n/)
        .map((line) => toPosix(line.trim()))
        .filter((line) => line.length > 0),
    );
  } catch {
    return new Set();
  }
}

function stripDiagnosticsDrawerBlocks(source) {
  return source.replace(
    /<[^>]*data-diagnostics-drawer[\s\S]*?<\/(?:details|section|div|aside)>/g,
    "",
  );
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
  }

  const inP5Scope = P5_SCOPED_PATH_RE.test(rel) || options.strict === true;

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
    for (const regex of [BANNER_OR_TODO_RE, SUPPRESSION_RE, EMPTY_CATCH_RE]) {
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
  }

  return violations;
}

export function runAntiSlopLint(options = {}) {
  const scriptDir = fileURLToPath(new URL(".", import.meta.url));
  const repoRoot = options.repoRoot ?? resolve(scriptDir, "../..");
  const stagedOnly = options.staged === true;
  const stagedSet = stagedOnly ? listStagedFiles(repoRoot) : new Set();

  const files = [];
  for (const sub of ["app", "crates", "extensions"]) {
    walkFiles(join(repoRoot, sub), repoRoot, files);
  }

  const violations = [];
  let scanned = 0;
  for (const file of files) {
    if (stagedOnly && !stagedSet.has(file.rel)) continue;
    let stat;
    try {
      stat = statSync(file.full);
    } catch {
      continue;
    }
    if (!stat.isFile()) continue;
    scanned += 1;
    const source = readFileSync(file.full, "utf8");
    violations.push(
      ...scanSourceForAntiSlop(file.rel, source, { strict: stagedOnly && stagedSet.has(file.rel) }),
    );
  }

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
