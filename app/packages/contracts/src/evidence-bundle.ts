import { z } from "zod";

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
const ISO_UTC_RE = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,6}))?Z$/;
const WINDOWS_DRIVE_RE = /^[A-Za-z]:/;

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

const FORBIDDEN_PATH_SEGMENTS = new Set([".agent-flow", ".git"]);

function hasControlOrBidiChar(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (
      code <= 0x1f ||
      (code >= 0x7f && code <= 0x9f) ||
      (code >= 0x202a && code <= 0x202e) ||
      (code >= 0x2066 && code <= 0x2069)
    ) {
      return true;
    }
  }
  return false;
}

function isValidIsoUtcTimestamp(value: string): boolean {
  const match = ISO_UTC_RE.exec(value);
  if (!match) return false;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const hour = Number(match[4]);
  const minute = Number(match[5]);
  const second = Number(match[6]);
  if (month < 1 || month > 12 || day < 1 || day > 31 || hour > 23 || minute > 59 || second > 59) {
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
  if (raw.includes("\\") || raw.startsWith("/") || raw.endsWith("/")) return false;
  if (WINDOWS_DRIVE_RE.test(raw)) return false;
  const segments = raw.split("/");
  for (const segment of segments) {
    if (!segment || segment === "." || segment === "..") return false;
    if (FORBIDDEN_PATH_SEGMENTS.has(segment.toLowerCase())) return false;
  }
  return true;
}

function pathMatchesMimeExtension(relativePath: string, mimeType: EvidenceMimeType): boolean {
  const lower = relativePath.toLowerCase();
  const allowed = ALLOWED_EXTENSIONS_BY_MIME[mimeType];
  return allowed.some((ext) => lower.endsWith(ext));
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
    if (!pathMatchesMimeExtension(item.relativePath, item.mimeType)) {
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

function canonicalizeValue(value: unknown): string {
  if (value === null) return "null";
  if (typeof value === "boolean" || typeof value === "string") return JSON.stringify(value);
  if (typeof value === "number") {
    if (!Number.isFinite(value)) throw new Error("Non-finite number in canonical evidence bundle");
    return JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    return `[${value.map((entry) => canonicalizeValue(entry)).join(",")}]`;
  }
  if (typeof value === "object") {
    const rec = value as Record<string, unknown>;
    const keys = Object.keys(rec)
      .filter((key) => rec[key] !== undefined)
      .sort(compareCodeUnits);
    return `{${keys.map((key) => `${JSON.stringify(key)}:${canonicalizeValue(rec[key])}`).join(",")}}`;
  }
  throw new Error(`Unsupported value type in canonical evidence bundle: ${typeof value}`);
}

const SHA256_K = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

function rotr(value: number, shift: number): number {
  return (value >>> shift) | (value << (32 - shift));
}

function sha256HexUtf8(input: string): string {
  const bytes = new TextEncoder().encode(input);
  const bitLen = bytes.length * 8;
  const paddedLen = Math.ceil((bytes.length + 9) / 64) * 64;
  const padded = new Uint8Array(paddedLen);
  padded.set(bytes);
  padded[bytes.length] = 0x80;
  const view = new DataView(padded.buffer);
  view.setUint32(paddedLen - 8, Math.floor(bitLen / 0x100000000), false);
  view.setUint32(paddedLen - 4, bitLen >>> 0, false);

  let h0 = 0x6a09e667;
  let h1 = 0xbb67ae85;
  let h2 = 0x3c6ef372;
  let h3 = 0xa54ff53a;
  let h4 = 0x510e527f;
  let h5 = 0x9b05688c;
  let h6 = 0x1f83d9ab;
  let h7 = 0x5be0cd19;
  const w = new Uint32Array(64);

  for (let offset = 0; offset < paddedLen; offset += 64) {
    for (let i = 0; i < 16; i += 1) {
      w[i] = view.getUint32(offset + i * 4, false);
    }
    for (let i = 16; i < 64; i += 1) {
      const s0 = rotr(w[i - 15] ?? 0, 7) ^ rotr(w[i - 15] ?? 0, 18) ^ ((w[i - 15] ?? 0) >>> 3);
      const s1 = rotr(w[i - 2] ?? 0, 17) ^ rotr(w[i - 2] ?? 0, 19) ^ ((w[i - 2] ?? 0) >>> 10);
      w[i] = ((w[i - 16] ?? 0) + s0 + (w[i - 7] ?? 0) + s1) >>> 0;
    }
    let a = h0;
    let b = h1;
    let c = h2;
    let d = h3;
    let e = h4;
    let f = h5;
    let g = h6;
    let h = h7;
    for (let i = 0; i < 64; i += 1) {
      const s1 = rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25);
      const ch = (e & f) ^ (~e & g);
      const temp1 = (h + s1 + ch + (SHA256_K[i] ?? 0) + (w[i] ?? 0)) >>> 0;
      const s0 = rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22);
      const maj = (a & b) ^ (a & c) ^ (b & c);
      const temp2 = (s0 + maj) >>> 0;
      h = g;
      g = f;
      f = e;
      e = (d + temp1) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (temp1 + temp2) >>> 0;
    }
    h0 = (h0 + a) >>> 0;
    h1 = (h1 + b) >>> 0;
    h2 = (h2 + c) >>> 0;
    h3 = (h3 + d) >>> 0;
    h4 = (h4 + e) >>> 0;
    h5 = (h5 + f) >>> 0;
    h6 = (h6 + g) >>> 0;
    h7 = (h7 + h) >>> 0;
  }

  return [h0, h1, h2, h3, h4, h5, h6, h7]
    .map((word) => word.toString(16).padStart(8, "0"))
    .join("");
}

export function canonicalizeEvidenceBundle(input: EvidenceBundle): EvidenceBundle {
  const parsed = EvidenceBundle.parse(input);
  const items = [...parsed.items].sort(
    (a, b) =>
      compareCodeUnits(a.source, b.source) ||
      compareCodeUnits(a.relativePath, b.relativePath) ||
      compareCodeUnits(a.id, b.id),
  );
  const labels = parsed.labels ? [...parsed.labels].sort(compareCodeUnits) : undefined;
  return {
    ...parsed,
    ...(labels !== undefined ? { labels } : {}),
    items,
  };
}

export function serializeCanonicalEvidenceBundle(input: EvidenceBundle): string {
  const canonical = canonicalizeEvidenceBundle(input);
  return canonicalizeValue(canonical);
}

export function fingerprintEvidenceBundle(input: EvidenceBundle): string {
  return sha256HexUtf8(serializeCanonicalEvidenceBundle(input));
}

export interface EvidenceCompletionEvaluation {
  readonly complete: boolean;
  readonly authority: "run.done";
  readonly evidencePresent: boolean;
  readonly reason: "run_done_recorded" | "missing_run_done_evidence_is_advisory_only";
}

export function evaluateCompletionWithEvidence(params: {
  readonly bundle: EvidenceBundle;
  readonly ledgerEvents: readonly { readonly kind: string }[];
}): EvidenceCompletionEvaluation {
  const parsed = EvidenceBundle.parse(params.bundle);
  let sawRunDone = false;
  let terminalAfterRunDone = false;
  for (const evt of params.ledgerEvents) {
    if (sawRunDone) {
      terminalAfterRunDone = true;
      break;
    }
    if (evt.kind === "run.done") {
      sawRunDone = true;
    }
  }
  const complete = sawRunDone && !terminalAfterRunDone;
  return {
    complete,
    authority: parsed.completionAuthority,
    evidencePresent: parsed.items.length > 0,
    reason: complete ? "run_done_recorded" : "missing_run_done_evidence_is_advisory_only",
  };
}
