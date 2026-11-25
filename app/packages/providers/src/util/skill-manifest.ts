import { createHash } from "node:crypto";
import {
  closeSync,
  constants as fsConstants,
  fstatSync,
  openSync,
  readSync,
  realpathSync,
  type Stats,
  statSync,
} from "node:fs";
import { isAbsolute, join, sep } from "node:path";
import type { VerifySkillManifestOutput } from "@codeden/contracts";
import { isSecretPath } from "../policy/paths";
import { isProviderLoginFile } from "../policy/provider-logins";

export const MAX_SKILL_MANIFEST_BYTES = 1024 * 1024;
export const MAX_SKILL_RESOURCES = 256;
export const MAX_SKILL_FILE_BYTES = 16 * 1024 * 1024;

export type SkillManifestErrorCode =
  | "sha256_mismatch"
  | "forbidden_path"
  | "file_changed"
  | "invalid_manifest"
  | "size_mismatch"
  | "path_escape";

export class SkillManifestError extends Error {
  readonly code: SkillManifestErrorCode;

  constructor(code: SkillManifestErrorCode, message: string) {
    super(message);
    this.name = "SkillManifestError";
    this.code = code;
  }
}

function hasControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) return true;
  }
  return false;
}

function isUnsafePath(filePath: string): boolean {
  return isSecretPath(filePath) || isProviderLoginFile(filePath);
}

function isWithinRoot(canonicalRoot: string, candidate: string): boolean {
  if (candidate === canonicalRoot) return true;
  const prefix = canonicalRoot.endsWith(sep) ? canonicalRoot : `${canonicalRoot}${sep}`;
  return candidate.startsWith(prefix);
}

function validateResourceUri(uri: string): void {
  if (uri.length === 0 || hasControlChars(uri) || uri.includes("://")) {
    throw new SkillManifestError("invalid_manifest", `invalid resource uri '${uri}'`);
  }
  if (uri.startsWith("/") || uri.includes("\\")) {
    throw new SkillManifestError("path_escape", `resource uri '${uri}' escapes skill root`);
  }
  for (const segment of uri.split("/")) {
    if (segment.length === 0 || segment === "." || segment === "..") {
      throw new SkillManifestError(
        "path_escape",
        `resource uri '${uri}' contains unsafe path segment`,
      );
    }
  }
}

