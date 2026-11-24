import { badRequest, ServiceError } from "../services/errors";

export const SECRET_INGRESS_REJECTION_REASON = "Use Vault instead of plaintext chat";
export const DEFAULT_MIN_KNOWN_SECRET_LENGTH = 4;
export const MAX_MIN_KNOWN_SECRET_LENGTH = 256;
export const DEFAULT_MAX_TOTAL_SCAN_BYTES = 4 * 1024 * 1024;
export const MAX_ALLOWED_SCAN_BYTES = 16 * 1024 * 1024;
export const DEFAULT_MAX_ATTACHMENTS = 64;
export const MAX_ALLOWED_ATTACHMENTS = 256;
const MAX_PEM_BLOCK_SPAN_CHARS = 65_536;

export type SecretPatternKind =
  | "github_pat_classic"
  | "github_pat_fine_grained"
  | "api_secret_key"
  | "xai_api_key"
  | "aws_access_key_id"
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
  readonly start: number;
  readonly end: number;
  readonly length: number;
  readonly redacted: string;
}

export interface SecretIngressScanResult {
  readonly allowed: boolean;
  readonly rejectionReason: string | null;
  readonly matches: readonly RedactedSecretMatch[];
  readonly redactedText?: string;
}

export class SecretIngressError extends ServiceError {
  readonly matches: readonly RedactedSecretMatch[];
  readonly matchCount: number;

  constructor(matches: readonly RedactedSecretMatch[]) {
    super(400, "plaintext_secret_rejected", SECRET_INGRESS_REJECTION_REASON);
    this.name = "SecretIngressError";
    this.matches = Object.freeze([...matches]);
    this.matchCount = matches.length;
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

const PATTERN_PRIORITY: Readonly<Record<SecretPatternKind, number>> = {
  pem_private_key: 1,
  github_pat_fine_grained: 2,
  github_pat_classic: 3,
  xai_api_key: 4,
  api_secret_key: 5,
  aws_access_key_id: 6,
  bearer_token: 7,
  jwt_token: 8,
  known_vault_secret: 9,
};

const PEM_BEGIN_RE = /-----BEGIN (?:[A-Z0-9]+ ){0,4}PRIVATE KEY-----/g;
const PEM_END_PREFIX = "-----END ";
const PEM_END_SUFFIX = "PRIVATE KEY-----";

const CREDENTIAL_PATTERNS: readonly PatternSpec[] = [
  {
    kind: "github_pat_fine_grained",
    priority: PATTERN_PRIORITY.github_pat_fine_grained,
    regex: /(?<![A-Za-z0-9_])github_pat_[A-Za-z0-9_]{20,255}(?![A-Za-z0-9_])/g,
  },
  {
    kind: "github_pat_classic",
    priority: PATTERN_PRIORITY.github_pat_classic,
    regex: /(?<![A-Za-z0-9_])gh[pousr]_[A-Za-z0-9]{20,255}(?![A-Za-z0-9_])/g,
  },
  {
    kind: "xai_api_key",
    priority: PATTERN_PRIORITY.xai_api_key,
    regex: /(?<![A-Za-z0-9_-])xai-[A-Za-z0-9_-]{20,255}(?![A-Za-z0-9_-])/g,
  },
  {
    kind: "api_secret_key",
    priority: PATTERN_PRIORITY.api_secret_key,
    regex:
      /(?<![A-Za-z0-9_-])sk-(?:ant-|proj-|svcacct-|live-|test-)?[A-Za-z0-9_-]{20,255}(?![A-Za-z0-9_-])/g,
  },
  {
    kind: "aws_access_key_id",
    priority: PATTERN_PRIORITY.aws_access_key_id,
    regex: /(?<![A-Za-z0-9_])(?:AKIA|ASIA)[0-9A-Z]{16}(?![A-Za-z0-9_])/g,
  },
  {
    kind: "bearer_token",
    priority: PATTERN_PRIORITY.bearer_token,
    regex:
      /(?<![A-Za-z0-9_-])Bearer[ \t]+[A-Za-z0-9._~+\-/]{20,2048}={0,2}(?![A-Za-z0-9._~+\-/=])/gi,
  },
  {
    kind: "jwt_token",
    priority: PATTERN_PRIORITY.jwt_token,
    regex:
      /(?<![A-Za-z0-9_-])eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}(?![A-Za-z0-9_-])/g,
  },
];

const utf8Decoder = new TextDecoder("utf-8", { fatal: false });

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
  const unique = new Set<string>();
  for (const secret of knownSecrets) {
    if (typeof secret !== "string") continue;
    if (secret.length < minLength) continue;
    unique.add(secret);
  }
  return [...unique].sort((a, b) => {
    if (b.length !== a.length) return b.length - a.length;
    return a < b ? -1 : a > b ? 1 : 0;
  });
}

