import { basenameOf, dirnameOf, type ParsedDiffFile } from "./tamper-diff-parser";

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

const ALLOWED_LOCKFILE_HOSTS = new Set([
  "registry.npmjs.org",
  "registry.yarnpkg.com",
  "crates.io",
  "static.crates.io",
  "index.crates.io",
  "pypi.org",
  "files.pythonhosted.org",
]);

const CARGO_OFFICIAL_INDEX_QUOTED_RE =
  /"registry\+https:\/\/github\.com\/rust-lang\/crates\.io-index"/g;
export const JSON_UNICODE_ESCAPE_RE = /\\u[0-9a-fA-F]{4}|\\u\{[0-9a-fA-F]+\}|\\x[0-9a-fA-F]{2}/;
const TRAILING_BACKSLASH_RE = /\\\s*$/;
const JSON_LEADING_COLON_RE = /^\s*:/;
const JSON_KEY_COLON_EOL_RE = /^\s*"[^"]+"\s*:\s*$/;
const JSON_BARE_QUOTED_KEY_RE = /^\s*"[^"]*"\s*$/;

const LOCKFILE_ANY_SCHEME_URI_RE = /([A-Za-z][A-Za-z0-9+.-]*):\/\/[^\s"'<>),}]+/gi;
const LOCKFILE_AT_PROTOCOL_RE = /@([A-Za-z][A-Za-z0-9+.-]*):([^\s"',}]+)/gi;
const LOCKFILE_LOCATION_FIELD_RE =
  /\b(?:resolved|tarball|url|download|source)["']?\s*(?:[:=]\s*|\s+)["']([^"']+)["']|\b(?:resolved|tarball|url|download|source)\s*[:=]\s*([^\s"',{}]+)/gi;
const LOCKFILE_VERSION_FIELD_RE =
  /\b(?:version|specifier)["']?\s*[:=]\s*["']?([A-Za-z][A-Za-z0-9+.-]*:[^\s"',}]+)/gi;
const LOCKFILE_PNPM_VERSION_LINE_RE = /^\s*["']?version["']?\s*:/;
const LOCKFILE_PNPM_VALID_VERSION_RE =
  /^\s*["']?version["']?\s*:\s*["']?(?:\d+\.[^"'\s]*|workspace:[^"'\s]*|npm:[^"'\s]*)["']?\s*$/;
const LOCKFILE_YAML_SMUGGLE_RE =
  /(?:^|[\s:,[{])![A-Za-z0-9_!-]+|(?:^|[\s:,[{])[&*][A-Za-z0-9_.-]+|:\s*[>|][+-]?\s*$|^\s*\?\s+/;
const LOCKFILE_SPLIT_KEY_RE =
  /^\s*["']?(?:resolved|resolution|tarball|url|download|source|version|specifier|link|repo|type|directory|path|editable|virtual)["']?\s*[:=]\s*$/i;
const LOCKFILE_BARE_SCHEME_LINE_RE =
  /^\s*["']?(?:link|file|portal|patch|exec|git\+https?|git\+ssh|git|ssh):/i;
const LOCKFILE_STRUCTURAL_BLOCK_RE =
  /\blink["']?\s*[:=]\s*true\b|\brepo["']?\s*[:=]\s*[^\s,}]+|\btype["']?\s*[:=]\s*["']?(?:git|directory|file|path|editable)["']?|\b(?:directory|editable|virtual)["']?\s*[:=]\s*["']?(?!\.(?:["']|\s|,|\}|$))[^\s,}]+|\{\s*[^}]*\b(?:directory|path|editable)["']?\s*[:=]/i;
const YARN_BUILTIN_COMPAT_PATCH_RE =
  /^(typescript|resolve|fsevents)@[^#\s]+#(?:~|optional!)?builtin<compat\/\1>(?:::[^"'\s]*)?$/i;
const BUN_LOCK_ENTRY_RE = /^\s*"([^"]+)"\s*:\s*\[\s*"([^"]+)"/;
const SAFE_LOCKFILE_AT_PROTOCOLS = new Set(["npm", "workspace"]);
const SAFE_LOCKFILE_VERSION_PROTOCOLS = new Set(["npm", "workspace"]);

export function hasUnclosedQuote(line: string, checkSingle: boolean): boolean {
  let quote: string | null = null;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i] ?? "";
    if (quote !== null) {
      if (quote === '"' && ch === "\\" && i + 1 < line.length) {
        i += 1;
        continue;
      }
      if (quote === "'" && ch === "'" && line[i + 1] === "'") {
        i += 1;
        continue;
      }
      if (ch === quote) quote = null;
      continue;
    }
    if (ch === '"') quote = '"';
    else if (checkSingle && ch === "'") quote = "'";
  }
  return quote !== null;
}

export function isDisallowedJsonStructureLine(line: string): string | null {
  if (JSON_UNICODE_ESCAPE_RE.test(line)) return "Encoded escape sequence";
  if (TRAILING_BACKSLASH_RE.test(line)) return "Trailing backslash line continuation";
  if (hasUnclosedQuote(line, false)) return "Unclosed JSON string across line boundary";
  if (JSON_LEADING_COLON_RE.test(line)) return "Split JSON member starting with ':'";
  if (JSON_KEY_COLON_EOL_RE.test(line)) return "Split JSON key-without-value line";
  if (JSON_BARE_QUOTED_KEY_RE.test(line)) return "Bare JSON string key without ':' on same line";
  return null;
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

function countBraceDelta(line: string): number {
  let delta = 0;
  let inStr = false;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i] ?? "";
    if (inStr) {
      if (ch === "\\" && i + 1 < line.length) i += 1;
      else if (ch === '"') inStr = false;
      continue;
    }
    if (ch === '"') inStr = true;
    else if (ch === "{") delta += 1;
    else if (ch === "}") delta -= 1;
  }
  return delta;
}

function stripPkgVersionSuffix(spec: string): string | null {
  const cleaned = spec.trim().replace(/^['"/]+|['":]+$/g, "");
  const atIdx = cleaned.indexOf("@", 1);
  if (atIdx <= 0) return null;
  return cleaned.slice(0, atIdx);
}

function inferNpmLockEntryPackage(lines: readonly string[]): string | null {
  let pkg: string | null = null;
  let depth = 0;
  for (const line of lines) {
    const m = /"([^"]*node_modules\/([^"]+))"\s*:\s*\{/.exec(line);
    if (m?.[2]) {
      const full = m[2];
      const nestedIdx = full.lastIndexOf("node_modules/");
      pkg = nestedIdx >= 0 ? full.slice(nestedIdx + "node_modules/".length) : full;
      depth = Math.max(1, countBraceDelta(line));
      continue;
    }
    if (pkg !== null) {
      depth += countBraceDelta(line);
      if (depth <= 0) {
        pkg = null;
        depth = 0;
      }
    }
  }
  return pkg;
}

function inferPnpmOrYarnEntryPackage(lines: readonly string[], isYarn: boolean): string | null {
  let pkg: string | null = null;
  for (const line of lines) {
    if (isYarn) {
      if (/^[^\s#]/.test(line) && line.trimEnd().endsWith(":")) {
        const firstSpec = line.split(",", 1)[0] ?? "";
        pkg = stripPkgVersionSuffix(firstSpec);
      }
    } else {
      const m =
        /^\s{1,4}['"]?(\/?@?[A-Za-z0-9_.-]+(?:\/[A-Za-z0-9_.-]+)?@[^:'"\s]+)['"]?\s*:\s*$/.exec(
          line,
        );
      if (m?.[1]) pkg = stripPkgVersionSuffix(m[1]);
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
  expectedPkg: string | null = null,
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
    if (expectedPkg !== null) {
      const tarballPkg = extractNpmTarballPackage(parsedUrl);
      if (tarballPkg !== null && tarballPkg !== expectedPkg) {
        return {
          ok: false,
          reason: `Lockfile tarball package '${tarballPkg}' does not match entry '${expectedPkg}'`,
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
  const isJsonLock =
    fileName === "package-lock.json" ||
    fileName === "npm-shrinkwrap.json" ||
    fileName === "bun.lock";
  const isBunLock = fileName === "bun.lock";
  const isYamlLock = fileName === "pnpm-lock.yaml" || fileName === "yarn.lock";
  const isPnpmLock = fileName === "pnpm-lock.yaml";
  const isYarnLock = fileName === "yarn.lock";

  for (const added of file.addedLines) {
    const scrubbed = added.content.replace(CARGO_OFFICIAL_INDEX_QUOTED_RE, '""');
    if (isJsonLock) {
      const jsonErr = isDisallowedJsonStructureLine(scrubbed);
      if (jsonErr) {
        out.push({
          line: added.line,
          reason: `${jsonErr} in lockfile '${file.path}' is blocked`,
          content: added.content,
        });
        continue;
      }
    } else if (
      JSON_UNICODE_ESCAPE_RE.test(scrubbed) ||
      TRAILING_BACKSLASH_RE.test(scrubbed) ||
      JSON_LEADING_COLON_RE.test(scrubbed)
    ) {
      out.push({
        line: added.line,
        reason: `Encoded escape, line continuation, or leading ':' in lockfile '${file.path}' is blocked`,
        content: added.content,
      });
      continue;
    }

    if (isYamlLock) {
      if (hasUnclosedQuote(scrubbed, true) || LOCKFILE_YAML_SMUGGLE_RE.test(scrubbed)) {
        out.push({
          line: added.line,
          reason: `Disallowed YAML quote continuation, tag, anchor, alias, or block scalar in lockfile '${file.path}'`,
          content: added.content,
        });
        continue;
      }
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

    if (isPnpmLock && LOCKFILE_PNPM_VERSION_LINE_RE.test(scrubbed)) {
      if (!LOCKFILE_PNPM_VALID_VERSION_RE.test(scrubbed)) {
        out.push({
          line: added.line,
          reason: `Non-canonical or package-aliased version entry in pnpm lockfile '${file.path}' is blocked`,
          content: added.content,
        });
        continue;
      }
    }

    if (isBunLock) {
      const bunMatch = BUN_LOCK_ENTRY_RE.exec(scrubbed);
      if (bunMatch?.[1] && bunMatch[2]) {
        const expected = bunMatch[1];
        const actual = stripPkgVersionSuffix(bunMatch[2]);
        if (actual !== null && actual !== expected) {
          out.push({
            line: added.line,
            reason: `Bun lockfile entry '${expected}' resolves to mismatched package '${actual}'`,
            content: added.content,
          });
          continue;
        }
      }
    }

    let flagged = false;
    for (const match of scrubbed.matchAll(LOCKFILE_AT_PROTOCOL_RE)) {
      const proto = (match[1] ?? "").toLowerCase();
      const rest = match[2] ?? "";
      if (proto === "patch" && YARN_BUILTIN_COMPAT_PATCH_RE.test(rest)) continue;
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

    const expectedPkg = isJsonLock
      ? inferNpmLockEntryPackage(added.contextBefore)
      : isPnpmLock || isYarnLock
        ? inferPnpmOrYarnEntryPackage(added.contextBefore, isYarnLock)
        : null;

    for (const match of scrubbed.matchAll(LOCKFILE_LOCATION_FIELD_RE)) {
      const val = (match[1] ?? match[2] ?? "").trim();
      if (val.length === 0) continue;
      const check = isAllowedLockfileHttpsUrl(val, expectedPkg);
      if (!check.ok) {
        out.push({ line: added.line, reason: check.reason, content: added.content });
        flagged = true;
        break;
      }
    }
    if (flagged) continue;

    for (const uriMatch of scrubbed.matchAll(LOCKFILE_ANY_SCHEME_URI_RE)) {
      const check = isAllowedLockfileHttpsUrl(uriMatch[0], expectedPkg);
      if (!check.ok) {
        out.push({ line: added.line, reason: check.reason, content: added.content });
        break;
      }
    }
  }
  return out;
}
