import {
  classifyActionRisk,
  computeActionFingerprint,
  computeKpiProgressRatio,
  isKpiTargetMet,
} from "./goal-risk";
import {
  type CostCallV2Sample,
  CostCallV2SampleSchema,
  type GoalActionEvaluation,
  type GoalDefinition,
  type GoalDefinitionInput,
  GoalDefinitionSchema,
  type GoalEscalationRecord,
  type GoalFailureOutcome,
  type GoalGateFailureEvidence,
  type GoalGateFailureEvidenceInput,
  GoalGateFailureEvidenceSchema,
  type GoalKpiSpec,
  type GoalLedgerCompletionEvidence,
  GoalLedgerCompletionEvidenceSchema,
  type GoalLoopStatus,
  type GoalMeasurement,
  type GoalMeasurementOutcome,
  type GoalProposedAction,
  GoalProposedActionSchema,
  type GoalStatusReport,
  type HighRiskGoalCategory,
  MAX_FAILURE_EVIDENCE_BYTES,
} from "./goal-types";

export { classifyActionRisk, computeKpiProgressRatio, isKpiTargetMet };

const COMPLETED_CARD_STATES: ReadonlySet<string> = new Set([
  "DONE",
  "READY_TO_MERGE",
  "PR_OPEN",
  "MERGED",
]);
const NANODOLLARS_PER_USD = 1_000_000_000;
const MAX_RAW_EXCERPT_SCAN_CHARS = 65_536;
const MAX_SCAN_BOUNDARY_BACKTRACK_CHARS = 512;
const FAILURE_TRUNCATION_SUFFIX = "...[truncated]";
const EMPTY_FAILURE_EXCERPT_PLACEHOLDER = "(no output captured)";
const DEFAULT_FAILURE_GATE_ID = "unknown_gate";
const MAX_GATE_ID_BYTES = 128;
const MAX_RULE_ID_BYTES = 128;
const MAX_FILE_PATH_BYTES = 384;
const MAX_RUN_ID_BYTES = 128;
const MAX_RECORDED_AT_BYTES = 64;
const ISO_TIMESTAMP_RE = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,9})?(?:Z|[+-]\d{2}:\d{2})$/;

const SECRET_KEY_NAMES =
  "(?:api[_-]?key|secret[_-]?access[_-]?key|access[_-]?key|access[_-]?token|refresh[_-]?token|auth[_-]?token|client[_-]?secret|secret[_-]?key|private[_-]?key|webhook[_-]?secret|signing[_-]?secret|password|passwd|pwd|token|secret|authorization|x-api-key|cookie)";
const PEM_PRIVATE_KEY_RE =
  /-----BEGIN [A-Z0-9 ]{0,40}PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z0-9 ]{0,40}PRIVATE KEY-----|$)/gi;