function collectPemMatches(value: string, out: RawSpanMatch[]): void {
  PEM_BEGIN_RE.lastIndex = 0;
  let match = PEM_BEGIN_RE.exec(value);
  while (match !== null) {
    const start = match.index;
    let end = start + match[0].length;
    const windowEnd = Math.min(value.length, end + MAX_PEM_BLOCK_SPAN_CHARS);
    const searchSlice = value.slice(end, windowEnd);
    const endPrefixPos = searchSlice.indexOf(PEM_END_PREFIX);
    if (endPrefixPos >= 0) {
      const endSuffixPos = searchSlice.indexOf(
        PEM_END_SUFFIX,
        endPrefixPos + PEM_END_PREFIX.length,
      );
      if (endSuffixPos >= 0 && endSuffixPos - endPrefixPos <= 64) {
        end = end + endSuffixPos + PEM_END_SUFFIX.length;
      }
    }
    out.push({
      kind: "pem_private_key",
      priority: PATTERN_PRIORITY.pem_private_key,
      start,
      end,
    });
    PEM_BEGIN_RE.lastIndex = end;
    match = PEM_BEGIN_RE.exec(value);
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
      cursor = value.indexOf(secret, cursor + secret.length);
    }
  }
}

function resolveNonOverlappingSpans(raw: readonly RawSpanMatch[]): readonly RawSpanMatch[] {
  if (raw.length === 0) return [];
  const sorted = [...raw].sort((a, b) => {
    if (a.start !== b.start) return a.start - b.start;
    const lenA = a.end - a.start;
    const lenB = b.end - b.start;
    if (lenA !== lenB) return lenB - lenA;
    return a.priority - b.priority;
  });
  const kept: RawSpanMatch[] = [];
  let lastEnd = -1;
  for (const span of sorted) {
    if (span.start < lastEnd) continue;
    kept.push(span);
    lastEnd = span.end;
  }
  return kept;
}

function applySinglePassRedaction(value: string, spans: readonly RawSpanMatch[]): string {
  if (spans.length === 0) return value;
  const parts: string[] = [];
  let cursor = 0;
  for (const span of spans) {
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
  return resolveNonOverlappingSpans(raw);
}

function byteLengthOfText(value: string): number {
  return Buffer.byteLength(value, "utf8");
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
    start: span.start,
    end: span.end,
    length: span.end - span.start,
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

  let totalBytes = 0;
  if (input.text !== undefined) {
    totalBytes += byteLengthOfText(input.text);
  }
  for (const attachment of attachments) {
    if (!attachment || typeof attachment !== "object" || typeof attachment.name !== "string") {
      throw badRequest("Each attachment must include a string name", "invalid_ingress_input");
    }
    totalBytes += byteLengthOfText(attachment.name);
    if (attachment.content === undefined) continue;
    if (typeof attachment.content === "string") {
      totalBytes += byteLengthOfText(attachment.content);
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
  let redactedText: string | undefined;

  if (input.text !== undefined) {
    const textSpans = scanStringValue(input.text, knownSecrets);
    for (const span of textSpans) {
      matches.push(toRedactedMatch(span, "text"));
    }
    redactedText = applySinglePassRedaction(input.text, textSpans);
  }

  for (let index = 0; index < attachments.length; index += 1) {
    const attachment = attachments[index];
    if (!attachment) continue;
    const nameSpans = scanStringValue(attachment.name, knownSecrets);
    const safeName =
      nameSpans.length > 0 ? applySinglePassRedaction(attachment.name, nameSpans) : attachment.name;
    for (const span of nameSpans) {
      matches.push(toRedactedMatch(span, "attachment_name", { index, safeName }));
    }
    if (attachment.content === undefined) continue;
    const decoded =
      typeof attachment.content === "string"
        ? attachment.content
        : utf8Decoder.decode(attachment.content);
    const contentSpans = scanStringValue(decoded, knownSecrets);
    for (const span of contentSpans) {
      matches.push(toRedactedMatch(span, "attachment_content", { index, safeName }));
    }
  }

  const allowed = matches.length === 0;
  return Object.freeze({
    allowed,
    rejectionReason: allowed ? null : SECRET_INGRESS_REJECTION_REASON,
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
    throw new SecretIngressError(result.matches);
  }
  return result;
}
