import { existsSync, readFileSync, statSync } from "node:fs";
import { extname } from "node:path";

const TEXT_EXTENSIONS = new Set([
  ".txt",
  ".csv",
  ".tsv",
  ".md",
  ".markdown",
  ".log",
  ".json",
  ".jsonl",
  ".xml",
  ".yaml",
  ".yml",
  ".ini",
  ".toml",
  ".sql",
  ".html",
  ".htm",
  ".css",
  ".js",
  ".mjs",
  ".cjs",
  ".ts",
  ".tsx",
  ".jsx",
  ".py",
  ".rs",
  ".sh",
]);

const TEXT_MEDIA_TYPES = new Set([
  "application/json",
  "application/xml",
  "application/yaml",
  "application/x-yaml",
  "application/javascript",
  "application/csv",
]);

export function isTextAttachment(filePath: string, mediaType?: string): boolean {
  const mime = mediaType?.split(";")[0]?.trim().toLowerCase() ?? "";
  if (mime.startsWith("text/") || TEXT_MEDIA_TYPES.has(mime)) return true;
  if (mime.startsWith("image/") || mime.startsWith("audio/") || mime.startsWith("video/")) {
    return false;
  }
  const ext = extname(filePath).toLowerCase();
  return TEXT_EXTENSIONS.has(ext);
}

export function validateOrDecodeTextBytes(
  bytes: Uint8Array,
  name: string,
):
  | { ok: true; encoding: "utf-8" | "utf-16le" | "utf-16be"; bytes: Buffer }
  | { ok: false; reason: string } {
  if (bytes.length >= 2 && bytes[0] === 0xff && bytes[1] === 0xfe) {
    try {
      const text = new TextDecoder("utf-16le", { fatal: true }).decode(bytes.subarray(2));
      return { ok: true, encoding: "utf-16le", bytes: Buffer.from(text, "utf8") };
    } catch {
      return { ok: false, reason: `Attachment '${name}' has an invalid UTF-16LE byte sequence` };
    }
  }
  if (bytes.length >= 2 && bytes[0] === 0xfe && bytes[1] === 0xff) {
    try {
      const text = new TextDecoder("utf-16be", { fatal: true }).decode(bytes.subarray(2));
      return { ok: true, encoding: "utf-16be", bytes: Buffer.from(text, "utf8") };
    } catch {
      return { ok: false, reason: `Attachment '${name}' has an invalid UTF-16BE byte sequence` };
    }
  }
  try {
    new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    return { ok: true, encoding: "utf-8", bytes: Buffer.from(bytes) };
  } catch {
    return { ok: false, reason: `Attachment '${name}' is not valid UTF-8 text` };
  }
}

export function isUtf8File(filePath: string): boolean {
  if (!existsSync(filePath)) return true;
  let raw: Buffer;
  try {
    const st = statSync(filePath);
    if (!st.isFile()) return true;
    raw = readFileSync(filePath);
  } catch {
    return true;
  }
  try {
    new TextDecoder("utf-8", { fatal: true }).decode(raw);
    return true;
  } catch {
    return false;
  }
}

export function omittedNonUtf8Placeholder(name: string): string {
  return `[attachment omitted: non-UTF-8 file ${name} (not valid UTF-8 text)]`;
}
