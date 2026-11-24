import { readdirSync, readFileSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, extname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

let cachedParseSync = null;

function getAstParseSync() {
  if (cachedParseSync) return cachedParseSync;
  const requireFromVitest = createRequire(import.meta.resolve("vitest"));
  const viteEntry = requireFromVitest.resolve("vite");
  const requireFromVite = createRequire(viteEntry);
  const rolldownExp = requireFromVite("rolldown/experimental");
  if (typeof rolldownExp?.parseSync !== "function") {
    throw new Error("lint-bot-walls: rolldown/experimental parseSync unavailable");
  }
  cachedParseSync = rolldownExp.parseSync;
  return cachedParseSync;
}

function parserFilenameFor(relPosix) {
  const ext = extname(relPosix).toLowerCase();
  if (ext === ".tsx" || ext === ".jsx" || ext === ".ts" || ext === ".js") return relPosix;
  if (ext === ".mts" || ext === ".cts") return `${relPosix}.ts`;
  return `${relPosix}.js`;
}

export const BANNED_WALL_PACKAGES = [
  "puppeteer-extra-plugin-stealth",
  "playwright-extra-plugin-stealth",
  "playwright-stealth",
  "puppeteer-stealth",
  "undetected-chromedriver",
  "rebrowser-puppeteer",
  "rebrowser-playwright",
  "2captcha",
  "@2captcha/captcha-solver",
  "anticaptcha",
  "@antiadmin/anticaptchaofficial",
  "capsolver",
  "capsolver-npm",
  "node-capsolver",
  "capmonster",
  "nopecha",
  "deathbycaptcha",
  "puppeteer-extra-plugin-recaptcha",
  "solver-captcha",
  "fingerprint-injector",
  "fingerprint-generator",
];

const BANNED_SET = new Set(BANNED_WALL_PACKAGES.map((p) => p.toLowerCase()));

const SKIP_DIRS = new Set([
  "node_modules",
  "dist",
  ".git",
  ".turbo",
  "drizzle",
  "test",
  "tests",
  "e2e",
  "fixtures",
  "__tests__",
]);

const CHECKED_EXTENSIONS = new Set([".ts", ".tsx", ".mts", ".cts", ".mjs", ".js", ".cjs"]);

function isBannedPackageSpecifier(specifier) {
  const lower = specifier.trim().toLowerCase();
  if (BANNED_SET.has(lower)) return true;
  for (const pkg of BANNED_SET) {
    if (lower.startsWith(`${pkg}/`)) return true;
  }
  return false;
}

function stringValue(node) {
  if (!node || typeof node !== "object") return null;
  if (node.type === "Literal" && typeof node.value === "string") return node.value;
  if (
    node.type === "TemplateLiteral" &&
    Array.isArray(node.expressions) &&
    node.expressions.length === 0 &&
    Array.isArray(node.quasis) &&
    node.quasis.length === 1
  ) {
    return node.quasis[0]?.value?.cooked ?? node.quasis[0]?.value?.raw ?? null;
  }
  return null;
}

function isNavigatorTarget(node) {
  if (!node || typeof node !== "object") return false;
  if (node.type === "Identifier" && node.name === "navigator") return true;
  if (node.type === "MemberExpression") {
    const propName = node.computed ? stringValue(node.property) : node.property?.name;
    if (propName === "navigator") return true;
    if (
      propName === "prototype" &&
      node.object?.type === "Identifier" &&
      node.object.name === "Navigator"
    ) {
      return true;
    }
    if (propName === "prototype" && isNavigatorTarget(node.object)) return true;
  }
  if (node.type === "CallExpression") {
    const callee = node.callee;
    if (
      callee?.type === "MemberExpression" &&
      callee.object?.name === "Object" &&
      callee.property?.name === "getPrototypeOf" &&
      Array.isArray(node.arguments) &&
      isNavigatorTarget(node.arguments[0])
    ) {
      return true;
    }
  }
  return false;
}

function isDefinePropertyCallee(callee) {
  if (callee?.type !== "MemberExpression") return false;
  const objName = callee.object?.type === "Identifier" ? callee.object.name : null;
  const propName = callee.computed ? stringValue(callee.property) : callee.property?.name;
  return (objName === "Object" || objName === "Reflect") && propName === "defineProperty";
}

function lineOfOffset(source, offset) {
  if (typeof offset !== "number" || offset < 0) return 1;
  let line = 1;
  for (let i = 0; i < offset && i < source.length; i += 1) {
    if (source.charCodeAt(i) === 10) line += 1;
  }
  return line;
}

function walkAst(node, visit) {
  if (!node || typeof node !== "object") return;
  visit(node);
  for (const key of Object.keys(node)) {
    if (key === "start" || key === "end" || key === "loc") continue;
    const child = node[key];
    if (Array.isArray(child)) {
      for (const item of child) {
        if (item && typeof item === "object" && typeof item.type === "string") {
          walkAst(item, visit);
        }
      }
    } else if (child && typeof child === "object" && typeof child.type === "string") {
      walkAst(child, visit);
    }
  }
}

export function scanPackageJsonForWallViolations(jsonText, relPosix) {
  const violations = [];
  let parsed;
  try {
    parsed = JSON.parse(jsonText);
  } catch {
    return violations;
  }
  const sections = ["dependencies", "devDependencies", "peerDependencies", "optionalDependencies"];
  for (const section of sections) {
    const deps = parsed?.[section];
    if (!deps || typeof deps !== "object") continue;
    for (const pkgName of Object.keys(deps)) {
      if (isBannedPackageSpecifier(pkgName)) {
        violations.push({
          file: relPosix,
          line: 1,
          rule: "BANNED_WALL_PACKAGE",
          detail: `Forbidden stealth/CAPTCHA-solver dependency "${pkgName}" in ${section}`,
        });
      }
    }
  }
  return violations;
}

export function scanSourceForWallViolations(source, relPosix) {
  const violations = [];
  const parsed = getAstParseSync()(parserFilenameFor(relPosix), source);
  const program = parsed?.program ?? parsed;
  walkAst(program, (node) => {
    if (
      (node.type === "ImportDeclaration" ||
        node.type === "ExportNamedDeclaration" ||
        node.type === "ExportAllDeclaration") &&
      node.source
    ) {
      const spec = stringValue(node.source);
      if (spec && isBannedPackageSpecifier(spec)) {
        violations.push({
          file: relPosix,
          line: lineOfOffset(source, node.start),
          rule: "BANNED_WALL_IMPORT",
          detail: `Forbidden stealth/CAPTCHA-solver import "${spec}"`,
        });
      }
    }
    if (node.type === "ImportExpression") {
      const spec = stringValue(node.source);
      if (spec && isBannedPackageSpecifier(spec)) {
        violations.push({
          file: relPosix,
          line: lineOfOffset(source, node.start),
          rule: "BANNED_WALL_IMPORT",
          detail: `Forbidden stealth/CAPTCHA-solver dynamic import "${spec}"`,
        });
      }
    }
    if (node.type === "CallExpression") {
      if (node.callee?.type === "Identifier" && node.callee.name === "require") {
        const spec = stringValue(node.arguments?.[0]);
        if (spec && isBannedPackageSpecifier(spec)) {
          violations.push({
            file: relPosix,
            line: lineOfOffset(source, node.start),
            rule: "BANNED_WALL_IMPORT",
            detail: `Forbidden stealth/CAPTCHA-solver require("${spec}")`,
          });
        }
      }
      if (
        isDefinePropertyCallee(node.callee) &&
        Array.isArray(node.arguments) &&
        node.arguments.length >= 2
      ) {
        const target = node.arguments[0];
        const prop = stringValue(node.arguments[1]);
        if (prop === "webdriver" && isNavigatorTarget(target)) {
          violations.push({
            file: relPosix,
            line: lineOfOffset(source, node.start),
            rule: "WEBDRIVER_OVERRIDE",
            detail: "Forbidden navigator.webdriver defineProperty override",
          });
        }
      }
    }
    if (node.type === "AssignmentExpression" && node.left?.type === "MemberExpression") {
      const propName = node.left.computed
        ? stringValue(node.left.property)
        : node.left.property?.name;
      if (propName === "webdriver" && isNavigatorTarget(node.left.object)) {
        violations.push({
          file: relPosix,
          line: lineOfOffset(source, node.start),
          rule: "WEBDRIVER_OVERRIDE",
          detail: "Forbidden navigator.webdriver assignment override",
        });
      }
    }
    const lit = stringValue(node);
    if (lit?.includes("AutomationControlled") && lit.includes("--disable-blink-features")) {
      violations.push({
        file: relPosix,
        line: lineOfOffset(source, node.start),
        rule: "AUTOMATION_CONTROLLED_FLAG",
        detail: "Forbidden Chromium --disable-blink-features=AutomationControlled stealth flag",
      });
    }
  });
  return violations;
}

export function runLintBotWalls(rootDir) {
  const root = resolve(rootDir);
  const violations = [];
  let scannedFiles = 0;

  function walk(dir) {
    for (const entry of readdirSync(dir)) {
      const full = join(dir, entry);
      const st = statSync(full);
      if (st.isDirectory()) {
        if (SKIP_DIRS.has(entry)) continue;
        walk(full);
        continue;
      }
      if (!st.isFile()) continue;
      const relPosix = relative(root, full).replace(/\\/g, "/");
      if (relPosix === "scripts/lint-bot-walls.mjs") continue;
      if (entry === "package.json") {
        scannedFiles += 1;
        violations.push(...scanPackageJsonForWallViolations(readFileSync(full, "utf8"), relPosix));
        continue;
      }
      if (!CHECKED_EXTENSIONS.has(extname(entry).toLowerCase())) continue;
      scannedFiles += 1;
      violations.push(...scanSourceForWallViolations(readFileSync(full, "utf8"), relPosix));
    }
  }

  walk(root);
  return { scannedFiles, violations };
}

const isMain =
  process.argv[1] && resolve(process.argv[1]) === resolve(fileURLToPath(import.meta.url));

if (isMain) {
  const appRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
  const targetArgIdx = process.argv.indexOf("--root");
  const rootDir =
    targetArgIdx >= 0 && process.argv[targetArgIdx + 1]
      ? resolve(process.argv[targetArgIdx + 1])
      : appRoot;
  const { scannedFiles, violations } = runLintBotWalls(rootDir);
  if (violations.length > 0) {
    for (const v of violations) {
      console.error(`${v.file}:${v.line} [${v.rule}] ${v.detail}`);
    }
    console.error(
      `lint-bot-walls: FAILED (${violations.length} violation(s) across ${scannedFiles} files)`,
    );
    process.exit(1);
  }
  console.log(`lint-bot-walls: OK (${scannedFiles} files scanned, 0 violations)`);
}