const GITHUB_TOKEN_RE =
  /(?<![A-Za-z0-9_-])(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{16,256}(?![A-Za-z0-9_-])/g;
const GITHUB_FINE_PAT_RE = /(?<![A-Za-z0-9_-])github_pat_[A-Za-z0-9_]{20,256}(?![A-Za-z0-9_-])/g;
const GITLAB_PAT_RE = /(?<![A-Za-z0-9_-])glpat-[A-Za-z0-9_-]{16,256}(?![A-Za-z0-9_-])/g;
const NPM_TOKEN_RE = /(?<![A-Za-z0-9_-])npm_[A-Za-z0-9]{20,256}(?![A-Za-z0-9_-])/g;
const SK_TOKEN_RE =
  /(?<![A-Za-z0-9_-])(?:sk|rk)[-_](?:proj[-_]|ant[-_]|live[-_]|test[-_])?[A-Za-z0-9_-]{16,256}(?![A-Za-z0-9_-])/g;
const XAI_TOKEN_RE = /(?<![A-Za-z0-9_-])xai-[A-Za-z0-9_-]{16,256}(?![A-Za-z0-9_-])/g;
const SLACK_TOKEN_RE = /(?<![A-Za-z0-9_-])xox[baprs]-[A-Za-z0-9-]{10,256}(?![A-Za-z0-9_-])/g;
const AWS_KEY_ID_RE =
  /(?<![A-Za-z0-9_-])(?:AKIA|ASIA|AGPA|AIDA|AROA|AIPA|ANPA|ANVA)[0-9A-Z]{16}(?![A-Za-z0-9_-])/g;
const CHANNEL_TOKEN_RE = /(?<![A-Za-z0-9_-])cdc_[A-Za-z0-9_-]{16,256}(?![A-Za-z0-9_-])/g;
const GOOGLE_API_KEY_RE = /(?<![A-Za-z0-9_-])AIza[0-9A-Za-z_-]{35}(?![A-Za-z0-9_-])/g;
const WEBHOOK_SECRET_RE = /(?<![A-Za-z0-9_-])whsec_[A-Za-z0-9_-]{16,256}(?![A-Za-z0-9_-])/g;
const JWT_TOKEN_RE =
  /(?<![A-Za-z0-9_-])eyJ[A-Za-z0-9_-]{8,512}\.[A-Za-z0-9_-]{8,2048}\.[A-Za-z0-9_-]{8,512}(?![A-Za-z0-9_-])/g;
const AUTH_SCHEME_RE = /\b(Bearer|Basic|Token)\s+[A-Za-z0-9._~+/=-]{8,512}/gi;
const URL_CREDENTIALS_RE = /\b([a-z][a-z0-9+.-]{1,15}:\/\/)([^/\s:@]{1,128}):([^/\s@]{1,256})@/gi;
const QUOTED_SECRET_KV_RE = new RegExp(
  `((?:["']?)(?<![A-Za-z0-9_-])[a-z0-9_-]{0,40}${SECRET_KEY_NAMES}(?:["']?)\\s*[:=]\\s*)(["'])(?:\\\\.|(?!\\2)[^\\\\\\r\\n]){1,512}\\2`,
  "gi",
);
const UNQUOTED_SECRET_KV_RE = new RegExp(
  `((?:["']?)(?<![A-Za-z0-9_-])[a-z0-9_-]{0,40}${SECRET_KEY_NAMES}(?:["']?)\\s*[:=]\\s*)(?!\\[REDACTED\\])([^\\s"',;&}\\]\\)]{1,512})`,
  "gi",
);
const CLI_SECRET_FLAG_RE = new RegExp(
  `((?<![A-Za-z0-9_-])--?[a-z0-9_-]{0,40}${SECRET_KEY_NAMES}\\s+)(?!\\[REDACTED\\])(?:"(?:\\\\.|[^"\\\\\\r\\n]){1,512}"|'(?:\\\\.|[^'\\\\\\r\\n]){1,512}'|[^\\s"',;&}\\]\\)]{1,512})`,
  "gi",
);
const UNICODE_FORMAT_RE = /\p{Cf}/gu;

interface ActiveReservation {
  remainingNanos: number;
  runId?: string;
}

function roundUsd(value: number): number {
  return Math.round(value * 1_000_000) / 1_000_000;
}

function toNanodollars(usd: number): number {
  return Math.round(usd * NANODOLLARS_PER_USD);
}

function fromNanodollars(nanos: number): number {
  return roundUsd(nanos / NANODOLLARS_PER_USD);
}

function isStrictlyBetterKpiValue(kpi: GoalKpiSpec, candidate: number, bestValue: number): boolean {
  if (!Number.isFinite(candidate) || !Number.isFinite(bestValue)) return false;
  const delta = kpi.direction === "minimize" ? bestValue - candidate : candidate - bestValue;
  const span = Math.abs(kpi.targetValue - kpi.baselineValue);
  const minDelta = Math.max(kpi.tolerance, span > 0 ? span * 1e-6 : 1e-9, 1e-9);
  return delta > minDelta;
}

function sliceScanWindow(text: string, maxChars: number): string {
  if (text.length <= maxChars) return text;
  let cut = maxChars;
  const minCut = Math.max(0, cut - MAX_SCAN_BOUNDARY_BACKTRACK_CHARS);
  let foundBoundary = false;
  for (let i = cut - 1; i >= minCut; i -= 1) {
    if (text.charCodeAt(i) <= 0x20) {
      cut = i;
      foundBoundary = true;
      break;
    }
  }
  if (!foundBoundary) {
    cut = minCut;
  }
  if (cut > 0) {
    const code = text.charCodeAt(cut - 1);
    if (code >= 0xd800 && code <= 0xdbff) {
      cut -= 1;
    }
  }
  return text.slice(0, cut);
}

function replaceAnsiWithSentinel(text: string): string {
  let out = "";
  let i = 0;
  while (i < text.length) {
    const code = text.charCodeAt(i);
    if (code === 0x1b && i + 1 < text.length) {
      const next = text.charCodeAt(i + 1);
      if (next === 0x5b) {
        let j = i + 2;
        while (j < text.length) {
          const ch = text.charCodeAt(j);
          if ((ch >= 0x30 && ch <= 0x3f) || (ch >= 0x20 && ch <= 0x2f)) {
            j += 1;
            continue;
          }
          break;
        }
        if (j < text.length) {
          const finalCh = text.charCodeAt(j);
          if (finalCh >= 0x40 && finalCh <= 0x7e) {
            out += "\u0007";
            i = j + 1;
            continue;
          }
        }
        out += "\u0007";
        i += 1;
        continue;
      }
      if (next === 0x5d) {
        i += 2;
        while (i < text.length) {
          const ch = text.charCodeAt(i);
          if (ch === 0x07) {
            i += 1;
            break;
          }
          if (ch === 0x1b && i + 1 < text.length && text.charCodeAt(i + 1) === 0x5c) {
            i += 2;
            break;
          }
          i += 1;
        }
        out += "\u0007";
        continue;
      }
      out += "\u0007";
      i += 1;
      continue;
    }
    out += text.charAt(i);
    i += 1;
  }
  return out;
}

function isValidIsoTimestamp(value: string): boolean {
  return ISO_TIMESTAMP_RE.test(value) && Number.isFinite(Date.parse(value));
}

function stripControlAndAnsiChars(text: string, preserveMultiline: boolean): string {
  const normalized = text.replace(/\r\n?/g, "\n");
  let out = "";
  let i = 0;
  while (i < normalized.length) {
    const code = normalized.charCodeAt(i);
    if (code === 0x1b && i + 1 < normalized.length) {
      const next = normalized.charCodeAt(i + 1);
      if (next === 0x5b) {
        let j = i + 2;
        while (j < normalized.length) {
          const ch = normalized.charCodeAt(j);
          if ((ch >= 0x30 && ch <= 0x3f) || (ch >= 0x20 && ch <= 0x2f)) {
            j += 1;
            continue;
          }
          break;
        }
        if (j < normalized.length) {
          const finalCh = normalized.charCodeAt(j);
          if (finalCh >= 0x40 && finalCh <= 0x7e) {
            i = j + 1;
            continue;
          }
        }
        i += 1;
        continue;
      }
      if (next === 0x5d) {
        i += 2;
        while (i < normalized.length) {
          const ch = normalized.charCodeAt(i);
          if (ch === 0x07) {
            i += 1;
            break;
          }
          if (ch === 0x1b && i + 1 < normalized.length && normalized.charCodeAt(i + 1) === 0x5c) {
            i += 2;
            break;
          }
          i += 1;
        }
        continue;
      }
      i += 1;
      continue;
    }
    if (code === 0x09 || code === 0x0a) {
      out += preserveMultiline ? normalized.charAt(i) : " ";
      i += 1;
      continue;
    }
    if (
      (code >= 0x00 && code <= 0x1f) ||
      (code >= 0x7f && code <= 0x9f) ||
      code === 0x2028 ||
      code === 0x2029
    ) {
      i += 1;
      continue;
    }
    if (code >= 0xd800 && code <= 0xdbff) {
      if (i + 1 < normalized.length) {
        const low = normalized.charCodeAt(i + 1);
        if (low >= 0xdc00 && low <= 0xdfff) {
          out += normalized.slice(i, i + 2);
          i += 2;
          continue;
        }
      }
      i += 1;
      continue;
    }
    if (code >= 0xdc00 && code <= 0xdfff) {
      i += 1;
      continue;
    }
    out += normalized.charAt(i);
    i += 1;
  }
  return out.replace(UNICODE_FORMAT_RE, "");
}

function redactSecrets(text: string): string {
  return text
    .replace(PEM_PRIVATE_KEY_RE, "[REDACTED]")
    .replace(GITHUB_TOKEN_RE, "[REDACTED]")
    .replace(GITHUB_FINE_PAT_RE, "[REDACTED]")
    .replace(GITLAB_PAT_RE, "[REDACTED]")
    .replace(NPM_TOKEN_RE, "[REDACTED]")
    .replace(SK_TOKEN_RE, "[REDACTED]")
    .replace(XAI_TOKEN_RE, "[REDACTED]")
    .replace(SLACK_TOKEN_RE, "[REDACTED]")
    .replace(AWS_KEY_ID_RE, "[REDACTED]")
    .replace(CHANNEL_TOKEN_RE, "[REDACTED]")
    .replace(GOOGLE_API_KEY_RE, "[REDACTED]")
    .replace(WEBHOOK_SECRET_RE, "[REDACTED]")
    .replace(JWT_TOKEN_RE, "[REDACTED]")
    .replace(AUTH_SCHEME_RE, "$1 [REDACTED]")
    .replace(URL_CREDENTIALS_RE, "$1$2:[REDACTED]@")
    .replace(QUOTED_SECRET_KV_RE, "$1$2[REDACTED]$2")
    .replace(UNQUOTED_SECRET_KV_RE, "$1[REDACTED]")
    .replace(CLI_SECRET_FLAG_RE, "$1[REDACTED]");
}

function truncateUtf8Bytes(text: string, maxBytes: number): string {
  if (Buffer.byteLength(text, "utf8") <= maxBytes) return text;
  const codePoints = Array.from(text);
  let lo = 0;
  let hi = codePoints.length;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    const candidate = codePoints.slice(0, mid).join("");
    if (Buffer.byteLength(candidate, "utf8") <= maxBytes) {
      lo = mid;
    } else {
      hi = mid - 1;
    }
  }
  return codePoints.slice(0, lo).join("");
}

