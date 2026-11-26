import { createHash } from "node:crypto";
import { inflateRawSync, inflateSync } from "node:zlib";
import {
  type AfRunReceiptPayload,
  AfRunReceiptPayloadSchema,
  CompiledPageBundleSchema,
  computeAfRunCompositeSha256,
  P45_DELIVERABLE_TYPES,
  type P45DeliverableValidator,
} from "@codeden/contracts/bots";
import { z } from "zod";
import {
  composeDeliverableValidators,
  createP45ContentDeliverableValidators,
  IcsCalendarValidator,
} from "../content/artifact-export";
import { verifyCompiledPageBundle } from "../pages/sandboxed-page-compiler";

export const DELIVERABLE_TYPES = P45_DELIVERABLE_TYPES;

export type DeliverableType = (typeof DELIVERABLE_TYPES)[number];

export const DeliverableTypeSchema = z.enum(DELIVERABLE_TYPES);

export const RECEIPT_STATES = ["DRAFT", "VALIDATED", "INVALID", "SIGNED_OFF", "SEALED"] as const;

export type ReceiptState = (typeof RECEIPT_STATES)[number];

export const DESK_ONLY_DELIVERABLE_TYPES: ReadonlySet<DeliverableType> = new Set([
  "external_effect",
  "af_run",
]);

export const DEFAULT_SIGNOFF_REQUIRED: Readonly<Record<DeliverableType, boolean>> = Object.freeze({
  csv: false,
  pdf: false,
  media: true,
  image_set: true,
  email_draft: true,
  post_draft: true,
  research_report: false,
  ledger_entry: true,
  skill_patch: true,
  external_effect: false,
  af_run: false,
  bot_page: false,
  calendar_ics: false,
});

export interface ArtifactVaultBlob {
  readonly vaultRef: string;
  readonly bytes: Buffer;
  readonly sha256: string;
}

export interface ArtifactVaultHeaderInfo {
  readonly vaultRef: string;
  readonly sha256: string;
  readonly bytes: number;
  readonly headerBytes: Buffer;
}

export interface ArtifactVault {
  get(vaultRef: string): ArtifactVaultBlob | null;
  readHeaderBytes?(vaultRef: string): ArtifactVaultHeaderInfo | null;
}

export function resolveMediaVaultHeaderAndSha(
  vault: ArtifactVault,
  vaultRef: string,
): { readonly sha256: string; readonly headerBytes: Buffer } | null {
  if (typeof vault.readHeaderBytes === "function") {
    const header = vault.readHeaderBytes(vaultRef);
    return header ? { sha256: header.sha256, headerBytes: header.headerBytes } : null;
  }
  const blob = vault.get(vaultRef);
  return blob ? { sha256: blob.sha256, headerBytes: blob.bytes } : null;
}

export class MemoryArtifactVault implements ArtifactVault {
  private readonly blobs = new Map<string, Buffer>();

  put(vaultRef: string, content: Buffer | string): ArtifactVaultBlob {
    const cleanRef = vaultRef.trim();
    if (cleanRef.length === 0) {
      throw new Error("vaultRef must be non-empty");
    }
    const bytes = Buffer.isBuffer(content) ? Buffer.from(content) : Buffer.from(content, "utf8");
    const sha256 = sha256Hex(bytes);
    this.blobs.set(cleanRef, bytes);
    return { vaultRef: cleanRef, bytes: Buffer.from(bytes), sha256 };
  }

  get(vaultRef: string): ArtifactVaultBlob | null {
    const stored = this.blobs.get(vaultRef);
    if (!stored) return null;
    const copy = Buffer.from(stored);
    return { vaultRef, bytes: copy, sha256: sha256Hex(copy) };
  }

  overwriteForTest(vaultRef: string, content: Buffer | string): void {
    const bytes = Buffer.isBuffer(content) ? Buffer.from(content) : Buffer.from(content, "utf8");
    this.blobs.set(vaultRef, bytes);
  }
}

export interface ValidatorFinding {
  readonly code: string;
  readonly message: string;
  readonly path?: string;
}

export interface ValidatorResult {
  readonly validatorId: string;
  readonly version: string;
  readonly pass: boolean;
  readonly findings: readonly ValidatorFinding[];
  readonly metadata?: Readonly<Record<string, unknown>>;
}

export interface ValidatableArtifact {
  readonly type: DeliverableType;
  readonly artifactSha256: string;
  readonly vaultRef: string;
  readonly bytes: Buffer;
  readonly expectedStepId?: string | null;
  readonly vault?: ArtifactVault;
  readonly spec?: Readonly<Record<string, unknown>>;
}

export interface DeliverableValidator {
  readonly id: string;
  readonly version: string;
  readonly deliverableType: DeliverableType;
  validate(artifact: ValidatableArtifact): ValidatorResult;
}

export class ReceiptTamperError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ReceiptTamperError";
  }
}

export function sha256Hex(input: Buffer | string): string {
  return createHash("sha256").update(input).digest("hex");
}

export function computeSealedSha256(parts: {
  readonly artifactSha256: string;
  readonly validatorsSha256: string;
  readonly signoffApprovalId?: string | null;
  readonly externalEffectRef?: string | null;
}): string {
  const canonical = JSON.stringify([
    parts.artifactSha256,
    parts.validatorsSha256,
    parts.signoffApprovalId ?? "",
    parts.externalEffectRef ?? "",
  ]);
  return sha256Hex(canonical);
}

export { type AfRunReceiptPayload, AfRunReceiptPayloadSchema, computeAfRunCompositeSha256 };

