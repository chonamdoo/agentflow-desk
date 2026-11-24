import { badRequest, ServiceError } from "../services/errors";

export const SECRET_INGRESS_REJECTION_REASON = "Use Vault instead of plaintext chat";
export const DEFAULT_MIN_KNOWN_SECRET_LENGTH = 4;
export const MAX_MIN_KNOWN_SECRET_LENGTH = 256;
export const DEFAULT_MAX_TOTAL_SCAN_BYTES = 4 * 1024 * 1024;
export const MAX_ALLOWED_SCAN_BYTES = 16 * 1024 * 1024;
export const DEFAULT_MAX_ATTACHMENTS = 64;
export const MAX_ALLOWED_ATTACHMENTS = 256;
export const MAX_KNOWN_SECRETS_COUNT = 128;
export const MAX_KNOWN_SECRET_LENGTH = 4_096;
export const MAX_REPORTED_MATCHES = 256;

export type SecretPatternKind =
  | "github_pat_classic"
  | "github_pat_fine_grained"
  | "api_secret_key"
  | "xai_api_key"
  | "aws_access_key_id"
  | "aws_secret_access_key"
  | "pem_private_key"
  | "bearer_token"
  | "jwt_token"
  | "known_vault_secret";

export type SecretIngressSource = "text" | "attachment_name" | "attachment_content";

export interface SecretIngressAttachment {
  readonly name: string;
  readonly content?: string | Uint8Array;
  readonly mimeType?: string;
}

export interface SecretIngressInput {
  readonly text?: string;
  readonly attachments?: readonly SecretIngressAttachment[];
}

export interface SecretIngressGuardOptions {
  readonly knownSecrets?: readonly string[];
  readonly minKnownSecretLength?: number;
  readonly maxTotalScanBytes?: number;
  readonly maxAttachments?: number;
}

export interface RedactedSecretMatch {
  readonly kind: SecretPatternKind;
  readonly source: SecretIngressSource;
  readonly attachmentIndex?: number;
  readonly attachmentName?: string;
  readonly redacted: string;
}

export interface SecretIngressScanResult {
  readonly allowed: boolean;
  readonly rejectionReason: string | null;
  readonly totalMatches: number;
  readonly matches: readonly RedactedSecretMatch[];
  readonly redactedText?: string;
}

export class SecretIngressError extends ServiceError {
  readonly matches: readonly RedactedSecretMatch[];
  readonly matchCount: number;

  constructor(matches: readonly RedactedSecretMatch[], totalMatches = matches.length) {
    super(400, "plaintext_secret_rejected", SECRET_INGRESS_REJECTION_REASON);
    this.name = "SecretIngressError";
    this.matches = Object.freeze(matches.slice(0, MAX_REPORTED_MATCHES));
    this.matchCount = Math.max(totalMatches, this.matches.length);
  }

  toJSON(): {
    readonly error: {
      readonly code: string;
      readonly message: string;
      readonly matchCount: number;
      readonly matches: readonly RedactedSecretMatch[];
    };
  } {
    return {
      error: {
        code: this.code,
        message: this.message,
        matchCount: this.matchCount,
        matches: this.matches,
      },
    };
  }
}

interface PatternSpec {
  readonly kind: SecretPatternKind;
  readonly priority: number;
  readonly regex: RegExp;
}

interface RawSpanMatch {
  readonly kind: SecretPatternKind;
  readonly priority: number;
  readonly start: number;
  readonly end: number;
}

interface NormalizedView {
  readonly normalized: string;
  readonly rawStartByNormIdx: readonly number[];
  readonly rawEndByNormIdx: readonly number[];
}

const PATTERN_PRIORITY: Readonly<Record<SecretPatternKind, number>> = {
  pem_private_key: 1,
  github_pat_fine_grained: 2,
  github_pat_classic: 3,
  xai_api_key: 4,
  api_secret_key: 5,
  aws_access_key_id: 6,
  aws_secret_access_key: 7,
  bearer_token: 8,
  jwt_token: 9,
  known_vault_secret: 10,
};

const PEM_BEGIN_RE = /-----BEGIN (?:[A-Z0-9]+ ){0,4}PRIVATE KEY(?: BLOCK)?-----/g;
const PEM_END_RE = /-----END (?:[A-Z0-9]+ ){0,4}PRIVATE KEY(?: BLOCK)?-----/g;
const PEM_ARMOR_HEADER_RE =
  /^[ \t]*(?:Proc-Type|DEK-Info|Version|Comment|Hash|Charset):[^\r\n]*[ \t]*$/;
