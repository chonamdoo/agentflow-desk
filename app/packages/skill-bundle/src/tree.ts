import { createHash } from "node:crypto";
import { posix } from "node:path";
import {
  P45_SKILL_LIMITS,
  type SkillFileRole,
  type SkillManifestEntry,
  SkillRelPathSchema,
} from "@codeden/contracts/bots";

const FORBIDDEN_SKILL_SEGMENTS = new Set([".git", ".agent-flow", "agent-flow"]);
const EXECUTABLE_EXTENSIONS = new Set([
  ".sh",
  ".bash",
  ".zsh",
  ".py",
  ".rb",
  ".pl",
  ".js",
  ".mjs",
  ".cjs",
  ".ts",
  ".mts",
  ".cts",
  ".ps1",
  ".bat",
  ".cmd",
  ".exe",
  ".bin",
]);

export function sha256Hex(input: Buffer | Uint8Array | string): string {
  return createHash("sha256").update(input).digest("hex");
}

function normalizeCanonicalValue(value: unknown): unknown {
  if (typeof value === "string") {
    return value.normalize("NFC");
  }
  if (Array.isArray(value)) {
    return value.map((item) => normalizeCanonicalValue(item));
  }
  if (value !== null && typeof value === "object") {
    const obj = value as Record<string, unknown>;
    const sorted: Record<string, unknown> = {};
    for (const key of Object.keys(obj).sort()) {
      const entry = obj[key];
      if (entry !== undefined) {
        sorted[key.normalize("NFC")] = normalizeCanonicalValue(entry);
      }
    }
    return sorted;
  }
  return value;
}

export function canonicalJson(value: unknown): string {
  return JSON.stringify(normalizeCanonicalValue(value));
}

export function classifySkillFileRole(relPath: string): SkillFileRole {
  if (relPath === "SKILL.md") return "skill_md";
  if (relPath.startsWith("references/")) return "reference";
  if (relPath.startsWith("scripts/")) return "script";
  return "asset";
}

export function isExecutableLikeFile(relPath: string, bytes: Buffer): boolean {
  if (relPath.startsWith("scripts/")) return true;
  const lower = relPath.toLowerCase();
  for (const ext of EXECUTABLE_EXTENSIONS) {
    if (lower.endsWith(ext)) return true;
  }
  return bytes.length >= 2 && bytes[0] === 0x23 && bytes[1] === 0x21;
}

export function normalizeSkillRelPath(rawPath: string): string {
  const nfc = rawPath.normalize("NFC");
  if (nfc.includes("\0") || nfc.includes("\\") || nfc.startsWith("/")) {
    throw new Error(`Unsafe skill relative path '${rawPath}'`);
  }
  const parsed = SkillRelPathSchema.safeParse(nfc);
  if (!parsed.success) {
    throw new Error(`Invalid skill relative path '${rawPath}'`);
  }
  const normalized = posix.normalize(nfc);
  if (
    normalized === "." ||
    normalized === ".." ||
    normalized.startsWith("../") ||
    normalized.startsWith("/")
  ) {
    throw new Error(`Escaping skill relative path '${rawPath}'`);
  }
  const segments = normalized.split("/");
  for (const seg of segments) {
    if (seg.length === 0 || seg === "." || seg === "..") {
      throw new Error(`Malformed segment in skill path '${rawPath}'`);
    }
    if (FORBIDDEN_SKILL_SEGMENTS.has(seg.toLowerCase())) {
      throw new Error(`Forbidden segment '${seg}' in skill path '${rawPath}'`);
    }
  }
  return normalized;
}

export function computeSkillTreeSha256(
  entries: ReadonlyArray<{
    readonly relPath: string;
    readonly role: string;
    readonly sha256: string;
    readonly bytes: number;
  }>,
): string {
  const sorted = [...entries]
    .sort((a, b) => (a.relPath < b.relPath ? -1 : a.relPath > b.relPath ? 1 : 0))
    .map((e) => [e.relPath, e.role, e.sha256, e.bytes]);
  return sha256Hex(canonicalJson(sorted));
}

export function buildSkillManifestFromBuffers(
  files: ReadonlyArray<{ readonly relPath: string; readonly bytes: Buffer }>,
): { readonly manifest: readonly SkillManifestEntry[]; readonly treeSha256: string } {
  if (files.length > P45_SKILL_LIMITS.maxFilesPerSkillTree) {
    throw new Error(`Skill tree exceeds ${P45_SKILL_LIMITS.maxFilesPerSkillTree} file limit`);
  }
  const seenLower = new Set<string>();
  const manifest: SkillManifestEntry[] = [];

  for (const file of files) {
    const relPath = normalizeSkillRelPath(file.relPath);
    const lower = relPath.toLowerCase();
    if (seenLower.has(lower)) {
      throw new Error(`Case-insensitive path collision on '${relPath}'`);
    }
    seenLower.add(lower);
    if (file.bytes.byteLength > P45_SKILL_LIMITS.maxSingleSkillFileBytes) {
      throw new Error(`Skill file '${relPath}' exceeds size limit`);
    }
    const role = classifySkillFileRole(relPath);
    const inert = role === "script" || isExecutableLikeFile(relPath, file.bytes);
    manifest.push({
      relPath,
      role,
      sha256: sha256Hex(file.bytes),
      bytes: file.bytes.byteLength,
      inert,
    });
  }

  manifest.sort((a, b) => (a.relPath < b.relPath ? -1 : a.relPath > b.relPath ? 1 : 0));
  return {
    manifest,
    treeSha256: computeSkillTreeSha256(manifest),
  };
}