const LEAK_PATTERNS: ReadonlyArray<{ readonly code: string; readonly re: RegExp }> = [
  {
    code: "leak_pem_private_key",
    re: /-----BEGIN [A-Z0-9 ]{0,40}PRIVATE KEY-----/i,
  },
  {
    code: "leak_github_token",
    re: /(?<![A-Za-z0-9_-])(?:gh[pousr]_[A-Za-z0-9]{16,}|github_pat_[A-Za-z0-9_]{20,})(?![A-Za-z0-9_-])/,
  },
  {
    code: "leak_provider_sk_token",
    re: /(?<![A-Za-z0-9_-])(?:(?:sk|rk)[-_](?:proj[-_]|ant[-_]|live[-_]|test[-_])?[A-Za-z0-9_-]{16,}|xai-[A-Za-z0-9_-]{16,}|glpat-[A-Za-z0-9_-]{16,}|npm_[A-Za-z0-9]{20,})(?![A-Za-z0-9_-])/,
  },
  {
    code: "leak_aws_key",
    re: /(?<![A-Za-z0-9_-])(?:AKIA|ASIA|AGPA|AIDA|AROA|AIPA|ANPA|ANVA)[0-9A-Z]{16}(?![A-Za-z0-9_-])/,
  },
  {
    code: "leak_slack_or_channel_token",
    re: /(?<![A-Za-z0-9_-])(?:xox[baprs]-[A-Za-z0-9-]{10,}|cdc_[A-Za-z0-9_-]{16,}|whsec_[A-Za-z0-9_-]{16,}|AIza[0-9A-Za-z_-]{35})(?![A-Za-z0-9_-])/,
  },
  {
    code: "leak_jwt",
    re: /(?<![A-Za-z0-9_-])eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}(?![A-Za-z0-9_-])/,
  },
  {
    code: "leak_auth_bearer",
    re: /\b(?:Bearer|Basic|Token)\s+[A-Za-z0-9._~+/=-]{8,}/i,
  },
  {
    code: "leak_url_credentials",
    re: /\b[a-z][a-z0-9+.-]{1,15}:\/\/[^/\s:@]{1,128}:[^/\s@]{1,}@/i,
  },
  {
    code: "leak_secret_assignment",
    re: /(?:["']?)(?<![A-Za-z0-9_-])[a-z0-9_-]{0,40}(?:api[_-]?key|secret[_-]?access[_-]?key|access[_-]?key|access[_-]?token|refresh[_-]?token|auth[_-]?token|client[_-]?secret|secret[_-]?key|private[_-]?key|password|passwd|pwd)(?:["']?)\s*[:=]\s*(?!\[REDACTED\])(?:"[^"\r\n]{4,}"|'[^'\r\n]{4,}'|[^\s"',;&}\])]{4,})/i,
  },
];

export function detectSecretLeaks(text: string): readonly ValidatorFinding[] {
  const findings: ValidatorFinding[] = [];
  for (const { code, re } of LEAK_PATTERNS) {
    if (re.test(text)) {
      findings.push({ code, message: `Potential secret detected by ${code}` });
    }
  }
  return findings;
}

const HEX_64_RE = /^[a-f0-9]{64}$/i;
const LOWER_HEX_64_RE = /^[a-f0-9]{64}$/;
const LOWER_HEX_40_RE = /^[a-f0-9]{40}$/;
const STRICT_NUMBER_RE = /^-?\d+(?:\.\d+)?$/;
const STRICT_INTEGER_RE = /^-?\d+$/;
const FORMULA_PREFIX_CHARS = new Set(["=", "+", "-", "@", "\t", "\r"]);
const MAX_PDF_INFLATE_BYTES = 2 * 1024 * 1024;
const MAX_PDF_TOTAL_INFLATE_BYTES = 4 * 1024 * 1024;

function parseRfc4180Csv(input: string): {
  readonly rows: readonly (readonly string[])[];
  readonly error?: string;
} {
  const rows: string[][] = [];
  let row: string[] = [];
  let field = "";
  let inQuotes = false;
  let fieldStarted = false;
  let i = 0;

  while (i < input.length) {
    const ch = input.charAt(i);
    if (inQuotes) {
      if (ch === '"') {
        if (i + 1 < input.length && input.charAt(i + 1) === '"') {
          field += '"';
          i += 2;
          continue;
        }
        inQuotes = false;
        i += 1;
        if (i < input.length) {
          const after = input.charAt(i);
          if (after !== "," && after !== "\r" && after !== "\n") {
            return { rows: [], error: `Unexpected character '${after}' after closing quote` };
          }
        }
        continue;
      }
      field += ch;
      i += 1;
      continue;
    }

    if (ch === '"') {
      if (fieldStarted) {
        return { rows: [], error: "Unexpected quote inside unquoted CSV field" };
      }
      inQuotes = true;
      fieldStarted = true;
      i += 1;
      continue;
    }
    if (ch === ",") {
      row.push(field);
      field = "";
      fieldStarted = false;
      i += 1;
      continue;
    }
    if (ch === "\r" || ch === "\n") {
      row.push(field);
      rows.push(row);
      row = [];
      field = "";
      fieldStarted = false;
      if (ch === "\r" && i + 1 < input.length && input.charAt(i + 1) === "\n") {
        i += 2;
      } else {
        i += 1;
      }
      continue;
    }
    field += ch;
    fieldStarted = true;
    i += 1;
  }

  if (inQuotes) {
    return { rows: [], error: "Unclosed quoted CSV field" };
  }
  if (fieldStarted || row.length > 0) {
    row.push(field);
    rows.push(row);
  }
  return { rows };
}

const CsvColumnSpecSchema = z
  .object({
    name: z.string().min(1),
    type: z.enum(["string", "number", "integer", "boolean"]).default("string"),
    required: z.boolean().default(false),
  })
  .strict();

const CsvSpecSchema = z
  .object({
    columns: z.array(CsvColumnSpecSchema).optional(),
    minRows: z.number().int().min(0).optional(),
    maxRows: z.number().int().min(0).optional(),
    reconciliation: z
      .object({
        billedColumn: z.string().min(1),
        adjustmentColumn: z.string().min(1),
        paidColumn: z.string().min(1),
        balanceColumn: z.string().min(1),
        tolerance: z.number().finite().min(0).default(0.005),
      })
      .strict()
      .optional(),
  })
  .strict();

const csvValidator: DeliverableValidator = {
  id: "validator.csv",
  version: "1.0.0",
  deliverableType: "csv",
  validate(artifact) {
    const findings: ValidatorFinding[] = [];
    const text = artifact.bytes.toString("utf8");
    const parsed = parseRfc4180Csv(text);
    if (parsed.error) {
      findings.push({ code: "csv_parse_error", message: parsed.error });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    if (parsed.rows.length === 0) {
      findings.push({ code: "csv_empty", message: "CSV contains no rows" });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }

    const header = parsed.rows[0] ?? [];
    const dataRows = parsed.rows.slice(1);
    const colCount = header.length;
    if (colCount === 0 || header.every((h) => h.trim().length === 0)) {
      findings.push({ code: "csv_missing_header", message: "CSV header row is empty" });
    }

    const spec = artifact.spec ? CsvSpecSchema.parse(artifact.spec) : {};
    if (spec.minRows !== undefined && dataRows.length < spec.minRows) {
      findings.push({
        code: "csv_min_rows",
        message: `Row count ${dataRows.length} is below minRows ${spec.minRows}`,
      });
    }
    if (spec.maxRows !== undefined && dataRows.length > spec.maxRows) {
      findings.push({
        code: "csv_max_rows",
        message: `Row count ${dataRows.length} exceeds maxRows ${spec.maxRows}`,
      });
    }

    const colTypes = new Map<number, "string" | "number" | "integer" | "boolean">();
    if (spec.columns) {
      for (const colSpec of spec.columns) {
        const idx = header.indexOf(colSpec.name);
        if (idx === -1) {
          findings.push({
            code: "csv_missing_column",
            message: `Required schema column '${colSpec.name}' missing`,
          });
        } else {
          colTypes.set(idx, colSpec.type);
        }
      }
    }

    for (let hIdx = 0; hIdx < header.length; hIdx += 1) {
      const hVal = header[hIdx] ?? "";
      const hTrimmed = hVal.trim();
      if (
        FORMULA_PREFIX_CHARS.has(hVal.charAt(0)) ||
        FORMULA_PREFIX_CHARS.has(hTrimmed.charAt(0))
      ) {
        findings.push({
          code: "csv_formula_injection",
          message: `Header cell at col ${hIdx} begins with forbidden formula prefix`,
          path: `header[${hIdx}]`,
        });
      }
    }

    for (let rIdx = 0; rIdx < dataRows.length; rIdx += 1) {
      const row = dataRows[rIdx] ?? [];
      if (row.length !== colCount) {
        findings.push({
          code: "csv_column_count_mismatch",
          message: `Row ${rIdx + 1} has ${row.length} columns, expected ${colCount}`,
          path: `row[${rIdx + 1}]`,
        });
        continue;
      }
      for (let cIdx = 0; cIdx < row.length; cIdx += 1) {
        const rawCell = row[cIdx] ?? "";
        const trimmed = rawCell.trim();
        const colType = colTypes.get(cIdx) ?? "string";
        const firstRaw = rawCell.charAt(0);
        const firstTrimmed = trimmed.charAt(0);
        const isAllowedNegativeNumber =
          (colType === "number" || colType === "integer") &&
          firstRaw === "-" &&
          STRICT_NUMBER_RE.test(trimmed);

        if (
          !isAllowedNegativeNumber &&
          (FORMULA_PREFIX_CHARS.has(firstRaw) || FORMULA_PREFIX_CHARS.has(firstTrimmed))
        ) {
          findings.push({
            code: "csv_formula_injection",
            message: `Formula injection prefix detected at row ${rIdx + 1} col ${cIdx}`,
            path: `row[${rIdx + 1}][${cIdx}]`,
          });
        }

        if (spec.columns) {
          const matchingCol = spec.columns.find((c) => header[cIdx] === c.name);
          if (matchingCol) {
            if (matchingCol.required && trimmed.length === 0) {
              findings.push({
                code: "csv_required_empty",
                message: `Column '${matchingCol.name}' is empty at row ${rIdx + 1}`,
                path: `row[${rIdx + 1}].${matchingCol.name}`,
              });
            } else if (trimmed.length > 0) {
              if (matchingCol.type === "number" && !STRICT_NUMBER_RE.test(trimmed)) {
                findings.push({
                  code: "csv_invalid_number",
                  message: `Invalid number '${trimmed}' in '${matchingCol.name}' at row ${rIdx + 1}`,
                  path: `row[${rIdx + 1}].${matchingCol.name}`,
                });
              } else if (matchingCol.type === "integer" && !STRICT_INTEGER_RE.test(trimmed)) {
                findings.push({
                  code: "csv_invalid_integer",
                  message: `Invalid integer '${trimmed}' in '${matchingCol.name}' at row ${rIdx + 1}`,
                  path: `row[${rIdx + 1}].${matchingCol.name}`,
                });
              } else if (
                matchingCol.type === "boolean" &&
                trimmed !== "true" &&
                trimmed !== "false"
              ) {
                findings.push({
                  code: "csv_invalid_boolean",
                  message: `Invalid boolean '${trimmed}' in '${matchingCol.name}' at row ${rIdx + 1}`,
                  path: `row[${rIdx + 1}].${matchingCol.name}`,
                });
              }
            }
          }
        }
      }
    }

    if (spec.reconciliation) {
      const { billedColumn, adjustmentColumn, paidColumn, balanceColumn, tolerance } =
        spec.reconciliation;
      const bIdx = header.indexOf(billedColumn);
      const aIdx = header.indexOf(adjustmentColumn);
      const pIdx = header.indexOf(paidColumn);
      const balIdx = header.indexOf(balanceColumn);
      if (bIdx === -1 || aIdx === -1 || pIdx === -1 || balIdx === -1) {
        findings.push({
          code: "csv_reconciliation_missing_column",
          message: "One or more reconciliation columns are missing from CSV header",
        });
      } else {
        for (let rIdx = 0; rIdx < dataRows.length; rIdx += 1) {
          const row = dataRows[rIdx] ?? [];
          const bStr = (row[bIdx] ?? "").trim();
          const aStr = (row[aIdx] ?? "").trim();
          const pStr = (row[pIdx] ?? "").trim();
          const balStr = (row[balIdx] ?? "").trim();
          if (
            !STRICT_NUMBER_RE.test(bStr) ||
            !STRICT_NUMBER_RE.test(aStr) ||
            !STRICT_NUMBER_RE.test(pStr) ||
            !STRICT_NUMBER_RE.test(balStr)
          ) {
            findings.push({
              code: "csv_reconciliation_non_numeric",
              message: `Empty or non-numeric reconciliation value at row ${rIdx + 1}`,
              path: `row[${rIdx + 1}]`,
            });
            continue;
          }
          const billed = Number(bStr);
          const adj = Number(aStr);
          const paid = Number(pStr);
          const bal = Number(balStr);
          const expected = billed - adj - paid;
          if (Math.abs(expected - bal) > tolerance) {
            findings.push({
              code: "csv_reconciliation_mismatch",
              message: `Row ${rIdx + 1} reconciliation failed: expected ${expected.toFixed(2)}, got ${bal.toFixed(2)}`,
              path: `row[${rIdx + 1}]`,
            });
          }
        }
      }
    }

    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
      metadata: { rowCount: dataRows.length, columnCount: colCount },
    };
  },
};

function decodePdfNameHexEscapes(raw: string): string {
  return raw.replace(/#([0-9a-fA-F]{2})/g, (_match, hex: string) =>
    String.fromCharCode(Number.parseInt(hex, 16)),
  );
}

function extractPdfLiteralStringsLinear(decoded: string): string {
  const chunks: string[] = [];
  let i = 0;
  const n = decoded.length;
  while (i < n) {
    if (decoded.charCodeAt(i) !== 0x28) {
      i += 1;
      continue;
    }
    i += 1;
    let depth = 1;
    let buf = "";
    while (i < n && depth > 0) {
      const code = decoded.charCodeAt(i);
      if (code === 0x5c && i + 1 < n) {
        buf += decoded.charAt(i + 1);
        i += 2;
        continue;
      }
      if (code === 0x28) {
        depth += 1;
        buf += "(";
        i += 1;
        continue;
      }
      if (code === 0x29) {
        depth -= 1;
        if (depth > 0) buf += ")";
        i += 1;
        continue;
      }
      buf += decoded.charAt(i);
      i += 1;
    }
    if (depth === 0 && buf.length > 0) {
      chunks.push(buf);
    }
  }
  return chunks.join(" ");
}

function isPdfStreamPreBoundary(byteVal: number): boolean {
  return (
    byteVal === 0x00 ||
    byteVal === 0x09 ||
    byteVal === 0x0a ||
    byteVal === 0x0c ||
    byteVal === 0x0d ||
    byteVal === 0x20 ||
    byteVal === 0x3e
  );
}

const PDF_DISALLOWED_STREAM_FEATURE_RE =
  /\/(?:DecodeParms|Predictor|ASCIIHexDecode|ASCII85Decode|LZWDecode|RunLengthDecode|Crypt|JBIG2Decode|JPXDecode)(?![A-Za-z0-9])/i;
const PDF_FILTER_OCCURRENCE_RE = /\/Filter(?![A-Za-z0-9])\s*(\[[^\]]*\]|\/[A-Za-z0-9]+)?/gi;

function hasUnsupportedPdfFilterFeatures(decodedPdf: string): {
  readonly unsupported: boolean;
  readonly hasCompressedStreams: boolean;
} {
  if (PDF_DISALLOWED_STREAM_FEATURE_RE.test(decodedPdf)) {
    return { unsupported: true, hasCompressedStreams: true };
  }
  let sawFilter = false;
  for (const match of decodedPdf.matchAll(PDF_FILTER_OCCURRENCE_RE)) {
    sawFilter = true;
    const rawArg = (match[1] ?? "").trim();
    const isPlainFlate =
      /^\/FlateDecode$/i.test(rawArg) ||
      (rawArg.startsWith("[") && /^\/FlateDecode$/i.test(rawArg.slice(1, -1).trim()));
    if (!isPlainFlate) {
      return { unsupported: true, hasCompressedStreams: true };
    }
  }
  const hasObjStm = /\/ObjStm(?![A-Za-z0-9])/i.test(decodedPdf);
  return { unsupported: false, hasCompressedStreams: sawFilter || hasObjStm };
}

function decompressPdfStreams(
  rawBytes: Buffer,
  decodedPdf: string,
): {
  readonly decompressedTexts: readonly string[];
  readonly unreadableCompressedStream: boolean;
} {
  const filterCheck = hasUnsupportedPdfFilterFeatures(decodedPdf);
  if (filterCheck.unsupported) {
    return { decompressedTexts: [], unreadableCompressedStream: true };
  }

  const decompressedTexts: string[] = [];
  let unreadableCompressedStream = false;
  let totalInflatedBytes = 0;
  let inflatedStreamCount = 0;
  const streamToken = Buffer.from("stream", "ascii");
  const endStreamToken = Buffer.from("endstream", "ascii");
  let cursor = 0;

  while (cursor < rawBytes.length) {
    const startIdx = rawBytes.indexOf(streamToken, cursor);
    if (startIdx === -1) break;
    const prevByte = startIdx > 0 ? (rawBytes[startIdx - 1] ?? 0x20) : 0x20;
    if (!isPdfStreamPreBoundary(prevByte)) {
      cursor = startIdx + streamToken.length;
      continue;
    }
    let bodyStart = startIdx + streamToken.length;
    const immediateAfter = rawBytes[bodyStart];
    if (
      immediateAfter !== undefined &&
      ((immediateAfter >= 0x41 && immediateAfter <= 0x5a) ||
        (immediateAfter >= 0x61 && immediateAfter <= 0x7a) ||
        (immediateAfter >= 0x30 && immediateAfter <= 0x39))
    ) {
      cursor = startIdx + streamToken.length;
      continue;
    }
    while (
      bodyStart < rawBytes.length &&
      (rawBytes[bodyStart] === 0x20 ||
        rawBytes[bodyStart] === 0x09 ||
        rawBytes[bodyStart] === 0x0c ||
        rawBytes[bodyStart] === 0x00)
    ) {
      bodyStart += 1;
    }
    if (rawBytes[bodyStart] === 0x0d && rawBytes[bodyStart + 1] === 0x0a) {
      bodyStart += 2;
    } else if (rawBytes[bodyStart] === 0x0a || rawBytes[bodyStart] === 0x0d) {
      bodyStart += 1;
    } else {
      if (filterCheck.hasCompressedStreams) {
        unreadableCompressedStream = true;
      }
      cursor = startIdx + streamToken.length;
      continue;
    }
    const endIdx = rawBytes.indexOf(endStreamToken, bodyStart);
    if (endIdx === -1) {
      if (filterCheck.hasCompressedStreams) {
        unreadableCompressedStream = true;
      }
      break;
    }
    let bodyEnd = endIdx;
    while (
      bodyEnd > bodyStart &&
      (rawBytes[bodyEnd - 1] === 0x0a || rawBytes[bodyEnd - 1] === 0x0d)
    ) {
      bodyEnd -= 1;
    }

    const compressed = rawBytes.subarray(bodyStart, bodyEnd);
    if (compressed.length > 0 && filterCheck.hasCompressedStreams) {
      const remainingBudget = MAX_PDF_TOTAL_INFLATE_BYTES - totalInflatedBytes;
      if (remainingBudget <= 0) {
        unreadableCompressedStream = true;
        cursor = endIdx + endStreamToken.length;
        continue;
      }
      const cap = Math.min(MAX_PDF_INFLATE_BYTES, remainingBudget);
      let inflated: Buffer | null = null;
      try {
        inflated = inflateSync(compressed, { maxOutputLength: cap });
      } catch {
        try {
          inflated = inflateRawSync(compressed, { maxOutputLength: cap });
        } catch {
          unreadableCompressedStream = true;
        }
      }
      if (inflated) {
        inflatedStreamCount += 1;
        totalInflatedBytes += inflated.byteLength;
        const decodedStream = decodePdfNameHexEscapes(inflated.toString("latin1"));
        if (hasUnsupportedPdfFilterFeatures(decodedStream).unsupported) {
          unreadableCompressedStream = true;
        }
        decompressedTexts.push(decodedStream);
      }
    }
    cursor = endIdx + endStreamToken.length;
  }

  if (filterCheck.hasCompressedStreams && inflatedStreamCount === 0) {
    unreadableCompressedStream = true;
  }

  return { decompressedTexts, unreadableCompressedStream };
}

const PDF_FORBIDDEN_TOKENS: ReadonlyArray<{ readonly code: string; readonly re: RegExp }> = [
  { code: "pdf_javascript_forbidden", re: /\/JavaScript(?![A-Za-z0-9])/i },
  { code: "pdf_js_forbidden", re: /\/JS(?![A-Za-z0-9])/i },
  { code: "pdf_launch_forbidden", re: /\/Launch(?![A-Za-z0-9])/i },
  { code: "pdf_open_action_forbidden", re: /\/OpenAction(?![A-Za-z0-9])/i },
  { code: "pdf_additional_action_forbidden", re: /\/AA(?![A-Za-z0-9])/ },
  { code: "pdf_rich_media_forbidden", re: /\/RichMedia(?![A-Za-z0-9])/i },
  { code: "pdf_embedded_file_forbidden", re: /\/EmbeddedFile(?![A-Za-z0-9])/i },
  { code: "pdf_xfa_forbidden", re: /\/XFA(?![A-Za-z0-9])/i },
  { code: "pdf_uri_action_forbidden", re: /\/URI(?![A-Za-z0-9])/i },
  { code: "pdf_submit_form_forbidden", re: /\/SubmitForm(?![A-Za-z0-9])/i },
  { code: "pdf_gotor_forbidden", re: /\/GoToR(?![A-Za-z0-9])/i },
  { code: "pdf_import_data_forbidden", re: /\/ImportData(?![A-Za-z0-9])/i },
  { code: "pdf_encrypted_forbidden", re: /\/Encrypt(?![A-Za-z0-9])/i },
];

const PdfSpecSchema = z
  .object({
    minPages: z.number().int().min(1).default(1),
    maxPages: z.number().int().min(1).default(10_000),
  })
  .strict();

const pdfValidator: DeliverableValidator = {
  id: "validator.pdf",
  version: "1.0.0",
  deliverableType: "pdf",
  validate(artifact) {
    const findings: ValidatorFinding[] = [];
    const rawLatin1 = artifact.bytes.toString("latin1");
    if (!/^%PDF-[12]\.\d/.test(rawLatin1)) {
      findings.push({ code: "pdf_invalid_header", message: "Missing valid %PDF header" });
    }
    if (!rawLatin1.includes("%%EOF")) {
      findings.push({ code: "pdf_missing_eof", message: "Missing %%EOF trailer" });
    }

    const decoded = decodePdfNameHexEscapes(rawLatin1);
    const { decompressedTexts, unreadableCompressedStream } = decompressPdfStreams(
      artifact.bytes,
      decoded,
    );
    if (unreadableCompressedStream) {
      findings.push({
        code: "pdf_unreadable_compressed_stream",
        message: "Failed to decompress FlateDecode or ObjStm stream; rejecting fail-closed",
      });
    }

    const allInspectable = [decoded, ...decompressedTexts].join("\n");
    for (const token of PDF_FORBIDDEN_TOKENS) {
      if (token.re.test(allInspectable)) {
        findings.push({
          code: token.code,
          message: `Forbidden active PDF action detected (${token.code})`,
        });
      }
    }

    const pageMatches = allInspectable.match(/\/Type\s*\/Page(?![A-Za-z0-9])/g) ?? [];
    const pageCount = pageMatches.length;
    const spec = artifact.spec ? PdfSpecSchema.parse(artifact.spec) : PdfSpecSchema.parse({});
    if (pageCount < spec.minPages || pageCount > spec.maxPages) {
      findings.push({
        code: "pdf_page_count_out_of_range",
        message: `PDF page count ${pageCount} outside [${spec.minPages}, ${spec.maxPages}]`,
      });
    }

    const extractedText = extractPdfLiteralStringsLinear(allInspectable);
    const extractedTextSha256 = sha256Hex(extractedText);

    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
      metadata: { pageCount, extractedTextSha256 },
    };
  },
};

function hasValidMediaMagic(buf: Buffer): boolean {
  if (buf.length >= 12 && buf.subarray(4, 8).toString("ascii") === "ftyp") return true;
  if (buf.length >= 4 && buf[0] === 0x1a && buf[1] === 0x45 && buf[2] === 0xdf && buf[3] === 0xa3) {
    return true;
  }
  if (
    buf.length >= 12 &&
    buf.subarray(0, 4).toString("ascii") === "RIFF" &&
    buf.subarray(8, 12).toString("ascii") === "WAVE"
  ) {
    return true;
  }
  if (buf.length >= 4 && buf.subarray(0, 4).toString("ascii") === "OggS") return true;
  if (buf.length >= 3 && buf.subarray(0, 3).toString("ascii") === "ID3") return true;
  return false;
}

export const MediaProbePayloadSchema = z
  .object({
    mediaVaultRef: z.string().trim().min(1),
    mediaSha256: z.string().regex(HEX_64_RE),
    durationSec: z.number().finite().positive(),
    width: z.number().int().positive(),
    height: z.number().int().positive(),
    videoCodec: z.string().trim().min(1),
    audioCodec: z.string().trim().min(1).optional(),
    fps: z.number().finite().positive(),
    hasAudioTrack: z.boolean(),
    loudnessLufs: z.number().finite().optional(),
  })
  .strict();

const MediaSpecSchema = z
  .object({
    minDurationSec: z.number().finite().positive().optional(),
    maxDurationSec: z.number().finite().positive().optional(),
    expectedWidth: z.number().int().positive().optional(),
    expectedHeight: z.number().int().positive().optional(),
    allowedVideoCodecs: z.array(z.string().min(1)).optional(),
    minFps: z.number().finite().positive().optional(),
    maxFps: z.number().finite().positive().optional(),
    requireAudioTrack: z.boolean().default(true),
    minLoudnessLufs: z.number().finite().optional(),
    maxLoudnessLufs: z.number().finite().optional(),
    trustedProbeSha256: z.string().regex(HEX_64_RE).optional(),
  })
  .strict();

const mediaValidator: DeliverableValidator = {
  id: "validator.media",
  version: "1.0.0",
  deliverableType: "media",
  validate(artifact) {
    const findings: ValidatorFinding[] = [];
    let parsedJson: unknown;
    try {
      parsedJson = JSON.parse(artifact.bytes.toString("utf8"));
    } catch {
      findings.push({ code: "media_invalid_probe_json", message: "Invalid media probe JSON" });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const probeResult = MediaProbePayloadSchema.safeParse(parsedJson);
    if (!probeResult.success) {
      findings.push({
        code: "media_invalid_probe_schema",
        message: "Media probe payload invalid or contains unknown fields",
      });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const probe = probeResult.data;
    const spec = artifact.spec ? MediaSpecSchema.parse(artifact.spec) : MediaSpecSchema.parse({});

    if (!artifact.vault) {
      findings.push({
        code: "media_missing_vault",
        message: "Vault is required to verify media artifact bytes",
      });
    } else {
      const mediaEntry = resolveMediaVaultHeaderAndSha(artifact.vault, probe.mediaVaultRef);
      if (!mediaEntry) {
        findings.push({
          code: "media_blob_missing",
          message: `Media blob '${probe.mediaVaultRef}' not found in vault`,
        });
      } else {
        if (mediaEntry.sha256 !== probe.mediaSha256.toLowerCase()) {
          findings.push({
            code: "media_blob_hash_mismatch",
            message: "Media binary SHA-256 does not match probe mediaSha256",
          });
        }
        if (!hasValidMediaMagic(mediaEntry.headerBytes)) {
          findings.push({
            code: "media_invalid_container_magic",
            message: "Media binary lacks recognized MP4/WebM/WAV/OGG/MP3 container magic bytes",
          });
        }
      }
    }

    if (
      spec.trustedProbeSha256 &&
      artifact.artifactSha256.toLowerCase() !== spec.trustedProbeSha256.toLowerCase()
    ) {
      findings.push({
        code: "media_untrusted_probe",
        message: "Media probe digest does not match Desk-generated trustedProbeSha256",
      });
    }

    if (spec.minDurationSec !== undefined && probe.durationSec < spec.minDurationSec) {
      findings.push({
        code: "media_duration_too_short",
        message: "Media duration below recipe minimum",
      });
    }
    if (spec.maxDurationSec !== undefined && probe.durationSec > spec.maxDurationSec) {
      findings.push({
        code: "media_duration_too_long",
        message: "Media duration exceeds recipe maximum",
      });
    }
    if (spec.expectedWidth !== undefined && probe.width !== spec.expectedWidth) {
      findings.push({ code: "media_width_mismatch", message: "Media width mismatch" });
    }
    if (spec.expectedHeight !== undefined && probe.height !== spec.expectedHeight) {
      findings.push({ code: "media_height_mismatch", message: "Media height mismatch" });
    }
    if (spec.allowedVideoCodecs && !spec.allowedVideoCodecs.includes(probe.videoCodec)) {
      findings.push({
        code: "media_codec_disallowed",
        message: `Disallowed video codec ${probe.videoCodec}`,
      });
    }
    if (spec.minFps !== undefined && probe.fps < spec.minFps) {
      findings.push({ code: "media_fps_too_low", message: "Media fps below recipe minimum" });
    }
    if (spec.maxFps !== undefined && probe.fps > spec.maxFps) {
      findings.push({ code: "media_fps_too_high", message: "Media fps exceeds recipe maximum" });
    }
    if (spec.requireAudioTrack && !probe.hasAudioTrack) {
      findings.push({ code: "media_missing_audio_track", message: "Required audio track missing" });
    }
    if (spec.minLoudnessLufs !== undefined || spec.maxLoudnessLufs !== undefined) {
      if (probe.loudnessLufs === undefined) {
        findings.push({
          code: "media_missing_loudness",
          message: "Loudness LUFS measurement missing",
        });
      } else {
        if (spec.minLoudnessLufs !== undefined && probe.loudnessLufs < spec.minLoudnessLufs) {
          findings.push({ code: "media_loudness_too_quiet", message: "Loudness below LUFS floor" });
        }
        if (spec.maxLoudnessLufs !== undefined && probe.loudnessLufs > spec.maxLoudnessLufs) {
          findings.push({
            code: "media_loudness_too_loud",
            message: "Loudness above LUFS ceiling",
          });
        }
      }
    }

    return { validatorId: this.id, version: this.version, pass: findings.length === 0, findings };
  },
};

export const ImageSetItemSchema = z
  .object({
    width: z.number().int().positive(),
    height: z.number().int().positive(),
    colorSpace: z.string().trim().min(1),
    bytes: z.number().int().positive(),
    alt: z.string(),
    vaultRef: z.string().trim().min(1),
    sha256: z.string().regex(HEX_64_RE),
  })
  .strict();

export const ImageSetPayloadSchema = z
  .object({
    images: z.array(ImageSetItemSchema),
  })
  .strict();

const ImageSetSpecSchema = z
  .object({
    minCount: z.number().int().min(1).default(1),
    maxCount: z.number().int().min(1).default(50),
    expectedWidth: z.number().int().positive().optional(),
    expectedHeight: z.number().int().positive().optional(),
    allowedColorSpaces: z.array(z.string().min(1)).default(["srgb", "display-p3"]),
    maxBytesPerImage: z
      .number()
      .int()
      .positive()
      .default(10 * 1024 * 1024),
  })
  .strict();

function readPngDimensions(
  buf: Buffer,
): { readonly width: number; readonly height: number } | null {
  if (
    buf.length >= 24 &&
    buf[0] === 0x89 &&
    buf[1] === 0x50 &&
    buf[2] === 0x4e &&
    buf[3] === 0x47 &&
    buf.subarray(12, 16).toString("ascii") === "IHDR"
  ) {
    return {
      width: buf.readUInt32BE(16),
      height: buf.readUInt32BE(20),
    };
  }
  return null;
}

function hasValidImageMagic(buf: Buffer): boolean {
  if (buf.length >= 8 && buf[0] === 0x89 && buf[1] === 0x50 && buf[2] === 0x4e && buf[3] === 0x47) {
    return readPngDimensions(buf) !== null;
  }
  if (buf.length >= 3 && buf[0] === 0xff && buf[1] === 0xd8 && buf[2] === 0xff) {
    return true;
  }
  if (
    buf.length >= 12 &&
    buf.subarray(0, 4).toString("ascii") === "RIFF" &&
    buf.subarray(8, 12).toString("ascii") === "WEBP"
  ) {
    return true;
  }
  return false;
}

const imageSetValidator: DeliverableValidator = {
  id: "validator.image_set",
  version: "1.0.0",
  deliverableType: "image_set",
  validate(artifact) {
    const findings: ValidatorFinding[] = [];
    let parsedJson: unknown;
    try {
      parsedJson = JSON.parse(artifact.bytes.toString("utf8"));
    } catch {
      findings.push({ code: "image_set_invalid_json", message: "Invalid image_set JSON" });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const payloadResult = ImageSetPayloadSchema.safeParse(parsedJson);
    if (!payloadResult.success) {
      findings.push({
        code: "image_set_invalid_schema",
        message: "Invalid image_set payload (vaultRef and sha256 required; unknown keys forbidden)",
      });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const { images } = payloadResult.data;
    const spec = artifact.spec
      ? ImageSetSpecSchema.parse(artifact.spec)
      : ImageSetSpecSchema.parse({});

    if (images.length < spec.minCount || images.length > spec.maxCount) {
      findings.push({
        code: "image_set_count_out_of_range",
        message: `Image count ${images.length} outside [${spec.minCount}, ${spec.maxCount}]`,
      });
    }

    if (!artifact.vault) {
      findings.push({
        code: "image_set_missing_vault",
        message: "Vault is required to verify image_set member blobs",
      });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }

    for (let i = 0; i < images.length; i += 1) {
      const img = images[i];
      if (!img) continue;
      if (img.alt.trim().length === 0) {
        findings.push({
          code: "image_set_missing_alt",
          message: `Image ${i} missing non-empty alt text`,
          path: `images[${i}].alt`,
        });
      }
      if (spec.expectedWidth !== undefined && img.width !== spec.expectedWidth) {
        findings.push({
          code: "image_set_width_mismatch",
          message: `Image ${i} width ${img.width} !== ${spec.expectedWidth}`,
          path: `images[${i}].width`,
        });
      }
      if (spec.expectedHeight !== undefined && img.height !== spec.expectedHeight) {
        findings.push({
          code: "image_set_height_mismatch",
          message: `Image ${i} height ${img.height} !== ${spec.expectedHeight}`,
          path: `images[${i}].height`,
        });
      }
      if (!spec.allowedColorSpaces.includes(img.colorSpace.toLowerCase())) {
        findings.push({
          code: "image_set_color_space_disallowed",
          message: `Image ${i} colorSpace '${img.colorSpace}' disallowed`,
          path: `images[${i}].colorSpace`,
        });
      }
      if (img.bytes > spec.maxBytesPerImage) {
        findings.push({
          code: "image_set_bytes_exceeded",
          message: `Image ${i} size ${img.bytes} exceeds ${spec.maxBytesPerImage}`,
          path: `images[${i}].bytes`,
        });
      }
      const blob = artifact.vault.get(img.vaultRef);
      if (!blob) {
        findings.push({
          code: "image_set_missing_blob",
          message: `Image ${i} vaultRef '${img.vaultRef}' not found`,
          path: `images[${i}].vaultRef`,
        });
      } else {
        if (blob.sha256 !== img.sha256.toLowerCase()) {
          findings.push({
            code: "image_set_hash_mismatch",
            message: `Image ${i} hash mismatch`,
            path: `images[${i}].sha256`,
          });
        }
        if (blob.bytes.byteLength !== img.bytes) {
          findings.push({
            code: "image_set_byte_length_mismatch",
            message: `Image ${i} declared bytes ${img.bytes} !== actual ${blob.bytes.byteLength}`,
            path: `images[${i}].bytes`,
          });
        }
        if (!hasValidImageMagic(blob.bytes)) {
          findings.push({
            code: "image_set_invalid_magic",
            message: `Image ${i} bytes lack valid PNG/JPEG/WebP header`,
            path: `images[${i}].vaultRef`,
          });
        } else {
          const pngDims = readPngDimensions(blob.bytes);
          if (pngDims && (pngDims.width !== img.width || pngDims.height !== img.height)) {
            findings.push({
              code: "image_set_header_dimensions_mismatch",
              message: `Image ${i} PNG header ${pngDims.width}x${pngDims.height} !== declared ${img.width}x${img.height}`,
              path: `images[${i}].width`,
            });
          }
        }
      }
    }

    return { validatorId: this.id, version: this.version, pass: findings.length === 0, findings };
  },
};

const EMAIL_ADDR_RE = /^[^\s@<>(),;:"[\]\\]+@([A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+)$/;
const URL_EXTRACT_RE = /\b([a-z][a-z0-9+.-]{1,15}:(?:\/\/)?[^\s<>"')]+)/gi;
const PROTOCOL_RELATIVE_URL_RE =
  /(?:^|[\s(<"'])(\/\/[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+(?::\d+)?(?:\/[^\s<>"')]*)?)/g;
const SCHEMELESS_WWW_RE =
  /(?<![A-Za-z0-9@/:.-])\b(www\.[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+(?:\/[^\s<>"')]*)?)/gi;

function hasHeaderInjection(value: string): boolean {
  return value.includes("\r") || value.includes("\n") || value.includes("\0");
}

function extractLinkDomains(text: string): {
  readonly domains: readonly string[];
  readonly forbiddenSchemes: readonly string[];
} {
  const domains = new Set<string>();
  const forbiddenSchemes = new Set<string>();
  for (const match of text.matchAll(URL_EXTRACT_RE)) {
    const rawUrl = match[1] ?? "";
    const colonIdx = rawUrl.indexOf(":");
    const scheme = colonIdx !== -1 ? rawUrl.slice(0, colonIdx).toLowerCase() : "";
    if (scheme === "mailto") continue;
    if (scheme !== "http" && scheme !== "https") {
      if (
        rawUrl.includes("//") ||
        scheme === "javascript" ||
        scheme === "data" ||
        scheme === "vbscript"
      ) {
        forbiddenSchemes.add(scheme || "forbidden");
      }
      continue;
    }
    try {
      const parsed = new URL(rawUrl);
      domains.add(parsed.hostname.toLowerCase());
    } catch {
      forbiddenSchemes.add("malformed_url");
    }
  }
  for (const match of text.matchAll(PROTOCOL_RELATIVE_URL_RE)) {
    const rawRef = match[1] ?? "";
    try {
      const parsed = new URL(`https:${rawRef}`);
      domains.add(parsed.hostname.toLowerCase());
    } catch {
      forbiddenSchemes.add("malformed_url");
    }
  }
  for (const match of text.matchAll(SCHEMELESS_WWW_RE)) {
    const rawRef = match[1] ?? "";
    try {
      const parsed = new URL(`https://${rawRef}`);
      domains.add(parsed.hostname.toLowerCase());
    } catch {
      forbiddenSchemes.add("malformed_url");
    }
  }
  return { domains: [...domains], forbiddenSchemes: [...forbiddenSchemes] };
}

export const EmailDraftPayloadSchema = z
  .object({
    from: z.string().min(1),
    to: z.array(z.string().min(1)).min(1),
    cc: z.array(z.string().min(1)).default([]),
    subject: z.string().min(1),
    body: z.string().min(1),
    attachments: z
      .array(
        z
          .object({
            name: z.string().min(1),
            vaultRef: z.string().min(1),
            sha256: z.string().regex(HEX_64_RE),
          })
          .strict(),
      )
      .default([]),
  })
  .strict();

const EmailDraftSpecSchema = z
  .object({
    allowedRecipientDomains: z.array(z.string().min(1)).optional(),
    deniedRecipientDomains: z.array(z.string().min(1)).optional(),
    knownRecipients: z.array(z.string().min(1)).optional(),
    allowedLinkDomains: z.array(z.string().min(1)).optional(),
  })
  .strict();

const emailDraftValidator: DeliverableValidator = {
  id: "validator.email_draft",
  version: "1.0.0",
  deliverableType: "email_draft",
  validate(artifact) {
    const findings: ValidatorFinding[] = [];
    let parsedJson: unknown;
    try {
      parsedJson = JSON.parse(artifact.bytes.toString("utf8"));
    } catch {
      findings.push({ code: "email_invalid_json", message: "Invalid email_draft JSON" });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const payloadResult = EmailDraftPayloadSchema.safeParse(parsedJson);
    if (!payloadResult.success) {
      findings.push({
        code: "email_invalid_schema",
        message: "Invalid email_draft payload or unexpected fields",
      });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const email = payloadResult.data;
    const spec = artifact.spec
      ? EmailDraftSpecSchema.parse(artifact.spec)
      : EmailDraftSpecSchema.parse({});

    for (const [label, value] of [
      ["from", email.from],
      ["subject", email.subject],
      ...email.to.map((addr, idx) => [`to[${idx}]`, addr] as const),
      ...email.cc.map((addr, idx) => [`cc[${idx}]`, addr] as const),
      ...email.attachments.map((att, idx) => [`attachments[${idx}].name`, att.name] as const),
    ]) {
      if (hasHeaderInjection(value)) {
        findings.push({
          code: "email_header_injection",
          message: `CRLF/NUL header injection detected in ${label}`,
          path: label,
        });
      }
    }

    if (!EMAIL_ADDR_RE.test(email.from)) {
      findings.push({ code: "email_invalid_from", message: "Invalid from address" });
    }

    const allowedDomains = spec.allowedRecipientDomains?.map((d) => d.toLowerCase());
    const deniedDomains = new Set((spec.deniedRecipientDomains ?? []).map((d) => d.toLowerCase()));
    const knownRecipients = new Set((spec.knownRecipients ?? []).map((r) => r.toLowerCase()));
    const newRecipients: string[] = [];

    for (const addr of [...email.to, ...email.cc]) {
      const m = EMAIL_ADDR_RE.exec(addr);
      if (!m?.[1]) {
        findings.push({ code: "email_invalid_recipient", message: `Invalid recipient '${addr}'` });
        continue;
      }
      const domain = m[1].toLowerCase();
      if (deniedDomains.has(domain)) {
        findings.push({
          code: "email_denied_recipient_domain",
          message: `Recipient domain '${domain}' is denied`,
        });
      }
      if (allowedDomains && !allowedDomains.includes(domain)) {
        findings.push({
          code: "email_disallowed_recipient_domain",
          message: `Recipient domain '${domain}' is not in allowlist`,
        });
      }
      if (knownRecipients.size > 0 && !knownRecipients.has(addr.toLowerCase())) {
        newRecipients.push(addr);
      }
    }

    const links = extractLinkDomains(email.body);
    for (const scheme of links.forbiddenSchemes) {
      findings.push({
        code: "email_forbidden_link_scheme",
        message: `Forbidden link scheme '${scheme}' in email body`,
      });
    }
    if (spec.allowedLinkDomains) {
      const allowedLinks = new Set(spec.allowedLinkDomains.map((d) => d.toLowerCase()));
      for (const domain of links.domains) {
        if (!allowedLinks.has(domain)) {
          findings.push({
            code: "email_disallowed_link_domain",
            message: `Link domain '${domain}' is not in allowlist`,
          });
        }
      }
    }

    for (const att of email.attachments) {
      if (!artifact.vault) {
        findings.push({
          code: "email_attachment_unverified",
          message: `Attachment '${att.name}' cannot be verified without vault`,
        });
        continue;
      }
      const blob = artifact.vault.get(att.vaultRef);
      if (!blob || blob.sha256 !== att.sha256.toLowerCase()) {
        findings.push({
          code: "email_attachment_hash_mismatch",
          message: `Attachment '${att.name}' missing or SHA-256 mismatch`,
        });
      }
    }

    const leaks = detectSecretLeaks(
      [email.from, ...email.to, ...email.cc, email.subject, email.body].join("\n"),
    );
    findings.push(...leaks);

    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
      metadata: { linkDomains: links.domains, newRecipients },
    };
  },
};

const PostDraftPayloadSchema = z
  .object({
    channel: z.string().trim().min(1),
    text: z.string().min(1),
  })
  .strict();

const PostDraftSpecSchema = z
  .object({
    maxChars: z.number().int().positive().default(2000),
    allowedLinkDomains: z.array(z.string().min(1)).optional(),
  })
  .strict();

const postDraftValidator: DeliverableValidator = {
  id: "validator.post_draft",
  version: "1.0.0",
  deliverableType: "post_draft",
  validate(artifact) {
    const findings: ValidatorFinding[] = [];
    let parsedJson: unknown;
    try {
      parsedJson = JSON.parse(artifact.bytes.toString("utf8"));
    } catch {
      findings.push({ code: "post_invalid_json", message: "Invalid post_draft JSON" });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const payloadResult = PostDraftPayloadSchema.safeParse(parsedJson);
    if (!payloadResult.success) {
      findings.push({
        code: "post_invalid_schema",
        message: "Invalid post_draft payload or unexpected fields",
      });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const post = payloadResult.data;
    const spec = artifact.spec
      ? PostDraftSpecSchema.parse(artifact.spec)
      : PostDraftSpecSchema.parse({});

    const charCount = Array.from(post.text).length;
    if (charCount > spec.maxChars) {
      findings.push({
        code: "post_length_exceeded",
        message: `Post length ${charCount} exceeds channel cap ${spec.maxChars}`,
      });
    }

    const links = extractLinkDomains(post.text);
    for (const scheme of links.forbiddenSchemes) {
      findings.push({
        code: "post_forbidden_link_scheme",
        message: `Forbidden link scheme '${scheme}'`,
      });
    }
    if (spec.allowedLinkDomains) {
      const allowedLinks = new Set(spec.allowedLinkDomains.map((d) => d.toLowerCase()));
      for (const domain of links.domains) {
        if (!allowedLinks.has(domain)) {
          findings.push({
            code: "post_disallowed_link_domain",
            message: `Link domain '${domain}' is disallowed`,
          });
        }
      }
    }

    findings.push(...detectSecretLeaks(post.text));
    const mentions = Array.from(post.text.matchAll(/@[A-Za-z0-9_.-]+/g), (m) => m[0]);

    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
      metadata: { charCount, mentions, linkDomains: links.domains },
    };
  },
};

const ResearchReportPayloadSchema = z
  .object({
    title: z.string().trim().min(1),
    summary: z.string().trim().min(1),
    citations: z.array(
      z
        .object({
          sourceSha256: z.string().regex(HEX_64_RE),
          quote: z.string().min(1),
        })
        .strict(),
    ),
  })
  .strict();

const ResearchReportSpecSchema = z
  .object({
    minSources: z.number().int().min(1).default(1),
    sourceLedger: z.record(z.string(), z.string()),
  })
  .strict();

const researchReportValidator: DeliverableValidator = {
  id: "validator.research_report",
  version: "1.0.0",
  deliverableType: "research_report",
  validate(artifact) {
    const findings: ValidatorFinding[] = [];
    let parsedJson: unknown;
    try {
      parsedJson = JSON.parse(artifact.bytes.toString("utf8"));
    } catch {
      findings.push({ code: "research_invalid_json", message: "Invalid research_report JSON" });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const payloadResult = ResearchReportPayloadSchema.safeParse(parsedJson);
    if (!payloadResult.success) {
      findings.push({
        code: "research_invalid_schema",
        message: "Invalid research_report payload or unexpected fields",
      });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const specResult = ResearchReportSpecSchema.safeParse(artifact.spec);
    if (!specResult.success) {
      findings.push({
        code: "research_missing_source_ledger",
        message: "sourceLedger spec is required to verify research_report citations",
      });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }

    const report = payloadResult.data;
    const spec = specResult.data;
    const verifiedSources = new Set<string>();

    for (let i = 0; i < report.citations.length; i += 1) {
      const citation = report.citations[i];
      if (!citation) continue;
      const hashKey = citation.sourceSha256.toLowerCase();
      if (!Object.hasOwn(spec.sourceLedger, hashKey)) {
        findings.push({
          code: "research_citation_unresolved",
          message: `Citation ${i} sourceSha256 '${hashKey}' not found in source ledger`,
          path: `citations[${i}].sourceSha256`,
        });
        continue;
      }
      const snapshotBody = spec.sourceLedger[hashKey] ?? "";
      const liveHash = sha256Hex(snapshotBody);
      if (liveHash !== hashKey) {
        findings.push({
          code: "research_snapshot_hash_mismatch",
          message: `Source snapshot for citation ${i} failed SHA-256 verification`,
          path: `citations[${i}].sourceSha256`,
        });
        continue;
      }
      if (!snapshotBody.includes(citation.quote)) {
        findings.push({
          code: "research_quote_mismatch",
          message: `Citation ${i} quote does not appear verbatim in source snapshot`,
          path: `citations[${i}].quote`,
        });
        continue;
      }
      verifiedSources.add(hashKey);
    }

    if (verifiedSources.size < spec.minSources) {
      findings.push({
        code: "research_insufficient_sources",
        message: `Verified unique sources (${verifiedSources.size}) below minimum ${spec.minSources}`,
      });
    }

    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
      metadata: { verifiedSourceCount: verifiedSources.size },
    };
  },
};

const LedgerEntryPayloadSchema = z
  .object({
    entryKey: z.string().trim().min(1),
    currency: z.string().regex(/^[A-Z]{3}$/),
    lines: z
      .array(
        z
          .object({
            account: z.string().trim().min(1),
            debitCents: z.number().int().min(0),
            creditCents: z.number().int().min(0),
          })
          .strict(),
      )
      .min(2),
  })
  .strict();

const LedgerEntrySpecSchema = z
  .object({
    expectedCurrency: z
      .string()
      .regex(/^[A-Z]{3}$/)
      .optional(),
    sourceExtractedTotalCents: z.number().int().positive().optional(),
    existingEntryKeys: z.array(z.string()).default([]),
  })
  .strict();

const ledgerEntryValidator: DeliverableValidator = {
  id: "validator.ledger_entry",
  version: "1.0.0",
  deliverableType: "ledger_entry",
  validate(artifact) {
    const findings: ValidatorFinding[] = [];
    let parsedJson: unknown;
    try {
      parsedJson = JSON.parse(artifact.bytes.toString("utf8"));
    } catch {
      findings.push({ code: "ledger_invalid_json", message: "Invalid ledger_entry JSON" });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const payloadResult = LedgerEntryPayloadSchema.safeParse(parsedJson);
    if (!payloadResult.success) {
      findings.push({
        code: "ledger_invalid_schema",
        message: "Invalid ledger_entry payload or unexpected fields",
      });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const entry = payloadResult.data;
    const spec = artifact.spec
      ? LedgerEntrySpecSchema.parse(artifact.spec)
      : LedgerEntrySpecSchema.parse({});

    if (spec.expectedCurrency && entry.currency !== spec.expectedCurrency) {
      findings.push({
        code: "ledger_currency_mismatch",
        message: `Currency ${entry.currency} !== expected ${spec.expectedCurrency}`,
      });
    }
    if (spec.existingEntryKeys.includes(entry.entryKey)) {
      findings.push({
        code: "ledger_duplicate_entry_key",
        message: `Duplicate ledger entryKey '${entry.entryKey}'`,
      });
    }

    let totalDebit = 0;
    let totalCredit = 0;
    for (let i = 0; i < entry.lines.length; i += 1) {
      const line = entry.lines[i];
      if (!line) continue;
      if (line.debitCents > 0 && line.creditCents > 0) {
        findings.push({
          code: "ledger_line_both_sides",
          message: `Line ${i} has both debit and credit`,
          path: `lines[${i}]`,
        });
      }
      if (line.debitCents === 0 && line.creditCents === 0) {
        findings.push({
          code: "ledger_line_zero",
          message: `Line ${i} has zero debit and zero credit`,
          path: `lines[${i}]`,
        });
      }
      totalDebit += line.debitCents;
      totalCredit += line.creditCents;
    }

    if (totalDebit <= 0 || totalDebit !== totalCredit) {
      findings.push({
        code: "ledger_unbalanced",
        message: `Unbalanced entry: debit ${totalDebit} !== credit ${totalCredit}`,
      });
    }
    if (
      spec.sourceExtractedTotalCents !== undefined &&
      totalDebit !== spec.sourceExtractedTotalCents
    ) {
      findings.push({
        code: "ledger_source_amount_mismatch",
        message: `Total ${totalDebit} !== source extracted amount ${spec.sourceExtractedTotalCents}`,
      });
    }

    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
      metadata: { totalDebit, totalCredit },
    };
  },
};

const SkillPatchSpecSchema = z
  .object({
    skillRoot: z.string().trim().min(1).default("skills/"),
    allowExecModeChange: z.boolean().default(false),
  })
  .strict();

function isPathInsideSkillRoot(rawPath: string, skillRoot: string): boolean {
  const cleaned = rawPath.replace(/\\/g, "/").replace(/^[ab]\//, "");
  if (cleaned === "/dev/null") return true;
  if (cleaned.startsWith("/") || cleaned.startsWith("~") || /^[A-Za-z]:\//.test(cleaned)) {
    return false;
  }
  const segments = cleaned.split("/");
  if (segments.some((seg) => seg === ".." || seg === ".git" || seg === ".agent-flow")) {
    return false;
  }
  const normalizedRoot = skillRoot.replace(/\\/g, "/").replace(/\/+$/, "");
  return cleaned === normalizedRoot || cleaned.startsWith(`${normalizedRoot}/`);
}

const skillPatchValidator: DeliverableValidator = {
  id: "validator.skill_patch",
  version: "1.0.0",
  deliverableType: "skill_patch",
  validate(artifact) {
    const findings: ValidatorFinding[] = [];
    const diffText = artifact.bytes.toString("utf8");
    const spec = artifact.spec
      ? SkillPatchSpecSchema.parse(artifact.spec)
      : SkillPatchSpecSchema.parse({});

    const lines = diffText.split(/\r?\n/);
    let hasHunk = false;
    let hasFileHeader = false;
    let execModeChanged = false;

    for (let i = 0; i < lines.length; i += 1) {
      const line = lines[i] ?? "";
      if (line.startsWith("@@ ") && line.includes(" @@")) {
        hasHunk = true;
      }
      if (line === "GIT binary patch" || /^Binary files .+ differ$/.test(line)) {
        findings.push({
          code: "skill_patch_binary_forbidden",
          message: "Binary patches are forbidden in skill_patch",
          path: `line:${i + 1}`,
        });
      }
      if (line.startsWith("diff --git ")) {
        const parts = line.slice("diff --git ".length).trim().split(/\s+/);
        for (const p of parts.slice(0, 2)) {
          if (!p || !isPathInsideSkillRoot(p, spec.skillRoot)) {
            findings.push({
              code: "skill_patch_path_outside_root",
              message: `diff --git target '${p}' escapes allowed skillRoot '${spec.skillRoot}'`,
              path: `line:${i + 1}`,
            });
          }
        }
      }
      if (line.startsWith("--- ") || line.startsWith("+++ ")) {
        hasFileHeader = true;
        const targetPath = line.slice(4).split("\t")[0]?.trim() ?? "";
        if (!targetPath || !isPathInsideSkillRoot(targetPath, spec.skillRoot)) {
          findings.push({
            code: "skill_patch_path_outside_root",
            message: `Patch target '${targetPath}' escapes allowed skillRoot '${spec.skillRoot}'`,
            path: `line:${i + 1}`,
          });
        }
      }
      if (/^(?:new mode|new file mode)\s+100755\b/.test(line)) {
        execModeChanged = true;
      }
      if (/^(?:new mode|new file mode)\s+120000\b/.test(line)) {
        findings.push({
          code: "skill_patch_symlink_forbidden",
          message: "Symlink creation (mode 120000) is forbidden in skill_patch",
          path: `line:${i + 1}`,
        });
      }
      if (/^(?:rename from|rename to|copy from|copy to)\s+/.test(line)) {
        const movePath = line.replace(/^(?:rename|copy) (?:from|to)\s+/, "").trim();
        if (!movePath || !isPathInsideSkillRoot(movePath, spec.skillRoot)) {
          findings.push({
            code: "skill_patch_path_outside_root",
            message: `Patch rename/copy target '${movePath}' escapes allowed skillRoot '${spec.skillRoot}'`,
            path: `line:${i + 1}`,
          });
        }
      }
    }

    if (!hasFileHeader || !hasHunk) {
      findings.push({
        code: "skill_patch_invalid_diff",
        message: "Patch does not contain valid unified diff file headers and hunks",
      });
    }
    if (execModeChanged && !spec.allowExecModeChange) {
      findings.push({
        code: "skill_patch_exec_mode_forbidden",
        message:
          "Executable permission change (100755) is forbidden without explicit authorization",
      });
    }

    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
      metadata: { execModeChanged },
    };
  },
};

const ExternalEffectPayloadSchema = z
  .object({
    stepId: z.string().trim().min(1),
    receiptId: z.string().trim().min(1),
    provider: z.string().trim().min(1),
    consumedPayloadSha256: z.string().regex(HEX_64_RE),
    approvalId: z.string().trim().min(1).optional(),
    allowanceLedgerId: z.string().trim().min(1).optional(),
  })
  .strict();

const TrustedCommitReceiptSchema = z
  .object({
    stepId: z.string().trim().min(1),
    receiptId: z.string().trim().min(1),
    provider: z.string().trim().min(1),
    consumedPayloadSha256: z.string().regex(HEX_64_RE),
    approvalId: z.string().trim().min(1).optional(),
    allowanceLedgerId: z.string().trim().min(1).optional(),
  })
  .strict();

const ExternalEffectSpecSchema = z
  .object({
    trustedCommitReceipt: TrustedCommitReceiptSchema,
  })
  .strict();

const externalEffectValidator: DeliverableValidator = {
  id: "validator.external_effect",
  version: "1.0.0",
  deliverableType: "external_effect",
  validate(artifact) {
    const findings: ValidatorFinding[] = [];
    let parsedJson: unknown;
    try {
      parsedJson = JSON.parse(artifact.bytes.toString("utf8"));
    } catch {
      findings.push({
        code: "external_effect_invalid_json",
        message: "Invalid external_effect JSON",
      });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const payloadResult = ExternalEffectPayloadSchema.safeParse(parsedJson);
    if (!payloadResult.success) {
      findings.push({
        code: "external_effect_invalid_schema",
        message: "Invalid external_effect receipt payload or unexpected fields",
      });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const specResult = ExternalEffectSpecSchema.safeParse(artifact.spec);
    if (!specResult.success) {
      findings.push({
        code: "external_effect_untrusted_self_report",
        message:
          "Desk-issued trustedCommitReceipt is required; self-reported receipts are rejected",
      });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const payload = payloadResult.data;
    const trusted = specResult.data.trustedCommitReceipt;

    if (!trusted.approvalId && !trusted.allowanceLedgerId) {
      findings.push({
        code: "external_effect_missing_authorization",
        message: "Trusted commit receipt must bind approvalId or allowanceLedgerId",
      });
    }
    if (
      artifact.expectedStepId &&
      (payload.stepId !== artifact.expectedStepId || trusted.stepId !== artifact.expectedStepId)
    ) {
      findings.push({
        code: "external_effect_step_id_mismatch",
        message: "Receipt stepId does not match bound deliverable stepId",
      });
    }
    if (
      payload.stepId !== trusted.stepId ||
      payload.receiptId !== trusted.receiptId ||
      payload.provider !== trusted.provider ||
      payload.consumedPayloadSha256.toLowerCase() !== trusted.consumedPayloadSha256.toLowerCase() ||
      (payload.approvalId ?? null) !== (trusted.approvalId ?? null) ||
      (payload.allowanceLedgerId ?? null) !== (trusted.allowanceLedgerId ?? null)
    ) {
      findings.push({
        code: "external_effect_receipt_mismatch",
        message: "Artifact receipt does not match Desk-issued trustedCommitReceipt",
      });
    }

    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
      metadata: { receiptId: payload.receiptId, stepId: payload.stepId },
    };
  },
};

export const TrustedAfVerificationSchema = z
  .object({
    stepId: z.string().trim().min(1),
    afRunId: z.string().trim().min(1),
    repoId: z.string().trim().min(1),
    headCommitSha: z.string().regex(LOWER_HEX_40_RE),
    runDoneVerified: z.boolean(),
    runDoneEventSha256: z.string().regex(LOWER_HEX_64_RE),
    tamperGatePassed: z.boolean(),
    tamperVerdictSha256: z.string().regex(LOWER_HEX_64_RE),
    scopeExecOutputSha256: z.string().regex(LOWER_HEX_64_RE),
    visualEvidenceSha256: z.string().regex(LOWER_HEX_64_RE).optional(),
  })
  .strict();

const AfRunSpecSchema = z
  .object({
    trustedAfVerification: TrustedAfVerificationSchema,
  })
  .strict();

const afRunValidator: DeliverableValidator = {
  id: "validator.af_run",
  version: "1.0.0",
  deliverableType: "af_run",
  validate(artifact) {
    const findings: ValidatorFinding[] = [];
    let parsedJson: unknown;
    try {
      parsedJson = JSON.parse(artifact.bytes.toString("utf8"));
    } catch {
      findings.push({ code: "af_run_invalid_json", message: "Invalid af_run evidence JSON" });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const payloadResult = AfRunReceiptPayloadSchema.safeParse(parsedJson);
    if (!payloadResult.success) {
      let mappedCustomIssue = false;
      for (const issue of payloadResult.error.issues) {
        if (issue.code === "custom" && issue.path[0] === "compositeArtifactSha256") {
          findings.push({
            code: "af_run_composite_hash_mismatch",
            message: "af_run compositeArtifactSha256 does not match deterministic binding",
          });
          mappedCustomIssue = true;
        } else if (
          issue.code === "custom" &&
          issue.path[0] === "evidence" &&
          issue.path[1] === "scopeExecOutputSha256"
        ) {
          findings.push({
            code: "af_run_verification_mismatch",
            message: "af_run evidence.scopeExecOutputSha256 does not match top-level hash",
          });
          mappedCustomIssue = true;
        }
      }
      if (!mappedCustomIssue) {
        findings.push({
          code: "af_run_invalid_schema",
          message: "Invalid af_run evidence payload or unexpected fields",
        });
      }
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }
    const specResult = AfRunSpecSchema.safeParse(artifact.spec);
    if (!specResult.success) {
      findings.push({
        code: "af_run_untrusted_self_report",
        message: "Fresh Desk trustedAfVerification from af ledger is required",
      });
      return { validatorId: this.id, version: this.version, pass: false, findings };
    }

    const ev = payloadResult.data;
    const trusted = specResult.data.trustedAfVerification;
    if (!trusted.runDoneVerified) {
      findings.push({
        code: "af_run_not_done_verified",
        message: "Fresh af run.done verification is required",
      });
    }
    if (!trusted.tamperGatePassed) {
      findings.push({
        code: "af_run_tamper_gate_failed",
        message: "test-tamper-gate must pass before sealing af_run deliverable",
      });
    }
    if (
      artifact.expectedStepId &&
      (ev.stepId !== artifact.expectedStepId || trusted.stepId !== artifact.expectedStepId)
    ) {
      findings.push({
        code: "af_run_step_id_mismatch",
        message: "af_run stepId does not match bound deliverable stepId",
      });
    }
    if (
      ev.stepId !== trusted.stepId ||
      ev.afRunId !== trusted.afRunId ||
      ev.repoId !== trusted.repoId ||
      ev.headCommitSha !== trusted.headCommitSha ||
      ev.runDoneEventSha256 !== trusted.runDoneEventSha256 ||
      ev.tamperVerdictSha256 !== trusted.tamperVerdictSha256 ||
      ev.scopeExecOutputSha256 !== trusted.scopeExecOutputSha256 ||
      (ev.evidence && ev.evidence.scopeExecOutputSha256 !== ev.scopeExecOutputSha256) ||
      (trusted.visualEvidenceSha256 !== undefined &&
        ev.evidence?.visualEvidenceSha256 !== trusted.visualEvidenceSha256)
    ) {
      findings.push({
        code: "af_run_verification_mismatch",
        message: "af_run artifact fields do not match Desk trustedAfVerification",
      });
    }

    const expectedComposite = computeAfRunCompositeSha256({
      afRunId: trusted.afRunId,
      headCommitSha: trusted.headCommitSha,
      runDoneEventSha256: trusted.runDoneEventSha256,
      scopeExecOutputSha256: trusted.scopeExecOutputSha256,
    });
    if (ev.compositeArtifactSha256 !== expectedComposite) {
      findings.push({
        code: "af_run_composite_hash_mismatch",
        message: "af_run compositeArtifactSha256 does not match deterministic binding",
      });
    }

    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
      metadata: { afRunId: ev.afRunId, stepId: ev.stepId, repoId: ev.repoId },
    };
  },
};

const icsValidatorAdapter = new IcsCalendarValidator();

export const calendarIcsValidator: DeliverableValidator = {
  id: "validator.calendar_ics",
  version: "1.0.0",
  deliverableType: "calendar_ics",
  validate(artifact: ValidatableArtifact): ValidatorResult {
    const res = icsValidatorAdapter.validate({
      type: "calendar_ics",
      artifactSha256: artifact.artifactSha256,
      vaultRef: artifact.vaultRef,
      bytes: artifact.bytes,
      expectedStepId: artifact.expectedStepId,
      spec: artifact.spec,
    });
    return {
      validatorId: this.id,
      version: this.version,
      pass: res.pass,
      findings: res.findings,
      metadata: res.metadata,
    };
  },
};

export const botPageValidator: DeliverableValidator = {
  id: "validator.bot_page",
  version: "1.0.0",
  deliverableType: "bot_page",
  validate(artifact: ValidatableArtifact): ValidatorResult {
    const findings: ValidatorFinding[] = [];
    let parsedJson: unknown;
    try {
      parsedJson = JSON.parse(artifact.bytes.toString("utf8"));
    } catch {
      return {
        validatorId: this.id,
        version: this.version,
        pass: false,
        findings: [{ code: "bot_page_invalid_json", message: "bot_page bundle is not valid JSON" }],
      };
    }
    const parsedBundle = CompiledPageBundleSchema.safeParse(parsedJson);
    if (!parsedBundle.success) {
      findings.push({
        code: "bot_page_schema_invalid",
        message: parsedBundle.error.issues[0]?.message ?? "Invalid compiled page bundle",
      });
    } else {
      const check = verifyCompiledPageBundle(parsedBundle.data);
      if (!check.ok) {
        findings.push({
          code: "bot_page_integrity_failed",
          message: check.reason,
        });
      }
    }
    return {
      validatorId: this.id,
      version: this.version,
      pass: findings.length === 0,
      findings,
    };
  },
};

function adaptP45Validator(v: P45DeliverableValidator): DeliverableValidator {
  return {
    id: v.id,
    version: v.version,
    deliverableType: v.deliverableType,
    validate(artifact: ValidatableArtifact): ValidatorResult {
      const res = v.validate({
        type: artifact.type,
        artifactSha256: artifact.artifactSha256,
        vaultRef: artifact.vaultRef,
        bytes: artifact.bytes,
        expectedStepId: artifact.expectedStepId,
        vault: artifact.vault,
        spec: artifact.spec,
      });
      return {
        validatorId: v.id,
        version: v.version,
        pass: res.pass,
        findings: res.findings,
        metadata: res.metadata,
      };
    },
  };
}

export class DeliverableValidatorRegistry {
  private readonly validators = new Map<DeliverableType, DeliverableValidator>();

  constructor(initial?: readonly DeliverableValidator[]) {
    const baseDefaults: readonly DeliverableValidator[] = [
      csvValidator,
      pdfValidator,
      mediaValidator,
      imageSetValidator,
      emailDraftValidator,
      postDraftValidator,
      researchReportValidator,
      ledgerEntryValidator,
      skillPatchValidator,
      externalEffectValidator,
      afRunValidator,
      botPageValidator,
      calendarIcsValidator,
    ];
    const defaults: readonly DeliverableValidator[] =
      initial ??
      (composeDeliverableValidators(
        baseDefaults as readonly P45DeliverableValidator[],
        createP45ContentDeliverableValidators().map(
          adaptP45Validator,
        ) as readonly P45DeliverableValidator[],
      ) as readonly DeliverableValidator[]);
    for (const v of defaults) {
      this.validators.set(v.deliverableType, v);
    }
  }

  get(type: string): DeliverableValidator | undefined {
    const parsed = DeliverableTypeSchema.safeParse(type);
    if (!parsed.success) return undefined;
    return this.validators.get(parsed.data);
  }

  validate(artifact: ValidatableArtifact): ValidatorResult {
    const validator = this.get(artifact.type);
    if (!validator) {
      return {
        validatorId: "validator.registry",
        version: "1.0.0",
        pass: false,
        findings: [
          {
            code: "unsupported_deliverable_type",
            message: `Unsupported deliverable type '${String(artifact.type)}'`,
          },
        ],
      };
    }
    const liveSha256 = sha256Hex(artifact.bytes);
    if (liveSha256 !== artifact.artifactSha256.toLowerCase()) {
      return {
        validatorId: validator.id,
        version: validator.version,
        pass: false,
        findings: [
          {
            code: "artifact_sha256_mismatch",
            message: "Artifact bytes do not match declared artifactSha256",
          },
        ],
      };
    }
    return validator.validate(artifact);
  }
}

export function createDefaultValidatorRegistry(): DeliverableValidatorRegistry {
  return new DeliverableValidatorRegistry();
}
