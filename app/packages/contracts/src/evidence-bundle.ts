import { z } from "zod";
import { sha256HexUtf8 } from "./evidence-sha256";

export const EVIDENCE_BUNDLE_SCHEMA_VERSION = "evidence-bundle/1" as const;

export const ALLOWED_EVIDENCE_MIME_TYPES = [
  "image/png",
  "image/jpeg",
  "image/webp",
  "video/mp4",
  "video/webm",
  "text/plain",
  "application/json",
] as const;

export const EvidenceMimeType = z.enum(ALLOWED_EVIDENCE_MIME_TYPES);
export type EvidenceMimeType = z.infer<typeof EvidenceMimeType>;

export const EvidenceSourceKind = z.enum([
  "af_verify_gate",
  "playwright_web",
  "mobile_mcp_maestro",
  "tmux_cli_e2e",
  "studio_contact_sheet",
]);
export type EvidenceSourceKind = z.infer<typeof EvidenceSourceKind>;

export const EvidenceArtifactKind = z.enum([
  "gate_log",
  "web_video",
  "web_trace",
  "mobile_screenshot",
  "mobile_recording",
  "cli_transcript",
  "contact_sheet_frame",
  "structured_report",
]);
export type EvidenceArtifactKind = z.infer<typeof EvidenceArtifactKind>;

export const MAX_EVIDENCE_ITEMS = 64;
export const MAX_EVIDENCE_BYTES_PER_ITEM = 250 * 1024 * 1024;
export const MAX_EVIDENCE_TOTAL_BYTES = 1024 * 1024 * 1024;
export const MAX_EVIDENCE_LABELS = 16;

const SAFE_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/;
const SAFE_LABEL_RE = /^[a-z0-9][a-z0-9._:-]{0,47}$/;
const SHA256_HEX_RE = /^[0-9a-f]{64}$/;
const ISO_UTC_RE = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,3}))?Z$/;
const WINDOWS_RESERVED_RE = /^(?:con|prn|aux|nul|(?:com|lpt)[1-9\u00b9\u00b2\u00b3])$/i;
const NTFS_SHORT_NAME_RE = /~\d+$/;
const FORBIDDEN_PATH_SEGMENTS = new Set([".agent-flow", ".git"]);

const ALLOWED_EXTENSIONS_BY_MIME: Readonly<Record<EvidenceMimeType, readonly string[]>> = {
  "image/png": [".png"],
  "image/jpeg": [".jpg", ".jpeg"],
  "image/webp": [".webp"],
  "video/mp4": [".mp4"],
  "video/webm": [".webm"],
  "text/plain": [".txt", ".log"],
  "application/json": [".json"],
};

const ALLOWED_KINDS_BY_SOURCE: Readonly<
  Record<EvidenceSourceKind, ReadonlySet<EvidenceArtifactKind>>
> = {
  af_verify_gate: new Set(["gate_log", "structured_report"]),
  playwright_web: new Set(["web_video", "web_trace", "structured_report"]),
  mobile_mcp_maestro: new Set(["mobile_screenshot", "mobile_recording", "structured_report"]),
  tmux_cli_e2e: new Set(["cli_transcript", "structured_report"]),
  studio_contact_sheet: new Set(["contact_sheet_frame", "structured_report"]),
};

const ALLOWED_MIMES_BY_KIND: Readonly<Record<EvidenceArtifactKind, ReadonlySet<EvidenceMimeType>>> =
  {
    gate_log: new Set(["text/plain"]),
    web_video: new Set(["video/mp4", "video/webm"]),
    web_trace: new Set(["application/json"]),
    mobile_screenshot: new Set(["image/png", "image/jpeg", "image/webp"]),
    mobile_recording: new Set(["video/mp4", "video/webm"]),
    cli_transcript: new Set(["text/plain"]),
    contact_sheet_frame: new Set(["image/png", "image/jpeg", "image/webp"]),
    structured_report: new Set(["application/json"]),
  };

function hasControlOrBidiChar(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (
      code <= 0x1f ||
      (code >= 0x7f && code <= 0x9f) ||
      code === 0x061c ||
      (code >= 0x200b && code <= 0x200f) ||
      (code >= 0x2028 && code <= 0x202e) ||
      (code >= 0x2060 && code <= 0x206f) ||
      code === 0xfeff
    ) {
      return true;
    }
  }
  return false;
}

function isValidIsoUtcTimestamp(value: string): boolean {
  const match = ISO_UTC_RE.exec(value);
  if (!match) return false;
  const [year, month, day, hour, minute, second] = match.slice(1, 7).map(Number);
  if (
    year === undefined ||
    month === undefined ||
    day === undefined ||
    hour === undefined ||
    minute === undefined ||
    second === undefined ||
    month < 1 ||
    month > 12 ||
    day < 1 ||
    day > 31 ||
    hour > 23 ||
    minute > 59 ||
    second > 59
  ) {
    return false;
  }
  const date = new Date(Date.UTC(year, month - 1, day, hour, minute, second));
  return (
    date.getUTCFullYear() === year &&
    date.getUTCMonth() === month - 1 &&
    date.getUTCDate() === day &&
    date.getUTCHours() === hour &&
    date.getUTCMinutes() === minute &&
    date.getUTCSeconds() === second
  );
}