function redactAndStrip(raw: string, maxScanChars: number, preserveMultiline: boolean): string {
  const windowed = sliceScanWindow(raw, maxScanChars);
  const passRaw = redactSecrets(windowed);
  const passAnsiSeparated = redactSecrets(replaceAnsiWithSentinel(passRaw));
  const stripped = stripControlAndAnsiChars(passAnsiSeparated, preserveMultiline);
  return redactSecrets(stripped);
}

function sanitizeSingleLineField(raw: string, maxBytes: number): string {
  const cleaned = redactAndStrip(raw, 4096, false).replace(/\s+/g, " ").trim();
  return truncateUtf8Bytes(cleaned, maxBytes).trim();
}

function fitEvidenceToByteBudget(
  evidence: GoalGateFailureEvidence,
  maxBytes: number,
): GoalGateFailureEvidence {
  if (Buffer.byteLength(JSON.stringify(evidence), "utf8") <= maxBytes) {
    return Object.freeze(evidence);
  }
  const codePoints = Array.from(evidence.excerpt);
  let lo = 0;
  let hi = codePoints.length;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    const candidate: GoalGateFailureEvidence = {
      ...evidence,
      excerpt: `${codePoints.slice(0, mid).join("")}${FAILURE_TRUNCATION_SUFFIX}`,
    };
    if (Buffer.byteLength(JSON.stringify(candidate), "utf8") <= maxBytes) {
      lo = mid;
    } else {
      hi = mid - 1;
    }
  }
  const truncatedExcerpt = `${codePoints.slice(0, lo).join("")}${FAILURE_TRUNCATION_SUFFIX}`;
  return Object.freeze({
    ...evidence,
    excerpt: truncatedExcerpt,
  });
}

