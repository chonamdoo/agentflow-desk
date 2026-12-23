import { z } from "zod";

/** Core cancellation lifecycle stage inferred strictly from `af-board/1` state. */
export const AfCancellationStage = z.enum([
  "not_accepted",
  "accepted_not_promoted",
  "promoted_cleaning",
  "cleanup_done",
  "cancelled_before_start",
  "unknown",
]);
export type AfCancellationStage = z.infer<typeof AfCancellationStage>;

/** Classification distinguishing Core non-reflection, Desk UI lag, normal display, and missing clues. */
export const AfDiagnosisVerdict = z.enum([
  "core_not_reflected",
  "desk_display_delayed",
  "normal_display",
  "insufficient_evidence",
]);
export type AfDiagnosisVerdict = z.infer<typeof AfDiagnosisVerdict>;

/** Confirmed Desk-only local defect draft queued prior to Core shared intake integration. */
export const AfDiagnosticDraft = z.object({
  schema: z.literal("afdesk-defect-draft/1"),
  id: z.string().min(1),
  fingerprint: z.string().min(1),
  target: z.literal("desk"),
  reasonCode: z.string().min(1),
  projectId: z.string().min(1),
  runId: z.string().nullable(),
  requestId: z.string().nullable(),
  origin: z.string().nullable(),
  coreStage: AfCancellationStage,
  coreCardState: z.string().nullable(),
  uiCardState: z.string().nullable(),
  verdict: AfDiagnosisVerdict,
  uiDeadlineMs: z.number().nonnegative(),
  elapsedSinceBoardMs: z.number().nonnegative(),
  count: z.number().int().positive(),
});
export type AfDiagnosticDraft = z.infer<typeof AfDiagnosticDraft>;

/** Static validation finding emitted by `af` when rejecting a custom v2 YAML composition. */
export const AfCompositionFinding = z.object({
  code: z.string().min(1),
  path: z.string().optional(),
  message: z.string().min(1),
  cycle: z.array(z.string()).optional(),
  related: z.array(z.string()).optional(),
});
export type AfCompositionFinding = z.infer<typeof AfCompositionFinding>;

/** Structured pre-genesis start refusal codes surfaced by `af start` (`CONTRACTS.md` §3.4, §11, §25.4). */
export const AfStartRefusalCode = z.enum([
  "composition_invalid",
  "kit_too_old",
  "kit_upgrade_blocked",
]);
export type AfStartRefusalCode = z.infer<typeof AfStartRefusalCode>;

/** Structured refusal metadata passed through from `af start` without failing sessions (`CONTRACTS.md` §7.2). */
export const AfStartRefusalDiagnostic = z.discriminatedUnion("code", [
  z.object({
    code: z.literal("composition_invalid"),
    exitCode: z.literal(2),
    message: z.string().min(1),
    errors: z.array(AfCompositionFinding).optional(),
  }),
  z.object({
    code: z.literal("kit_too_old"),
    exitCode: z.literal(78),
    message: z.string().min(1),
  }),
  z.object({
    code: z.literal("kit_upgrade_blocked"),
    exitCode: z.literal(78),
    message: z.string().min(1),
  }),
]);
export type AfStartRefusalDiagnostic = z.infer<typeof AfStartRefusalDiagnostic>;

const AF_COMPOSITION_ID_RE = /^[a-z0-9][a-z0-9-]{0,63}(?:@[1-9][0-9]*)?$/;
const AF_COMPOSITION_YAML_EXT_RE = /\.(?:yaml|yml)$/;

function isSafeAfCompositionPath(value: string): boolean {
  if (value.startsWith("/") || value.startsWith("~")) return false;
  if (value.includes("\\") || /^[A-Za-z]:/.test(value)) return false;
  if (!AF_COMPOSITION_YAML_EXT_RE.test(value)) return false;
  const normalized = value.replace(/^(?:\.\/)+/, "");
  if (normalized.length === 0 || normalized.startsWith("-") || normalized.startsWith("/")) {
    return false;
  }
  const segments = normalized.split("/");
  return segments.every((seg) => seg.length > 0 && seg !== "." && seg !== "..");
}