const PEM_BASE64_LINE_RE = /^[ \t]*(?:[A-Za-z0-9+/=]{8,}|=[A-Za-z0-9+/]{4})[ \t]*$/;
const PEM_SHORT_PADDED_TAIL_RE = /^[ \t]*[A-Za-z0-9+/]{1,7}={1,2}[ \t]*$/;
const INVISIBLE_PROPERTY_RE = /^(?:\p{Cf}|\p{Mn})$/u;

function isInvisibleCodePoint(cp: number, unit: string): boolean {
  if (
    cp === 0x034f ||
    cp === 0x115f ||
    cp === 0x1160 ||
    cp === 0x17b4 ||
    cp === 0x17b5 ||
    cp === 0x180e ||
    cp === 0x2800 ||
    cp === 0x3164 ||
    cp === 0xffa0 ||
    (cp >= 0xe0000 && cp <= 0xe01ef)
  ) {
    return true;
  }
  return INVISIBLE_PROPERTY_RE.test(unit);
}

const CREDENTIAL_PATTERNS: readonly PatternSpec[] = [
  {
    kind: "github_pat_fine_grained",
    priority: PATTERN_PRIORITY.github_pat_fine_grained,
    regex: /(?<![A-Za-z0-9_])github_pat_[A-Za-z0-9_]{20,}(?![A-Za-z0-9_])/g,
  },
  {
    kind: "github_pat_classic",
    priority: PATTERN_PRIORITY.github_pat_classic,
    regex: /(?<![A-Za-z0-9_])gh[pousr]_[A-Za-z0-9]{20,}(?![A-Za-z0-9_])/g,
  },
  {
    kind: "xai_api_key",
    priority: PATTERN_PRIORITY.xai_api_key,
    regex: /(?<![A-Za-z0-9_-])xai-[A-Za-z0-9_-]{20,}(?![A-Za-z0-9_-])/g,
  },
  {
    kind: "api_secret_key",
    priority: PATTERN_PRIORITY.api_secret_key,
    regex:
      /(?<![A-Za-z0-9_-])sk-(?:ant-|proj-|svcacct-|live-|test-)?[A-Za-z0-9_-]{20,}(?![A-Za-z0-9_-])/g,
  },
  {
    kind: "aws_access_key_id",
    priority: PATTERN_PRIORITY.aws_access_key_id,
    regex: /(?<![A-Za-z0-9_])(?:AKIA|ASIA)[0-9A-Z]{16}(?![A-Za-z0-9_])/g,
  },
  {
    kind: "aws_secret_access_key",
    priority: PATTERN_PRIORITY.aws_secret_access_key,
    regex:
      /(?<![A-Za-z0-9_])(?:aws_secret_access_key|SecretAccessKey)["']?[ \t]*[:=][ \t]*["']?[A-Za-z0-9/+=]{40}["']?(?![A-Za-z0-9/+=])/gi,
  },
  {
    kind: "bearer_token",
    priority: PATTERN_PRIORITY.bearer_token,
    regex: /(?<![A-Za-z0-9_-])Bearer[ \t]+[A-Za-z0-9._~+\-/]{20,}={0,2}(?![A-Za-z0-9._~+\-/=])/gi,
  },
  {
    kind: "jwt_token",
    priority: PATTERN_PRIORITY.jwt_token,
    regex:
      /(?<![A-Za-z0-9_-])eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]*(?![A-Za-z0-9_-])/g,
  },
];

const utf8Decoder = new TextDecoder("utf-8", { fatal: false });
const utf16LeDecoder = new TextDecoder("utf-16le", { fatal: false });
const utf16BeDecoder = new TextDecoder("utf-16be", { fatal: false });

function redactTagFor(kind: SecretPatternKind): string {
  return `[redacted:${kind}]`;
}

function resolveBoundedInt(
  value: number | undefined,
  fallback: number,
  min: number,
  max: number,
  name: string,
): number {
  if (value === undefined) return fallback;
  if (!Number.isInteger(value) || value < min || value > max) {
    throw badRequest(
      `${name} must be an integer between ${min} and ${max}`,
      "invalid_guard_option",
    );
  }
  return value;
}