export function sanitizeGateFailureEvidence(
  rawInput: GoalGateFailureEvidenceInput,
  nowIso: string = new Date().toISOString(),
): GoalGateFailureEvidence {
  const parsed = GoalGateFailureEvidenceSchema.parse(rawInput);
  const cleanedGateId = sanitizeSingleLineField(parsed.gateId, MAX_GATE_ID_BYTES);
  const gateId = cleanedGateId.length > 0 ? cleanedGateId : DEFAULT_FAILURE_GATE_ID;
  const ruleId = parsed.ruleId ? sanitizeSingleLineField(parsed.ruleId, MAX_RULE_ID_BYTES) : "";
  const filePath = parsed.filePath
    ? sanitizeSingleLineField(parsed.filePath, MAX_FILE_PATH_BYTES)
    : "";
  const runId = parsed.runId ? sanitizeSingleLineField(parsed.runId, MAX_RUN_ID_BYTES) : "";
  const recordedAtCandidate = parsed.recordedAt
    ? sanitizeSingleLineField(parsed.recordedAt, MAX_RECORDED_AT_BYTES)
    : "";
  const fallbackNowIso = sanitizeSingleLineField(nowIso, MAX_RECORDED_AT_BYTES);
  const recordedAt = isValidIsoTimestamp(recordedAtCandidate)
    ? recordedAtCandidate
    : fallbackNowIso;

  const cleanedExcerpt = redactAndStrip(parsed.excerpt, MAX_RAW_EXCERPT_SCAN_CHARS, true).trim();
  const excerpt = cleanedExcerpt.length > 0 ? cleanedExcerpt : EMPTY_FAILURE_EXCERPT_PLACEHOLDER;

  const assembled: GoalGateFailureEvidence = {
    gateId,
    ...(ruleId.length > 0 ? { ruleId } : {}),
    ...(filePath.length > 0 ? { filePath } : {}),
    ...(parsed.line !== undefined ? { line: parsed.line } : {}),
    excerpt,
    ...(runId.length > 0 ? { runId } : {}),
    recordedAt,
  };
  return fitEvidenceToByteBudget(assembled, MAX_FAILURE_EVIDENCE_BYTES);
}

export interface GoalAfDispatcher {
  resolveActionPaths(action: GoalProposedAction): Promise<readonly string[]> | readonly string[];
  dispatch(
    action: GoalProposedAction,
  ): Promise<{ readonly accepted: boolean; readonly runId?: string }>;
}

export interface GoalLoopEngineOptions {
  readonly now?: () => number;
}

export class GoalLoopEngine {
  readonly definition: Readonly<GoalDefinition>;
  private readonly now: () => number;
  private readonly maxCostNanos: number;
  private status: GoalLoopStatus = "running";
  private currentValue: number;
  private bestVerifiedValue: number;
  private iterationsCompleted = 0;
  private dispatchesCount = 0;
  private consecutiveFailures = 0;
  private circuitBreakerTripSeq = 0;
  private lastFailureEvidence: GoalGateFailureEvidence | null = null;
  private spentCostNanos = 0;
  private nextReservationSeq = 1;
  private readonly recordedCallIds = new Set<string>();
  private readonly dispatchedRunIds = new Set<string>();
  private readonly consumedVerifiedRunIds = new Set<string>();
  private readonly failedRunIds = new Set<string>();
  private readonly activeReservations = new Map<string, ActiveReservation>();
  private readonly measurements: GoalMeasurement[] = [];
  private readonly pendingEscalations = new Map<string, GoalEscalationRecord>();
  private readonly pendingEscalationFingerprints = new Map<string, string>();
  private readonly approvedActionFingerprints = new Map<string, string>();
  private readonly circuitBreakerEscalationIds = new Set<string>();

  constructor(definition: GoalDefinitionInput, opts: GoalLoopEngineOptions = {}) {
    this.definition = Object.freeze(GoalDefinitionSchema.parse(definition));
    this.now = opts.now ?? Date.now;
    this.maxCostNanos = toNanodollars(this.definition.budget.maxCostUsd);
    this.currentValue = this.definition.kpi.baselineValue;
    this.bestVerifiedValue = this.definition.kpi.baselineValue;
  }

  getStatus(): GoalLoopStatus {
    return this.status;
  }

  getConsecutiveFailures(): number {
    return this.consecutiveFailures;
  }

  getLastFailureEvidence(): GoalGateFailureEvidence | null {
    return this.lastFailureEvidence;
  }

  getSpentCostUsd(): number {
    return fromNanodollars(this.spentCostNanos);
  }

  getReservedCostUsd(): number {
    return fromNanodollars(this.getReservedCostNanos());
  }

  getRemainingBudgetUsd(): number {
    const remainingNanos = Math.max(
      0,
      this.maxCostNanos - this.spentCostNanos - this.getReservedCostNanos(),
    );
    return fromNanodollars(remainingNanos);
  }

  releaseRunReservation(runId: string): number {
    let released = 0;
    for (const [key, reservation] of this.activeReservations.entries()) {
      if (reservation.runId === runId) {
        this.activeReservations.delete(key);
        released += 1;
      }
    }
    return released;
  }

  recordCostCall(sample: CostCallV2Sample): {
    readonly accepted: boolean;
    readonly spentCostUsd: number;
    readonly remainingBudgetUsd: number;
    readonly budgetExhausted: boolean;
  } {
    const validated = CostCallV2SampleSchema.parse(sample);
    if (this.recordedCallIds.has(validated.callId)) {
      return {
        accepted: false,
        spentCostUsd: this.getSpentCostUsd(),
        remainingBudgetUsd: this.getRemainingBudgetUsd(),
        budgetExhausted: this.spentCostNanos >= this.maxCostNanos,
      };
    }
    this.recordedCallIds.add(validated.callId);
    const deltaNanos = toNanodollars(validated.costUsd);
    this.spentCostNanos += deltaNanos;
    this.settleReservationsForCost(validated.runId, deltaNanos);
    const exhausted = this.spentCostNanos >= this.maxCostNanos;
    if (exhausted && this.status !== "achieved" && this.status !== "stopped") {
      this.status = "budget_exhausted";
    }
    return {
      accepted: true,
      spentCostUsd: this.getSpentCostUsd(),
      remainingBudgetUsd: this.getRemainingBudgetUsd(),
      budgetExhausted: exhausted,
    };
  }

