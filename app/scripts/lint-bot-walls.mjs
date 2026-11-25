import { existsSync, lstatSync, readdirSync, readFileSync } from "node:fs";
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

const ALWAYS_SKIP_DIRS = new Set(["node_modules", "dist", ".git", ".turbo", "drizzle"]);

const CHECKED_EXTENSIONS = new Set([".ts", ".tsx", ".mts", ".cts", ".mjs", ".js", ".cjs"]);

const INJECTED_WEBDRIVER_RE =
  /(?:Object\.(?:definePropert(?:y|ies)|getPrototypeOf)\s*\([^)]*navigator|Reflect\.(?:defineProperty|set)\s*\([^)]*navigator|navigator\s*(?:\.\s*__proto__|\[["'`]webdriver["'`]\]|\.\s*webdriver)\s*=|delete\s+(?:Object\.getPrototypeOf\s*\(\s*navigator\s*\)|navigator(?:\.__proto__)?|Navigator\.prototype)\s*(?:\.\s*webdriver|\[["'`]webdriver["'`]\]))/i;

function isTestDirectoryPath(relPosix) {
  return (
    /^(?:apps|packages)\/[^/]+\/(?:test|tests|e2e|fixtures|__tests__)(?:\/|$)/.test(relPosix) ||
    /^(?:test|tests|e2e|fixtures|__tests__)(?:\/|$)/.test(relPosix)
  );
}

function isBannedPackageSpecifier(specifier) {
  const lower = specifier.trim().toLowerCase();
  if (BANNED_SET.has(lower)) return true;
  for (const pkg of BANNED_SET) {
    if (lower.startsWith(`${pkg}/`)) return true;
  }
  return false;
}

function bannedPackageInVersionValue(value) {
  if (typeof value !== "string") return null;
  const lower = value.trim().toLowerCase();
  for (const pkg of BANNED_SET) {
    if (
      lower.startsWith(`npm:${pkg}@`) ||
      lower === `npm:${pkg}` ||
      lower.includes(`/${pkg}.git`) ||
      lower.includes(`/${pkg}#`) ||
      lower.endsWith(`/${pkg}`)
    ) {
      return pkg;
    }
  }
  return null;
}