function normalizeKnownSecrets(
  knownSecrets: readonly string[] | undefined,
  minLength: number,
): readonly string[] {
  if (!knownSecrets || knownSecrets.length === 0) return [];
  if (knownSecrets.length > MAX_KNOWN_SECRETS_COUNT) {
    throw badRequest(
      `knownSecrets exceeds maximum count (${MAX_KNOWN_SECRETS_COUNT})`,
      "invalid_guard_option",
    );
  }
  const unique = new Set<string>();
  for (const secret of knownSecrets) {
    if (typeof secret !== "string") {
      throw badRequest("Each known secret must be a string", "invalid_guard_option");
    }
    if (secret.length < minLength || secret.length > MAX_KNOWN_SECRET_LENGTH) {
      throw badRequest(
        `Each known secret length must be between ${minLength} and ${MAX_KNOWN_SECRET_LENGTH}`,
        "invalid_guard_option",
      );
    }
    unique.add(secret);
  }
  return [...unique].sort((a, b) => {
    if (b.length !== a.length) return b.length - a.length;
    return a < b ? -1 : a > b ? 1 : 0;
  });
}

function buildNormalizedView(value: string): NormalizedView {
  const chars: string[] = [];
  const rawStartByNormIdx: number[] = [];
  const rawEndByNormIdx: number[] = [];
  for (let i = 0; i < value.length; ) {
    const cp = value.codePointAt(i);
    if (cp === undefined) break;
    const rawLen = cp > 0xffff ? 2 : 1;
    const rawUnit = value.slice(i, i + rawLen);
    if (!isInvisibleCodePoint(cp, rawUnit)) {
      const folded = rawUnit.normalize("NFKC");
      for (let j = 0; j < folded.length; j += 1) {
        chars.push(folded[j] ?? "");
        rawStartByNormIdx.push(i);
        rawEndByNormIdx.push(i + rawLen);
      }
    }
    i += rawLen;
  }
  return {
    normalized: chars.join(""),
    rawStartByNormIdx,
    rawEndByNormIdx,
  };
}

function isBase64CharCode(c: number): boolean {
  return (
    (c >= 65 && c <= 90) ||
    (c >= 97 && c <= 122) ||
    (c >= 48 && c <= 57) ||
    c === 43 ||
    c === 47 ||
    c === 61
  );
}

function consumeTruncatedPemBody(value: string, startAfterHeader: number, limit: number): number {
  let cursor = startAfterHeader;
  let wsEnd = cursor;
  while (wsEnd < limit && (value[wsEnd] === " " || value[wsEnd] === "\t")) {
    wsEnd += 1;
  }
  if (wsEnd < limit && value[wsEnd] !== "\r" && value[wsEnd] !== "\n") {
    let inlineCursor = cursor;
    while (inlineCursor < limit) {
      let sep = inlineCursor;
      while (sep < limit && (value[sep] === " " || value[sep] === "\t")) {
        sep += 1;
      }
      if (sep === inlineCursor || sep >= limit) break;
      let tokEnd = sep;
      while (tokEnd < limit && isBase64CharCode(value.charCodeAt(tokEnd))) {
        tokEnd += 1;
      }
      const tokLen = tokEnd - sep;
      const hasPadding = tokEnd > sep && value[tokEnd - 1] === "=";
      if (tokLen < 16 && !(inlineCursor > cursor && hasPadding && tokLen >= 2)) break;
      if (
        tokEnd < limit &&
        value[tokEnd] !== " " &&
        value[tokEnd] !== "\t" &&
        value[tokEnd] !== "\r" &&
        value[tokEnd] !== "\n"
      ) {
        break;
      }
      inlineCursor = tokEnd;
    }
    return inlineCursor;
  }
  cursor = wsEnd;
  if (cursor < limit && value[cursor] === "\r") cursor += 1;
  if (cursor < limit && value[cursor] === "\n") cursor += 1;

  let seenBody = false;
  let usedArmorSeparator = false;
  while (cursor < limit) {
    let lineEnd = value.indexOf("\n", cursor);
    if (lineEnd === -1 || lineEnd >= limit) {
      lineEnd = limit;
    }
    const lineContent = value.slice(cursor, lineEnd).replace(/\r$/, "");
    if (lineContent.length === 0) {
      if (!seenBody && !usedArmorSeparator) {
        usedArmorSeparator = true;
        cursor = lineEnd < limit ? lineEnd + 1 : limit;
        continue;
      }
      break;
    }
    if (!seenBody && PEM_ARMOR_HEADER_RE.test(lineContent)) {
      cursor = lineEnd < limit ? lineEnd + 1 : limit;
      continue;
    }
    if (
      PEM_BASE64_LINE_RE.test(lineContent) ||
      (seenBody && PEM_SHORT_PADDED_TAIL_RE.test(lineContent))
    ) {
      seenBody = true;
      cursor = lineEnd < limit ? lineEnd + 1 : limit;
      continue;
    }
    break;
  }
  return cursor;
}

