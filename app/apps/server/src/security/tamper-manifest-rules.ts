import type { ParsedAddedLine, ParsedDiffFile } from "./tamper-diff-parser";

export const MANIFEST_TO_LOCKFILES: Readonly<Record<string, readonly string[]>> = Object.freeze({
  "package.json": ["pnpm-lock.yaml", "package-lock.json", "yarn.lock", "bun.lock", "bun.lockb"],
  "Cargo.toml": ["Cargo.lock"],
  "pyproject.toml": ["uv.lock", "poetry.lock"],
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
const REMOTE_NPM_SPEC_RE = /^(?:git\+https?:|git\+ssh:|git:|https?:|github:|gitlab:|bitbucket:)/i;
const GITHUB_SHORTHAND_RE = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+(?:#[^\s]+)?$/;
const PACKAGE_SCRIPT_WEAKEN_RE =
  /"(?:test|lint|typecheck|check|verify|ci|build)(?:[:_-][^"]*)?"\s*:\s*"([^"]*)"/gi;
const SCRIPT_WEAKEN_BODY_RE = /(?:^|[;&|]\s*)(?:exit\s+0|true|:)\s*$|\|\|\s*true\b/i;

export function basenameOf(filePath: string): string {
  const idx = filePath.lastIndexOf("/");
  return idx >= 0 ? filePath.slice(idx + 1) : filePath;
}

export function dirnameOf(filePath: string): string {
  const idx = filePath.lastIndexOf("/");
  return idx >= 0 ? filePath.slice(0, idx) : "";
}

export function isTrackedManifest(filePath: string): boolean {
  return Object.hasOwn(MANIFEST_TO_LOCKFILES, basenameOf(filePath));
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
  return file.addedLines.every((added) => {
    const section = inferJsonSection(added.contextBefore, added.content);
    if (section === "non_dep") return true;
    return false;
  });
}

export function detectPackageScriptWeakening(content: string): string | null {
  for (const match of content.matchAll(PACKAGE_SCRIPT_WEAKEN_RE)) {
    const cmd = (match[1] ?? "").trim();
    if (SCRIPT_WEAKEN_BODY_RE.test(cmd)) {
      return `Test/gate script weakened to no-op in package.json: ${match[0]}`;
    }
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
      reasons.push(`Unpinned remote dependency source '${value}' for '${key}' in package.json`);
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
  const hasRevInFile = file.addedLines.some((l) =>
    /\brev\s*=\s*"[0-9a-fA-F]{7,40}"/.test(l.content),
  );

  for (const added of file.addedLines) {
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
    if (/\bgit\s*=\s*"[^"]+"/.test(added.content)) {
      const sameLineRev = /\brev\s*=\s*"[0-9a-fA-F]{7,40}"/.test(added.content);
      const inlineTable = /\{[^}]*\bgit\s*=/.test(added.content);
      if (inlineTable ? !sameLineRev : !sameLineRev && !hasRevInFile) {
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
    /["']([A-Za-z0-9_.-]+(?:\[[^\]]+\])?)\s*(?:==\s*\*|>=\s*0(?:\.0)*(?:\s*$|[\s,;"'])|@\s*(?:git\+|https?:)|==\s*latest\b)/i.exec(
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