/** Validated `af start --composition` selector: lowercase graph ID (`[@<version>]`) or safe repo-relative YAML path. */
export const AfCompositionSelector = z
  .string()
  .refine(
    (v) =>
      v.length > 0 &&
      v.length <= 256 &&
      v === v.trim() &&
      !/[\0\p{Cc}]/u.test(v) &&
      !v.startsWith("-") &&
      (AF_COMPOSITION_ID_RE.test(v) || isSafeAfCompositionPath(v)),
    "Invalid composition identifier or relative YAML path",
  );

/** Classified `af start` deterministic refusal paired with its HTTP status (`CONTRACTS.md` §7.2). */
export interface AfStartRefusalMatch {
  readonly status: 409 | 422;
  readonly diagnostic: AfStartRefusalDiagnostic;
}

const COMPOSITION_INVALID_MESSAGE =
  "Fix the custom v2 YAML composition validation errors and retry `af start`.";
const KIT_TOO_OLD_MESSAGE = "Run `af install` for this repository after unfinished runs settle.";
const KIT_UPGRADE_BLOCKED_MESSAGE =
  "Finish or abort unfinished runs in this repository, then run `af project add` or `af install`.";

function parseJsonRecord(text: string): Record<string, unknown> | null {
  const trimmed = text.trim();
  if (!trimmed.startsWith("{")) return null;
  try {
    const parsed: unknown = JSON.parse(trimmed);
    return parsed && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

function extractAfLineCode(text: string): string | null {
  const match = /(?:^|\n)\s*af:\s*([a-z0-9_]+)\s*:/i.exec(text);
  return match?.[1]?.toLowerCase() ?? null;
}

function extractJsonRefusalCode(text: string): string | null {
  const parsed = parseJsonRecord(text);
  if (!parsed) return null;
  if (typeof parsed.code === "string") return parsed.code.toLowerCase();
  if (typeof parsed.error === "string") return parsed.error.toLowerCase();
  if (typeof parsed.refused === "string") return parsed.refused.toLowerCase();
  const kit = parsed.kit as { action?: unknown } | undefined;
  if (kit?.action === "blocked") return "kit_upgrade_blocked";
  return null;
}

function parseCompositionFindings(raw: unknown): AfCompositionFinding[] | undefined {
  if (!Array.isArray(raw)) return undefined;
  const parsed = z.array(AfCompositionFinding).safeParse(raw);
  return parsed.success ? parsed.data : undefined;
}

/** Classifies `af start` Step-0 refusals (`composition_invalid`, `kit_too_old`, `kit_upgrade_blocked`) without failing sessions. */
export function classifyAfStartRefusal(result: {
  code: number;
  stdout: string;
  stderr: string;
}): AfStartRefusalMatch | null {
  const explicitCode =
    extractAfLineCode(result.stderr) ??
    extractJsonRefusalCode(result.stdout) ??
    extractJsonRefusalCode(result.stderr) ??
    extractAfLineCode(result.stdout);

  if (result.code === 2) {
    if (explicitCode !== "composition_invalid") return null;
    const stdoutJson = parseJsonRecord(result.stdout);
    const errors = parseCompositionFindings(stdoutJson?.errors);
    return {
      status: 422,
      diagnostic: {
        code: "composition_invalid",
        exitCode: 2,
        message: COMPOSITION_INVALID_MESSAGE,
        ...(errors !== undefined ? { errors } : {}),
      },
    };
  }
  if (result.code === 78) {
    const combined = `${result.stderr}\n${result.stdout}`;
    if (explicitCode === "kit_too_old") {
      return {
        status: 409,
        diagnostic: {
          code: "kit_too_old",
          exitCode: 78,
          message: KIT_TOO_OLD_MESSAGE,
        },
      };
    }
    if (explicitCode === "kit_upgrade_blocked") {
      return {
        status: 409,
        diagnostic: {
          code: "kit_upgrade_blocked",
          exitCode: 78,
          message: KIT_UPGRADE_BLOCKED_MESSAGE,
        },
      };
    }
    if (combined.includes("kit_upgrade_blocked")) {
      return {
        status: 409,
        diagnostic: {
          code: "kit_upgrade_blocked",
          exitCode: 78,
          message: KIT_UPGRADE_BLOCKED_MESSAGE,
        },
      };
    }
    if (combined.includes("kit_too_old")) {
      return {
        status: 409,
        diagnostic: {
          code: "kit_too_old",
          exitCode: 78,
          message: KIT_TOO_OLD_MESSAGE,
        },
      };
    }
  }
  return null;
}
