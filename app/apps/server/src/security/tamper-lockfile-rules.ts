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
  /^\s*["']?version["']?\s*:\s*["']?(?:\d+\.[^"'\s]*|workspace:[^"'\s]*)["']?\s*$/;
const LOCKFILE_YAML_SMUGGLE_RE =
  /(?:^|[\s:,[{])![A-Za-z0-9_!-]+|(?:^|[\s:,[{])[&*][A-Za-z0-9_.-]+|:\s*[>|][+-]?\s*$|^\s*\?\s+/;
const LOCKFILE_YAML_DISALLOWED_VALUE_SCHEME_RE =
  /:\s*["']?(?:link|file|portal|exec|patch|git\+https?|git\+ssh|git|ssh|ftp):/i;
const LOCKFILE_YAML_FLOW_HEADER_RE = /^\s{0,4}['"]?[^:'"\n]+@[^:'"\n]+['"]?\s*:\s*\{/;
const LOCKFILE_PNPM_FLOW_VER_RE = /\{[^}]*\b(?:version|specifier)\s*:/i;
const LOCKFILE_PNPM_SNAPSHOT_ALIAS_RE =
  /^\s*['"]?(?!resolution['"]?\s*:)([^:'"\s]+)['"]?\s*:\s*['"]?(?:(?:npm:)?(\/?@?[A-Za-z][A-Za-z0-9_./-]*)@[^\s'",}]+|\/(@?[A-Za-z][A-Za-z0-9_.-]*(?:\/[A-Za-z0-9_.-]+)?)\/\d+[^\s'",}]*)/;
const LOCKFILE_SPLIT_KEY_RE =
  /^\s*["']?(?:resolved|resolution|tarball|url|download|source|version|specifier|link|repo|type|directory|path|editable|virtual)["']?\s*[:=]\s*$/i;
const LOCKFILE_BARE_SCHEME_LINE_RE =
  /^\s*["']?(?:link|file|portal|patch|exec|git\+https?|git\+ssh|git|ssh):/i;
const LOCKFILE_STRUCTURAL_BLOCK_RE =
  /\blink["']?\s*[:=]\s*true\b|\brepo["']?\s*[:=]\s*[^\s,}]+|\btype["']?\s*[:=]\s*["']?(?:git|directory|file|path|editable)["']?|\b(?:directory|editable|virtual)["']?\s*[:=]\s*["']?(?!\.(?:["']|\s|,|\}|$))[^\s,}]+|\{\s*[^}]*\b(?:directory|path|editable)["']?\s*[:=]/i;
const YARN_BUILTIN_COMPAT_PATCH_RE =
  /^(typescript|resolve|fsevents)@[^#\s]+#(?:~|optional!)?builtin<compat\/\1>(?:::[^"'\s]*)?$/i;
const YARN_BERRY_RES_RE = /^\s*resolution\s*:\s*["']([^"']+)["']/i;
const NPM_NODE_MODULES_OPEN_RE = /"([^"]*node_modules\/([^"]+))"\s*:\s*\{/;
const NPM_NAME_FIELD_RE = /"name"\s*:\s*"([^"]+)"/g;
const PNPM_PKG_HEADER_RE =
  /^\s{1,4}['"]?(\/?@?[A-Za-z0-9_.-]+(?:\/[A-Za-z0-9_.-]+)?@[^:'"\s]+)['"]?\s*:\s*$/;
const BUN_ARRAY_OPEN_RE = /^\s*"([^"]+)"\s*:\s*\[(.*)$/;
const BUN_FIRST_STRING_RE = /^\s*"([^"]+)"/;
const SAFE_LOCKFILE_AT_PROTOCOLS = new Set(["npm", "workspace"]);
const SAFE_LOCKFILE_VERSION_PROTOCOLS = new Set(["npm", "workspace"]);

function hasYamlInlineComment(line: string): boolean {
  let quote: string | null = null;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i] ?? "";
    if (quote !== null) {
      if (quote === '"' && ch === "\\" && i + 1 < line.length) i += 1;
      else if (ch === quote) quote = null;
      continue;
    }
    if (ch === '"' || ch === "'") quote = ch;
    else if (ch === "#" && i > 0 && (line[i - 1] === " " || line[i - 1] === "\t")) return true;
  }
  return false;
}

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

function hasJsoncCommentOutsideStrings(line: string): boolean {
  let inStr = false;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i] ?? "";
    const next = line[i + 1] ?? "";
    if (inStr) {
      if (ch === "\\" && i + 1 < line.length) i += 1;
      else if (ch === '"') inStr = false;
      continue;
    }
    if (ch === '"') inStr = true;
    else if (ch === "/" && (next === "/" || next === "*")) return true;
  }
  return false;
}

export function isDisallowedJsonStructureLine(line: string): string | null {
  if (JSON_UNICODE_ESCAPE_RE.test(line)) return "Encoded escape sequence";
  if (line.includes("\\/")) return "Escaped slash sequence";
  if (TRAILING_BACKSLASH_RE.test(line)) return "Trailing backslash line continuation";
  if (hasUnclosedQuote(line, false)) return "Unclosed JSON string across line boundary";
  if (hasJsoncCommentOutsideStrings(line)) return "JSONC comment smuggling";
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

function parseYarnHeaderDescriptors(line: string): {
  readonly pkg: string | null;
  readonly mixedOrAliased: boolean;
} {
  const withoutColon = line
    .trim()
    .replace(/:$/, "")
    .replace(/^['"]|['"]$/g, "");
  const parts = withoutColon
    .split(",")
    .map((p) => p.trim())
    .filter((p) => p.length > 0);
  if (parts.length === 0) return { pkg: null, mixedOrAliased: false };
  let firstPkg: string | null = null;
  for (const part of parts) {
    const cleaned = part.replace(/^['"]|['"]$/g, "");
    const pkg = stripPkgVersionSuffix(cleaned);
    if (pkg === null) return { pkg: null, mixedOrAliased: true };
    const afterPkg = cleaned.slice(pkg.length + 1);
    if (/^npm:[^@\s]+@/i.test(afterPkg)) return { pkg: null, mixedOrAliased: true };
    if (firstPkg === null) firstPkg = pkg;
    else if (pkg !== firstPkg) return { pkg: null, mixedOrAliased: true };
  }
  return { pkg: firstPkg, mixedOrAliased: false };
}

function extractBunExpectedPkg(key: string): string {
  const scopedIdx = key.lastIndexOf("/@");
  if (scopedIdx >= 0) return key.slice(scopedIdx + 1);
  if (key.startsWith("@")) return key;
  const slashIdx = key.lastIndexOf("/");
  return slashIdx >= 0 ? key.slice(slashIdx + 1) : key;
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
  expectedPkg: string | null,
  requirePkgHeader: boolean,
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
    const tarballPkg = extractNpmTarballPackage(parsedUrl);
    if (tarballPkg !== null && requirePkgHeader) {
      if (expectedPkg === null) {
        return {
          ok: false,
          reason: `Lockfile tarball URL for '${tarballPkg}' modified without enclosing package header in diff context`,
        };
      }
      if (tarballPkg !== expectedPkg) {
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
  const isNpmJsonLock = fileName === "package-lock.json" || fileName === "npm-shrinkwrap.json";
  const isBunLock = fileName === "bun.lock";
  const isJsonLock = isNpmJsonLock || isBunLock;
  const isPnpmLock = fileName === "pnpm-lock.yaml";
  const isYarnLock = fileName === "yarn.lock";
  const isYamlLock = isPnpmLock || isYarnLock;
  const requirePkgHeader = isNpmJsonLock || isPnpmLock || isYarnLock;

  let activeEntryPkg: string | null = null;
  let activeContextAliasName: string | null = null;
  let npmDepth = 0;
  let bunEntryPkg: string | null = null;
  let bunExpectFirstItem = false;

  for (const ev of file.hunkEvents) {
    if (ev.kind === "hunk_start") {
      activeEntryPkg = null;
      activeContextAliasName = null;
      npmDepth = 0;
      bunEntryPkg = null;
      bunExpectFirstItem = false;
      continue;
    }
    if (ev.kind === "removed") continue;

    const raw = ev.content;
    if (isNpmJsonLock) {
      const open = NPM_NODE_MODULES_OPEN_RE.exec(raw);
      if (open?.[2]) {
        const full = open[2];
        const nestedIdx = full.lastIndexOf("node_modules/");
        activeEntryPkg = nestedIdx >= 0 ? full.slice(nestedIdx + "node_modules/".length) : full;
        activeContextAliasName = null;
        npmDepth = Math.max(1, countBraceDelta(raw));
      } else if (activeEntryPkg !== null) {
        if (ev.kind === "context" && npmDepth === 1) {
          for (const aliasMatch of raw.matchAll(NPM_NAME_FIELD_RE)) {
            if (aliasMatch[1]) activeContextAliasName = aliasMatch[1];
          }
        }
        npmDepth += countBraceDelta(raw);
        if (npmDepth <= 0) {
          activeEntryPkg = null;
          activeContextAliasName = null;
          npmDepth = 0;
        }
      }
    } else if (isYarnLock) {
      if (/^[^\s#]/.test(raw) && raw.trimEnd().endsWith(":")) {
        const parsedHeader = parseYarnHeaderDescriptors(raw);
        activeEntryPkg = parsedHeader.pkg;
        if (parsedHeader.mixedOrAliased && ev.kind === "added") {
          out.push({
            line: ev.line,
            reason: `Yarn lockfile header mixes distinct package names or embeds an npm alias in '${file.path}'`,
            content: raw,
          });
          continue;
        }
      }
    } else if (isPnpmLock) {
      const m = PNPM_PKG_HEADER_RE.exec(raw);
      if (m?.[1]) activeEntryPkg = stripPkgVersionSuffix(m[1]);
    }

    if (ev.kind !== "added") {
      if (isBunLock) {
        const open = BUN_ARRAY_OPEN_RE.exec(raw);
        if (open?.[1]) {
          bunEntryPkg = extractBunExpectedPkg(open[1]);
          bunExpectFirstItem = !BUN_FIRST_STRING_RE.test(open[2] ?? "");
        } else if (bunExpectFirstItem && BUN_FIRST_STRING_RE.test(raw)) {
          bunExpectFirstItem = false;
        }
      }
      continue;
    }

    const scrubbed = raw.replace(CARGO_OFFICIAL_INDEX_QUOTED_RE, '""');

    if (isJsonLock) {
      const jsonErr = isDisallowedJsonStructureLine(scrubbed);
      if (jsonErr) {
        out.push({
          line: ev.line,
          reason: `${jsonErr} in lockfile '${file.path}' is blocked`,
          content: raw,
        });
        continue;
      }
      if (isNpmJsonLock && [...scrubbed.matchAll(/node_modules\//g)].length > 1) {
        out.push({
          line: ev.line,
          reason: `Multiple node_modules entries on one line in lockfile '${file.path}' are blocked`,
          content: raw,
        });
        continue;
      }
      if (isBunLock && [...scrubbed.matchAll(/"[^"]+"\s*:\s*\[/g)].length > 1) {
        out.push({
          line: ev.line,
          reason: `Multiple bun lockfile entries on one line in '${file.path}' are blocked`,
          content: raw,
        });
        continue;
      }
    } else if (
      JSON_UNICODE_ESCAPE_RE.test(scrubbed) ||
      TRAILING_BACKSLASH_RE.test(scrubbed) ||
      JSON_LEADING_COLON_RE.test(scrubbed)
    ) {
      out.push({
        line: ev.line,
        reason: `Encoded escape, line continuation, or leading ':' in lockfile '${file.path}' is blocked`,
        content: raw,
      });
      continue;
    }

    if (isYamlLock) {
      if (
        hasUnclosedQuote(scrubbed, true) ||
        hasYamlInlineComment(scrubbed) ||
        LOCKFILE_YAML_FLOW_HEADER_RE.test(scrubbed) ||
        LOCKFILE_YAML_SMUGGLE_RE.test(scrubbed) ||
        LOCKFILE_YAML_DISALLOWED_VALUE_SCHEME_RE.test(scrubbed)
      ) {
        out.push({
          line: ev.line,
          reason: `Disallowed YAML construct, inline comment, flow header, or local/git protocol value in lockfile '${file.path}'`,
          content: raw,
        });
        continue;
      }
    }

    if (LOCKFILE_SPLIT_KEY_RE.test(scrubbed) || LOCKFILE_BARE_SCHEME_LINE_RE.test(scrubbed)) {
      out.push({
        line: ev.line,
        reason: `Split key-without-value or bare protocol line in lockfile '${file.path}' is blocked`,
        content: raw,
      });
      continue;
    }

    if (LOCKFILE_STRUCTURAL_BLOCK_RE.test(scrubbed) || /\bgit@[^\s"',}]+/i.test(scrubbed)) {
      out.push({
        line: ev.line,
        reason: `Unpinned git/local/link/directory dependency source in lockfile '${file.path}'`,
        content: raw,
      });
      continue;
    }

    if (isNpmJsonLock) {
      let mismatchedName: string | null = null;
      for (const addedName of scrubbed.matchAll(NPM_NAME_FIELD_RE)) {
        if (addedName[1] && addedName[1] !== activeEntryPkg) {
          mismatchedName = addedName[1];
          break;
        }
      }
      if (mismatchedName !== null) {
        out.push({
          line: ev.line,
          reason: `Lockfile entry '${activeEntryPkg ?? "<unknown>"}' sets mismatched package name '${mismatchedName}'`,
          content: raw,
        });
        continue;
      }
    }

    if (isPnpmLock) {
      if (
        (LOCKFILE_PNPM_VERSION_LINE_RE.test(scrubbed) &&
          !LOCKFILE_PNPM_VALID_VERSION_RE.test(scrubbed)) ||
        LOCKFILE_PNPM_FLOW_VER_RE.test(scrubbed) ||
        LOCKFILE_PNPM_SNAPSHOT_ALIAS_RE.test(scrubbed)
      ) {
        out.push({
          line: ev.line,
          reason: `Non-canonical, flow-mapped, or package-aliased version entry in pnpm lockfile '${file.path}' is blocked`,
          content: raw,
        });
        continue;
      }
    }

    if (isYarnLock) {
      const berryRes = YARN_BERRY_RES_RE.exec(scrubbed);
      if (berryRes?.[1] && /@npm:/i.test(berryRes[1])) {
        const resPkg = stripPkgVersionSuffix(berryRes[1]);
        if (activeEntryPkg === null || resPkg !== activeEntryPkg) {
          out.push({
            line: ev.line,
            reason: `Yarn resolution package '${resPkg ?? berryRes[1]}' does not match entry '${activeEntryPkg ?? "<unknown>"}'`,
            content: raw,
          });
          continue;
        }
      }
    }

    if (isBunLock) {
      const open = BUN_ARRAY_OPEN_RE.exec(scrubbed);
      if (open?.[1]) {
        bunEntryPkg = extractBunExpectedPkg(open[1]);
        const inlineFirst = BUN_FIRST_STRING_RE.exec(open[2] ?? "");
        if (inlineFirst?.[1]) {
          bunExpectFirstItem = false;
          const actual = stripPkgVersionSuffix(inlineFirst[1]);
          if (actual !== null && actual !== bunEntryPkg) {
            out.push({
              line: ev.line,
              reason: `Bun lockfile entry '${bunEntryPkg}' resolves to mismatched package '${actual}'`,
              content: raw,
            });
            continue;
          }
        } else {
          bunExpectFirstItem = true;
        }
      } else if (bunExpectFirstItem) {
        const nextFirst = BUN_FIRST_STRING_RE.exec(scrubbed);
        if (nextFirst?.[1]) {
          bunExpectFirstItem = false;
          const actual = stripPkgVersionSuffix(nextFirst[1]);
          if (actual !== null && actual !== bunEntryPkg) {
            out.push({
              line: ev.line,
              reason: `Bun lockfile entry '${bunEntryPkg}' resolves to mismatched package '${actual}'`,
              content: raw,
            });
            continue;
          }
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
          line: ev.line,
          reason: `Disallowed protocol '${proto}:' in lockfile '${file.path}'`,
          content: raw,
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
          line: ev.line,
          reason: `Disallowed version/specifier protocol '${proto}:' in lockfile '${file.path}'`,
          content: raw,
        });
        flagged = true;
        break;
      }
    }
    if (flagged) continue;

    const expectedPkg = isNpmJsonLock ? (activeContextAliasName ?? activeEntryPkg) : activeEntryPkg;

    for (const match of scrubbed.matchAll(LOCKFILE_LOCATION_FIELD_RE)) {
      const val = (match[1] ?? match[2] ?? "").trim();
      if (val.length === 0) continue;
      const check = isAllowedLockfileHttpsUrl(val, expectedPkg, requirePkgHeader);
      if (!check.ok) {
        out.push({ line: ev.line, reason: check.reason, content: raw });
        flagged = true;
        break;
      }
    }
    if (flagged) continue;

    for (const uriMatch of scrubbed.matchAll(LOCKFILE_ANY_SCHEME_URI_RE)) {
      const check = isAllowedLockfileHttpsUrl(uriMatch[0], expectedPkg, requirePkgHeader);
      if (!check.ok) {
        out.push({ line: ev.line, reason: check.reason, content: raw });
        break;
      }
    }
  }
  return out;
}