function collectPemMatches(value: string, out: RawSpanMatch[]): void {
  const begins: { readonly start: number; readonly end: number }[] = [];
  PEM_BEGIN_RE.lastIndex = 0;
  let match = PEM_BEGIN_RE.exec(value);
  while (match !== null) {
    begins.push({ start: match.index, end: match.index + match[0].length });
    match = PEM_BEGIN_RE.exec(value);
  }
  if (begins.length === 0) return;

  const ends: { readonly start: number; readonly end: number }[] = [];
  PEM_END_RE.lastIndex = 0;
  match = PEM_END_RE.exec(value);
  while (match !== null) {
    ends.push({ start: match.index, end: match.index + match[0].length });
    match = PEM_END_RE.exec(value);
  }

  let endCursor = 0;
  let consumedUntil = -1;
  for (let i = 0; i < begins.length; i += 1) {
    const begin = begins[i];
    if (!begin || begin.start < consumedUntil) continue;
    const nextBeginStart = begins[i + 1]?.start ?? value.length;
    while (endCursor < ends.length && (ends[endCursor]?.start ?? 0) < begin.end) {
      endCursor += 1;
    }
    const candidateEnd = ends[endCursor];
    let spanEnd: number;
    if (candidateEnd && candidateEnd.start < nextBeginStart) {
      spanEnd = candidateEnd.end;
      endCursor += 1;
    } else {
      spanEnd = consumeTruncatedPemBody(value, begin.end, nextBeginStart);
    }
    out.push({
      kind: "pem_private_key",
      priority: PATTERN_PRIORITY.pem_private_key,
      start: begin.start,
      end: spanEnd,
    });
    consumedUntil = spanEnd;
  }
}

function collectPatternMatches(value: string, out: RawSpanMatch[]): void {
  collectPemMatches(value, out);
  for (const spec of CREDENTIAL_PATTERNS) {
    spec.regex.lastIndex = 0;
    let match = spec.regex.exec(value);
    while (match !== null) {
      out.push({
        kind: spec.kind,
        priority: spec.priority,
        start: match.index,
        end: match.index + match[0].length,
      });
      if (match[0].length === 0) {
        spec.regex.lastIndex += 1;
      }
      match = spec.regex.exec(value);
    }
  }
}

function collectKnownSecretMatches(
  value: string,
  knownSecrets: readonly string[],
  out: RawSpanMatch[],
): void {
  for (const secret of knownSecrets) {
    let cursor = value.indexOf(secret, 0);
    while (cursor !== -1) {
      out.push({
        kind: "known_vault_secret",
        priority: PATTERN_PRIORITY.known_vault_secret,
        start: cursor,
        end: cursor + secret.length,
      });
      cursor = value.indexOf(secret, cursor + 1);
    }
  }
}

function deduplicateAndSortSpans(raw: readonly RawSpanMatch[]): readonly RawSpanMatch[] {
  if (raw.length === 0) return [];
  const unique = new Map<string, RawSpanMatch>();
  for (const span of raw) {
    const key = `${span.start}:${span.end}:${span.kind}`;
    if (!unique.has(key)) {
      unique.set(key, span);
    }
  }
  return [...unique.values()].sort((a, b) => {
    if (a.start !== b.start) return a.start - b.start;
    const lenDiff = b.end - b.start - (a.end - a.start);
    if (lenDiff !== 0) return lenDiff;
    return a.priority - b.priority;
  });
}

