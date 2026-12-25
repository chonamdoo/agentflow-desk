import { randomUuid } from "@/lib/random-uuid";

export function generateSlugSalt(): string {
  return randomUuid().replace(/-/g, "").slice(0, 6);
}

export function toSlug(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 30);
}

export function resolveAutoSlug(displayName: string, slugSalt: string): string {
  const trimmed = displayName.trim();
  if (trimmed.length === 0) return "";
  const ascii = toSlug(trimmed);
  const strippedNonAscii = /[^\x20-\x7e]/.test(trimmed);
  if (strippedNonAscii || ascii.length < 2) {
    const prefix = ascii.length > 0 ? ascii.slice(0, 23).replace(/-+$/, "") : "bot";
    return `${prefix || "bot"}-${slugSalt}`;
  }
  return ascii;
}
