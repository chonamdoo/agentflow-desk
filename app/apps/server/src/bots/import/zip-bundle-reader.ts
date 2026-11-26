import type { ImportBundleFile, ImportFormat } from "@codeden/contracts/bots";
import { unzipSync } from "fflate";
import { normalizeSkillRelPath } from "../scenarios/skill-tree-verify";

const ZIP_BUNDLE_LIMITS = {
  maxEntries: 64,
  maxUncompressedBytes: 2 * 1024 * 1024,
  maxCompressionRatio: 10,
} as const;

export type ZipBundleRejectionCode =
  | "zip_slip_blocked"
  | "zip_bomb_blocked"
  | "zip_binary_blocked"
  | "symlink_blocked"
  | "nul_byte_blocked"
  | "path_collision_blocked"
  | "parse_rejected";

export type ZipBundleExtractResult =
  | {
      readonly ok: true;
      readonly files: readonly ImportBundleFile[];
      readonly detectedFormat: ImportFormat;
    }
  | {
      readonly ok: false;
      readonly code: ZipBundleRejectionCode;
      readonly locator: string;
      readonly detail: string;
    };

const BINARY_EXT_RE =
  /\.(?:exe|dll|so|dylib|bin|wasm|class|jar|pyc|pyo|o|a|dmg|pkg|msi|deb|rpm|png|jpg|jpeg|gif|webp|ico|pdf|zip|tar|gz)$/i;

function isBinaryExecutableMagic(bytes: Uint8Array): boolean {
  if (bytes.byteLength < 4) return false;
  if (bytes[0] === 0x7f && bytes[1] === 0x45 && bytes[2] === 0x4c && bytes[3] === 0x46) {
    return true;
  }
  if (bytes[0] === 0x4d && bytes[1] === 0x5a) {
    return true;
  }
  if (
    (bytes[0] === 0xcf || bytes[0] === 0xce) &&
    bytes[1] === 0xfa &&
    bytes[2] === 0xed &&
    bytes[3] === 0xfe
  ) {
    return true;
  }
  if (
    bytes[0] === 0xfe &&
    bytes[1] === 0xed &&
    bytes[2] === 0xfa &&
    (bytes[3] === 0xce || bytes[3] === 0xcf)
  ) {
    return true;
  }
  if (bytes[0] === 0x00 && bytes[1] === 0x61 && bytes[2] === 0x73 && bytes[3] === 0x6d) {
    return true;
  }
  return false;
}

interface CentralDirEntryMeta {
  readonly fileName: string;
  readonly isDirectory: boolean;
  readonly isSymlink: boolean;
  readonly compressedSize: number;
  readonly uncompressedSize: number;
}

function findEndOfCentralDirectory(buf: Buffer): number {
  const minOffset = Math.max(0, buf.byteLength - 65_557);
  for (let i = buf.byteLength - 22; i >= minOffset; i -= 1) {
    if (buf.readUInt32LE(i) === 0x06054b50) {
      return i;
    }
  }
  return -1;
}

function inspectZipCentralDirectory(zipBuf: Buffer): CentralDirEntryMeta[] | null {
  if (zipBuf.byteLength < 22) return null;
  const eocdOffset = findEndOfCentralDirectory(zipBuf);
  if (eocdOffset < 0) return null;
  const entryCount = zipBuf.readUInt16LE(eocdOffset + 10);
  const cdSize = zipBuf.readUInt32LE(eocdOffset + 12);
  const cdOffset = zipBuf.readUInt32LE(eocdOffset + 16);
  if (cdOffset + cdSize > eocdOffset) return null;

  const entries: CentralDirEntryMeta[] = [];
  let cursor = cdOffset;
  for (let i = 0; i < entryCount; i += 1) {
    if (cursor + 46 > eocdOffset || zipBuf.readUInt32LE(cursor) !== 0x02014b50) {
      return null;
    }
    const versionMadeBy = zipBuf.readUInt16LE(cursor + 4);
    const compressedSize = zipBuf.readUInt32LE(cursor + 20);
    const uncompressedSize = zipBuf.readUInt32LE(cursor + 24);
    const nameLen = zipBuf.readUInt16LE(cursor + 28);
    const extraLen = zipBuf.readUInt16LE(cursor + 30);
    const commentLen = zipBuf.readUInt16LE(cursor + 32);
    const externalAttr = zipBuf.readUInt32LE(cursor + 38);
    if (cursor + 46 + nameLen + extraLen + commentLen > eocdOffset) {
      return null;
    }
    const fileName = zipBuf.subarray(cursor + 46, cursor + 46 + nameLen).toString("utf8");
    const creatorHost = versionMadeBy >> 8;
    const unixMode = (externalAttr >>> 16) & 0o170000;
    const isSymlink =
      (creatorHost === 3 || creatorHost === 19 || unixMode !== 0) && unixMode === 0o120000;
    const isDirectory = fileName.endsWith("/") || (unixMode === 0o040000 && uncompressedSize === 0);
    entries.push({
      fileName,
      isDirectory,
      isSymlink,
      compressedSize,
      uncompressedSize,
    });
    cursor += 46 + nameLen + extraLen + commentLen;
  }
  return entries;
}