function mergeOverlappingSpans(sorted: readonly RawSpanMatch[]): readonly RawSpanMatch[] {
  if (sorted.length === 0) return [];
  const merged: RawSpanMatch[] = [];
  for (const span of sorted) {
    const prev = merged[merged.length - 1];
    if (!prev || span.start > prev.end) {
      merged.push({ ...span });
      continue;
    }
    const kind = span.priority < prev.priority ? span.kind : prev.kind;
    const priority = Math.min(prev.priority, span.priority);
    merged[merged.length - 1] = {
      kind,
      priority,
      start: prev.start,
      end: Math.max(prev.end, span.end),
    };
  }
  return merged;
}

function applySinglePassRedaction(value: string, spans: readonly RawSpanMatch[]): string {
  const merged = mergeOverlappingSpans(spans);
  if (merged.length === 0) return value;
  const parts: string[] = [];
  let cursor = 0;
  for (const span of merged) {
    if (span.start > cursor) {
      parts.push(value.slice(cursor, span.start));
    }
    parts.push(redactTagFor(span.kind));
    cursor = span.end;
  }
  if (cursor < value.length) {
    parts.push(value.slice(cursor));
  }
  return parts.join("");
}

function scanStringValue(value: string, knownSecrets: readonly string[]): readonly RawSpanMatch[] {
  if (value.length === 0) return [];
  const raw: RawSpanMatch[] = [];
  collectPatternMatches(value, raw);
  collectKnownSecretMatches(value, knownSecrets, raw);

  const view = buildNormalizedView(value);
  if (view.normalized !== value && view.normalized.length > 0) {
    const normMatches: RawSpanMatch[] = [];
    collectPatternMatches(view.normalized, normMatches);
    collectKnownSecretMatches(view.normalized, knownSecrets, normMatches);
    for (const nm of normMatches) {
      const mappedStart = view.rawStartByNormIdx[nm.start];
      const mappedEnd = view.rawEndByNormIdx[nm.end - 1];
      if (mappedStart !== undefined && mappedEnd !== undefined && mappedEnd > mappedStart) {
        raw.push({
          kind: nm.kind,
          priority: nm.priority,
          start: mappedStart,
          end: mappedEnd,
        });
      }
    }
  }
  return deduplicateAndSortSpans(raw);
}

function decodeAttachmentBytes(bytes: Uint8Array): readonly string[] {
  const decoded: string[] = [];
  if (bytes.byteLength >= 2) {
    if (bytes[0] === 0xff && bytes[1] === 0xfe) {
      decoded.push(utf16LeDecoder.decode(bytes.subarray(2)));
      return decoded;
    }
    if (bytes[0] === 0xfe && bytes[1] === 0xff) {
      decoded.push(utf16BeDecoder.decode(bytes.subarray(2)));
      return decoded;
    }
  }
  decoded.push(utf8Decoder.decode(bytes));
  const sampleLen = Math.min(bytes.byteLength, 512);
  if (sampleLen >= 8 && bytes.byteLength % 2 === 0) {
    let evenZeros = 0;
    let oddZeros = 0;
    for (let i = 0; i < sampleLen; i += 2) {
      if (bytes[i] === 0) evenZeros += 1;
      if (bytes[i + 1] === 0) oddZeros += 1;
    }
    const pairs = sampleLen / 2;
    if (oddZeros >= pairs * 0.4) {
      decoded.push(utf16LeDecoder.decode(bytes));
    } else if (evenZeros >= pairs * 0.4) {
      decoded.push(utf16BeDecoder.decode(bytes));
    }
  }
  return decoded;
}

function toRedactedMatch(
  span: RawSpanMatch,
  source: SecretIngressSource,
  attachmentMeta?: { readonly index: number; readonly safeName: string },
): RedactedSecretMatch {
  return Object.freeze({
    kind: span.kind,
    source,
    ...(attachmentMeta
      ? {
          attachmentIndex: attachmentMeta.index,
          attachmentName: attachmentMeta.safeName,
        }
      : {}),
    redacted: redactTagFor(span.kind),
  });
}