function canonicalizeSkillRoot(rootDir: string): string {
  if (rootDir.length === 0 || hasControlChars(rootDir) || !isAbsolute(rootDir)) {
    throw new SkillManifestError(
      "invalid_manifest",
      `root must be a valid non-empty absolute path: '${rootDir}'`,
    );
  }
  if (isUnsafePath(rootDir)) {
    throw new SkillManifestError(
      "forbidden_path",
      `root points to a forbidden secret path: '${rootDir}'`,
    );
  }
  let canonical: string;
  try {
    canonical = realpathSync(rootDir);
  } catch (err) {
    throw new SkillManifestError(
      "invalid_manifest",
      `failed to canonicalize root ${rootDir}: ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  if (isUnsafePath(canonical)) {
    throw new SkillManifestError(
      "forbidden_path",
      `canonical root '${canonical}' points to a forbidden secret path`,
    );
  }
  let st: Stats;
  try {
    st = statSync(canonical);
  } catch (err) {
    throw new SkillManifestError(
      "invalid_manifest",
      `failed to stat root ${canonical}: ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  if (!st.isDirectory()) {
    throw new SkillManifestError("invalid_manifest", `root ${canonical} is not a directory`);
  }
  return canonical;
}

function fileIdentityKey(st: Stats): string {
  return `${st.dev}:${st.ino}:${st.ctimeMs}:${st.mtimeMs}:${st.size}`;
}

export function verifySkillManifest(
  rootDir: string,
  manifestInput: string | Record<string, unknown>,
): VerifySkillManifestOutput {
  let parsed: unknown;
  if (typeof manifestInput === "string") {
    if (Buffer.byteLength(manifestInput, "utf8") > MAX_SKILL_MANIFEST_BYTES) {
      throw new SkillManifestError(
        "invalid_manifest",
        `manifest exceeds ${MAX_SKILL_MANIFEST_BYTES} bytes`,
      );
    }
    try {
      parsed = JSON.parse(manifestInput);
    } catch (err) {
      throw new SkillManifestError(
        "invalid_manifest",
        `invalid manifest json: ${err instanceof Error ? err.message : String(err)}`,
      );
    }
  } else {
    parsed = manifestInput;
  }

  const canonicalRoot = canonicalizeSkillRoot(rootDir);

  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new SkillManifestError("invalid_manifest", "manifest root must be a json object");
  }
  const obj = parsed as Record<string, unknown>;
  if (!Array.isArray(obj.resources)) {
    throw new SkillManifestError(
      "invalid_manifest",
      "manifest 'resources' must be an array of resource entries",
    );
  }
  if (obj.resources.length > MAX_SKILL_RESOURCES) {
    throw new SkillManifestError(
      "invalid_manifest",
      `manifest exceeds maximum resource count of ${MAX_SKILL_RESOURCES}`,
    );
  }

  const seenUris = new Set<string>();
  const verified: Array<{ uri: string; sha256: string; size: number }> = [];

  for (const item of obj.resources) {
    if (!item || typeof item !== "object" || Array.isArray(item)) {
      throw new SkillManifestError("invalid_manifest", "resource entry must be an object");
    }
    const entry = item as Record<string, unknown>;
    if (typeof entry.uri !== "string") {
      throw new SkillManifestError("invalid_manifest", "resource entry missing string 'uri'");
    }
    const uri = entry.uri;
    validateResourceUri(uri);
    if (seenUris.has(uri)) {
      throw new SkillManifestError("invalid_manifest", `duplicate resource uri '${uri}'`);
    }
    seenUris.add(uri);

    if (typeof entry.digest !== "string" || !/^sha256:[0-9a-f]{64}$/.test(entry.digest)) {
      throw new SkillManifestError(
        "invalid_manifest",
        `resource '${uri}' digest must match sha256:<64-hex>`,
      );
    }
    const expectedHex = entry.digest.slice(7);

    if (
      typeof entry.size !== "number" ||
      !Number.isInteger(entry.size) ||
      entry.size < 0 ||
      entry.size > MAX_SKILL_FILE_BYTES
    ) {
      throw new SkillManifestError(
        "invalid_manifest",
        `resource '${uri}' size must be integer 0..=${MAX_SKILL_FILE_BYTES}`,
      );
    }
    const expectedSize = entry.size;

    const targetPath = join(canonicalRoot, uri);
    if (isUnsafePath(targetPath)) {
      throw new SkillManifestError(
        "forbidden_path",
        `path points to a forbidden secret path: '${targetPath}'`,
      );
    }

    let canonicalFile: string;
    try {
      canonicalFile = realpathSync(targetPath);
    } catch (err) {
      throw new SkillManifestError(
        "invalid_manifest",
        `failed to canonicalize ${targetPath}: ${err instanceof Error ? err.message : String(err)}`,
      );
    }
    if (isUnsafePath(canonicalFile)) {
      throw new SkillManifestError(
        "forbidden_path",
        `canonical target '${canonicalFile}' points to a forbidden secret path`,
      );
    }
    if (!isWithinRoot(canonicalRoot, canonicalFile)) {
      throw new SkillManifestError("path_escape", `resource '${uri}' resolves outside skill root`);
    }

    let preStat: Stats;
    try {
      preStat = statSync(canonicalFile);
    } catch (err) {
      throw new SkillManifestError(
        "invalid_manifest",
        `failed to stat ${canonicalFile}: ${err instanceof Error ? err.message : String(err)}`,
      );
    }
    if (!preStat.isFile()) {
      throw new SkillManifestError("invalid_manifest", `${canonicalFile} is not a regular file`);
    }
    const preIdentity = fileIdentityKey(preStat);

    const fd = openSync(canonicalFile, fsConstants.O_RDONLY);
    let actualHex: string;
    try {
      const openStat = fstatSync(fd);
      if (!openStat.isFile()) {
        throw new SkillManifestError("invalid_manifest", `${canonicalFile} is not a regular file`);
      }
      if (fileIdentityKey(openStat) !== preIdentity) {
        throw new SkillManifestError("file_changed", `file identity changed while opening ${uri}`);
      }
      if (openStat.size > MAX_SKILL_FILE_BYTES) {
        throw new SkillManifestError(
          "invalid_manifest",
          `resource '${uri}' file on disk exceeds ${MAX_SKILL_FILE_BYTES} bytes`,
        );
      }
      if (openStat.size !== expectedSize) {
        throw new SkillManifestError(
          "size_mismatch",
          `size mismatch for '${uri}': expected ${expectedSize}, got ${openStat.size}`,
        );
      }

      const hash = createHash("sha256");
      const chunk = Buffer.allocUnsafe(65_536);
      let offset = 0;
      while (true) {
        const read = readSync(fd, chunk, 0, chunk.length, offset);
        if (read === 0) break;
        hash.update(chunk.subarray(0, read));
        offset += read;
      }
      actualHex = hash.digest("hex");

      const fstatAfter = fstatSync(fd);
      const pathAfter = statSync(targetPath);
      if (
        fileIdentityKey(fstatAfter) !== preIdentity ||
        fileIdentityKey(pathAfter) !== preIdentity
      ) {
        throw new SkillManifestError(
          "file_changed",
          `resource '${uri}' changed during verification`,
        );
      }
    } finally {
      closeSync(fd);
    }

    if (actualHex !== expectedHex) {
      throw new SkillManifestError(
        "sha256_mismatch",
        `sha256 mismatch for '${uri}': expected ${expectedHex}, got ${actualHex}`,
      );
    }

    verified.push({ uri, sha256: actualHex, size: expectedSize });
  }

  verified.sort((a, b) => (a.uri < b.uri ? -1 : a.uri > b.uri ? 1 : 0));
  return { ok: true, verified };
}