function hasUnsafeZipPath(rawName: string): boolean {
  if (!rawName || rawName.includes("\0") || rawName.includes("\\") || rawName.startsWith("/")) {
    return true;
  }
  if (/^[A-Za-z]:/.test(rawName)) return true;
  const parts = rawName.split("/");
  return parts.some((seg) => seg === "..");
}

function stripCommonRootFolder(paths: readonly string[]): Map<string, string> {
  const nonEmpty = paths.filter((p) => p.length > 0);
  if (nonEmpty.length === 0) return new Map();
  const firstSegs = new Set(nonEmpty.map((p) => p.split("/")[0] ?? ""));
  const allHaveSubpath = nonEmpty.every((p) => p.includes("/"));
  const prefix = firstSegs.size === 1 && allHaveSubpath ? `${[...firstSegs][0]}/` : "";
  const mapped = new Map<string, string>();
  for (const p of nonEmpty) {
    mapped.set(p, prefix && p.startsWith(prefix) ? p.slice(prefix.length) : p);
  }
  return mapped;
}

export function detectFormatFromBundleFiles(files: readonly ImportBundleFile[]): ImportFormat {
  const names = new Set(files.map((f) => f.relPath.toLowerCase()));
  if (names.has("plugin.json")) {
    return "agent_plugin_manifest";
  }
  if (
    [...names].some(
      (n) => n === "agents.yaml" || n === "agents.yml" || n.endsWith(".yaml") || n.endsWith(".yml"),
    )
  ) {
    return "openbot_yaml_v1";
  }
  if (
    names.has("skill.md") &&
    !names.has("bot.md") &&
    !names.has("soul.md") &&
    !names.has("agent.md")
  ) {
    return "agent_skill_dir";
  }
  if (
    [...names].some(
      (n) => n === "bot.md" || n === "soul.md" || n === "agent.md" || n.endsWith(".bot.md"),
    )
  ) {
    return "bot_markdown_v1";
  }
  for (const f of files) {
    if (!f.relPath.toLowerCase().endsWith(".json")) continue;
    const raw =
      f.contentUtf8 ??
      (f.contentBase64 ? Buffer.from(f.contentBase64, "base64").toString("utf8") : "");
    try {
      const parsed = JSON.parse(raw) as Record<string, unknown>;
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        if (
          parsed.schema === "afdesk.scenario-pack" ||
          parsed.schema === "agentflow.bot-recipe/2"
        ) {
          return "native_recipe_v2";
        }
        if (typeof parsed.instructions === "string" && typeof parsed.title === "string") {
          return "grok_bot_prompt_json_v1";
        }
      }
    } catch (err) {
      console.debug(
        "zip-bundle-reader: skipping non-JSON file during format sniff",
        f.relPath,
        err instanceof Error ? err.message : String(err),
      );
    }
  }
  if ([...names].some((n) => n.endsWith(".md"))) {
    return "bot_markdown_v1";
  }
  return "native_recipe_v2";
}