export function scanIngressForSecrets(
  input: SecretIngressInput,
  options: SecretIngressGuardOptions = {},
): SecretIngressScanResult {
  if (!input || typeof input !== "object") {
    throw badRequest("Secret ingress input must be an object", "invalid_ingress_input");
  }
  if (input.text !== undefined && typeof input.text !== "string") {
    throw badRequest("Secret ingress text must be a string", "invalid_ingress_input");
  }
  if (input.attachments !== undefined && !Array.isArray(input.attachments)) {
    throw badRequest("Secret ingress attachments must be an array", "invalid_ingress_input");
  }

  const minKnownSecretLength = resolveBoundedInt(
    options.minKnownSecretLength,
    DEFAULT_MIN_KNOWN_SECRET_LENGTH,
    DEFAULT_MIN_KNOWN_SECRET_LENGTH,
    MAX_MIN_KNOWN_SECRET_LENGTH,
    "minKnownSecretLength",
  );
  const maxTotalScanBytes = resolveBoundedInt(
    options.maxTotalScanBytes,
    DEFAULT_MAX_TOTAL_SCAN_BYTES,
    1,
    MAX_ALLOWED_SCAN_BYTES,
    "maxTotalScanBytes",
  );
  const maxAttachments = resolveBoundedInt(
    options.maxAttachments,
    DEFAULT_MAX_ATTACHMENTS,
    1,
    MAX_ALLOWED_ATTACHMENTS,
    "maxAttachments",
  );

  const attachments = input.attachments ?? [];
  if (attachments.length > maxAttachments) {
    throw new ServiceError(
      413,
      "ingress_too_many_attachments",
      `Inbound payload exceeds maximum attachment count (${maxAttachments})`,
    );
  }

  let totalBytes = input.text !== undefined ? Buffer.byteLength(input.text, "utf8") : 0;
  for (const attachment of attachments) {
    if (!attachment || typeof attachment !== "object" || typeof attachment.name !== "string") {
      throw badRequest("Each attachment must include a string name", "invalid_ingress_input");
    }
    totalBytes += Buffer.byteLength(attachment.name, "utf8");
    if (attachment.content === undefined) continue;
    if (typeof attachment.content === "string") {
      totalBytes += Buffer.byteLength(attachment.content, "utf8");
    } else if (attachment.content instanceof Uint8Array) {
      totalBytes += attachment.content.byteLength;
    } else {
      throw badRequest(
        "Attachment content must be a string or Uint8Array",
        "invalid_ingress_input",
      );
    }
  }
  if (totalBytes > maxTotalScanBytes) {
    throw new ServiceError(
      413,
      "ingress_payload_too_large",
      `Inbound payload exceeds maximum secret scan size (${maxTotalScanBytes} bytes)`,
    );
  }

  const knownSecrets = normalizeKnownSecrets(options.knownSecrets, minKnownSecretLength);
  const matches: RedactedSecretMatch[] = [];
  let totalMatches = 0;
  let redactedText: string | undefined;

  const recordMatch = (match: RedactedSecretMatch): void => {
    totalMatches += 1;
    if (matches.length < MAX_REPORTED_MATCHES) {
      matches.push(match);
    }
  };

  if (input.text !== undefined) {
    const textSpans = scanStringValue(input.text, knownSecrets);
    for (const span of textSpans) {
      recordMatch(toRedactedMatch(span, "text"));
    }
    redactedText = applySinglePassRedaction(input.text, textSpans);
  }

  for (let index = 0; index < attachments.length; index += 1) {
    const attachment = attachments[index] as SecretIngressAttachment;
    const nameSpans = scanStringValue(attachment.name, knownSecrets);
    const safeName =
      nameSpans.length > 0 ? applySinglePassRedaction(attachment.name, nameSpans) : attachment.name;
    for (const span of nameSpans) {
      recordMatch(toRedactedMatch(span, "attachment_name", { index, safeName }));
    }
    if (attachment.content === undefined) continue;
    const candidates =
      typeof attachment.content === "string"
        ? [attachment.content]
        : decodeAttachmentBytes(attachment.content);
    for (const decoded of candidates) {
      const contentSpans = scanStringValue(decoded, knownSecrets);
      for (const span of contentSpans) {
        recordMatch(toRedactedMatch(span, "attachment_content", { index, safeName }));
      }
    }
  }

  const allowed = totalMatches === 0;
  return Object.freeze({
    allowed,
    rejectionReason: allowed ? null : SECRET_INGRESS_REJECTION_REASON,
    totalMatches,
    matches: Object.freeze(matches),
    ...(redactedText !== undefined ? { redactedText } : {}),
  });
}

export function assertNoPlaintextSecrets(
  input: SecretIngressInput,
  options: SecretIngressGuardOptions = {},
): SecretIngressScanResult {
  const result = scanIngressForSecrets(input, options);
  if (!result.allowed) {
    throw new SecretIngressError(result.matches, result.totalMatches);
  }
  return result;
}