export function isSafeRelativeEvidencePath(raw: string): boolean {
  if (!raw || raw.length > 256 || raw !== raw.trim()) return false;
  if (hasControlOrBidiChar(raw)) return false;
  if (raw.includes("\\") || raw.includes(":") || raw.startsWith("/") || raw.endsWith("/")) {
    return false;
  }
  for (const segment of raw.split("/")) {
    if (!segment || segment === "." || segment === "..") return false;
    if (segment !== segment.trim() || segment.endsWith(".")) return false;
    if (FORBIDDEN_PATH_SEGMENTS.has(segment.toLowerCase())) return false;
    const stem = (segment.split(".")[0] ?? "").trim();
    if (WINDOWS_RESERVED_RE.test(stem) || NTFS_SHORT_NAME_RE.test(stem)) return false;
  }
  return true;
}

function safeTextField(maxLength: number) {
  return z
    .string()
    .min(1)
    .max(maxLength)
    .refine((value) => value === value.trim() && !hasControlOrBidiChar(value), {
      message: "Must be trimmed text without control or bidirectional override characters",
    });
}

const IsoUtcTimestamp = z.string().refine(isValidIsoUtcTimestamp, {
  message: "Must be a valid ISO-8601 UTC timestamp ending in Z",
});

export const EvidenceItemMetadata = z
  .object({
    gateName: safeTextField(128).optional(),
    gateStatus: z.enum(["passed", "failed", "error", "unavailable"]).optional(),
    viewport: z
      .string()
      .regex(/^\d{2,5}x\d{2,5}$/)
      .optional(),
    device: safeTextField(96).optional(),
    timestampMs: z.number().int().nonnegative().max(Number.MAX_SAFE_INTEGER).optional(),
    frameIndex: z.number().int().nonnegative().max(1_000_000).optional(),
    exitCode: z.number().int().min(-255).max(255).optional(),
    durationMs: z.number().int().nonnegative().max(Number.MAX_SAFE_INTEGER).optional(),
  })
  .strict();
export type EvidenceItemMetadata = z.infer<typeof EvidenceItemMetadata>;

export const EvidenceItem = z
  .object({
    id: z.string().regex(SAFE_ID_RE),
    source: EvidenceSourceKind,
    kind: EvidenceArtifactKind,
    relativePath: z.string().refine(isSafeRelativeEvidencePath, {
      message: "Invalid or unsafe relative evidence path",
    }),
    mimeType: EvidenceMimeType,
    sha256: z.string().regex(SHA256_HEX_RE, "Expected 64-character lowercase SHA-256 hex digest"),
    sizeBytes: z.number().int().nonnegative().max(MAX_EVIDENCE_BYTES_PER_ITEM),
    capturedAt: IsoUtcTimestamp,
    caption: safeTextField(280).optional(),
    metadata: EvidenceItemMetadata.optional(),
  })
  .strict()
  .superRefine((item, ctx) => {
    const lowerPath = item.relativePath.toLowerCase();
    if (!ALLOWED_EXTENSIONS_BY_MIME[item.mimeType].some((ext) => lowerPath.endsWith(ext))) {
      ctx.addIssue({
        code: "custom",
        path: ["relativePath"],
        message: `File extension does not match allowed MIME type ${item.mimeType}`,
      });
    }
    if (!ALLOWED_KINDS_BY_SOURCE[item.source].has(item.kind)) {
      ctx.addIssue({
        code: "custom",
        path: ["kind"],
        message: `Artifact kind ${item.kind} is not valid for source ${item.source}`,
      });
    }
    if (!ALLOWED_MIMES_BY_KIND[item.kind].has(item.mimeType)) {
      ctx.addIssue({
        code: "custom",
        path: ["mimeType"],
        message: `MIME type ${item.mimeType} is not valid for artifact kind ${item.kind}`,
      });
    }
  });
export type EvidenceItem = z.infer<typeof EvidenceItem>;