function stringValue(node) {
  if (!node || typeof node !== "object") return null;
  if (node.type === "Literal" && typeof node.value === "string") return node.value;
  if (node.type === "BinaryExpression" && node.operator === "+") {
    const left = stringValue(node.left);
    const right = stringValue(node.right);
    if (left !== null && right !== null) return left + right;
    return null;
  }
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

function templateRawText(node) {
  if (node?.type !== "TemplateLiteral" || !Array.isArray(node.quasis)) return null;
  return node.quasis.map((q) => q?.value?.cooked ?? q?.value?.raw ?? "").join("");
}

function collectNavigatorAliases(program) {
  const aliases = new Set(["navigator"]);
  walkAst(program, (node) => {
    if (
      node.type === "VariableDeclarator" &&
      node.id?.type === "Identifier" &&
      isNavigatorTarget(node.init, aliases)
    ) {
      aliases.add(node.id.name);
    }
  });
  return aliases;
}

function isNavigatorTarget(node, aliases) {
  if (!node || typeof node !== "object") return false;
  if (node.type === "Identifier" && aliases.has(node.name)) return true;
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
    if (
      (propName === "prototype" || propName === "__proto__") &&
      isNavigatorTarget(node.object, aliases)
    ) {
      return true;
    }
  }
  if (node.type === "CallExpression") {
    const callee = node.callee;
    if (
      callee?.type === "MemberExpression" &&
      callee.object?.name === "Object" &&
      callee.property?.name === "getPrototypeOf" &&
      Array.isArray(node.arguments) &&
      isNavigatorTarget(node.arguments[0], aliases)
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

function isDefinePropertiesCallee(callee) {
  if (callee?.type !== "MemberExpression") return false;
  const objName = callee.object?.type === "Identifier" ? callee.object.name : null;
  const propName = callee.computed ? stringValue(callee.property) : callee.property?.name;
  return objName === "Object" && propName === "defineProperties";
}

function isReflectSetCallee(callee) {
  if (callee?.type !== "MemberExpression") return false;
  const objName = callee.object?.type === "Identifier" ? callee.object.name : null;
  const propName = callee.computed ? stringValue(callee.property) : callee.property?.name;
  return objName === "Reflect" && propName === "set";
}

function objectExpressionHasKey(node, keyName) {
  if (node?.type !== "ObjectExpression" || !Array.isArray(node.properties)) return false;
  return node.properties.some((prop) => {
    if (prop?.type !== "Property") return false;
    const key = prop.computed ? stringValue(prop.key) : (prop.key?.name ?? stringValue(prop.key));
    return key === keyName;
  });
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

function scanDepObject(obj, sectionPath, relPosix, violations) {
  if (!obj || typeof obj !== "object") return;
  if (Array.isArray(obj)) {
    for (const item of obj) {
      if (typeof item === "string" && isBannedPackageSpecifier(item)) {
        violations.push({
          file: relPosix,
          line: 1,
          rule: "BANNED_WALL_PACKAGE",
          detail: `Forbidden stealth/CAPTCHA-solver dependency "${item}" in ${sectionPath}`,
        });
      }
    }
    return;
  }
  for (const [pkgName, verVal] of Object.entries(obj)) {
    if (isBannedPackageSpecifier(pkgName)) {
      violations.push({
        file: relPosix,
        line: 1,
        rule: "BANNED_WALL_PACKAGE",
        detail: `Forbidden stealth/CAPTCHA-solver dependency "${pkgName}" in ${sectionPath}`,
      });
    }
    const aliased = bannedPackageInVersionValue(verVal);
    if (aliased) {
      violations.push({
        file: relPosix,
        line: 1,
        rule: "BANNED_WALL_PACKAGE",
        detail: `Forbidden aliased stealth/CAPTCHA-solver dependency "${pkgName}" -> "${verVal}" in ${sectionPath}`,
      });
    }
    if (verVal && typeof verVal === "object") {
      scanDepObject(verVal, `${sectionPath}.${pkgName}`, relPosix, violations);
    }
  }
}

export function scanPackageJsonForWallViolations(jsonText, relPosix) {
  const violations = [];
  let parsed;
  try {
    parsed = JSON.parse(jsonText);
  } catch (err) {
    violations.push({
      file: relPosix,
      line: 1,
      rule: "PARSE_ERROR",
      detail: `Failed to parse package.json: ${err instanceof Error ? err.message : String(err)}`,
    });
    return violations;
  }
  const sections = [
    "dependencies",
    "devDependencies",
    "peerDependencies",
    "optionalDependencies",
    "bundledDependencies",
    "bundleDependencies",
    "overrides",
    "resolutions",
  ];
  for (const section of sections) {
    if (parsed?.[section] !== undefined) {
      scanDepObject(parsed[section], section, relPosix, violations);
    }
  }
  if (parsed?.pnpm?.overrides !== undefined) {
    scanDepObject(parsed.pnpm.overrides, "pnpm.overrides", relPosix, violations);
  }
  return violations;
}

export function scanLockfileForWallViolations(lockText, relPosix) {
  const violations = [];
  const lines = lockText.split(/\r?\n/);
  for (let i = 0; i < lines.length; i += 1) {
    const raw = lines[i] ?? "";
    const match = /^\s+['"]?([@a-z0-9_.-]+(?:\/[a-z0-9_.-]+)?)@/i.exec(raw);
    if (!match?.[1]) continue;
    const pkg = match[1].toLowerCase();
    if (isBannedPackageSpecifier(pkg)) {
      violations.push({
        file: relPosix,
        line: i + 1,
        rule: "BANNED_WALL_LOCKFILE_PACKAGE",
        detail: `Forbidden transitive stealth/CAPTCHA-solver package "${pkg}" in lockfile`,
      });
    }
  }
  return violations;
}

export function scanSourceForWallViolations(source, relPosix) {
  const violations = [];
  let parsed;
  try {
    parsed = getAstParseSync()(parserFilenameFor(relPosix), source);
  } catch (err) {
    violations.push({
      file: relPosix,
      line: 1,
      rule: "PARSE_ERROR",
      detail: `AST parse failed: ${err instanceof Error ? err.message : String(err)}`,
    });
    return violations;
  }
  if (Array.isArray(parsed?.errors) && parsed.errors.length > 0) {
    violations.push({
      file: relPosix,
      line: 1,
      rule: "PARSE_ERROR",
      detail: `AST parse reported ${parsed.errors.length} syntax error(s)`,
    });
    return violations;
  }
  const program = parsed?.program ?? parsed;
  const aliases = collectNavigatorAliases(program);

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
    if (node.type === "TSExternalModuleReference") {
      const spec = stringValue(node.expression);
      if (spec && isBannedPackageSpecifier(spec)) {
        violations.push({
          file: relPosix,
          line: lineOfOffset(source, node.start),
          rule: "BANNED_WALL_IMPORT",
          detail: `Forbidden stealth/CAPTCHA-solver TS import = require("${spec}")`,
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
      const isDirectRequire = node.callee?.type === "Identifier" && node.callee.name === "require";
      const isRequireResolve =
        node.callee?.type === "MemberExpression" &&
        node.callee.object?.type === "Identifier" &&
        node.callee.object.name === "require" &&
        node.callee.property?.name === "resolve";
      const isCreateRequireCall =
        node.callee?.type === "CallExpression" &&
        node.callee.callee?.type === "Identifier" &&
        node.callee.callee.name === "createRequire";
      if (isDirectRequire || isRequireResolve || isCreateRequireCall) {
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
        if (prop === "webdriver" && isNavigatorTarget(target, aliases)) {
          violations.push({
            file: relPosix,
            line: lineOfOffset(source, node.start),
            rule: "WEBDRIVER_OVERRIDE",
            detail: "Forbidden navigator.webdriver defineProperty override",
          });
        }
      }
      if (
        isDefinePropertiesCallee(node.callee) &&
        Array.isArray(node.arguments) &&
        node.arguments.length >= 2 &&
        isNavigatorTarget(node.arguments[0], aliases) &&
        objectExpressionHasKey(node.arguments[1], "webdriver")
      ) {
        violations.push({
          file: relPosix,
          line: lineOfOffset(source, node.start),
          rule: "WEBDRIVER_OVERRIDE",
          detail: "Forbidden navigator.webdriver defineProperties override",
        });
      }
      if (
        isReflectSetCallee(node.callee) &&
        Array.isArray(node.arguments) &&
        node.arguments.length >= 2 &&
        isNavigatorTarget(node.arguments[0], aliases) &&
        stringValue(node.arguments[1]) === "webdriver"
      ) {
        violations.push({
          file: relPosix,
          line: lineOfOffset(source, node.start),
          rule: "WEBDRIVER_OVERRIDE",
          detail: "Forbidden Reflect.set navigator.webdriver override",
        });
      }
    }
    if (node.type === "AssignmentExpression" && node.left?.type === "MemberExpression") {
      const propName = node.left.computed
        ? stringValue(node.left.property)
        : node.left.property?.name;
      if (propName === "webdriver" && isNavigatorTarget(node.left.object, aliases)) {
        violations.push({
          file: relPosix,
          line: lineOfOffset(source, node.start),
          rule: "WEBDRIVER_OVERRIDE",
          detail: "Forbidden navigator.webdriver assignment override",
        });
      }
    }
    if (
      node.type === "UnaryExpression" &&
      node.operator === "delete" &&
      node.argument?.type === "MemberExpression"
    ) {
      const propName = node.argument.computed
        ? stringValue(node.argument.property)
        : node.argument.property?.name;
      if (propName === "webdriver" && isNavigatorTarget(node.argument.object, aliases)) {
        violations.push({
          file: relPosix,
          line: lineOfOffset(source, node.start),
          rule: "WEBDRIVER_OVERRIDE",
          detail: "Forbidden delete navigator.webdriver override",
        });
      }
    }
    if (node.type === "Property") {
      const propKey = node.computed
        ? stringValue(node.key)
        : (node.key?.name ?? stringValue(node.key));
      if (propKey === "excludeSwitches" || propKey === "ignoreDefaultArgs") {
        const text = JSON.stringify(node.value);
        if (text.includes("enable-automation")) {
          violations.push({
            file: relPosix,
            line: lineOfOffset(source, node.start),
            rule: "AUTOMATION_CONTROLLED_FLAG",
            detail: `Forbidden stealth switch suppression in "${propKey}"`,
          });
        }
      }
    }
    const textVal = stringValue(node) ?? templateRawText(node);
    if (textVal) {
      if (textVal.includes("AutomationControlled")) {
        violations.push({
          file: relPosix,
          line: lineOfOffset(source, node.start),
          rule: "AUTOMATION_CONTROLLED_FLAG",
          detail: "Forbidden Chromium AutomationControlled stealth switch",
        });
      }
      if (INJECTED_WEBDRIVER_RE.test(textVal)) {
        violations.push({
          file: relPosix,
          line: lineOfOffset(source, node.start),
          rule: "WEBDRIVER_OVERRIDE",
          detail: "Forbidden injected script overriding navigator.webdriver",
        });
      }
    }
  });
  return violations;
}

export function runLintBotWalls(rootDir) {
  const root = resolve(rootDir);
  const violations = [];
  let scannedFiles = 0;

  const lockfilePath = join(root, "pnpm-lock.yaml");
  if (existsSync(lockfilePath) && lstatSync(lockfilePath).isFile()) {
    scannedFiles += 1;
    violations.push(
      ...scanLockfileForWallViolations(readFileSync(lockfilePath, "utf8"), "pnpm-lock.yaml"),
    );
  }

  function walk(dir) {
    for (const entry of readdirSync(dir)) {
      const full = join(dir, entry);
      const st = lstatSync(full);
      if (st.isSymbolicLink()) continue;
      const relPosix = relative(root, full).replace(/\\/g, "/");
      if (st.isDirectory()) {
        if (ALWAYS_SKIP_DIRS.has(entry) || isTestDirectoryPath(relPosix)) continue;
        walk(full);
        continue;
      }
      if (!st.isFile()) continue;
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
