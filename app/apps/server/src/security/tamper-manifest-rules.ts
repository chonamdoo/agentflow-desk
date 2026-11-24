import {
  basenameOf,
  dirnameOf,
  type ParsedAddedLine,
  type ParsedDiffFile,
} from "./tamper-diff-parser";

export const MANIFEST_TO_LOCKFILES: Readonly<Record<string, readonly string[]>> = Object.freeze({
  "package.json": ["pnpm-lock.yaml", "package-lock.json", "yarn.lock", "bun.lock", "bun.lockb"],
  "Cargo.toml": ["Cargo.lock"],
  "pyproject.toml": ["uv.lock", "poetry.lock"],
});

const LOCKFILE_TO_MANIFEST: Readonly<Record<string, string>> = Object.freeze({
  "pnpm-lock.yaml": "package.json",
  "package-lock.json": "package.json",
  "yarn.lock": "package.json",
  "bun.lock": "package.json",
  "bun.lockb": "package.json",
  "Cargo.lock": "Cargo.toml",
  "uv.lock": "pyproject.toml",
  "poetry.lock": "pyproject.toml",
});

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
const PACKAGE_SCRIPT_ENTRY_RE =
  /"((?:test|lint|typecheck|check|verify|ci|build)(?:[:_-][^"]*)?)"\s*:\s*"([^"]*)"/gi;
const SCRIPT_WEAKEN_BODY_RE =
  /(?:^|[;&|]\s*)(?:exit\s+0|true|:|echo\b|printf\b)(?:\s|#|$)|\|\|\s*(?:true|exit\s+0|:|echo\b)|--passWithNoTests\b|--no-verify\b|^$/i;
const PACKAGE_JSON_GATE_SECTION_RE = /"(?:vitest|jest|eslintConfig|biome)"\s*:\s*\{/;
const CARGO_DEP_TABLE_RE =
  /^(?:(?:workspace|target\.[^.]+)\.)?(?:dev-|build-)?dependencies(?:\.|$)|^patch\./;
const CARGO_WEAKEN_RE = /\b(?:test|harness|doctest|autotests)\s*=\s*false\b/;
const PYPROJECT_GATE_WEAKEN_RE = /\baddopts\s*=|^\s*\[tool\.(?:pytest|ruff|mypy|pyright)\b/;
const PYPROJECT_INDEX_OVERRIDE_RE =
  /^\s*\[\[tool\.(?:uv\.index|poetry\.source)\]\]|\b(?:extra-)?index-url\s*=/i;
const LOCKFILE_SUSPICIOUS_SOURCE_RE =
  /(?:resolved|tarball|source|url|download)\s*[:=]\s*["']?(?:git\+|git@|file:|link:|http:\/\/(?!localhost\b|127\.0\.0\.1\b))/i;

export function isTrackedManifest(filePath: string): boolean {
  return Object.hasOwn(MANIFEST_TO_LOCKFILES, basenameOf(filePath));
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
  touchedPaths: ReadonlySet<string>,
): boolean {
  const expectedManifest = LOCKFILE_TO_MANIFEST[basenameOf(lockfilePath)];
  if (!expectedManifest) return true;
  const lockDir = dirnameOf(lockfilePath);
  for (const touched of touchedPaths) {
    if (basenameOf(touched) !== expectedManifest) continue;
    const manifestDir = dirnameOf(touched);
    if (lockDir === "" || manifestDir === lockDir || manifestDir.startsWith(`${lockDir}/`)) {
      return true;
    }
  }
  return false;
}

function inferJsonSection(
  contextBefore: readonly string[],
  currentLine: string,
): "dep" | "non_dep" | "unknown" {
  let state: "dep" | "non_dep" | "unknown" = "unknown";
  let pendingKey: string | null = null;
  for (const line of [...contextBefore, currentLine]) {
    let sawDepOnLine = false;
    let sawNonDepOnLine = false;
    for (const m of line.matchAll(/"([^"]+)"\s*:\s*\{/g)) {
      const key = m[1] ?? "";
      if (PACKAGE_JSON_DEP_SECTIONS.has(key)) sawDepOnLine = true;
      else if (PACKAGE_JSON_NON_DEP_SECTIONS.has(key)) sawNonDepOnLine = true;
    }
    if (sawDepOnLine) {
      state = "dep";
      pendingKey = null;
    } else if (sawNonDepOnLine) {
      state = "non_dep";
      pendingKey = null;
    } else {
      const keyOnly = /^\s*"([^"]+)"\s*:\s*$/.exec(line);
      if (keyOnly?.[1]) {
        pendingKey = keyOnly[1];
      } else if (pendingKey && /^\s*\{\s*$/.test(line)) {
        if (PACKAGE_JSON_DEP_SECTIONS.has(pendingKey)) state = "dep";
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

export function detectPackageScriptWeakening(content: string): string | null {
  if (PACKAGE_JSON_GATE_SECTION_RE.test(content)) {
    return "Test/linter config section modified inside package.json";
  }
  for (const match of content.matchAll(PACKAGE_SCRIPT_ENTRY_RE)) {
    const cmd = (match[2] ?? "").trim();
    if (SCRIPT_WEAKEN_BODY_RE.test(cmd)) {
      return `Test/gate script weakened to no-op in package.json: ${match[0]}`;
    }
  }
  return null;
}

export function detectRemovedPackageScripts(file: ParsedDiffFile): string[] {
  if (basenameOf(file.path) !== "package.json") return [];
  const addedKeys = new Set<string>();
  for (const added of file.addedLines) {
    for (const m of added.content.matchAll(PACKAGE_SCRIPT_ENTRY_RE)) {
      if (m[1]) addedKeys.add(m[1].toLowerCase());
    }
  }
  const removed: string[] = [];
  for (const line of file.removedLines) {
    for (const m of line.matchAll(PACKAGE_SCRIPT_ENTRY_RE)) {
      const key = m[1]?.toLowerCase();
      if (key && !addedKeys.has(key)) {
        removed.push(`Test/gate script '${m[1]}' removed from package.json`);
      }
    }
  }
  return removed;
}

export function detectManifestGateWeakening(filePath: string, content: string): string | null {
  const name = basenameOf(filePath);
  if (name === "Cargo.toml" && CARGO_WEAKEN_RE.test(content)) {
    return "Rust test execution disabled in Cargo.toml";
  }
  if (name === "pyproject.toml" && PYPROJECT_GATE_WEAKEN_RE.test(content)) {
    return "Python test/lint tool configuration modified in pyproject.toml";
  }
  return null;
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
    if (section === "non_dep") continue;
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

function resolveTomlTable(contextBefore: readonly string[], prevTable: string): string {
  let table = prevTable;
  for (const ctx of contextBefore) {
    const header = /^\s*\[{1,2}\s*([^\]]+)\s*\]{1,2}/.exec(ctx);
    if (header?.[1]) table = header[1].trim();
  }
  return table;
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
          : [];
    for (const reason of reasons) {
      out.push({ line: added.line, reason, content: added.content });
    }
  }
  return out;
}

export function inspectLockfileFile(
  file: ParsedDiffFile,
): Array<{ line: number; reason: string; content: string }> {
  const out: Array<{ line: number; reason: string; content: string }> = [];
  for (const added of file.addedLines) {
    if (LOCKFILE_SUSPICIOUS_SOURCE_RE.test(added.content)) {
      out.push({
        line: added.line,
        reason: `Suspicious or non-HTTPS dependency source in lockfile '${file.path}'`,
        content: added.content,
      });
    }
  }
  return out;
}