export function extractSafeZipBundle(zipBytes: Buffer | Uint8Array): ZipBundleExtractResult {
  const zipBuf = Buffer.isBuffer(zipBytes) ? zipBytes : Buffer.from(zipBytes);
  const cdEntries = inspectZipCentralDirectory(zipBuf);
  if (!cdEntries) {
    return {
      ok: false,
      code: "parse_rejected",
      locator: "bundle.zip",
      detail: "Invalid ZIP central directory",
    };
  }
  if (cdEntries.length === 0) {
    return {
      ok: false,
      code: "parse_rejected",
      locator: "bundle.zip",
      detail: "ZIP archive is empty",
    };
  }
  if (cdEntries.length > ZIP_BUNDLE_LIMITS.maxEntries) {
    return {
      ok: false,
      code: "zip_bomb_blocked",
      locator: "bundle.zip",
      detail: `ZIP entry count (${cdEntries.length}) exceeds max ${ZIP_BUNDLE_LIMITS.maxEntries}`,
    };
  }

  let declaredTotalUncompressed = 0;
  let declaredTotalCompressed = 0;
  for (const entry of cdEntries) {
    if (entry.isSymlink) {
      return {
        ok: false,
        code: "symlink_blocked",
        locator: entry.fileName,
        detail: "ZIP archive contains symlink entry",
      };
    }
    if (hasUnsafeZipPath(entry.fileName)) {
      return {
        ok: false,
        code: "zip_slip_blocked",
        locator: entry.fileName,
        detail: "ZIP entry path escapes bundle root",
      };
    }
    declaredTotalUncompressed += entry.uncompressedSize;
    declaredTotalCompressed += Math.max(1, entry.compressedSize);
    if (
      declaredTotalUncompressed > ZIP_BUNDLE_LIMITS.maxUncompressedBytes ||
      (entry.uncompressedSize > 4096 &&
        entry.uncompressedSize / Math.max(1, entry.compressedSize) >
          ZIP_BUNDLE_LIMITS.maxCompressionRatio)
    ) {
      return {
        ok: false,
        code: "zip_bomb_blocked",
        locator: entry.fileName,
        detail: "ZIP archive exceeds uncompressed size or compression ratio limit",
      };
    }
  }
  if (
    declaredTotalUncompressed > 4096 &&
    declaredTotalUncompressed / Math.max(1, declaredTotalCompressed) >
      ZIP_BUNDLE_LIMITS.maxCompressionRatio
  ) {
    return {
      ok: false,
      code: "zip_bomb_blocked",
      locator: "bundle.zip",
      detail: "ZIP archive total compression ratio exceeds limit",
    };
  }

  let unzipped: Record<string, Uint8Array>;
  try {
    let runningTotal = 0;
    unzipped = unzipSync(new Uint8Array(zipBuf), {
      filter(file) {
        if (file.name.endsWith("/")) return false;
        runningTotal += file.originalSize;
        if (runningTotal > ZIP_BUNDLE_LIMITS.maxUncompressedBytes) {
          throw new Error("ZIP_BOMB_LIMIT");
        }
        return true;
      },
    });
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    return {
      ok: false,
      code: msg.includes("ZIP_BOMB_LIMIT") ? "zip_bomb_blocked" : "parse_rejected",
      locator: "bundle.zip",
      detail: msg,
    };
  }

  const filePaths = Object.keys(unzipped).filter((name) => !name.endsWith("/"));
  if (filePaths.length === 0 || filePaths.length > ZIP_BUNDLE_LIMITS.maxEntries) {
    return {
      ok: false,
      code: filePaths.length === 0 ? "parse_rejected" : "zip_bomb_blocked",
      locator: "bundle.zip",
      detail: "Invalid extracted file count",
    };
  }

  const strippedMap = stripCommonRootFolder(filePaths);
  const seenLower = new Set<string>();
  const bundleFiles: ImportBundleFile[] = [];
  let actualTotalBytes = 0;

  for (const rawPath of filePaths.sort()) {
    const content = unzipped[rawPath];
    if (!content) continue;
    actualTotalBytes += content.byteLength;
    if (actualTotalBytes > ZIP_BUNDLE_LIMITS.maxUncompressedBytes) {
      return {
        ok: false,
        code: "zip_bomb_blocked",
        locator: rawPath,
        detail: "Actual uncompressed ZIP size exceeds 2 MiB limit",
      };
    }
    const candidateRel = strippedMap.get(rawPath) ?? rawPath;
    let cleanRel: string;
    try {
      cleanRel = normalizeSkillRelPath(candidateRel);
    } catch {
      return {
        ok: false,
        code: "zip_slip_blocked",
        locator: rawPath,
        detail: "Normalized ZIP path is unsafe",
      };
    }
    const lower = cleanRel.toLowerCase();
    if (seenLower.has(lower)) {
      return {
        ok: false,
        code: "path_collision_blocked",
        locator: cleanRel,
        detail: "Case-insensitive ZIP path collision",
      };
    }
    seenLower.add(lower);

    const buf = Buffer.from(content);
    if (buf.includes(0)) {
      return {
        ok: false,
        code: "nul_byte_blocked",
        locator: cleanRel,
        detail: "ZIP entry contains NUL bytes",
      };
    }
    if (BINARY_EXT_RE.test(lower) || isBinaryExecutableMagic(content)) {
      return {
        ok: false,
        code: "zip_binary_blocked",
        locator: cleanRel,
        detail: "Binary or executable files are blocked in ZIP packs",
      };
    }
    bundleFiles.push({
      relPath: cleanRel,
      contentBase64: buf.toString("base64"),
    });
  }

  if (
    actualTotalBytes > 4096 &&
    actualTotalBytes / Math.max(1, zipBuf.byteLength) > ZIP_BUNDLE_LIMITS.maxCompressionRatio
  ) {
    return {
      ok: false,
      code: "zip_bomb_blocked",
      locator: "bundle.zip",
      detail: "Actual ZIP compression ratio exceeds 10:1",
    };
  }

  return {
    ok: true,
    files: bundleFiles,
    detectedFormat: detectFormatFromBundleFiles(bundleFiles),
  };
}