  recordFailure(input: GoalGateFailureEvidenceInput): GoalFailureOutcome {
    const nowIso = new Date(this.now()).toISOString();
    const parsedInput = GoalGateFailureEvidenceSchema.parse(input);
    const rawRunId = parsedInput.runId?.trim();
    const sanitized = sanitizeGateFailureEvidence(parsedInput, nowIso);
    const maxConsecutiveFailures = this.definition.budget.maxConsecutiveFailures;

    if (this.status === "achieved") {
      return {
        status: this.status,
        circuitBreakerTripped: false,
        consecutiveFailures: this.consecutiveFailures,
        maxConsecutiveFailures,
        reasonCode: "goal_already_achieved",
        lastFailureEvidence: this.lastFailureEvidence,
      };
    }

    if (this.status === "stopped") {
      return {
        status: this.status,
        circuitBreakerTripped: false,
        consecutiveFailures: this.consecutiveFailures,
        maxConsecutiveFailures,
        reasonCode: "goal_stopped",
        lastFailureEvidence: this.lastFailureEvidence,
      };
    }

    if (this.status === "budget_exhausted") {
      if (rawRunId) {
        this.releaseRunReservation(rawRunId);
      }
      return {
        status: this.status,
        circuitBreakerTripped: false,
        consecutiveFailures: this.consecutiveFailures,
        maxConsecutiveFailures,
        reasonCode: "budget_cap_exceeded",
        lastFailureEvidence: this.lastFailureEvidence,
      };
    }

    if (rawRunId) {
      this.releaseRunReservation(rawRunId);
      this.failedRunIds.add(rawRunId);
    }

    const existingCb = this.getActiveCircuitBreakerEscalation();
    if (existingCb !== undefined) {
      return {
        status: this.status,
        circuitBreakerTripped: true,
        consecutiveFailures: this.consecutiveFailures,
        maxConsecutiveFailures,
        reasonCode: "consecutive_failure_cap",
        lastFailureEvidence: this.lastFailureEvidence,
        escalation: existingCb,
      };
    }

    this.lastFailureEvidence = sanitized;
    this.consecutiveFailures += 1;

    if (this.consecutiveFailures >= maxConsecutiveFailures) {
      this.status = "needs_you";
      this.circuitBreakerTripSeq += 1;
      const actionId = `circuit_breaker_${this.circuitBreakerTripSeq}`;
      const escalation: GoalEscalationRecord = Object.freeze({
        actionId,
        summary: `Circuit breaker tripped after ${this.consecutiveFailures} consecutive gate failures (last gate: ${sanitized.gateId})`,
        riskCategory: "consecutive_failure_cap",
        reasonCode: "consecutive_failure_cap",
        triggeredByPaths: Object.freeze(sanitized.filePath ? [sanitized.filePath] : []),
        cardState: "NEEDS_YOU",
        escalatedAt: nowIso,
        failureEvidence: sanitized,
      });
      this.pendingEscalations.set(actionId, escalation);
      this.circuitBreakerEscalationIds.add(actionId);
      return {
        status: this.status,
        circuitBreakerTripped: true,
        consecutiveFailures: this.consecutiveFailures,
        maxConsecutiveFailures,
        reasonCode: "consecutive_failure_cap",
        lastFailureEvidence: this.lastFailureEvidence,
        escalation,
      };
    }

    return {
      status: this.status,
      circuitBreakerTripped: false,
      consecutiveFailures: this.consecutiveFailures,
      maxConsecutiveFailures,
      reasonCode: "failure_recorded",
      lastFailureEvidence: this.lastFailureEvidence,
    };
  }

  recordMeasurement(input: {
    readonly value: number;
    readonly measuredAt?: string;
    readonly note?: string;
    readonly completionEvidence?: GoalLedgerCompletionEvidence;
  }): GoalMeasurementOutcome {
    if (!Number.isFinite(input.value)) {
      throw new Error("Goal KPI measurement value must be a finite number");
    }
    const evidence = input.completionEvidence
      ? GoalLedgerCompletionEvidenceSchema.parse(input.completionEvidence)
      : undefined;
    const kpiMet = isKpiTargetMet(this.definition.kpi, input.value);
    const progressRatio = computeKpiProgressRatio(this.definition.kpi, input.value);
    const completionVerified =
      evidence !== undefined &&
      evidence.hasRunDoneEvent === true &&
      COMPLETED_CARD_STATES.has(evidence.cardState) &&
      this.dispatchedRunIds.has(evidence.runId) &&
      !this.consumedVerifiedRunIds.has(evidence.runId) &&
      !this.failedRunIds.has(evidence.runId);

    if (completionVerified && evidence) {
      this.releaseRunReservation(evidence.runId);
    }

    if (this.status === "achieved") {
      return {
        status: this.status,
        kpiMet: true,
        progressRatio: 1,
        completionVerified: true,
        reasonCode: "goal_already_achieved",
      };
    }

    if (this.status === "stopped") {
      return {
        status: this.status,
        kpiMet,
        progressRatio,
        completionVerified,
        reasonCode: "goal_stopped",
      };
    }

    if (this.status === "budget_exhausted") {
      return {
        status: this.status,
        kpiMet,
        progressRatio,
        completionVerified,
        reasonCode: "budget_cap_exceeded",
      };
    }

    const measuredAt = input.measuredAt ?? new Date(this.now()).toISOString();
    this.measurements.push(
      Object.freeze({
        value: input.value,
        measuredAt,
        ...(input.note ? { note: input.note } : {}),
        ...(evidence ? { completionEvidence: evidence } : {}),
      }),
    );
    this.currentValue = input.value;
    this.iterationsCompleted += 1;

    if (this.status === "needs_you" || this.pendingEscalations.size > 0) {
      return {
        status: this.status,
        kpiMet,
        progressRatio,
        completionVerified,
        reasonCode:
          this.getActiveCircuitBreakerEscalation() !== undefined
            ? "consecutive_failure_cap"
            : "pending_escalation_unresolved",
      };
    }

    if (completionVerified && evidence) {
      this.consumedVerifiedRunIds.add(evidence.runId);
      const madeProgress =
        kpiMet ||
        isStrictlyBetterKpiValue(this.definition.kpi, input.value, this.bestVerifiedValue);
      if (madeProgress) {
        this.consecutiveFailures = 0;
        this.bestVerifiedValue = input.value;
      }
    }

    if (kpiMet) {
      if (!completionVerified) {
        return {
          status: this.status,
          kpiMet: true,
          progressRatio,
          completionVerified: false,
          reasonCode: "unverified_run_completion",
        };
      }
      this.consecutiveFailures = 0;
      this.status = "achieved";
      return {
        status: this.status,
        kpiMet: true,
        progressRatio: 1,
        completionVerified: true,
        reasonCode: "kpi_target_achieved",
      };
    }

    if (this.iterationsCompleted >= this.definition.budget.maxIterations) {
      this.status = "budget_exhausted";
      return {
        status: this.status,
        kpiMet: false,
        progressRatio,
        completionVerified,
        reasonCode: "max_iterations_reached",
      };
    }

    return {
      status: this.status,
      kpiMet: false,
      progressRatio,
      completionVerified,
      reasonCode: "iteration_recorded",
    };
  }

