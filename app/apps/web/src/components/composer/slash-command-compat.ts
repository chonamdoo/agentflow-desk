import type { SlashCommand, SnapshotProviderDescriptor } from "@codeden/contracts";
import { normalizeAccountFailoverProvider } from "@/lib/api/provider-accounts-api";

export const RESERVED_SLASH_COMMANDS = [
  "compact",
  "restore",
  "btw",
  "side",
  "side-chat",
  "skill",
  "dry-run",
] as const;

const HOST_HANDLED_SLASH_COMMANDS: ReadonlySet<string> = new Set(["compact", "btw", "side"]);

const MAX_SKILL_SLUG_LENGTH = 64;
const MAX_SLASH_COMMAND_NAME_LENGTH = 128;
export const COMPACT_FOCUS_MAX_BYTES = 512;

const SKILL_SLUG_RE = /^[A-Za-z0-9_-]+$/;
const COMPACT_SLASH_RE = /^\/compact(?:\s+([\s\S]*))?$/i;
const utf8Encoder = new TextEncoder();

export function isReservedSlashCommand(name: string): boolean {
  const head = name.split(":", 1)[0] ?? name;
  const lower = head.toLowerCase();
  return RESERVED_SLASH_COMMANDS.some((reserved) => reserved === lower);
}

export function isSafeSkillSlug(name: string): boolean {
  return name.length > 0 && name.length <= MAX_SKILL_SLUG_LENGTH && SKILL_SLUG_RE.test(name);
}

export function isSafeSlashCommandName(name: string): boolean {
  if (
    name.length === 0 ||
    name.length > MAX_SLASH_COMMAND_NAME_LENGTH ||
    isReservedSlashCommand(name)
  ) {
    return false;
  }
  return name.split(":").every(isSafeSkillSlug);
}

export function isValidSlashCommandEntryShape(entry: Pick<SlashCommand, "name" | "kind">): boolean {
  const name = entry.name;
  if (name.length === 0 || name.length > MAX_SLASH_COMMAND_NAME_LENGTH) {
    return false;
  }
  if (entry.kind === "skill") {
    const slug = name.toLowerCase().startsWith("skill:") ? name.slice("skill:".length) : name;
    return isSafeSkillSlug(slug);
  }
  return HOST_HANDLED_SLASH_COMMANDS.has(name) || isSafeSlashCommandName(name);
}

export function normalizeSlashCommandProvider(
  raw: string | null | undefined,
  descriptors: readonly Pick<SnapshotProviderDescriptor, "id" | "aliases">[] = [],
): string | null {
  const trimmed = raw?.trim() ?? "";
  if (!trimmed) return null;
  const lower = trimmed.toLowerCase();
  for (const descriptor of descriptors) {
    const canonical = descriptor.id.trim();
    if (!canonical) continue;
    if (canonical.toLowerCase() === lower) {
      return canonical;
    }
    if (descriptor.aliases?.some((alias) => alias.trim().toLowerCase() === lower)) {
      return canonical;
    }
  }
  const fallback = normalizeAccountFailoverProvider(trimmed);
  return fallback || null;
}

export function parseCompactSlashDraft(text: string): { focus: string } | null {
  const trimmedStart = text.trimStart();
  const match = COMPACT_SLASH_RE.exec(trimmedStart);
  if (!match) return null;
  return { focus: (match[1] ?? "").trim() };
}

export function measureCompactFocusBytes(focus: string): number {
  return utf8Encoder.encode(focus).byteLength;
}
