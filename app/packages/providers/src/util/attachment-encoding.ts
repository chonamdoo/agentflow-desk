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
  ".env",
  ".conf",
  ".cfg",
  ".properties",
  ".diff",
  ".patch",
  ".svg",
]);

const HIDDEN_TEXT_CONTROL_RE = /[\u202A-\u202E\u2066-\u2069\u{E0000}-\u{E007F}]/gu;

export function stripHiddenDocumentText(text: string): string {
  return text.replace(HIDDEN_TEXT_CONTROL_RE, "");
}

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
  | { ok: true; encoding: "utf-8" | "utf-16le" | "utf-16be"; bytes: Buffer; sanitized: boolean }
  | { ok: false; reason: string } {
  if (bytes.length >= 2 && bytes[0] === 0xff && bytes[1] === 0xfe) {
    try {
      const rawText = new TextDecoder("utf-16le", { fatal: true }).decode(bytes.subarray(2));
      if (rawText.includes("\0")) {
        return { ok: false, reason: `Attachment '${name}' contains NUL bytes` };
      }
      const text = stripHiddenDocumentText(rawText);
      return {
        ok: true,
        encoding: "utf-16le",
        bytes: Buffer.from(text, "utf8"),
        sanitized: text !== rawText,
      };
    } catch {
      return { ok: false, reason: `Attachment '${name}' has an invalid UTF-16LE byte sequence` };
    }
  }
  if (bytes.length >= 2 && bytes[0] === 0xfe && bytes[1] === 0xff) {
    try {
      const rawText = new TextDecoder("utf-16be", { fatal: true }).decode(bytes.subarray(2));
      if (rawText.includes("\0")) {
        return { ok: false, reason: `Attachment '${name}' contains NUL bytes` };
      }
      const text = stripHiddenDocumentText(rawText);
      return {
        ok: true,
        encoding: "utf-16be",
        bytes: Buffer.from(text, "utf8"),
        sanitized: text !== rawText,
      };
    } catch {
      return { ok: false, reason: `Attachment '${name}' has an invalid UTF-16BE byte sequence` };
    }
  }
  if (bytes.includes(0)) {
    return { ok: false, reason: `Attachment '${name}' contains binary NUL bytes` };
  }
  try {
    const rawText = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    const text = stripHiddenDocumentText(rawText);
    const sanitized = text !== rawText;
    return {
      ok: true,
      encoding: "utf-8",
      bytes: sanitized ? Buffer.from(text, "utf8") : Buffer.from(bytes),
      sanitized,
    };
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
  if (raw.includes(0)) return false;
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