  evaluateAction(rawAction: GoalProposedAction): GoalActionEvaluation {
    const action = GoalProposedActionSchema.parse(rawAction);
    const spentUsd = this.getSpentCostUsd();
    const remaining = this.getRemainingBudgetUsd();
    const kpiMet = this.status === "achieved";

    if (kpiMet) {
      return {
        decision: "goal_achieved",
        reasonCode: "goal_already_achieved",
        reason: "Goal KPI target has already been verified and achieved",
        escalationState: "NONE",
        effectiveRiskCategory: action.riskCategory,
        spentCostUsd: spentUsd,
        remainingBudgetUsd: remaining,
        kpiMet: true,
      };
    }

    if (this.status === "stopped") {
      return {
        decision: "stopped",
        reasonCode: "goal_stopped",
        reason: "Goal loop has been stopped and cannot execute further actions",
        escalationState: "NONE",
        effectiveRiskCategory: action.riskCategory,
        spentCostUsd: spentUsd,
        remainingBudgetUsd: remaining,
        kpiMet: false,
      };
    }

    if (this.status === "needs_you" || this.pendingEscalations.size > 0) {
      const circuitBreakerActive = this.getActiveCircuitBreakerEscalation() !== undefined;
      return {
        decision: "needs_you",
        reasonCode: circuitBreakerActive
          ? "consecutive_failure_cap"
          : "pending_escalation_unresolved",
        reason: circuitBreakerActive
          ? `Circuit breaker tripped after ${this.consecutiveFailures} consecutive failures (cap ${this.definition.budget.maxConsecutiveFailures}); resolve NEEDS_YOU escalation before continuing`
          : "Resolve pending NEEDS_YOU escalations before continuing automated steps",
        escalationState: "NEEDS_YOU",
        effectiveRiskCategory: action.riskCategory,
        spentCostUsd: spentUsd,
        remainingBudgetUsd: remaining,
        kpiMet: false,
      };
    }

    const usedIterations = Math.max(this.iterationsCompleted, this.dispatchesCount);
    if (usedIterations >= this.definition.budget.maxIterations) {
      return {
        decision: "halt_budget",
        reasonCode: "max_iterations_reached",
        reason: `Iteration count ${usedIterations} reached cap ${this.definition.budget.maxIterations}`,
        escalationState: "NEEDS_YOU",
        effectiveRiskCategory: action.riskCategory,
        spentCostUsd: spentUsd,
        remainingBudgetUsd: remaining,
        kpiMet: false,
      };
    }

    const committedNanos = this.spentCostNanos + this.getReservedCostNanos();
    const projectedNanos = committedNanos + toNanodollars(action.estimatedCostUsd);
    if (
      this.status === "budget_exhausted" ||
      committedNanos >= this.maxCostNanos ||
      projectedNanos > this.maxCostNanos
    ) {
      const projectedSpend = fromNanodollars(projectedNanos);
      return {
        decision: "halt_budget",
        reasonCode: "budget_cap_exceeded",
        reason: `Projected spend $${projectedSpend.toFixed(4)} exceeds cap $${this.definition.budget.maxCostUsd.toFixed(4)}`,
        escalationState: "NEEDS_YOU",
        effectiveRiskCategory: action.riskCategory,
        spentCostUsd: spentUsd,
        remainingBudgetUsd: remaining,
        kpiMet: false,
      };
    }

    const isForeignAbort =
      action.afOp === "abort-run" && (!action.runId || !this.dispatchedRunIds.has(action.runId));
    const risk = classifyActionRisk(action);
    const requiresApproval = isForeignAbort || risk.isHighRisk;

    if (requiresApproval) {
      const effectiveCategory = isForeignAbort ? "security_boundary" : risk.effectiveCategory;
      const approvedFingerprint = this.approvedActionFingerprints.get(action.id);
      if (approvedFingerprint && approvedFingerprint === computeActionFingerprint(action)) {
        return {
          decision: "auto_execute",
          reasonCode: "human_approved_escalation",
          reason: `Previously approved high-risk action (${effectiveCategory}) authorized for single execution`,
          escalationState: "NONE",
          effectiveRiskCategory: effectiveCategory,
          spentCostUsd: spentUsd,
          remainingBudgetUsd: remaining,
          kpiMet: false,
        };
      }
      const reasonCode = isForeignAbort
        ? "foreign_run_abort"
        : risk.unknownPaths
          ? "unknown_action_paths"
          : `high_risk_${risk.effectiveCategory}`;
      const reason = isForeignAbort
        ? `Aborting foreign run (${action.runId ?? "unknown"}) not dispatched by this goal requires human approval in NEEDS_YOU`
        : risk.unknownPaths
          ? "Action with empty or unknown target paths requires human approval in NEEDS_YOU"
          : `High-risk action (${risk.effectiveCategory}) requires human approval in NEEDS_YOU`;
      return {
        decision: "needs_you",
        reasonCode,
        reason,
        escalationState: "NEEDS_YOU",
        effectiveRiskCategory: effectiveCategory,
        spentCostUsd: spentUsd,
        remainingBudgetUsd: remaining,
        kpiMet: false,
      };
    }

    return {
      decision: "auto_execute",
      reasonCode: "low_risk_within_budget",
      reason: `Low-risk action (${action.riskCategory}) approved within budget cap`,
      escalationState: "NONE",
      effectiveRiskCategory: risk.effectiveCategory,
      spentCostUsd: spentUsd,
      remainingBudgetUsd: remaining,
      kpiMet: false,
    };
  }

