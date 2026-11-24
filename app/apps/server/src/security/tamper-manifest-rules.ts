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

const ALWAYS_UNPINNED_NPM_VALUES = new Set(["*", "latest", "x", "X", ">=0", ">=0.0.0"]);
const DEP_SECTION_UNPINNED_NPM_VALUES = new Set([
  "*",
  "latest",
  "next",
  "canary",
  "alpha",
  "beta",
  "rc",
  "x",
  "X",
  ">=0",
  ">=0.0.0",
  "",
]);

const REMOTE_NPM_SPEC_RE = /^(?:git\+https?:|git\+ssh:|git:|https?:|github:|gitlab:|bitbucket:)/i;
const NPM_ALIAS_UNPINNED_RE = /^npm:[^@]+@(?:latest|\*|next|canary|x|>=0(?:\.0)*)$/i;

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
  const list = MANIFEST_TO_LOCKFILES[basenameOf(manifestPath)];
  return list?.[0] ?? "lockfile";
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
  for (const line of [...contextBefore, currentLine]) {
    const openMatch = /"([^"]+)"\s*:\s*\{/.exec(line);
    if (openMatch?.[1]) {
      if (PACKAGE_JSON_DEP_SECTIONS.has(openMatch[1])) {
        state = "dep";
      } else if (PACKAGE_JSON_NON_DEP_SECTIONS.has(openMatch[1])) {
        state = "non_dep";
      }
    }
    if (/^\s*\}\s*,?\s*$/.test(line)) {
      state = "unknown";
    }
  }
  return state;
}

function checkPackageJsonPairs(content: string, contextBefore: readonly string[]): string[] {
  const reasons: string[] = [];
  const section = inferJsonSection(contextBefore, content);
  if (section === "non_dep") return reasons;

  const pairRe = /"([^"]+)"\s*:\s*"([^"]*)"/g;
  for (const match of content.matchAll(pairRe)) {
    const key = match[1] ?? "";
    const value = (match[2] ?? "").trim();
    if (PACKAGE_JSON_NON_DEP_KEYS.has(key) && section !== "dep") continue;
    if (value.startsWith("workspace:")) continue;
    const unpinnedSet =
      section === "dep" ? DEP_SECTION_UNPINNED_NPM_VALUES : ALWAYS_UNPINNED_NPM_VALUES;
    if (unpinnedSet.has(value)) {
      reasons.push(`Unpinned dependency range '${value}' for '${key}' in package.json`);
      continue;
    }
    if (NPM_ALIAS_UNPINNED_RE.test(value)) {
      reasons.push(`Unpinned npm alias '${value}' for '${key}' in package.json`);
      continue;
    }
    if (REMOTE_NPM_SPEC_RE.test(value)) {
      reasons.push(`Unpinned remote dependency source '${value}' for '${key}' in package.json`);
      continue;
    }
    if (/(?:^|\|\||\s)\*(?:\s|\|\||$)/.test(value)) {
      reasons.push(`Wildcard dependency range '${value}' for '${key}' in package.json`);
    }
  }
  return reasons;
}

function checkCargoTomlLine(content: string): string[] {
  const reasons: string[] = [];
  const directWildcard = /^\s*([A-Za-z0-9_.-]+)\s*=\s*"\s*(\*|latest)\s*"/.exec(content);
  if (directWildcard) {
    reasons.push(
      `Unpinned Cargo dependency range '${directWildcard[2]}' for '${directWildcard[1]}'`,
    );
    return reasons;
  }
  const tableWildcard = /\bversion\s*=\s*"\s*(\*|latest)\s*"/.exec(content);
  if (tableWildcard) {
    reasons.push(`Unpinned Cargo dependency range '${tableWildcard[1]}'`);
  }
  if (/\bgit\s*=\s*"[^"]+"/.test(content) && !/\brev\s*=\s*"[0-9a-fA-F]{7,40}"/.test(content)) {
    reasons.push("Cargo git dependency without a pinned commit rev");
  }
  return reasons;
}

function checkPyprojectTomlLine(content: string, contextBefore: readonly string[]): string[] {
  const reasons: string[] = [];
  const tomlWildcard = /^\s*([A-Za-z0-9_.-]+)\s*=\s*"\s*(\*|latest)\s*"/.exec(content);
  if (tomlWildcard) {
    reasons.push(`Unpinned Python dependency range '${tomlWildcard[2]}' for '${tomlWildcard[1]}'`);
    return reasons;
  }
  const versionWildcard = /\bversion\s*=\s*"\s*(\*|latest)\s*"/.exec(content);
  if (versionWildcard) {
    reasons.push(`Unpinned Python dependency range '${versionWildcard[1]}'`);
  }
  const pep508Bad =
    /["']([A-Za-z0-9_.-]+(?:\[[^\]]+\])?)\s*(?:==\s*\*|>=\s*0(?:\.0)*(?:\s*$|[\s,;"'])|@\s*(?:git\+|https?:)|==\s*latest\b)/i.exec(
      content,
    );
  if (pep508Bad) {
    reasons.push(`Unpinned or remote Python dependency specifier for '${pep508Bad[1]}'`);
    return reasons;
  }
  const inDepsList = contextBefore.some((line) => /\bdependencies\s*=\s*\[/.test(line));
  if (inDepsList) {
    const barePkg = /^\s*["']([A-Za-z0-9][A-Za-z0-9_.-]*(?:\[[^\]]+\])?)["']\s*,?\s*$/.exec(
      content,
    );
    if (barePkg?.[1]) {
      reasons.push(`Unpinned Python dependency '${barePkg[1]}' without version constraint`);
    }
  }
  return reasons;
}

export function detectUnpinnedManifestLines(
  manifestFileName: string,
  content: string,
  contextBefore: readonly string[],
): string[] {
  if (manifestFileName === "package.json") {
    return checkPackageJsonPairs(content, contextBefore);
  }
  if (manifestFileName === "Cargo.toml") {
    return checkCargoTomlLine(content);
  }
  if (manifestFileName === "pyproject.toml") {
    return checkPyprojectTomlLine(content, contextBefore);
  }
  return [];
}
