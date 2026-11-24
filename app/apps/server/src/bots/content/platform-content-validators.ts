import { createHash } from "node:crypto";
import {
  type BrandDictionary,
  BrandDictionarySchema,
  type BrandToneGuardReport,
  BrandToneGuardReportSchema,
  MAX_BRAND_DICTIONARY_ENTRIES,
  P45Sha256HexSchema,
  PLATFORM_VALIDATOR_RULES_VERSION,
  type PlatformContentPayload,
  PlatformContentPayloadSchema,
  type PlatformMediaItem,
  type PlatformValidationIssue,
  type PlatformValidationReport,
  PlatformValidationReportSchema,
  type PlatformValidatorId,
  PlatformValidatorIdSchema,
  THREADS_RULE_TABLE_DATA,
  type XThreadPayload,
  XThreadPayloadSchema,
} from "../../../../../packages/contracts/src/p45-content-media";

export { PLATFORM_VALIDATOR_RULES_VERSION, THREADS_RULE_TABLE_DATA };

const GRAPHEME_SEGMENTER = new Intl.Segmenter("en", { granularity: "grapheme" });
const X_URL_OR_BARE_DOMAIN_RE =
  /(?<![@\w.\x2f-])(?:https?:\x2f\x2f[^\s<>()[\]{}"']+|(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+(?:com|org|net|io|co|ai|dev|app|edu|gov|mil|int|kr|jp|uk|de|fr|me|tv|gg|fm|be|sh|so|gl|im|is|la|ms|mx|nz|ph|pt|sg|tw|vn|za|id|my|th|hk|at|cz|dk|fi|gr|hu|ie|il|no|ro|tr|ua|cl|ar|pe|xyz|info|biz|tech|cloud|news|blog|shop|site|online|store|live|link|page|ly|to|cc|us|ca|au|in|cn|br|es|it|nl|se|ch|pl|ru|eu|pro|mobi|asia|media|studio|design|agency|digital|world|today|club|space|zone|run|build|wiki|pub|vc|fyi|art|bot)(?![a-z0-9-])(?::\d{1,5})?(?:\x2f[^\s<>()[\]{}"']*)?)/gi;
const TRAILING_URL_PUNCT_RE = /[.,!?;:'")\]}]+$/;
const HASHTAG_RE = /#[\p{L}\p{N}_]+/gu;
const EMOJI_GRAPHEME_RE =
  /\p{Extended_Pictographic}|^[#*0-9]\uFE0F?\u20E3$|^\p{Regional_Indicator}{2}$/u;
const X_WEIGHTED_URL_LENGTH = 23;

const MARKDOWN_LINK_RE = /\[[^\]]*\]\(([^)\s]+)\)/g;
const RAW_URI_IN_TEXT_RE = /\b([a-z][a-z0-9+.-]{1,15}:[^\s<>()[\]{}"']+)/gi;
const PROTOCOL_RELATIVE_LINK_RE = /(?:^|[\s(<"'])(\x2f\x2f[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+)/g;
const INLINE_CITATION_MARKER_RE = /\[(\d{1,3})\](?!\()/g;

const PII_EMAIL_RE = /\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,24}\b/g;
const PII_RRN_RE = /(?<!\d)(\d{6})[-\s]?([1-8]\d{6})(?!\d)/g;
const PII_CARD_CANDIDATE_RE = /(?<!\d)(?:\d[ -]?){13,19}(?!\d)/g;
const PII_KR_PHONE_RE = /(?<!\d)(?:01[016789]|02|0[3-6][1-5])[-\s.]?\d{3,4}[-\s.]?\d{4}(?!\d)/g;
const PII_INTL_PHONE_RE =
  /(?<!\d)(?:\+\d{1,3}[-\s.]?)(?:\(\d{1,4}\)|\d{1,4})[-\s.]?\d{3,4}[-\s.]?\d{4}(?!\d)/g;
const PII_NANP_PHONE_RE = /(?<!\d)(?:\(\d{3}\)|\d{3})[-\s.]\d{3}[-\s.]\d{4}(?!\d)/g;

const DEFAULT_SECRET_PATTERNS: ReadonlyArray<{ readonly code: string; readonly re: RegExp }> = [
  { code: "secret_pem_private_key", re: /-----BEGIN [A-Z0-9 ]{0,40}PRIVATE KEY-----/i },
  {
    code: "secret_github_token",
    re: /(?<![A-Za-z0-9_-])(?:gh[pousr]_[A-Za-z0-9]{16,}|github_pat_[A-Za-z0-9_]{20,})(?![A-Za-z0-9_-])/,
  },
  {
    code: "secret_provider_key",
    re: /(?<![A-Za-z0-9_-])(?:(?:sk|rk)[-_](?:proj[-_]|ant[-_]|live[-_]|test[-_])?[A-Za-z0-9_-]{16,}|xai-[A-Za-z0-9_-]{16,}|glpat-[A-Za-z0-9_-]{16,}|AIza[0-9A-Za-z_-]{35})(?![A-Za-z0-9_-])/,
  },
  {
    code: "secret_aws_key",
    re: /(?<![A-Za-z0-9_-])(?:AKIA|ASIA|AGPA|AIDA|AROA|AIPA|ANPA|ANVA)[0-9A-Z]{16}(?![A-Za-z0-9_-])/,
  },
  {
    code: "secret_channel_token",
    re: /(?<![A-Za-z0-9_-])(?:xox[baprs]-[A-Za-z0-9-]{10,}|whsec_[A-Za-z0-9_-]{16,})(?![A-Za-z0-9_-])/,
  },
  {
    code: "secret_jwt",
    re: /(?<![A-Za-z0-9_-])eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}(?![A-Za-z0-9_-])/,
  },
  {
    code: "secret_auth_bearer",
    re: /\b(?:Bearer|Basic)\s+[A-Za-z0-9._~+\x2f=-]{12,}/i,
  },
];

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

export interface SecretScanFinding {
  readonly code: string;
  readonly message: string;
}

export interface SecretScanPort {
  scan(text: string): readonly SecretScanFinding[];
}

export interface BrandDictionaryPort {
  active(botId: string): BrandDictionary | null | Promise<BrandDictionary | null>;
}

export const defaultSecretScanner: SecretScanPort = {
  scan(text: string): readonly SecretScanFinding[] {
    const findings: SecretScanFinding[] = [];
    for (const pattern of DEFAULT_SECRET_PATTERNS) {
      if (pattern.re.test(text)) {
        findings.push({
          code: pattern.code,
          message: `Potential secret detected by ${pattern.code}`,
        });
      }
    }
    return findings;
  },
};

export function normalizeBrandTerm(raw: string): string {
  return raw.normalize("NFKC").toLowerCase().replace(/\s+/g, " ").trim();
}

export function computeBrandDictionarySha256(forbiddenTerms: readonly string[]): string {
  const canonical = [
    ...new Set(forbiddenTerms.map(normalizeBrandTerm).filter((t) => t.length > 0)),
  ].sort();
  return sha256Hex(JSON.stringify(canonical));
}

export function createBrandDictionary(input: {
  readonly forbiddenTerms: readonly string[];
  readonly piiAllowlistSha256?: readonly string[];
}): BrandDictionary {
  if (input.forbiddenTerms.length > MAX_BRAND_DICTIONARY_ENTRIES) {
    throw new RangeError(
      `Brand dictionary cannot exceed ${MAX_BRAND_DICTIONARY_ENTRIES} forbidden terms`,
    );
  }
  const canonicalTerms = [
    ...new Set(input.forbiddenTerms.map(normalizeBrandTerm).filter((t) => t.length > 0)),
  ].sort();
  return BrandDictionarySchema.parse({
    dictSha256: computeBrandDictionarySha256(canonicalTerms),
    forbiddenTerms: canonicalTerms,
    piiAllowlistSha256: input.piiAllowlistSha256 ?? [],
  });
}

export function isValidKoreanRrn(part1: string, part2: string): boolean {
  if (!/^\d{6}$/.test(part1) || !/^[1-8]\d{6}$/.test(part2)) return false;
  const month = Number(part1.slice(2, 4));
  const day = Number(part1.slice(4, 6));
  if (month < 1 || month > 12 || day < 1 || day > 31) return false;
  const digits = `${part1}${part2}`.split("").map(Number);
  const weights = [2, 3, 4, 5, 6, 7, 8, 9, 2, 3, 4, 5];
  let sum = 0;
  for (let i = 0; i < 12; i += 1) {
    sum += (digits[i] ?? 0) * (weights[i] ?? 0);
  }
  const expectedCheck = (11 - (sum % 11)) % 10;
  return expectedCheck === digits[12];
}

export function isValidLuhnCardNumber(digitsOnly: string): boolean {
  if (!/^\d{13,19}$/.test(digitsOnly)) return false;
  if (/^(\d)\1+$/.test(digitsOnly)) return false;
  let sum = 0;
  let doubleNext = false;
  for (let i = digitsOnly.length - 1; i >= 0; i -= 1) {
    let digit = Number(digitsOnly[i] ?? "0");
    if (doubleNext) {
      digit *= 2;
      if (digit > 9) digit -= 9;
    }
    sum += digit;
    doubleNext = !doubleNext;
  }
  return sum % 10 === 0;
}

export function detectDeterministicPii(
  text: string,
  piiAllowlistSha256?: ReadonlySet<string>,
): PlatformValidationIssue[] {
  const allow = piiAllowlistSha256 ?? new Set<string>();
  const issues: PlatformValidationIssue[] = [];
  const coveredSpans: Array<{ start: number; end: number }> = [];

  for (const match of text.matchAll(PII_EMAIL_RE)) {
    const normalized = match[0].trim().toLowerCase();
    if (!allow.has(sha256Hex(normalized))) {
      issues.push({
        code: "pii_email_detected",
        severity: "error",
        field: "content",
        message: "Unapproved email address PII detected",
      });
      break;
    }
  }

  for (const match of text.matchAll(PII_RRN_RE)) {
    const part1 = match[1] ?? "";
    const part2 = match[2] ?? "";
    if (!isValidKoreanRrn(part1, part2)) continue;
    const start = match.index ?? 0;
    coveredSpans.push({ start, end: start + match[0].length });
    const normalized = `${part1}-${part2}`;
    if (!allow.has(sha256Hex(normalized))) {
      issues.push({
        code: "pii_rrn_detected",
        severity: "error",
        field: "content",
        message: "Unapproved Korean RRN PII detected",
      });
      break;
    }
  }

  for (const match of text.matchAll(PII_CARD_CANDIDATE_RE)) {
    const digits = match[0].replace(/[^0-9]/g, "");
    if (!isValidLuhnCardNumber(digits)) continue;
    const start = match.index ?? 0;
    coveredSpans.push({ start, end: start + match[0].length });
    if (!allow.has(sha256Hex(digits))) {
      issues.push({
        code: "pii_card_detected",
        severity: "error",
        field: "content",
        message: "Unapproved payment card number PII detected",
      });
      break;
    }
  }

  const overlapsCovered = (start: number, end: number): boolean =>
    coveredSpans.some((span) => start < span.end && end > span.start);

  const phoneRegexes = [PII_KR_PHONE_RE, PII_INTL_PHONE_RE, PII_NANP_PHONE_RE];
  let flaggedPhone = false;
  for (const re of phoneRegexes) {
    if (flaggedPhone) break;
    for (const match of text.matchAll(re)) {
      const start = match.index ?? 0;
      const end = start + match[0].length;
      if (overlapsCovered(start, end)) continue;
      const hasPlus = match[0].trim().startsWith("+");
      const digits = match[0].replace(/[^0-9]/g, "");
      if (digits.length < 9 || digits.length > 15) continue;
      const normalized = hasPlus ? `+${digits}` : digits;
      if (!allow.has(sha256Hex(normalized))) {
        issues.push({
          code: "pii_phone_detected",
          severity: "error",
          field: "content",
          message: "Unapproved phone number PII detected",
        });
        flaggedPhone = true;
        break;
      }
    }
  }

  return issues;
}

export function computeContentSignoffDigest(input: {
  readonly artifactSha256: string;
  readonly reportSha256: string;
  readonly rulesVersion: string;
  readonly dictSha256?: string | null;
}): string {
  const artifactSha = P45Sha256HexSchema.parse(input.artifactSha256);
  const reportSha = P45Sha256HexSchema.parse(input.reportSha256);
  const rulesVersion = input.rulesVersion.trim();
  if (rulesVersion.length === 0) {
    throw new RangeError("rulesVersion must be non-empty");
  }
  const dictSha = input.dictSha256 ? P45Sha256HexSchema.parse(input.dictSha256) : "";
  return sha256Hex(JSON.stringify([artifactSha, reportSha, rulesVersion, dictSha]));
}

export class BrandToneGuard {
  private readonly dictionaryPort?: BrandDictionaryPort;
  private readonly secretScanner: SecretScanPort;
  private readonly rulesVersion: string;

  constructor(options?: {
    readonly dictionaryPort?: BrandDictionaryPort;
    readonly secretScanner?: SecretScanPort;
    readonly rulesVersion?: string;
  }) {
    this.dictionaryPort = options?.dictionaryPort;
    this.secretScanner = options?.secretScanner ?? defaultSecretScanner;
    this.rulesVersion = options?.rulesVersion ?? PLATFORM_VALIDATOR_RULES_VERSION;
  }

  evaluateSync(input: {
    readonly text: string;
    readonly dictionary?: BrandDictionary | null;
    readonly rulesVersion?: string;
  }): BrandToneGuardReport {
    const rulesVersion = input.rulesVersion ?? this.rulesVersion;
    const findings: PlatformValidationIssue[] = [];
    let dictSha256: string | null = null;
    let piiAllowlist = new Set<string>();

    if (input.dictionary !== undefined && input.dictionary !== null) {
      const parsedDict = BrandDictionarySchema.safeParse(input.dictionary);
      if (!parsedDict.success) {
        findings.push({
          code: "brand_dictionary_invalid",
          severity: "error",
          field: "dictionary",
          message: "Brand dictionary schema invalid or exceeds 2000-entry cap",
        });
      } else {
        const dict = parsedDict.data;
        const recomputedSha = computeBrandDictionarySha256(dict.forbiddenTerms);
        if (recomputedSha !== dict.dictSha256) {
          findings.push({
            code: "brand_dictionary_sha256_mismatch",
            severity: "error",
            field: "dictionary",
            message: "Brand dictionary dictSha256 does not match pinned forbiddenTerms",
          });
        } else {
          dictSha256 = dict.dictSha256;
          piiAllowlist = new Set(dict.piiAllowlistSha256);
          const normCollapsed = normalizeBrandTerm(input.text);
          const normCompact = normCollapsed.replace(/\s+/g, "");
          for (const rawTerm of dict.forbiddenTerms) {
            const termCollapsed = normalizeBrandTerm(rawTerm);
            const termCompact = termCollapsed.replace(/\s+/g, "");
            if (
              termCompact.length > 0 &&
              (normCollapsed.includes(termCollapsed) || normCompact.includes(termCompact))
            ) {
              findings.push({
                code: "brand_tone_forbidden_term",
                severity: "error",
                field: "content",
                message: "Content matched owner-pinned forbidden brand dictionary term",
              });
              break;
            }
          }
        }
      }
    }

    findings.push(...detectDeterministicPii(input.text, piiAllowlist));

    try {
      const secretFindings = this.secretScanner.scan(input.text);
      for (const sf of secretFindings) {
        findings.push({
          code: sf.code,
          severity: "error",
          field: "content",
          message: sf.message,
        });
      }
    } catch {
      findings.push({
        code: "secret_scanner_error",
        severity: "error",
        field: "content",
        message: "Secret scanner threw an error; rejecting fail-closed",
      });
    }

    const verdict = findings.every((f) => f.severity !== "error") ? "pass" : "fail";
    const reportSha256 = sha256Hex(JSON.stringify({ verdict, rulesVersion, dictSha256, findings }));
    return BrandToneGuardReportSchema.parse({
      verdict,
      rulesVersion,
      dictSha256,
      reportSha256,
      findings,
    });
  }

  async evaluate(input: {
    readonly botId: string;
    readonly text: string;
    readonly timeoutMs?: number;
    readonly rulesVersion?: string;
  }): Promise<BrandToneGuardReport> {
    const rulesVersion = input.rulesVersion ?? this.rulesVersion;
    if (!this.dictionaryPort) {
      return this.evaluateSync({ text: input.text, dictionary: null, rulesVersion });
    }
    const timeoutMs = input.timeoutMs ?? 2_000;
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      const dict = await Promise.race<BrandDictionary | null>([
        Promise.resolve(this.dictionaryPort.active(input.botId)),
        new Promise<never>((_resolve, reject) => {
          timer = setTimeout(() => reject(new Error("Brand dictionary read timed out")), timeoutMs);
        }),
      ]);
      return this.evaluateSync({ text: input.text, dictionary: dict, rulesVersion });
    } catch {
      const findings: PlatformValidationIssue[] = [
        {
          code: "brand_dictionary_unavailable",
          severity: "error",
          field: "dictionary",
          message: "Failed to load owner brand dictionary; rejecting fail-closed",
        },
      ];
      const reportSha256 = sha256Hex(
        JSON.stringify({ verdict: "fail", rulesVersion, dictSha256: null, findings }),
      );
      return BrandToneGuardReportSchema.parse({
        verdict: "fail",
        rulesVersion,
        dictSha256: null,
        reportSha256,
        findings,
      });
    } finally {
      if (timer !== undefined) {
        clearTimeout(timer);
      }
    }
  }
}

export function countGraphemes(text: string): number {
  let count = 0;
  for (const _segment of GRAPHEME_SEGMENTER.segment(text)) {
    count += 1;
  }
  return count;
}

function isSingleWeightTwitterV3CodePoint(cp: number): boolean {
  return (
    (cp >= 0x0000 && cp <= 0x10ff) ||
    (cp >= 0x2000 && cp <= 0x200d) ||
    (cp >= 0x2010 && cp <= 0x201f) ||
    (cp >= 0x2032 && cp <= 0x2037)
  );
}

function measurePlainXWeightedSlice(slice: string): number {
  let weighted = 0;
  for (const { segment } of GRAPHEME_SEGMENTER.segment(slice)) {
    if (EMOJI_GRAPHEME_RE.test(segment)) {
      weighted += 2;
      continue;
    }
    for (const cpChar of segment) {
      const cp = cpChar.codePointAt(0) ?? 0;
      weighted += isSingleWeightTwitterV3CodePoint(cp) ? 1 : 2;
    }
  }
  return weighted;
}

export function computeXWeightedLength(rawText: string): number {
  const text = rawText.normalize("NFC");
  let weighted = 0;
  let lastIndex = 0;
  X_URL_OR_BARE_DOMAIN_RE.lastIndex = 0;
  for (const match of text.matchAll(X_URL_OR_BARE_DOMAIN_RE)) {
    const start = match.index ?? 0;
    const rawMatched = match[0];
    const trimmedUrl = rawMatched.replace(TRAILING_URL_PUNCT_RE, "");
    const end = start + trimmedUrl.length;
    if (trimmedUrl.length === 0) continue;
    weighted += measurePlainXWeightedSlice(text.slice(lastIndex, start));
    weighted += X_WEIGHTED_URL_LENGTH;
    lastIndex = end;
  }
  weighted += measurePlainXWeightedSlice(text.slice(lastIndex));
  return weighted;
}

function isRatioNear(ratio: number, target: number, tolerance = 0.04): boolean {
  return Math.abs(ratio - target) <= tolerance;
}

function isSupportedInstagramAspect(item: PlatformMediaItem): boolean {
  if (item.widthPx === undefined || item.heightPx === undefined) return false;
  const ratio = item.widthPx / item.heightPx;
  return (
    isRatioNear(ratio, 1, 0.05) ||
    isRatioNear(ratio, 4 / 5, 0.04) ||
    isRatioNear(ratio, 9 / 16, 0.04)
  );
}

function isSupportedYouTubeShortAspect(item: PlatformMediaItem): boolean {
  if (item.widthPx === undefined || item.heightPx === undefined) return false;
  const ratio = item.widthPx / item.heightPx;
  return isRatioNear(ratio, 9 / 16, 0.04) || isRatioNear(ratio, 1, 0.05);
}

function isStrictHttpsUrl(rawUrl: string): boolean {
  try {
    const parsed = new URL(rawUrl);
    return parsed.protocol === "https:" && parsed.hostname.length > 0;
  } catch {
    return false;
  }
}

export function validateXThread(rawPayload: XThreadPayload): PlatformValidationReport {
  const payload = XThreadPayloadSchema.parse(rawPayload);
  const issues: PlatformValidationIssue[] = [];
  let maxWeighted = 0;
  let totalMedia = 0;

  for (let idx = 0; idx < payload.posts.length; idx += 1) {
    const post = payload.posts[idx];
    if (!post) continue;
    totalMedia += post.media.length;
    const postReport = validatePlatformContent({
      platform: "x",
      text: post.text,
      media: post.media,
    });
    maxWeighted = Math.max(maxWeighted, postReport.metrics.weightedLength ?? 0);
    for (const issue of postReport.issues) {
      issues.push({
        ...issue,
        field: `posts[${idx}].${issue.field}`,
      });
    }
  }

  return PlatformValidationReportSchema.parse({
    platform: "x_thread",
    rulesVersion: PLATFORM_VALIDATOR_RULES_VERSION,
    valid: issues.every((i) => i.severity !== "error"),
    issues,
    metrics: {
      weightedLength: maxWeighted,
      postCount: payload.posts.length,
      mediaCount: totalMedia,
    },
  });
}

export function validatePlatformContent(
  rawPayload: PlatformContentPayload,
  options?: {
    readonly secretScanner?: SecretScanPort;
    readonly brandDictionary?: BrandDictionary | null;
  },
): PlatformValidationReport {
  const payload = PlatformContentPayloadSchema.parse(rawPayload);
  const issues: PlatformValidationIssue[] = [];

  if (payload.platform === "x") {
    const weightedLength = computeXWeightedLength(payload.text);
    if (weightedLength === 0 && payload.media.length === 0) {
      issues.push({
        code: "x_empty_post",
        severity: "error",
        field: "text",
        message: "X post must include text or media",
      });
    }
    if (weightedLength > 280) {
      issues.push({
        code: "x_weighted_length_exceeded",
        severity: "error",
        field: "text",
        message: `X post weighted length ${weightedLength} exceeds 280`,
      });
    }
    const videos = payload.media.filter((m) => m.kind === "video").length;
    const images = payload.media.filter((m) => m.kind === "image").length;
    const pdfs = payload.media.filter((m) => m.kind === "pdf").length;
    if (pdfs > 0) {
      issues.push({
        code: "x_pdf_unsupported",
        severity: "error",
        field: "media",
        message: "X does not support PDF attachments",
      });
    }
    if (videos > 1 || (videos === 1 && images > 0)) {
      issues.push({
        code: "x_video_mix_forbidden",
        severity: "error",
        field: "media",
        message: "X allows at most 1 video and cannot mix video with images",
      });
    }
    if (images > 4) {
      issues.push({
        code: "x_image_limit_exceeded",
        severity: "error",
        field: "media",
        message: `X allows at most 4 images, received ${images}`,
      });
    }
    return PlatformValidationReportSchema.parse({
      platform: "x",
      rulesVersion: PLATFORM_VALIDATOR_RULES_VERSION,
      valid: issues.every((i) => i.severity !== "error"),
      issues,
      metrics: {
        weightedLength,
        graphemeLength: countGraphemes(payload.text),
        mediaCount: payload.media.length,
      },
    });
  }

  if (payload.platform === "threads") {
    const graphemeLength = countGraphemes(payload.text);
    const textAttachmentLength =
      payload.textAttachment !== undefined ? countGraphemes(payload.textAttachment) : undefined;
    if (graphemeLength === 0 && payload.media.length === 0 && !textAttachmentLength) {
      issues.push({
        code: "threads_empty_post",
        severity: "error",
        field: "text",
        message: "Threads post must include body, textAttachment, or media",
      });
    }
    if (graphemeLength > THREADS_RULE_TABLE_DATA.maxBodyChars) {
      issues.push({
        code: "threads_body_limit_exceeded",
        severity: "error",
        field: "text",
        message: `Threads body length ${graphemeLength} exceeds ${THREADS_RULE_TABLE_DATA.maxBodyChars} characters`,
      });
    }
    if (
      textAttachmentLength !== undefined &&
      textAttachmentLength > THREADS_RULE_TABLE_DATA.maxTextAttachmentChars
    ) {
      issues.push({
        code: "threads_text_attachment_limit_exceeded",
        severity: "error",
        field: "textAttachment",
        message: `Threads textAttachment length ${textAttachmentLength} exceeds ${THREADS_RULE_TABLE_DATA.maxTextAttachmentChars} characters`,
      });
    }
    if (payload.media.some((m) => m.kind === "pdf")) {
      issues.push({
        code: "threads_pdf_unsupported",
        severity: "error",
        field: "media",
        message: "Threads does not support PDF attachments",
      });
    }
    if (payload.media.length > THREADS_RULE_TABLE_DATA.carouselMaxItems) {
      issues.push({
        code: "threads_carousel_limit_exceeded",
        severity: "error",
        field: "media",
        message: `Threads carousel allows ${THREADS_RULE_TABLE_DATA.carouselMinItems}..${THREADS_RULE_TABLE_DATA.carouselMaxItems} items, received ${payload.media.length}`,
      });
    }
    return PlatformValidationReportSchema.parse({
      platform: "threads",
      rulesVersion: PLATFORM_VALIDATOR_RULES_VERSION,
      valid: issues.every((i) => i.severity !== "error"),
      issues,
      metrics: {
        graphemeLength,
        ...(textAttachmentLength !== undefined ? { textAttachmentLength } : {}),
        mediaCount: payload.media.length,
      },
    });
  }

  if (payload.platform === "linkedin") {
    const graphemeLength = countGraphemes(payload.text);
    if (graphemeLength === 0 && payload.media.length === 0) {
      issues.push({
        code: "linkedin_empty_post",
        severity: "error",
        field: "text",
        message: "LinkedIn post must include text or media",
      });
    }
    if (graphemeLength > 3_000) {
      issues.push({
        code: "linkedin_body_limit_exceeded",
        severity: "error",
        field: "text",
        message: `LinkedIn body length ${graphemeLength} exceeds 3000 characters`,
      });
    }
    const first210 = [...GRAPHEME_SEGMENTER.segment(payload.text)]
      .slice(0, 210)
      .map((s) => s.segment)
      .join("");
    const hook210Advisory = graphemeLength > 210 && !first210.includes("\n");
    if (hook210Advisory) {
      issues.push({
        code: "linkedin_hook_210_advisory",
        severity: "advisory",
        field: "text",
        message: "First 210 characters have no line break before LinkedIn fold",
      });
    }
    const pdfs = payload.media.filter((m) => m.kind === "pdf").length;
    const videos = payload.media.filter((m) => m.kind === "video").length;
    const images = payload.media.filter((m) => m.kind === "image").length;
    if (pdfs > 1 || (pdfs === 1 && (videos > 0 || images > 0))) {
      issues.push({
        code: "linkedin_pdf_mix_forbidden",
        severity: "error",
        field: "media",
        message: "LinkedIn PDF document carousel cannot mix with other media items",
      });
    }
    if (videos > 1 || (videos === 1 && images > 0)) {
      issues.push({
        code: "linkedin_video_mix_forbidden",
        severity: "error",
        field: "media",
        message: "LinkedIn allows at most 1 video and cannot mix video with images",
      });
    }
    if (images > 20) {
      issues.push({
        code: "linkedin_image_limit_exceeded",
        severity: "error",
        field: "media",
        message: `LinkedIn allows at most 20 images, received ${images}`,
      });
    }
    return PlatformValidationReportSchema.parse({
      platform: "linkedin",
      rulesVersion: PLATFORM_VALIDATOR_RULES_VERSION,
      valid: issues.every((i) => i.severity !== "error"),
      issues,
      hook210Advisory,
      metrics: {
        graphemeLength,
        mediaCount: payload.media.length,
      },
    });
  }

  if (payload.platform === "instagram") {
    const graphemeLength = countGraphemes(payload.caption);
    const hashtagCount = (payload.caption.match(HASHTAG_RE) ?? []).length;
    if (graphemeLength > 2_200) {
      issues.push({
        code: "instagram_caption_limit_exceeded",
        severity: "error",
        field: "caption",
        message: `Instagram caption length ${graphemeLength} exceeds 2200 characters`,
      });
    }
    if (hashtagCount > 30) {
      issues.push({
        code: "instagram_hashtag_limit_exceeded",
        severity: "error",
        field: "caption",
        message: `Instagram caption has ${hashtagCount} hashtags (max 30)`,
      });
    }
    if (payload.media.length === 0) {
      issues.push({
        code: "instagram_media_required",
        severity: "error",
        field: "media",
        message: "Instagram post requires at least 1 image or video",
      });
    }
    if (payload.media.length > 20) {
      issues.push({
        code: "instagram_carousel_limit_exceeded",
        severity: "error",
        field: "media",
        message: `Instagram allows at most 20 media items, received ${payload.media.length}`,
      });
    }
    if (payload.media.some((m) => m.kind === "pdf")) {
      issues.push({
        code: "instagram_pdf_unsupported",
        severity: "error",
        field: "media",
        message: "Instagram does not support PDF uploads",
      });
    }
    for (let idx = 0; idx < payload.media.length; idx += 1) {
      const item = payload.media[idx];
      if (!item || item.kind === "pdf") continue;
      if (item.widthPx === undefined || item.heightPx === undefined) {
        issues.push({
          code: "instagram_media_dimensions_required",
          severity: "error",
          field: `media[${idx}]`,
          message: `Instagram media[${idx}] requires widthPx and heightPx to verify aspect ratio`,
        });
      } else if (!isSupportedInstagramAspect(item)) {
        issues.push({
          code: "instagram_aspect_ratio_invalid",
          severity: "error",
          field: `media[${idx}]`,
          message: `Instagram media[${idx}] aspect ratio must be 1:1, 4:5, or 9:16`,
        });
      }
    }
    return PlatformValidationReportSchema.parse({
      platform: "instagram",
      rulesVersion: PLATFORM_VALIDATOR_RULES_VERSION,
      valid: issues.every((i) => i.severity !== "error"),
      issues,
      metrics: {
        graphemeLength,
        hashtagCount,
        mediaCount: payload.media.length,
      },
    });
  }

  if (payload.platform === "blog_article") {
    const titleLength = countGraphemes(payload.title.trim());
    const graphemeLength = countGraphemes(payload.bodyMarkdown);
    if (titleLength === 0) {
      issues.push({
        code: "blog_article_title_required",
        severity: "error",
        field: "title",
        message: "Blog article title is required",
      });
    }
    if (payload.bodyMarkdown.trim().length === 0) {
      issues.push({
        code: "blog_article_body_required",
        severity: "error",
        field: "bodyMarkdown",
        message: "Blog article bodyMarkdown must be non-empty",
      });
    }
    if (payload.requireCitations && payload.citations.length === 0) {
      issues.push({
        code: "blog_article_citations_required",
        severity: "error",
        field: "citations",
        message: "Blog article requires grounded HTTPS citations",
      });
    }

    for (let idx = 0; idx < payload.citations.length; idx += 1) {
      const cit = payload.citations[idx];
      if (cit && !isStrictHttpsUrl(cit.url)) {
        issues.push({
          code: "blog_article_non_https_link",
          severity: "error",
          field: `citations[${idx}].url`,
          message: "Blog article citations must use strict https: URLs",
        });
      }
    }

    for (const match of payload.bodyMarkdown.matchAll(MARKDOWN_LINK_RE)) {
      const target = (match[1] ?? "").trim();
      if (!isStrictHttpsUrl(target)) {
        issues.push({
          code: "blog_article_non_https_link",
          severity: "error",
          field: "bodyMarkdown",
          message: "Blog article markdown links must use strict https: URLs",
        });
        break;
      }
    }
    for (const match of payload.bodyMarkdown.matchAll(RAW_URI_IN_TEXT_RE)) {
      const candidate = (match[1] ?? "").replace(TRAILING_URL_PUNCT_RE, "");
      if (!isStrictHttpsUrl(candidate)) {
        issues.push({
          code: "blog_article_non_https_link",
          severity: "error",
          field: "bodyMarkdown",
          message: "Blog article body contains non-https URI scheme",
        });
        break;
      }
    }
    if (PROTOCOL_RELATIVE_LINK_RE.test(payload.bodyMarkdown)) {
      issues.push({
        code: "blog_article_non_https_link",
        severity: "error",
        field: "bodyMarkdown",
        message: "Blog article forbids protocol-relative links",
      });
    }
    PROTOCOL_RELATIVE_LINK_RE.lastIndex = 0;

    for (const match of payload.bodyMarkdown.matchAll(INLINE_CITATION_MARKER_RE)) {
      const index = Number(match[1]);
      if (index < 1 || index > payload.citations.length) {
        issues.push({
          code: "blog_article_ungrounded_citation",
          severity: "error",
          field: "citations",
          message: `Inline citation [${index}] has no matching grounded citation entry`,
        });
        break;
      }
    }

    const guard = new BrandToneGuard({ secretScanner: options?.secretScanner });
    const guardReport = guard.evaluateSync({
      text: `${payload.title}\n${payload.bodyMarkdown}`,
      dictionary: options?.brandDictionary ?? null,
    });
    if (guardReport.verdict === "fail") {
      issues.push(...guardReport.findings);
    }

    return PlatformValidationReportSchema.parse({
      platform: "blog_article",
      rulesVersion: PLATFORM_VALIDATOR_RULES_VERSION,
      valid: issues.every((i) => i.severity !== "error"),
      issues,
      lengthRuleAbsent: true,
      metrics: {
        titleLength,
        graphemeLength,
        citationCount: payload.citations.length,
        mediaCount: payload.media.length,
      },
    });
  }

  const titleLength = countGraphemes(payload.title);
  const descriptionUtf8Bytes = Buffer.byteLength(payload.description, "utf8");
  if (titleLength === 0) {
    issues.push({
      code: "youtube_title_required",
      severity: "error",
      field: "title",
      message: "YouTube title is required",
    });
  }
  if (titleLength > 100) {
    issues.push({
      code: "youtube_title_limit_exceeded",
      severity: "error",
      field: "title",
      message: `YouTube title length ${titleLength} exceeds 100 characters`,
    });
  }
  if (descriptionUtf8Bytes > 5_000) {
    issues.push({
      code: "youtube_description_bytes_exceeded",
      severity: "error",
      field: "description",
      message: `YouTube description is ${descriptionUtf8Bytes} UTF-8 bytes (max 5000)`,
    });
  }
  const video = payload.media.find((m) => m.kind === "video");
  if (!video) {
    issues.push({
      code: payload.isShort ? "youtube_short_video_required" : "youtube_video_required",
      severity: "error",
      field: "media",
      message: payload.isShort
        ? "YouTube Shorts requires a video item"
        : "YouTube post requires a video item",
    });
  } else if (payload.isShort) {
    if (video.durationSec === undefined) {
      issues.push({
        code: "youtube_short_duration_required",
        severity: "error",
        field: "media[0].durationSec",
        message: "YouTube Shorts video requires durationSec metadata to verify <= 180s limit",
      });
    } else if (video.durationSec > 180) {
      issues.push({
        code: "youtube_short_duration_exceeded",
        severity: "error",
        field: "media[0].durationSec",
        message: `YouTube Shorts duration ${video.durationSec}s exceeds 180s`,
      });
    }
    if (video.widthPx === undefined || video.heightPx === undefined) {
      issues.push({
        code: "youtube_short_dimensions_required",
        severity: "error",
        field: "media[0]",
        message: "YouTube Shorts video requires widthPx and heightPx to verify aspect ratio",
      });
    } else if (!isSupportedYouTubeShortAspect(video)) {
      issues.push({
        code: "youtube_short_aspect_invalid",
        severity: "error",
        field: "media[0]",
        message: "YouTube Shorts aspect ratio must be vertical 9:16 or square 1:1",
      });
    }
  }
  return PlatformValidationReportSchema.parse({
    platform: "youtube",
    rulesVersion: PLATFORM_VALIDATOR_RULES_VERSION,
    valid: issues.every((i) => i.severity !== "error"),
    issues,
    metrics: {
      titleLength,
      descriptionUtf8Bytes,
      mediaCount: payload.media.length,
    },
  });
}

export function validateByPlatformValidatorId(
  validatorId: PlatformValidatorId,
  payload: PlatformContentPayload | XThreadPayload,
  options?: {
    readonly secretScanner?: SecretScanPort;
    readonly brandDictionary?: BrandDictionary | null;
  },
): PlatformValidationReport {
  const id = PlatformValidatorIdSchema.parse(validatorId);
  if (id === "x_thread") {
    return validateXThread(XThreadPayloadSchema.parse(payload));
  }
  if (id === "instagram_carousel") {
    const parsed = PlatformContentPayloadSchema.parse(payload);
    if (parsed.platform !== "instagram") {
      throw new RangeError("instagram_carousel validator requires an instagram payload");
    }
    const res = validatePlatformContent(parsed, options);
    return PlatformValidationReportSchema.parse({ ...res, platform: "instagram_carousel" });
  }
  if (id === "youtube_shorts") {
    const parsed = PlatformContentPayloadSchema.parse(payload);
    if (parsed.platform !== "youtube" || !parsed.isShort) {
      throw new RangeError("youtube_shorts validator requires a youtube payload with isShort=true");
    }
    const res = validatePlatformContent(parsed, options);
    return PlatformValidationReportSchema.parse({ ...res, platform: "youtube_shorts" });
  }
  const parsed = PlatformContentPayloadSchema.parse(payload);
  if (parsed.platform !== id) {
    throw new RangeError(`${id} validator requires a ${id} payload`);
  }
  return validatePlatformContent(parsed, options);
}