  async stepAction(
    rawAction: GoalProposedAction,
    dispatcher: GoalAfDispatcher,
  ): Promise<{
    readonly evaluation: GoalActionEvaluation;
    readonly dispatched: boolean;
    readonly runId?: string;
  }> {
    const parsedAction = GoalProposedActionSchema.parse(rawAction);
    const resolvedPaths = await dispatcher.resolveActionPaths(parsedAction);
    const mergedPaths = Array.from(new Set([...parsedAction.touchesPaths, ...resolvedPaths]));
    const effectiveAction = GoalProposedActionSchema.parse({
      ...parsedAction,
      touchesPaths: mergedPaths,
    });

    const evaluation = this.evaluateAction(effectiveAction);
    if (evaluation.decision === "halt_budget") {
      if (this.status !== "achieved" && this.status !== "stopped") {
        this.status = "budget_exhausted";
      }
      return { evaluation, dispatched: false };
    }
    if (evaluation.decision === "needs_you") {
      if (
        evaluation.reasonCode !== "pending_escalation_unresolved" &&
        evaluation.reasonCode !== "consecutive_failure_cap"
      ) {
        const risk = classifyActionRisk(effectiveAction);
        this.status = "needs_you";
        const escalation: GoalEscalationRecord = Object.freeze({
          actionId: effectiveAction.id,
          summary: effectiveAction.summary,
          riskCategory: evaluation.effectiveRiskCategory as HighRiskGoalCategory,
          reasonCode: evaluation.reasonCode,
          triggeredByPaths: risk.triggeredPaths,
          cardState: "NEEDS_YOU",
          escalatedAt: new Date(this.now()).toISOString(),
        });
        this.pendingEscalations.set(effectiveAction.id, escalation);
        this.pendingEscalationFingerprints.set(
          effectiveAction.id,
          computeActionFingerprint(effectiveAction),
        );
      }
      return { evaluation, dispatched: false };
    }
    if (evaluation.decision !== "auto_execute") {
      return { evaluation, dispatched: false };
    }

    const usedApprovalFingerprint =
      evaluation.reasonCode === "human_approved_escalation"
        ? this.approvedActionFingerprints.get(effectiveAction.id)
        : undefined;
    if (usedApprovalFingerprint !== undefined) {
      this.approvedActionFingerprints.delete(effectiveAction.id);
    }

    const reservationKey = `res_${this.nextReservationSeq}`;
    this.nextReservationSeq += 1;
    const reservation: ActiveReservation = {
      remainingNanos: toNanodollars(effectiveAction.estimatedCostUsd),
    };
    this.activeReservations.set(reservationKey, reservation);
    this.dispatchesCount += 1;

    let result: { readonly accepted: boolean; readonly runId?: string };
    try {
      result = await dispatcher.dispatch(effectiveAction);
    } catch (err) {
      this.activeReservations.delete(reservationKey);
      this.dispatchesCount -= 1;
      if (usedApprovalFingerprint !== undefined) {
        this.approvedActionFingerprints.set(effectiveAction.id, usedApprovalFingerprint);
      }
      throw err;
    }

    if (!result.accepted) {
      this.activeReservations.delete(reservationKey);
      this.dispatchesCount -= 1;
      if (usedApprovalFingerprint !== undefined) {
        this.approvedActionFingerprints.set(effectiveAction.id, usedApprovalFingerprint);
      }
      return { evaluation, dispatched: false };
    }

    if (effectiveAction.afOp === "abort-run" && effectiveAction.runId) {
      this.activeReservations.delete(reservationKey);
      this.releaseRunReservation(effectiveAction.runId);
    } else if (result.runId) {
      this.dispatchedRunIds.add(result.runId);
      reservation.runId = result.runId;
    }

    return {
      evaluation,
      dispatched: true,
      ...(result.runId ? { runId: result.runId } : {}),
    };
  }

  resolveEscalation(actionId: string, resolution: "approved" | "rejected"): boolean {
    if (!this.pendingEscalations.delete(actionId)) return false;
    const isCircuitBreaker = this.circuitBreakerEscalationIds.delete(actionId);
    const fingerprint = this.pendingEscalationFingerprints.get(actionId);
    this.pendingEscalationFingerprints.delete(actionId);
    if (resolution === "rejected") {
      this.approvedActionFingerprints.delete(actionId);
      if (this.status !== "achieved") {
        this.status = "stopped";
      }
      return true;
    }
    if (isCircuitBreaker) {
      this.consecutiveFailures = 0;
    }
    if (fingerprint) {
      this.approvedActionFingerprints.set(actionId, fingerprint);
    }
    if (this.pendingEscalations.size === 0 && this.status === "needs_you") {
      this.status = "running";
    }
    return true;
  }

