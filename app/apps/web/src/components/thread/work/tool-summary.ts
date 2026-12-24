import { plural } from "@/lib/format";

/** Longest summary a collapsed tool row shows; CSS truncates it further in narrow columns. */
export const SUMMARY_MAX = 80;
export const TOOL_ERROR_SUMMARY_MAX = 140;

/** Object fields that usually describe a result, in order of preference. */
const SUMMARY_KEYS = [
  "summary",
  "message",
  "title",
  "name",
  "error",
  "status",
  "result",
  "text",
  "description",
];

/** The unmistakable start of a JSON document (`{"`, `[{`, `["`), even when it is cut short. */
const JSON_START = /^[[{]\s*[[{"]/;

const HIDDEN_OUTPUT = /^\[REDACTED sha256:[0-9a-fA-F]{12}\]$/;

/** Whether the text is one redaction marker and nothing else, as the server writes it. */
export function isHiddenMarker(text: string | undefined): boolean {
  return text !== undefined && HIDDEN_OUTPUT.test(text.trim());
}

/**
 * Whether the server hid everything a tool call has to show: its output, or, when it has no
 * output, its error message.
 */
export function hidesWholeOutput(output: string | undefined, error: string | undefined): boolean {
  return isHiddenMarker(output?.trim() || error);
}

/**
 * A short, readable one-line summary of a tool's text output for its collapsed row: a JSON
 * result gives its first descriptive field (or its item count), plain text its first non-empty
 * line. Capped at `max` characters. Undefined when there is nothing worth showing, such as
 * empty output or JSON without a descriptive field. The full output stays in the expanded
 * details.
 */
export function outputSummary(text: string | undefined, max = SUMMARY_MAX): string | undefined {
  const trimmed = text?.trim();
  if (!trimmed) return undefined;
  const summary = summarize(trimmed);
  return summary ? clip(summary, max) : undefined;
}

function summarize(text: string): string | undefined {
  if (text.startsWith("{") || text.startsWith("[")) {
    try {
      return describeValue(JSON.parse(text), 0);
    } catch {
      // Cut-off JSON is never a readable summary; text like `[INFO] ready` falls through.
      if (JSON_START.test(text)) return undefined;
    }
  }
  return firstLine(text);
}

function describeValue(value: unknown, depth: number): string | undefined {
  if (typeof value === "string") return firstLine(value);
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  if (Array.isArray(value)) return plural(value.length, "item");
  if (!value || typeof value !== "object") return undefined;
  const record = value as Record<string, unknown>;
  for (const key of SUMMARY_KEYS) {
    const field = record[key];
    if (typeof field === "string" && field.trim()) return firstLine(field);
  }
  // A single wrapping key, like `{"issue": {...}}`, describes what it wraps.
  const keys = Object.keys(record);
  if (keys.length === 1 && keys[0] !== undefined && depth < 2) {
    return describeValue(record[keys[0]], depth + 1);
  }
  return undefined;
}

/** First non-empty line with runs of whitespace collapsed. */
function firstLine(text: string): string | undefined {
  const line = text
    .split("\n")
    .map((l) => l.trim())
    .find(Boolean);
  return line?.replace(/\s+/g, " ");
}

const ERROR_KEYS = [
  "error",
  "message",
  "detail",
  "reason",
  "stderr",
  "summary",
  "text",
  "description",
  "content",
];

const ERROR_LINE_PATTERN =
  /^(?:error|fatal|panic|exception|fail(?:ed)?|traceback|caused by)(?:\[[^\]]+\])?\b[:\s-]|\b(?:error(?:\[[^\]]+\])?:|enoent|eacces|eperm|econnrefused|etimedout|command not found|permission denied|not found|timed out|unauthorized|forbidden|exit code \d+)/i;

function errorLine(text: string): string | undefined {
  const lines = text
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);
  if (lines.length === 0) return undefined;
  const preferred = lines.find((line) => ERROR_LINE_PATTERN.test(line)) ?? lines[0];
  return preferred?.replace(/\s+/g, " ");
}

function describeErrorValue(value: unknown, depth: number): string | undefined {
  if (typeof value === "string") return errorLine(value);
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  if (Array.isArray(value)) {
    if (depth >= 3) return undefined;
    for (const item of value) {
      const found = describeErrorValue(item, depth + 1);
      if (found) return found;
    }
    return undefined;
  }
  if (!value || typeof value !== "object") return undefined;
  const record = value as Record<string, unknown>;
  for (const key of ERROR_KEYS) {
    const field = record[key];
    if (field === undefined || field === null) continue;
    if (typeof field === "string" && field.trim()) return errorLine(field);
    if ((Array.isArray(field) || typeof field === "object") && depth < 2) {
      const nested = describeErrorValue(field, depth + 1);
      if (nested) return nested;
    }
  }
  const keys = Object.keys(record);
  if (keys.length === 1 && keys[0] !== undefined && depth < 2) {
    return describeErrorValue(record[keys[0]], depth + 1);
  }
  return undefined;
}

export function errorSummaryFromOutput(
  text: string | undefined,
  max = TOOL_ERROR_SUMMARY_MAX,
): string | undefined {
  const trimmed = text?.trim();
  if (!trimmed) return undefined;
  let summary: string | undefined;
  if (trimmed.startsWith("{") || trimmed.startsWith("[")) {
    try {
      summary = describeErrorValue(JSON.parse(trimmed), 0);
    } catch {
      if (!JSON_START.test(trimmed)) summary = errorLine(trimmed);
    }
  } else {
    summary = errorLine(trimmed);
  }
  return summary ? clip(summary, max) : undefined;
}

/** Cut to `max` characters (by code point), ending with an ellipsis when cut. */
export function clipText(text: string, max: number): string {
  return clip(text, max);
}

/** Cut to `max` characters (by code point), ending with an ellipsis when cut. */
function clip(text: string, max: number): string {
  const chars = Array.from(text);
  if (chars.length <= max) return text;
  return `${chars
    .slice(0, max - 1)
    .join("")
    .trimEnd()}…`;
}
