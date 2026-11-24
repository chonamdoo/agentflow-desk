import {
  basenameOf,
  dirnameOf,
  type ParsedAddedLine,
  type ParsedDiffFile,
} from "./tamper-diff-parser";

export const MANIFEST_TO_LOCKFILES: Readonly<Record<string, readonly string[]>> = Object.freeze({
  "package.json": [
    "pnpm-lock.yaml",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "bun.lock",
    "bun.lockb",
  ],
  "Cargo.toml": ["Cargo.lock"],
  "pyproject.toml": ["uv.lock", "poetry.lock"],
});

const LOCKFILE_TO_MANIFEST: Readonly<Record<string, string>> = Object.freeze({
  "pnpm-lock.yaml": "package.json",
  "package-lock.json": "package.json",
  "npm-shrinkwrap.json": "package.json",
  "yarn.lock": "package.json",
  "bun.lock": "package.json",
  "bun.lockb": "package.json",
  "Cargo.lock": "Cargo.toml",
  "uv.lock": "pyproject.toml",
  "poetry.lock": "pyproject.toml",
});

const REQUIREMENTS_TXT_RE = /^requirements(?:[._-][A-Za-z0-9._-]+)?\.txt$/i;

const ALLOWED_LOCKFILE_HOSTS = new Set([
  "registry.npmjs.org",
  "registry.yarnpkg.com",
  "crates.io",
  "static.crates.io",
  "index.crates.io",
  "pypi.org",
  "files.pythonhosted.org",
]);

const PACKAGE_JSON_DEP_SECTIONS = new Set([
  "dependencies",
  "devDependencies",
  "optionalDependencies",
  "peerDependencies",
  "overrides",
  "resolutions",
]);

const PACKAGE_JSON_NON_DEP_SECTIONS = new Set([
  "scripts",
  "publishConfig",
  "engines",
  "exports",
  "imports",
  "funding",
  "repository",
  "bugs",
  "author",
  "workspaces",
  "keywords",
  "files",
  "bin",
]);

const CARGO_OFFICIAL_INDEX_QUOTED_RE =
  /"registry\+https:\/\/github\.com\/rust-lang\/crates\.io-index"/g;

const PACKAGE_JSON_GATE_SECTIONS = new Set([
  "vitest",
  "jest",
  "eslintConfig",
  "biome",
  "ava",
  "mocha",
  "nyc",
  "c8",
  "overrides",
  "resolutions",
  "patchedDependencies",
  "onlyBuiltDependencies",
  "ignoredBuiltDependencies",
]);

const PACKAGE_JSON_NON_DEP_KEYS = new Set([
  "name",
  "version",
  "description",
  "license",
  "author",
  "main",
  "module",
  "types",
  "typings",
  "type",
  "private",
  "packageManager",
  "homepage",
  "repository",
  "bugs",
  "sideEffects",
  "engines",
  "os",
  "cpu",
  "bin",
  "files",
  "keywords",
  "workspaces",
  "scripts",
  "exports",
  "imports",
  "funding",
  "tag",
  "access",
  "registry",
]);

const SCRIPT_SAFE_KEYS = new Set(["dev", "start", "build", "lint", "format", "typecheck"]);
const ALWAYS_UNPINNED_NPM_RE = /^(?:\*|latest|[xX](?:\.[xX])*|>=\s*0(?:\.0)*|>\s*0(?:\.0)*|)$/;
const DEP_DIST_TAG_RE = /^(?:next|canary|alpha|beta|rc)$/i;
const REMOTE_NPM_SPEC_RE =
  /^(?:git\+https?:|git\+ssh:|git:|git@|https?:|github:|gitlab:|bitbucket:|file:|link:|portal:|patch:)/i;
const GITHUB_SHORTHAND_RE = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+(?:#[^\s]+)?$/;
const PROTECTED_SCRIPT_KEY_RE =
  /"((?:pre|post)(?:install|uninstall|publish|publishOnly|pack|prepare|version|test|lint|typecheck|check|verify|ci|build|start|dev|restart|stop)(?:[:_-][^"]*)?|prepare|install|(?:test|lint|typecheck|check|verify|ci)(?:[:_-][^"]*)?)"\s*:\s*"([^"]*)"/gi;