export const EvidenceBundle = z
  .object({
    schemaVersion: z.literal(EVIDENCE_BUNDLE_SCHEMA_VERSION),
    bundleId: z.string().regex(SAFE_ID_RE),
    runId: z.string().regex(SAFE_ID_RE).optional(),
    studioId: z.string().regex(SAFE_ID_RE).optional(),
    createdAt: IsoUtcTimestamp,
    completionAuthority: z.literal("run.done"),
    grantsCompletion: z.literal(false),
    labels: z.array(z.string().regex(SAFE_LABEL_RE)).max(MAX_EVIDENCE_LABELS).optional(),
    items: z.array(EvidenceItem).min(1).max(MAX_EVIDENCE_ITEMS),
  })
  .strict()
  .superRefine((bundle, ctx) => {
    if (!bundle.runId && !bundle.studioId) {
      ctx.addIssue({
        code: "custom",
        path: ["runId"],
        message: "EvidenceBundle requires at least one of runId or studioId",
      });
    }
    if (bundle.labels) {
      const seenLabels = new Set<string>();
      for (let i = 0; i < bundle.labels.length; i += 1) {
        const label = bundle.labels[i];
        if (!label) continue;
        if (seenLabels.has(label)) {
          ctx.addIssue({
            code: "custom",
            path: ["labels", i],
            message: `Duplicate label: ${label}`,
          });
        }
        seenLabels.add(label);
      }
    }
    const seenIds = new Set<string>();
    const seenPaths = new Set<string>();
    let totalBytes = 0;
    for (let i = 0; i < bundle.items.length; i += 1) {
      const item = bundle.items[i];
      if (!item) continue;
      if (seenIds.has(item.id)) {
        ctx.addIssue({
          code: "custom",
          path: ["items", i, "id"],
          message: `Duplicate evidence item id: ${item.id}`,
        });
      }
      seenIds.add(item.id);
      const pathKey = item.relativePath.toLowerCase();
      if (seenPaths.has(pathKey)) {
        ctx.addIssue({
          code: "custom",
          path: ["items", i, "relativePath"],
          message: `Duplicate evidence relativePath: ${item.relativePath}`,
        });
      }
      seenPaths.add(pathKey);
      totalBytes += item.sizeBytes;
    }
    if (totalBytes > MAX_EVIDENCE_TOTAL_BYTES) {
      ctx.addIssue({
        code: "custom",
        path: ["items"],
        message: `Total evidence bundle size (${totalBytes}) exceeds ${MAX_EVIDENCE_TOTAL_BYTES} bytes`,
      });
    }
  });
export type EvidenceBundle = z.infer<typeof EvidenceBundle>;

function compareCodeUnits(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

function canonicalizeTimestamp(isoUtc: string): string {
  return new Date(isoUtc).toISOString();
}

function canonicalizeValue(value: unknown): string {
  if (value === null) return "null";
  if (typeof value === "boolean" || typeof value === "string") return JSON.stringify(value);
  if (typeof value === "number") {
    if (!Number.isFinite(value)) throw new Error("Non-finite number in canonical evidence bundle");
    return JSON.stringify(value);
  }
  if (Array.isArray(value)) return `[${value.map((entry) => canonicalizeValue(entry)).join(",")}]`;
  if (typeof value === "object") {
    const rec = value as Record<string, unknown>;
    const keys = Object.keys(rec)
      .filter((key) => rec[key] !== undefined)
      .sort(compareCodeUnits);
    return `{${keys.map((key) => `${JSON.stringify(key)}:${canonicalizeValue(rec[key])}`).join(",")}}`;
  }
  throw new Error(`Unsupported value type in canonical evidence bundle: ${typeof value}`);
}

export function canonicalizeEvidenceBundle(input: EvidenceBundle): EvidenceBundle {
  const parsed = EvidenceBundle.parse(input);
  const items = parsed.items
    .map((item) => ({ ...item, capturedAt: canonicalizeTimestamp(item.capturedAt) }))
    .sort(
      (a, b) =>
        compareCodeUnits(a.source, b.source) ||
        compareCodeUnits(a.relativePath, b.relativePath) ||
        compareCodeUnits(a.id, b.id),
    );
  const labels = parsed.labels ? [...parsed.labels].sort(compareCodeUnits) : undefined;
  return {
    ...parsed,
    createdAt: canonicalizeTimestamp(parsed.createdAt),
    ...(labels !== undefined ? { labels } : {}),
    items,
  };
}

export function serializeCanonicalEvidenceBundle(input: EvidenceBundle): string {
  return canonicalizeValue(canonicalizeEvidenceBundle(input));
}

export function fingerprintEvidenceBundle(input: EvidenceBundle): string {
  return sha256HexUtf8(serializeCanonicalEvidenceBundle(input));
}

export interface EvidenceCompletionTruthCheck {
  readonly afRunDone: boolean;
  readonly authority: "run.done";
  readonly evidenceGrantsCompletion: false;
  readonly evidenceValid: boolean;
  readonly effectiveComplete: boolean;
}

export function assertEvidenceNeverGrantsCompletion(params: {
  readonly afRunDone: boolean;
  readonly bundle: unknown;
}): EvidenceCompletionTruthCheck {
  const parsed = EvidenceBundle.safeParse(params.bundle);
  return {
    afRunDone: params.afRunDone,
    authority: "run.done",
    evidenceGrantsCompletion: false,
    evidenceValid: parsed.success,
    effectiveComplete: params.afRunDone,
  };
}
