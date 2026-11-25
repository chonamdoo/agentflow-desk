import { redactSecrets } from "@codeden/contracts";

const FORBIDDEN_SENSITIVE_KEYS = new Set([
  "prompt",
  "reasoning",
  "thinking",
  "internalthoughts",
  "rawtranscript",
  "transcript",
  "messages",
  "toolargs",
  "tool_args",
  "tooloutput",
  "tool_output",
  "toolinfo",
  "tool_info",
  "log_uri",
  "loguri",
  "workspace_uris",
  "workspaceuris",
  "authtoken",
  "auth_token",
  "apikey",
  "api_key",
  "password",
  "secret",
  "cookie",
  "authorization",
]);

export function stripControlAndBidiChars(input: string): string {
  let out = "";
  for (let i = 0; i < input.length; i += 1) {
    const code = input.charCodeAt(i);
    if (
      code <= 0x1f ||
      (code >= 0x7f && code <= 0x9f) ||
      code === 0x061c ||
      (code >= 0x200b && code <= 0x200f) ||
      (code >= 0x2028 && code <= 0x202e) ||
      (code >= 0x2060 && code <= 0x206f) ||
      code === 0xfeff
    ) {
      continue;
    }
    out += input[i] ?? "";
  }
  return out;
}

export function sanitizeDisplayText(raw: string, maxLength: number, fallback: string): string {
  const redacted = redactSecrets(raw);
  const cleaned = stripControlAndBidiChars(redacted).replace(/\s+/g, " ").trim();
  if (cleaned.length === 0) return fallback;
  return cleaned.length > maxLength ? cleaned.slice(0, maxLength).trimEnd() : cleaned;
}

export function countSensitiveFields(value: unknown, depth = 0): number {
  if (depth > 8 || value === null || typeof value !== "object") return 0;
  if (Array.isArray(value)) {
    let total = 0;
    for (const item of value) {
      total += countSensitiveFields(item, depth + 1);
    }
    return total;
  }
  let count = 0;
  for (const [key, nested] of Object.entries(value as Record<string, unknown>)) {
    if (FORBIDDEN_SENSITIVE_KEYS.has(key.toLowerCase())) {
      count += 1;
      continue;
    }
    count += countSensitiveFields(nested, depth + 1);
  }
  return count;
}

export function buildShortIdTag(childId: string): string {
  const cleaned = stripControlAndBidiChars(childId).trim();
  if (cleaned.length <= 8) return cleaned || "unknown";
  return cleaned.slice(-8);
}

export function isIsoUtcTimestamp(value: string): boolean {
  return /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,3})?Z$/.test(value);
}

export function normalizeObservedAt(value: string | undefined, fallbackIso: string): string {
  if (typeof value === "string" && isIsoUtcTimestamp(value)) return value;
  return fallbackIso;
}