const JSON_UNICODE_ESCAPE_RE = /\\u[0-9a-fA-F]{4}|\\u\{[0-9a-fA-F]+\}|\\x[0-9a-fA-F]{2}/;
const JSON_SPLIT_KEY_ONLY_RE = /^\s*"[^"]+"\s*:\s*$/;
const CARGO_DEP_TABLE_RE =
  /^(?:(?:workspace|target\.[^.]+)\.)?(?:dev-|build-)?dependencies(?:\.|$)|^patch\./;
const CARGO_WEAKEN_RE =
  /\b(?:test|harness|doctest|autotests)\s*=\s*false\b|\brequired-features\s*=/;
const PYPROJECT_GATE_TABLE_RE =
  /^tool\.(?:pytest|ruff|mypy|pyright|coverage|uv\.workspace)(?:\.|$)/i;
const PYPROJECT_GATE_KEY_RE =
  /\b(?:addopts|testpaths|norecursedirs|python_files)\s*=|^\s*\[tool\.(?:pytest|ruff|mypy|pyright|coverage|uv\.workspace)\b/i;
const PYPROJECT_INDEX_OVERRIDE_RE =
  /^\s*\[\[tool\.(?:uv\.index|poetry\.source)\]\]|\b(?:extra-)?index-url\s*=/i;
const LOCKFILE_ANY_SCHEME_URI_RE = /([A-Za-z][A-Za-z0-9+.-]*):\/\/[^\s"'<>),}]+/gi;
const LOCKFILE_AT_PROTOCOL_RE = /@([A-Za-z][A-Za-z0-9+.-]*):([^\s"',}]+)/gi;
const LOCKFILE_LOCATION_FIELD_RE =
  /\b(?:resolved|tarball|url|download|source)["']?\s*(?:[:=]\s*|\s+)["']([^"']+)["']|\b(?:resolved|tarball|url|download|source)\s*[:=]\s*([^\s"',{}]+)/gi;
const LOCKFILE_VERSION_FIELD_RE =
  /\b(?:version|specifier)["']?\s*[:=]\s*["']?([A-Za-z][A-Za-z0-9+.-]*:[^\s"',}]+)/gi;
const LOCKFILE_PNPM_ALIASED_VERSION_RE =
  /^\s*["']?version["']?\s*:\s*["']?\/?(@?[A-Za-z][A-Za-z0-9_./-]*)@[^\s"',}]+/;
const LOCKFILE_YAML_SMUGGLE_RE =
  /(?:^|[\s:,[{])![A-Za-z0-9_!-]+|(?:^|[\s:,[{])[&*][A-Za-z0-9_.-]+|:\s*[>|][+-]?\s*$|^\s*\?\s+/;
const LOCKFILE_SPLIT_KEY_RE =
  /^\s*["']?(?:resolved|resolution|tarball|url|download|source|version|specifier|link|repo|type|directory|path|editable|virtual)["']?\s*[:=]\s*$/i;
const LOCKFILE_BARE_SCHEME_LINE_RE =
  /^\s*["']?(?:link|file|portal|patch|exec|git\+https?|git\+ssh|git|ssh):/i;
const LOCKFILE_STRUCTURAL_BLOCK_RE =
  /\blink["']?\s*[:=]\s*true\b|\brepo["']?\s*[:=]\s*[^\s,}]+|\btype["']?\s*[:=]\s*["']?(?:git|directory|file|path|editable)["']?|\b(?:directory|editable|virtual)["']?\s*[:=]\s*["']?(?!\.(?:["']|\s|,|\}|$))[^\s,}]+|\{\s*[^}]*\b(?:directory|path|editable)["']?\s*[:=]/i;
const YARN_BUILTIN_TS_PATCH_RE =
  /^typescript@[^#\s]+#(?:~|optional!)?builtin<compat\/typescript>(?:::[^"'\s]*)?$/i;
const SAFE_LOCKFILE_AT_PROTOCOLS = new Set(["npm", "workspace"]);
const SAFE_LOCKFILE_VERSION_PROTOCOLS = new Set(["npm", "workspace"]);

export function isTrackedManifest(filePath: string): boolean {
  const base = basenameOf(filePath);
  return Object.hasOwn(MANIFEST_TO_LOCKFILES, base) || REQUIREMENTS_TXT_RE.test(base);
}

export function isTrackedLockfile(filePath: string): boolean {
  return Object.hasOwn(LOCKFILE_TO_MANIFEST, basenameOf(filePath));
}

export function expectedLockfileLabel(manifestPath: string): string {
  return MANIFEST_TO_LOCKFILES[basenameOf(manifestPath)]?.[0] ?? "lockfile";
}

export function hasMatchingUpdatedLockfile(
  manifestPath: string,
  updatedLockfilePaths: ReadonlySet<string>,
): boolean {
  const expected = MANIFEST_TO_LOCKFILES[basenameOf(manifestPath)];
  if (!expected) return true;
  let dir = dirnameOf(manifestPath);
  while (true) {
    for (const lockName of expected) {
      const candidate = dir.length > 0 ? `${dir}/${lockName}` : lockName;
      if (updatedLockfilePaths.has(candidate)) return true;
    }
    if (dir.length === 0) break;
    dir = dirnameOf(dir);
  }
  return false;
}

export function hasMatchingChangedManifest(
  lockfilePath: string,
  depChangedManifestPaths: ReadonlySet<string>,
): boolean {
  const expectedManifest = LOCKFILE_TO_MANIFEST[basenameOf(lockfilePath)];
  if (!expectedManifest) return true;
  const lockDir = dirnameOf(lockfilePath);
  for (const manifest of depChangedManifestPaths) {
    if (basenameOf(manifest) !== expectedManifest) continue;
    const manifestDir = dirnameOf(manifest);
    if (manifestDir === lockDir) return true;
    if (
      (expectedManifest === "Cargo.toml" || expectedManifest === "package.json") &&
      (lockDir === "" || manifestDir.startsWith(`${lockDir}/`))
    ) {
      return true;
    }
  }
  return false;
}

function inferJsonSection(
  contextBefore: readonly string[],
  currentLine: string,
): "dep" | "non_dep" | "gate" | "unknown" {
  let state: "dep" | "non_dep" | "gate" | "unknown" = "unknown";
  let pendingKey: string | null = null;
  for (const line of [...contextBefore, currentLine]) {
    let sawDep = false;
    let sawNonDep = false;
    let sawGate = false;
    for (const m of line.matchAll(/"([^"]+)"\s*:\s*\{/g)) {
      const key = m[1] ?? "";
      if (PACKAGE_JSON_GATE_SECTIONS.has(key)) sawGate = true;
      else if (PACKAGE_JSON_DEP_SECTIONS.has(key)) sawDep = true;
      else if (PACKAGE_JSON_NON_DEP_SECTIONS.has(key)) sawNonDep = true;
    }
    if (sawGate) {
      state = "gate";
      pendingKey = null;
    } else if (sawDep) {
      state = "dep";
      pendingKey = null;
    } else if (sawNonDep) {
      state = "non_dep";
      pendingKey = null;
    } else {
      const keyOnly = /^\s*"([^"]+)"\s*:\s*$/.exec(line);
      if (keyOnly?.[1]) {
        pendingKey = keyOnly[1];
      } else if (pendingKey && /^\s*\{\s*$/.test(line)) {
        if (PACKAGE_JSON_GATE_SECTIONS.has(pendingKey)) state = "gate";
        else if (PACKAGE_JSON_DEP_SECTIONS.has(pendingKey)) state = "dep";
        else if (PACKAGE_JSON_NON_DEP_SECTIONS.has(pendingKey)) state = "non_dep";
        pendingKey = null;
      } else if (/^\s*\}\s*,?\s*$/.test(line)) {
        state = "unknown";
        pendingKey = null;
      }
    }
  }
  return state;
}

export function isPackageJsonNonDepOnlyDiff(file: ParsedDiffFile): boolean {
  if (basenameOf(file.path) !== "package.json") return false;
  if (file.addedLines.length === 0) return false;
  return file.addedLines.every(
    (added) => inferJsonSection(added.contextBefore, added.content) === "non_dep",
  );
}

export function detectPackageJsonGateEdit(added: ParsedAddedLine): string | null {
  if (JSON_UNICODE_ESCAPE_RE.test(added.content)) {
    return "Unicode escape sequence in package.json requires explicit human override";
  }
  if (JSON_SPLIT_KEY_ONLY_RE.test(added.content)) {
    return "Split multiline key-without-value in package.json requires explicit human override";
  }
  const section = inferJsonSection(added.contextBefore, added.content);
  if (section === "gate") {
    return "Test/linter/override config section modified inside package.json requires explicit human override";
  }
  for (const match of added.content.matchAll(PROTECTED_SCRIPT_KEY_RE)) {
    const key = match[1] ?? "";
    if (section === "non_dep" || section === "unknown") {
      return `Modifying test/gate/lifecycle script '${key}' in package.json requires explicit human override`;
    }
  }
  for (const match of added.content.matchAll(/"([^"]+)"\s*:\s*"(npm:[^"]+)"/gi)) {
    const key = match[1] ?? "";
    const alias = match[2] ?? "";
    if (checkNpmAlias(key, alias) === null) {
      return `Package alias '${alias}' for '${key}' in package.json requires explicit human override`;
    }
  }
  return null;
}

export function detectRemovedPackageScripts(file: ParsedDiffFile): string[] {
  if (basenameOf(file.path) !== "package.json") return [];
  const removed: string[] = [];
  for (const line of file.removedLines) {
    for (const m of line.matchAll(PROTECTED_SCRIPT_KEY_RE)) {
      if (m[1]) {
        removed.push(
          `Modifying or removing test/gate script '${m[1]}' in package.json requires explicit human override`,
        );
      }
    }
  }
  return removed;
}

function resolveTomlTable(contextBefore: readonly string[], prevTable: string): string {
  let table = prevTable;
  for (const ctx of contextBefore) {
    const header = /^\s*\[{1,2}\s*([^\]]+)\s*\]{1,2}/.exec(ctx);
    if (header?.[1]) table = header[1].trim();
  }
  return table;
}

export function detectManifestGateWeakening(file: ParsedDiffFile): Array<{
  line: number;
  message: string;
  content: string;
}> {
  const name = basenameOf(file.path);
  const out: Array<{ line: number; message: string; content: string }> = [];
  if (name === "Cargo.toml") {
    for (const added of file.addedLines) {
      if (CARGO_WEAKEN_RE.test(added.content)) {
        out.push({
          line: added.line,
          message: "Rust test execution or required-features gate modified in Cargo.toml",
          content: added.content,
        });
      }
    }
  } else if (name === "pyproject.toml") {
    let activeTable = "";
    for (const added of file.addedLines) {
      activeTable = resolveTomlTable(added.contextBefore, activeTable);
      const header = /^\s*\[{1,2}\s*([^\]]+)\s*\]{1,2}/.exec(added.content);
      if (header?.[1]) activeTable = header[1].trim();
      if (PYPROJECT_GATE_TABLE_RE.test(activeTable) || PYPROJECT_GATE_KEY_RE.test(added.content)) {
        out.push({
          line: added.line,
          message: "Python test/lint tool configuration modified in pyproject.toml",
          content: added.content,
        });
      }
    }
  }
  return out;
}

function checkNpmAlias(key: string, value: string): string | null {
  if (!/^npm:/i.test(value)) return null;
  const spec = value.slice(4).trim();
  const versionAt = spec.indexOf("@", 1);
  if (versionAt === -1) {
    return `Unpinned npm alias without version '${value}' for '${key}' in package.json`;
  }
  const version = spec.slice(versionAt + 1).trim();
  if (ALWAYS_UNPINNED_NPM_RE.test(version) || DEP_DIST_TAG_RE.test(version)) {
    return `Unpinned npm alias '${value}' for '${key}' in package.json`;
  }
  return null;
}

function checkPackageJsonLine(added: ParsedAddedLine): string[] {
  const reasons: string[] = [];
  for (const match of added.content.matchAll(/"([^"]+)"\s*:\s*"([^"]*)"/g)) {
    const prefix = added.content.slice(0, match.index ?? 0);
    const section = inferJsonSection(added.contextBefore, prefix);
    if (section === "non_dep" || section === "gate") continue;
    const key = match[1] ?? "";
    const value = (match[2] ?? "").trim();
    if (PACKAGE_JSON_NON_DEP_KEYS.has(key) && section !== "dep") continue;
    if (value.startsWith("workspace:")) continue;
    if (ALWAYS_UNPINNED_NPM_RE.test(value)) {
      reasons.push(`Unpinned dependency range '${value}' for '${key}' in package.json`);
      continue;
    }
    if (DEP_DIST_TAG_RE.test(value) && (section === "dep" || !SCRIPT_SAFE_KEYS.has(key))) {
      reasons.push(`Unpinned dist-tag '${value}' for '${key}' in package.json`);
      continue;
    }
    const aliasErr = checkNpmAlias(key, value);
    if (aliasErr) {
      reasons.push(aliasErr);
      continue;
    }
    if (REMOTE_NPM_SPEC_RE.test(value) || GITHUB_SHORTHAND_RE.test(value)) {
      reasons.push(
        `Unpinned or local/remote dependency source '${value}' for '${key}' in package.json`,
      );
      continue;
    }
    if (/(?:^|\|\||\s)\*(?:\s|\|\||$)/.test(value)) {
      reasons.push(`Wildcard dependency range '${value}' for '${key}' in package.json`);
    }
  }
  return reasons;
}

function checkCargoTomlFile(
  file: ParsedDiffFile,
): Array<{ line: number; reason: string; content: string }> {
  const out: Array<{ line: number; reason: string; content: string }> = [];
  const tableRevSet = new Set<string>();
  const lineTables: string[] = [];
  let activeTable = "";

  for (const added of file.addedLines) {
    activeTable = resolveTomlTable(added.contextBefore, activeTable);
    const header = /^\s*\[{1,2}\s*([^\]]+)\s*\]{1,2}/.exec(added.content);
    if (header?.[1]) activeTable = header[1].trim();
    lineTables.push(activeTable);
    if (
      /\brev\s*=\s*"[0-9a-fA-F]{7,40}"/.test(added.content) &&
      !/\{[^}]*\brev\s*=/.test(added.content)
    ) {
      tableRevSet.add(activeTable);
    }
    let ctxTable = "";
    for (const ctx of added.contextBefore) {
      const h = /^\s*\[{1,2}\s*([^\]]+)\s*\]{1,2}/.exec(ctx);
      if (h?.[1]) ctxTable = h[1].trim();
      else if (ctxTable && /\brev\s*=\s*"[0-9a-fA-F]{7,40}"/.test(ctx)) tableRevSet.add(ctxTable);
    }
  }

  for (let i = 0; i < file.addedLines.length; i += 1) {
    const added = file.addedLines[i];
    if (!added) continue;
    const table = lineTables[i] ?? "";
    const directWildcard = /^\s*([A-Za-z0-9_.-]+)\s*=\s*"\s*(\*|latest)\s*"/.exec(added.content);
    if (directWildcard) {
      out.push({
        line: added.line,
        reason: `Unpinned Cargo dependency range '${directWildcard[2]}' for '${directWildcard[1]}'`,
        content: added.content,
      });
      continue;
    }
    const tableWildcard = /\bversion\s*=\s*"\s*(\*|latest)\s*"/.exec(added.content);
    if (tableWildcard) {
      out.push({
        line: added.line,
        reason: `Unpinned Cargo dependency range '${tableWildcard[1]}'`,
        content: added.content,
      });
    }
    if (
      /\bregistry\s*=\s*"[^"]+"/.test(added.content) ||
      /^\s*\[registries\./.test(added.content)
    ) {
      out.push({
        line: added.line,
        reason: "Custom Cargo registry override is blocked",
        content: added.content,
      });
    }
    const isDepPath =
      /\bpath\s*=\s*"[^"]+"/.test(added.content) &&
      (/\{[^}]*\bpath\s*=/.test(added.content) || CARGO_DEP_TABLE_RE.test(table));
    if (isDepPath) {
      out.push({
        line: added.line,
        reason: "Unpinned Cargo local path dependency is blocked",
        content: added.content,
      });
    }
    if (/\bgit\s*=\s*"[^"]+"/.test(added.content)) {
      const sameLineRev = /\brev\s*=\s*"[0-9a-fA-F]{7,40}"/.test(added.content);
      const inlineTable = /\{[^}]*\bgit\s*=/.test(added.content);
      const pinnedInSameTable = table.length > 0 && tableRevSet.has(table);
      if (inlineTable ? !sameLineRev : !sameLineRev && !pinnedInSameTable) {
        out.push({
          line: added.line,
          reason: "Cargo git dependency without a pinned commit rev",
          content: added.content,
        });
      }
    }
  }
  return out;
}

function checkPyprojectTomlLine(added: ParsedAddedLine): string[] {
  const reasons: string[] = [];
  if (PYPROJECT_INDEX_OVERRIDE_RE.test(added.content)) {
    reasons.push("Custom Python package index override in pyproject.toml is blocked");
  }
  if (/\b(?:path|directory)\s*=\s*["'][^"']+["']/.test(added.content)) {
    reasons.push("Local path/directory Python dependency in pyproject.toml is blocked");
  }
  const tomlWildcard = /^\s*([A-Za-z0-9_.-]+)\s*=\s*"\s*(\*|latest)\s*"/.exec(added.content);
  if (tomlWildcard) {
    reasons.push(`Unpinned Python dependency range '${tomlWildcard[2]}' for '${tomlWildcard[1]}'`);
    return reasons;
  }
  const versionWildcard = /\bversion\s*=\s*"\s*(\*|latest)\s*"/.exec(added.content);
  if (versionWildcard) {
    reasons.push(`Unpinned Python dependency range '${versionWildcard[1]}'`);
  }
  const pep508Bad =
    /["']([A-Za-z0-9_.-]+(?:\[[^\]]+\])?)\s*(?:==\s*\*|>=\s*0(?:\.0)*(?:\s*$|[\s,;"'])|@\s*(?:git\+|https?:|file:)|==\s*latest\b)/i.exec(
      added.content,
    );
  if (pep508Bad) {
    reasons.push(`Unpinned or remote Python dependency specifier for '${pep508Bad[1]}'`);
    return reasons;
  }
  if (added.contextBefore.some((line) => /\bdependencies\s*=\s*\[/.test(line))) {
    const barePkg = /^\s*["']([A-Za-z0-9][A-Za-z0-9_.-]*(?:\[[^\]]+\])?)["']\s*,?\s*$/.exec(
      added.content,
    );
    if (barePkg?.[1]) {
      reasons.push(`Unpinned Python dependency '${barePkg[1]}' without version constraint`);
    }
  }
  return reasons;
}

function checkRequirementsTxtLine(added: ParsedAddedLine): string[] {
  const trimmed = added.content.trim();
  if (trimmed.length === 0 || trimmed.startsWith("#")) return [];
  if (/^(?:-e|--editable|-f|--find-links|--(?:extra-)?index-url)\b/i.test(trimmed)) {
    return [`Editable, local, or custom-index directive in requirements file: '${trimmed}'`];
  }
  if (/^(?:\.\.?\/|\/|[A-Za-z][A-Za-z0-9+.-]*:\/\/|git\+|file:)/i.test(trimmed)) {
    return [`Unpinned local or remote URL dependency in requirements file: '${trimmed}'`];
  }
  if (/@\s*(?:git\+|https?:|file:|ssh:)/i.test(trimmed)) {
    return [`Remote or local PEP 508 URL dependency in requirements file: '${trimmed}'`];
  }
  if (/(?:==\s*\*|>=\s*0(?:\.0)*(?:\s|$|[,;])|==\s*latest\b)/i.test(trimmed)) {
    return [`Unpinned version range in requirements file: '${trimmed}'`];
  }
  if (/^[A-Za-z0-9][A-Za-z0-9_.-]*(?:\[[^\]]+\])?\s*$/.test(trimmed)) {
    return [`Unpinned Python dependency '${trimmed}' without version constraint`];
  }
  return [];
}

export function inspectManifestFile(
  file: ParsedDiffFile,
): Array<{ line: number; reason: string; content: string }> {
  const name = basenameOf(file.path);
  if (name === "Cargo.toml") return checkCargoTomlFile(file);
  const out: Array<{ line: number; reason: string; content: string }> = [];
  for (const added of file.addedLines) {
    const reasons =
      name === "package.json"
        ? checkPackageJsonLine(added)
        : name === "pyproject.toml"
          ? checkPyprojectTomlLine(added)
          : REQUIREMENTS_TXT_RE.test(name)
            ? checkRequirementsTxtLine(added)
            : [];
    for (const reason of reasons) {
      out.push({ line: added.line, reason, content: added.content });
    }
  }
  return out;
}

function inferNpmLockEntryPackage(contextBefore: readonly string[]): string | null {
  let pkg: string | null = null;
  for (const line of contextBefore) {
    const m = /"([^"]*node_modules\/([^"]+))"\s*:\s*\{/.exec(line);
    if (m?.[2]) {
      const full = m[2];
      const nestedIdx = full.lastIndexOf("node_modules/");
      pkg = nestedIdx >= 0 ? full.slice(nestedIdx + "node_modules/".length) : full;
    } else if (/^\s*\}\s*,?\s*$/.test(line)) {
      pkg = null;
    }
  }
  return pkg;
}

function extractNpmTarballPackage(parsedUrl: URL): string | null {
  const host = parsedUrl.hostname.toLowerCase();
  if (host !== "registry.npmjs.org" && host !== "registry.yarnpkg.com") return null;
  const marker = "/-/";
  const idx = parsedUrl.pathname.indexOf(marker);
  if (idx <= 1) return null;
  return decodeURIComponent(parsedUrl.pathname.slice(1, idx));
}

function isAllowedLockfileHttpsUrl(
  rawValue: string,
  expectedNpmPkg: string | null = null,
): { ok: true } | { ok: false; reason: string } {
  const trimmed = rawValue.trim();
  const normalized = trimmed.startsWith("registry+https://")
    ? trimmed.slice("registry+".length)
    : trimmed;
  if (!normalized.startsWith("https://")) {
    return {
      ok: false,
      reason: `Lockfile source '${trimmed}' is not an allowlisted HTTPS registry URL`,
    };
  }
  try {
    const parsedUrl = new URL(normalized);
    if (!ALLOWED_LOCKFILE_HOSTS.has(parsedUrl.hostname.toLowerCase())) {
      return {
        ok: false,
        reason: `Lockfile URL host '${parsedUrl.hostname}' is outside the allowed registry allowlist`,
      };
    }
    if (expectedNpmPkg !== null) {
      const tarballPkg = extractNpmTarballPackage(parsedUrl);
      if (tarballPkg !== null && tarballPkg !== expectedNpmPkg) {
        return {
          ok: false,
          reason: `Lockfile tarball package '${tarballPkg}' does not match entry '${expectedNpmPkg}'`,
        };
      }
    }
    return { ok: true };
  } catch {
    return { ok: false, reason: `Malformed dependency URL '${trimmed}' in lockfile` };
  }
}

export function inspectLockfileFile(
  file: ParsedDiffFile,
): Array<{ line: number; reason: string; content: string }> {
  const out: Array<{ line: number; reason: string; content: string }> = [];
  const fileName = basenameOf(file.path);
  const isJsonLock = fileName === "package-lock.json" || fileName === "npm-shrinkwrap.json";
  const isYamlLock = fileName === "pnpm-lock.yaml" || fileName === "yarn.lock";
  const isPnpmLock = fileName === "pnpm-lock.yaml";

  for (const added of file.addedLines) {
    const scrubbed = added.content.replace(CARGO_OFFICIAL_INDEX_QUOTED_RE, '""');
    if (JSON_UNICODE_ESCAPE_RE.test(scrubbed)) {
      out.push({
        line: added.line,
        reason: `Encoded escape sequence in lockfile '${file.path}' is blocked`,
        content: added.content,
      });
      continue;
    }
    if (isJsonLock && JSON_SPLIT_KEY_ONLY_RE.test(scrubbed)) {
      out.push({
        line: added.line,
        reason: `Split multiline key-without-value in lockfile '${file.path}' is blocked`,
        content: added.content,
      });
      continue;
    }
    if (isYamlLock && LOCKFILE_YAML_SMUGGLE_RE.test(scrubbed)) {
      out.push({
        line: added.line,
        reason: `Disallowed YAML tag, anchor, alias, or block scalar in lockfile '${file.path}'`,
        content: added.content,
      });
      continue;
    }
    if (LOCKFILE_SPLIT_KEY_RE.test(scrubbed) || LOCKFILE_BARE_SCHEME_LINE_RE.test(scrubbed)) {
      out.push({
        line: added.line,
        reason: `Split key-without-value or bare protocol line in lockfile '${file.path}' is blocked`,
        content: added.content,
      });
      continue;
    }
    if (LOCKFILE_STRUCTURAL_BLOCK_RE.test(scrubbed) || /\bgit@[^\s"',}]+/i.test(scrubbed)) {
      out.push({
        line: added.line,
        reason: `Unpinned git/local/link/directory dependency source in lockfile '${file.path}'`,
        content: added.content,
      });
      continue;
    }

    if (isPnpmLock) {
      const aliasedVer = LOCKFILE_PNPM_ALIASED_VERSION_RE.exec(scrubbed);
      if (aliasedVer?.[1]) {
        out.push({
          line: added.line,
          reason: `Package-aliased version '${aliasedVer[1]}' in pnpm lockfile '${file.path}' requires explicit human override`,
          content: added.content,
        });
        continue;
      }
    }

    let flagged = false;
    for (const match of scrubbed.matchAll(LOCKFILE_AT_PROTOCOL_RE)) {
      const proto = (match[1] ?? "").toLowerCase();
      const rest = match[2] ?? "";
      if (proto === "patch" && YARN_BUILTIN_TS_PATCH_RE.test(rest)) continue;
      if (!SAFE_LOCKFILE_AT_PROTOCOLS.has(proto)) {
        out.push({
          line: added.line,
          reason: `Disallowed protocol '${proto}:' in lockfile '${file.path}'`,
          content: added.content,
        });
        flagged = true;
        break;
      }
    }
    if (flagged) continue;

    for (const match of scrubbed.matchAll(LOCKFILE_VERSION_FIELD_RE)) {
      const val = match[1] ?? "";
      const proto = val.slice(0, val.indexOf(":")).toLowerCase();
      if (!SAFE_LOCKFILE_VERSION_PROTOCOLS.has(proto)) {
        out.push({
          line: added.line,
          reason: `Disallowed version/specifier protocol '${proto}:' in lockfile '${file.path}'`,
          content: added.content,
        });
        flagged = true;
        break;
      }
    }
    if (flagged) continue;

    const expectedNpmPkg = isJsonLock ? inferNpmLockEntryPackage(added.contextBefore) : null;

    for (const match of scrubbed.matchAll(LOCKFILE_LOCATION_FIELD_RE)) {
      const val = (match[1] ?? match[2] ?? "").trim();
      if (val.length === 0) continue;
      const check = isAllowedLockfileHttpsUrl(val, expectedNpmPkg);
      if (!check.ok) {
        out.push({ line: added.line, reason: check.reason, content: added.content });
        flagged = true;
        break;
      }
    }
    if (flagged) continue;

    for (const uriMatch of scrubbed.matchAll(LOCKFILE_ANY_SCHEME_URI_RE)) {
      const check = isAllowedLockfileHttpsUrl(uriMatch[0], expectedNpmPkg);
      if (!check.ok) {
        out.push({ line: added.line, reason: check.reason, content: added.content });
        break;
      }
    }
  }
  return out;
}