  stop(): void {
    if (this.status !== "achieved") {
      this.status = "stopped";
    }
  }

  buildStatusReport(nowIso = new Date(this.now()).toISOString()): GoalStatusReport {
    const spentCostUsd = this.getSpentCostUsd();
    const reservedCostUsd = this.getReservedCostUsd();
    const remainingCostUsd = this.getRemainingBudgetUsd();
    const ratioUsed =
      this.maxCostNanos > 0 ? Math.min(1, roundUsd(this.spentCostNanos / this.maxCostNanos)) : 1;
    const warningTriggered = ratioUsed >= this.definition.budget.warnAtRatio;
    const exhausted = this.spentCostNanos >= this.maxCostNanos;
    const progressRatio = computeKpiProgressRatio(this.definition.kpi, this.currentValue);
    const met = this.status === "achieved";
    const pendingEscalations = Object.freeze([...this.pendingEscalations.values()]);
    const recentMeasurements = Object.freeze(this.measurements.slice(-5));

    const lines = [
      `Goal: ${this.definition.title} (${this.definition.id})`,
      `Status: ${this.status.toUpperCase()}`,
      `KPI (${this.definition.kpi.name}): ${this.currentValue} ${this.definition.kpi.unit} (baseline ${this.definition.kpi.baselineValue}, target ${this.definition.kpi.direction} ${this.definition.kpi.targetValue}, progress ${Math.round(progressRatio * 100)}%)`,
      `Budget: $${spentCostUsd.toFixed(4)} / $${this.definition.budget.maxCostUsd.toFixed(4)} (${Math.round(ratioUsed * 100)}% used, ${this.recordedCallIds.size} cost.call v2 records)`,
      `Iterations: ${this.iterationsCompleted} / ${this.definition.budget.maxIterations}`,
      `Consecutive failures: ${this.consecutiveFailures} / ${this.definition.budget.maxConsecutiveFailures}`,
      `Pending NEEDS_YOU escalations: ${pendingEscalations.length}`,
    ];
    if (this.lastFailureEvidence) {
      const locParts = [
        this.lastFailureEvidence.gateId,
        ...(this.lastFailureEvidence.ruleId ? [this.lastFailureEvidence.ruleId] : []),
        ...(this.lastFailureEvidence.filePath
          ? [
              this.lastFailureEvidence.line !== undefined
                ? `${this.lastFailureEvidence.filePath}:${this.lastFailureEvidence.line}`
                : this.lastFailureEvidence.filePath,
            ]
          : []),
      ];
      const compactExcerpt = this.lastFailureEvidence.excerpt.replace(/\s+/g, " ").trim();
      lines.push(`Last failure (${locParts.join(" | ")}): ${compactExcerpt}`);
    }

    return Object.freeze({
      goalId: this.definition.id,
      projectId: this.definition.projectId,
      title: this.definition.title,
      status: this.status,
      generatedAt: nowIso,
      kpi: Object.freeze({
        name: this.definition.kpi.name,
        unit: this.definition.kpi.unit,
        direction: this.definition.kpi.direction,
        baselineValue: this.definition.kpi.baselineValue,
        targetValue: this.definition.kpi.targetValue,
        currentValue: this.currentValue,
        progressRatio,
        met,
      }),
      budget: Object.freeze({
        spentCostUsd,
        reservedCostUsd,
        maxCostUsd: this.definition.budget.maxCostUsd,
        remainingCostUsd,
        ratioUsed,
        warningTriggered,
        exhausted,
        costCallCount: this.recordedCallIds.size,
      }),
      iterationsCompleted: this.iterationsCompleted,
      dispatchesCount: this.dispatchesCount,
      maxIterations: this.definition.budget.maxIterations,
      consecutiveFailures: this.consecutiveFailures,
      maxConsecutiveFailures: this.definition.budget.maxConsecutiveFailures,
      lastFailureEvidence: this.lastFailureEvidence,
      pendingEscalations,
      recentMeasurements,
      markdownSummary: lines.join("\n"),
    });
  }

  private getActiveCircuitBreakerEscalation(): GoalEscalationRecord | undefined {
    for (const actionId of this.circuitBreakerEscalationIds) {
      const record = this.pendingEscalations.get(actionId);
      if (record) return record;
    }
    return undefined;
  }

  private getReservedCostNanos(): number {
    let sum = 0;
    for (const reservation of this.activeReservations.values()) {
      sum += reservation.remainingNanos;
    }
    return sum;
  }

  private settleReservationsForCost(runId: string | undefined, costNanos: number): void {
    let remainingToSettle = costNanos;
    if (remainingToSettle <= 0) return;
    if (runId) {
      for (const [key, reservation] of this.activeReservations.entries()) {
        if (reservation.runId !== runId) continue;
        const deducted = Math.min(reservation.remainingNanos, remainingToSettle);
        reservation.remainingNanos -= deducted;
        remainingToSettle -= deducted;
        if (reservation.remainingNanos <= 0) {
          this.activeReservations.delete(key);
        }
        if (remainingToSettle <= 0) return;
      }
      return;
    }
    for (const [key, reservation] of this.activeReservations.entries()) {
      if (reservation.runId !== undefined) continue;
      const deducted = Math.min(reservation.remainingNanos, remainingToSettle);
      reservation.remainingNanos -= deducted;
      remainingToSettle -= deducted;
      if (reservation.remainingNanos <= 0) {
        this.activeReservations.delete(key);
      }
      if (remainingToSettle <= 0) return;
    }
  }
}
