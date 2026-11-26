import type { DatabaseSync } from "node:sqlite";
import { z } from "zod";
import { computeAfRunArtifactSha256 } from "../af-delegation/af-delegation";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";
import {
  AfRunReceiptPayloadSchema,
  type ArtifactVault,
  type ArtifactVaultBlob,
  computeSealedSha256,
  createDefaultValidatorRegistry,
  DEFAULT_SIGNOFF_REQUIRED,
  DESK_ONLY_DELIVERABLE_TYPES,
  type DeliverableType,
  DeliverableTypeSchema,
  type DeliverableValidatorRegistry,
  EmailDraftPayloadSchema,
  ImageSetPayloadSchema,
  MediaProbePayloadSchema,
  type ReceiptState,
  ReceiptTamperError,
  resolveMediaVaultHeaderAndSha,
  sha256Hex,
  type ValidatorResult,
} from "../receipts/receipt-validators";
import {
  BotRunEventLog,
  type BotRunEventRecord,
  type EventChainVerificationResult,
  ensureBotRunEventsSchema,
  GENESIS_EVENT_SHA256,
} from "./event-log";

export const BOT_RUN_DOMAINS = [
  "research",
  "browser_ops",
  "studio",
  "inbox",
  "calendar",
  "finance",
  "crm",
  "hardware",
  "custom",
] as const;

export type BotRunDomain = (typeof BOT_RUN_DOMAINS)[number];
export const BotRunDomainSchema = z.enum(BOT_RUN_DOMAINS);

export const BOT_RUN_STATES = [
  "QUEUED",
  "PRECHECK",
  "QUIET_SKIP",
  "RUNNING",
  "WAITING_APPROVAL",
  "WAITING_HUMAN_WALL",
  "WAITING_DELEGATION",
  "VERIFYING",
  "AWAITING_SIGNOFF",
  "DONE",
  "NEEDS_YOU",
  "FAILED",
  "CANCELLED",
  "ESTOPPED",
] as const;

export type BotRunState = (typeof BOT_RUN_STATES)[number];

export const TERMINAL_BOT_RUN_STATES: ReadonlySet<BotRunState> = new Set([
  "QUIET_SKIP",
  "DONE",
  "FAILED",
  "CANCELLED",
  "ESTOPPED",
]);

export const BOT_STEP_KINDS = [
  "llm_turn",
  "tool",
  "precheck",
  "validate",
  "af_delegate",
  "wait",
] as const;

export type BotStepKind = (typeof BOT_STEP_KINDS)[number];

export const BOT_STEP_STATES = [
  "planned",
  "gated",
  "executing",
  "succeeded",
  "failed",
  "uncertain",
  "skipped",
  "blocked_wall",
] as const;

export type BotStepState = (typeof BOT_STEP_STATES)[number];

const FINISHED_STEP_STATES: ReadonlySet<BotStepState> = new Set(["succeeded", "failed", "skipped"]);

const SIDE_EFFECT_ACTION_CLASSES: ReadonlySet<string> = new Set([
  "send",
  "financial",
  "destructive",
  "credential_fill",
  "af_delegate",
  "bot_contact",
]);

export function isSideEffectActionClass(actionClass: string | null | undefined): boolean {
  if (!actionClass) return false;
  const normalized = actionClass.trim().toLowerCase();
  if (normalized.length === 0) return false;
  const base = normalized.split(":")[0] ?? normalized;
  return base.startsWith("write_") || SIDE_EFFECT_ACTION_CLASSES.has(base);
}

export function isSideEffectStep(kind: BotStepKind, actionClass?: string | null): boolean {
  return kind === "af_delegate" || isSideEffectActionClass(actionClass);
}

export type RuntimeApprovalActionClass =
  | "deliverable_signoff"
  | "resume_run"
  | "needs_you_resume"
  | "uncertain_step_reconcile";

export interface ApprovalConsumeRequest {
  readonly approvalId: string;
  readonly botId: string;
  readonly runId: string;
  readonly actionClass: RuntimeApprovalActionClass;
  readonly payloadSha256: string;
  readonly policyEpoch: number;
  readonly nowMs: number;
}

export type ApprovalConsumeResult =
  | { readonly consumed: true }
  | { readonly consumed: false; readonly reason: string };

export interface ApprovalConsumePort {
  consume(input: ApprovalConsumeRequest): ApprovalConsumeResult;
}

export class ApprovalRejectedError extends Error {
  readonly approvalId: string;
  readonly reason: string;

  constructor(approvalId: string, reason: string) {
    super(`Approval '${approvalId}' rejected: ${reason}`);
    this.name = "ApprovalRejectedError";
    this.approvalId = approvalId;
    this.reason = reason;
  }
}

export function computeNeedsYouResumePayloadSha256(input: {
  readonly runId: string;
  readonly to: "RUNNING" | "AWAITING_SIGNOFF";
  readonly lastEventSeq: number;
  readonly lastEventSha256: string;
}): string {
  return sha256Hex(
    JSON.stringify([
      "needs_you_resume",
      input.runId,
      input.to,
      input.lastEventSeq,
      input.lastEventSha256,
    ]),
  );
}

export function computeUncertainStepReconcilePayloadSha256(input: {
  readonly runId: string;
  readonly stepId: string;
  readonly outcome: "succeeded" | "failed" | "skipped";
}): string {
  return sha256Hex(
    JSON.stringify(["uncertain_step_reconcile", input.runId, input.stepId, input.outcome]),
  );
}

let nextSavepointSeq = 0;
const activeTxPostCommitHooks = new WeakMap<DatabaseSync, Array<() => void>>();

export function registerPostCommitHook(db: DatabaseSync, hook: () => void): boolean {
  const hooks = activeTxPostCommitHooks.get(db);
  if (!hooks) return false;
  hooks.push(hook);
  return true;
}

export function runInSavepointTx<T>(db: DatabaseSync, fn: () => T): T {
  if (!db.isTransaction) {
    const postCommitHooks: Array<() => void> = [];
    db.exec("BEGIN IMMEDIATE;");
    let result: T;
    try {
      activeTxPostCommitHooks.set(db, postCommitHooks);
      result = fn();
      db.exec("COMMIT;");
    } catch (err) {
      if (db.isTransaction) {
        try {
          db.exec("ROLLBACK;");
        } catch (rbErr) {
          console.error("Failed to rollback SQLite transaction", rbErr);
        }
      }
      throw err;
    } finally {
      activeTxPostCommitHooks.delete(db);
    }
    for (const hook of postCommitHooks) {
      try {
        hook();
      } catch (hookErr) {
        console.error("Post-commit hook failed", hookErr);
      }
    }
    return result;
  }
  nextSavepointSeq += 1;
  const sp = `af_bot_sp_${nextSavepointSeq}`;
  const parentHooks = activeTxPostCommitHooks.get(db);
  const localHooks: Array<() => void> = [];
  db.exec(`SAVEPOINT ${sp};`);
  try {
    if (parentHooks) {
      activeTxPostCommitHooks.set(db, localHooks);
    }
    const result = fn();
    db.exec(`RELEASE SAVEPOINT ${sp};`);
    if (parentHooks) {
      parentHooks.push(...localHooks);
    }
    return result;
  } catch (err) {
    try {
      db.exec(`ROLLBACK TO SAVEPOINT ${sp};`);
      db.exec(`RELEASE SAVEPOINT ${sp};`);
    } catch (rbErr) {
      console.error(`Failed to rollback savepoint ${sp}`, rbErr);
    }
    throw err;
  } finally {
    if (parentHooks) {
      activeTxPostCommitHooks.set(db, parentHooks);
    }
  }
}

export type DeliverableIssuer = "bot" | "desk";

export const DEFAULT_RUNTIME_MAX_CONSECUTIVE_FAILURES = 3;
export const MAX_RUNTIME_FAILURE_EVIDENCE_BYTES = 2048;

export const ALLOWED_RUN_TRANSITIONS: Readonly<Record<BotRunState, readonly BotRunState[]>> =
  Object.freeze({
    QUEUED: ["PRECHECK", "RUNNING", "NEEDS_YOU", "FAILED", "CANCELLED", "ESTOPPED"],
    PRECHECK: ["QUIET_SKIP", "RUNNING", "NEEDS_YOU", "FAILED", "CANCELLED", "ESTOPPED"],
    QUIET_SKIP: [],
    RUNNING: [
      "WAITING_APPROVAL",
      "WAITING_HUMAN_WALL",
      "WAITING_DELEGATION",
      "VERIFYING",
      "NEEDS_YOU",
      "FAILED",
      "CANCELLED",
      "ESTOPPED",
    ],
    WAITING_APPROVAL: ["RUNNING", "NEEDS_YOU", "FAILED", "CANCELLED", "ESTOPPED"],
    WAITING_HUMAN_WALL: ["RUNNING", "NEEDS_YOU", "FAILED", "CANCELLED", "ESTOPPED"],
    WAITING_DELEGATION: ["RUNNING", "NEEDS_YOU", "FAILED", "CANCELLED", "ESTOPPED"],
    VERIFYING: [
      "AWAITING_SIGNOFF",
      "DONE",
      "RUNNING",
      "NEEDS_YOU",
      "FAILED",
      "CANCELLED",
      "ESTOPPED",
    ],
    AWAITING_SIGNOFF: ["DONE", "RUNNING", "NEEDS_YOU", "FAILED", "CANCELLED", "ESTOPPED"],
    DONE: [],
    NEEDS_YOU: ["RUNNING", "AWAITING_SIGNOFF", "FAILED", "CANCELLED", "ESTOPPED"],
    FAILED: [],
    CANCELLED: [],
    ESTOPPED: [],
  });

export function canTransitionRunState(from: BotRunState, to: BotRunState): boolean {
  return ALLOWED_RUN_TRANSITIONS[from].includes(to);
}

export class InvalidRunTransitionError extends Error {
  readonly from: BotRunState;
  readonly to: BotRunState;

  constructor(from: BotRunState, to: BotRunState, detail?: string) {
    super(
      detail
        ? `Invalid BotRun transition ${from} -> ${to}: ${detail}`
        : `Invalid BotRun transition ${from} -> ${to}`,
    );
    this.name = "InvalidRunTransitionError";
    this.from = from;
    this.to = to;
  }
}

export class DoneGuardViolationError extends Error {
  readonly reasons: readonly string[];

  constructor(reasons: readonly string[]) {
    super(`Cannot transition BotRun to DONE: ${reasons.join("; ")}`);
    this.name = "DoneGuardViolationError";
    this.reasons = reasons;
  }
}

export const CreateBotRunInputSchema = z.object({
  runId: z.string().trim().min(1).max(128),
  botId: z.string().trim().min(1).max(128),
  domain: BotRunDomainSchema,
  parentRunId: z.string().trim().min(1).max(128).optional(),
  chainId: z.string().trim().min(1).max(128),
  routineId: z.string().trim().min(1).max(128).optional(),
  studioId: z.string().trim().min(1).max(128).optional(),
  rootPrincipal: z.string().trim().min(1).max(128),
  taint: z.boolean().default(true),
  authorityCeiling: z.number().int().min(0).max(3).default(0),
  policyEpoch: z.number().int().min(1).default(1),
  tokenBudget: z.number().int().positive().default(100_000),
});

export type CreateBotRunInput = z.input<typeof CreateBotRunInputSchema>;

export interface BotRunRecord {
  readonly runId: string;
  readonly botId: string;
  readonly domain: BotRunDomain;
  readonly parentRunId: string | null;
  readonly chainId: string;
  readonly routineId: string | null;
  readonly studioId: string | null;
  readonly rootPrincipal: string;
  readonly taint: boolean;
  readonly authorityCeiling: number;
  readonly policyEpoch: number;
  readonly state: BotRunState;
  readonly consecutiveFailures: number;
  readonly tokenBudget: number;
  readonly tokensUsed: number;
  readonly lastEventSeq: number;
  readonly lastEventSha256: string;
  readonly createdAt: number;
  readonly updatedAt: number;
  readonly finishedAt: number | null;
}

export interface BotRunStepRecord {
  readonly stepId: string;
  readonly runId: string;
  readonly seq: number;
  readonly kind: BotStepKind;
  readonly actionClass: string | null;
  readonly sideEffect: boolean;
  readonly idempotencyKey: string | null;
  readonly state: BotStepState;
  readonly inputSha256: string | null;
  readonly outputSha256: string | null;
  readonly outputRef: string | null;
  readonly approvalId: string | null;
  readonly memoryPackSha256: string | null;
  readonly startedAt: number | null;
  readonly endedAt: number | null;
}

export interface BotDeliverableRecord {
  readonly deliverableId: string;
  readonly runId: string;
  readonly botId: string;
  readonly stepId: string | null;
  readonly issuer: DeliverableIssuer;
  readonly type: DeliverableType;
  readonly artifactSha256: string;
  readonly bytes: number;
  readonly vaultRef: string;
  readonly receiptState: ReceiptState;
  readonly required: boolean;
  readonly validatorsJson: string | null;
  readonly validatorsSha256: string | null;
  readonly signoffRequired: boolean;
  readonly signoffApprovalId: string | null;
  readonly externalEffectRef: string | null;
  readonly supersededBy: string | null;
  readonly sealedSha256: string | null;
  readonly sealedAt: number | null;
}

export interface DoneGuardEvaluation {
  readonly allowed: boolean;
  readonly reasons: readonly string[];
}

export interface CrashRecoveryReport {
  readonly markedUncertainStepIds: readonly string[];
  readonly requeuedStepIds: readonly string[];
  readonly escalatedRunIds: readonly string[];
}

export interface FailureEvidencePacket {
  readonly gateId: string;
  readonly excerpt: string;
  readonly stepId?: string;
  readonly recordedAt: number;
}

const FAILURE_SECRET_PATTERNS: readonly RegExp[] = [
  /-----BEGIN [A-Z0-9 ]{0,40}PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z0-9 ]{0,40}PRIVATE KEY-----|$)/gi,
  /(?<![A-Za-z0-9_-])(?:gh[pousr]_[A-Za-z0-9]{16,}|github_pat_[A-Za-z0-9_]{20,})(?![A-Za-z0-9_-])/g,
  /(?<![A-Za-z0-9_-])(?:(?:sk|rk)[-_](?:proj[-_]|ant[-_]|live[-_]|test[-_])?[A-Za-z0-9_-]{16,}|xai-[A-Za-z0-9_-]{16,}|glpat-[A-Za-z0-9_-]{16,}|npm_[A-Za-z0-9]{20,})(?![A-Za-z0-9_-])/g,
  /(?<![A-Za-z0-9_-])(?:AKIA|ASIA|AGPA|AIDA|AROA|AIPA|ANPA|ANVA)[0-9A-Z]{16}(?![A-Za-z0-9_-])/g,
  /(?<![A-Za-z0-9_-])(?:xox[baprs]-[A-Za-z0-9-]{10,}|cdc_[A-Za-z0-9_-]{16,}|whsec_[A-Za-z0-9_-]{16,}|AIza[0-9A-Za-z_-]{35})(?![A-Za-z0-9_-])/g,
  /(?<![A-Za-z0-9_-])eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}(?![A-Za-z0-9_-])/g,
  /\b(Bearer|Basic|Token)\s+[A-Za-z0-9._~+/=-]{8,}/gi,
  /\b([a-z][a-z0-9+.-]{1,15}:\/\/)([^/\s:@]{1,128}):([^/\s@]{1,})@/gi,
  /((?:["']?)(?<![A-Za-z0-9_-])[a-z0-9_-]{0,40}(?:api[_-]?key|secret[_-]?access[_-]?key|access[_-]?key|access[_-]?token|refresh[_-]?token|auth[_-]?token|client[_-]?secret|secret[_-]?key|private[_-]?key|password|passwd|pwd|token|secret)(?:["']?)\s*[:=]\s*)(?!\[REDACTED\])(?:"(?:\\.|[^"\\\r\n]){1,512}"|'(?:\\.|[^'\\\r\n]){1,512}'|[^\s"',;&}\])]{1,512})/gi,
  /((?<![A-Za-z0-9_-])--?[a-z0-9_-]{0,40}(?:api[_-]?key|password|passwd|pwd|token|secret)\s+)(?!\[REDACTED\])(?:"(?:\\.|[^"\\\r\n]){1,512}"|'(?:\\.|[^'\\\r\n]){1,512}'|[^\s"',;&}\])]{1,512})/gi,
];

function stripControlChars(raw: string): string {
  let out = "";
  for (let i = 0; i < raw.length; i += 1) {
    const code = raw.charCodeAt(i);
    if (code === 0x09 || code === 0x0a) {
      out += raw.charAt(i);
      continue;
    }
    if (
      (code >= 0x00 && code <= 0x1f) ||
      (code >= 0x7f && code <= 0x9f) ||
      code === 0x2028 ||
      code === 0x2029
    ) {
      continue;
    }
    out += raw.charAt(i);
  }
  return out.replace(/\p{Cf}/gu, "");
}

function redactFailureText(raw: string): string {
  let cut = Math.min(raw.length, 32_768);
  if (raw.length > 32_768) {
    const minCut = Math.max(0, cut - 512);
    let found = false;
    for (let i = cut - 1; i >= minCut; i -= 1) {
      if (raw.charCodeAt(i) <= 0x20) {
        cut = i;
        found = true;
        break;
      }
    }
    if (!found) cut = minCut;
  }
  const apply = (input: string): string => {
    let text = input;
    for (const re of FAILURE_SECRET_PATTERNS) {
      text = text.replace(re, (_match, g1?: string, g2?: string) => {
        if (re.source.startsWith("\\b(Bearer")) return `${g1 ?? ""} [REDACTED]`;
        if (re.source.startsWith("\\b([a-z]")) return `${g1 ?? ""}${g2 ?? ""}:[REDACTED]@`;
        if (re.source.startsWith("((?:") || re.source.startsWith("((?<")) {
          return `${g1 ?? ""}[REDACTED]`;
        }
        return "[REDACTED]";
      });
    }
    return text;
  };
  const pass1 = apply(raw.slice(0, cut));
  const pass2 = apply(stripControlChars(pass1));
  return pass2.trim() || "(no output captured)";
}

export function sanitizeFailureEvidencePacket(
  gateId: string,
  excerpt: string,
  recordedAt: number,
  stepId?: string,
): FailureEvidencePacket {
  const cleanGateId =
    redactFailureText(gateId).replace(/\s+/g, " ").slice(0, 128) || "unknown_gate";
  const cleanStepId = stepId
    ? redactFailureText(stepId).replace(/\s+/g, " ").slice(0, 128)
    : undefined;
  const redactedExcerpt = redactFailureText(excerpt);
  const base: FailureEvidencePacket = {
    gateId: cleanGateId,
    excerpt: redactedExcerpt,
    ...(cleanStepId ? { stepId: cleanStepId } : {}),
    recordedAt,
  };
  if (Buffer.byteLength(JSON.stringify(base), "utf8") <= MAX_RUNTIME_FAILURE_EVIDENCE_BYTES) {
    return Object.freeze(base);
  }
  const suffix = "...[truncated]";
  const cps = Array.from(redactedExcerpt);
  let lo = 0;
  let hi = cps.length;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    const candidate: FailureEvidencePacket = {
      ...base,
      excerpt: `${cps.slice(0, mid).join("")}${suffix}`,
    };
    if (
      Buffer.byteLength(JSON.stringify(candidate), "utf8") <= MAX_RUNTIME_FAILURE_EVIDENCE_BYTES
    ) {
      lo = mid;
    } else {
      hi = mid - 1;
    }
  }
  return Object.freeze({
    ...base,
    excerpt: `${cps.slice(0, lo).join("")}${suffix}`,
  });
}

function verifyDeliverableVaultBinding(opts: {
  readonly type: DeliverableType;
  readonly expectedArtifactSha256: string;
  readonly vaultRef: string;
  readonly blob: ArtifactVaultBlob;
}): boolean {
  const expected = opts.expectedArtifactSha256.toLowerCase();
  const refClean = opts.vaultRef.trim().toLowerCase();
  if (refClean.startsWith("sha256:") && opts.blob.sha256 !== refClean.slice("sha256:".length)) {
    return false;
  }
  if (opts.type !== "af_run") {
    return opts.blob.sha256 === expected;
  }
  if (opts.blob.sha256 === expected) {
    return true;
  }
  try {
    const parsed = AfRunReceiptPayloadSchema.safeParse(
      JSON.parse(opts.blob.bytes.toString("utf8")),
    );
    if (!parsed.success) {
      return false;
    }
    const canonicalSha = computeAfRunArtifactSha256({
      stepId: parsed.data.stepId,
      afRunId: parsed.data.afRunId,
      repoId: parsed.data.repoId,
      headCommitSha: parsed.data.headCommitSha,
      runDoneEventSha256: parsed.data.runDoneEventSha256,
      tamperVerdictSha256: parsed.data.tamperVerdictSha256,
      scopeExecOutputSha256: parsed.data.scopeExecOutputSha256,
      compositeArtifactSha256: parsed.data.compositeArtifactSha256,
    });
    return canonicalSha.toLowerCase() === expected;
  } catch (err) {
    console.error("Failed to verify af_run canonical artifact digest", err);
    return false;
  }
}

function verifyDeliverableVaultIntegrity(
  d: BotDeliverableRecord,
  vault: ArtifactVault,
): string | null {
  const blob = vault.get(d.vaultRef);
  if (
    !blob ||
    !verifyDeliverableVaultBinding({
      type: d.type,
      expectedArtifactSha256: d.artifactSha256,
      vaultRef: d.vaultRef,
      blob,
    })
  ) {
    return `Deliverable '${d.deliverableId}' vault artifact tampered or missing`;
  }
  if (d.type === "image_set") {
    try {
      const parsed = ImageSetPayloadSchema.parse(JSON.parse(blob.bytes.toString("utf8")));
      for (let i = 0; i < parsed.images.length; i += 1) {
        const img = parsed.images[i];
        if (!img) continue;
        const memberBlob = vault.get(img.vaultRef);
        if (!memberBlob || memberBlob.sha256 !== img.sha256.toLowerCase()) {
          return `Deliverable '${d.deliverableId}' image_set member[${i}] tampered or missing`;
        }
      }
    } catch {
      return `Deliverable '${d.deliverableId}' image_set manifest invalid at DONE check`;
    }
  }
  if (d.type === "media") {
    try {
      const parsed = MediaProbePayloadSchema.parse(JSON.parse(blob.bytes.toString("utf8")));
      const mediaEntry = resolveMediaVaultHeaderAndSha(vault, parsed.mediaVaultRef);
      if (!mediaEntry || mediaEntry.sha256 !== parsed.mediaSha256.toLowerCase()) {
        return `Deliverable '${d.deliverableId}' media binary blob tampered or missing`;
      }
    } catch {
      return `Deliverable '${d.deliverableId}' media probe invalid at DONE check`;
    }
  }
  if (d.type === "email_draft") {
    try {
      const parsed = EmailDraftPayloadSchema.parse(JSON.parse(blob.bytes.toString("utf8")));
      for (let i = 0; i < parsed.attachments.length; i += 1) {
        const att = parsed.attachments[i];
        if (!att) continue;
        const attBlob = vault.get(att.vaultRef);
        if (!attBlob || attBlob.sha256 !== att.sha256.toLowerCase()) {
          return `Deliverable '${d.deliverableId}' email attachment[${i}] tampered or missing`;
        }
      }
    } catch {
      return `Deliverable '${d.deliverableId}' email_draft payload invalid at DONE check`;
    }
  }
  return null;
}

function isSealedDeliverableValid(d: BotDeliverableRecord, vault?: ArtifactVault): string | null {
  if (d.receiptState !== "SEALED") {
    return `Deliverable '${d.deliverableId}' is ${d.receiptState}, not SEALED`;
  }
  if (!d.sealedSha256 || !d.validatorsSha256) {
    return `Sealed deliverable '${d.deliverableId}' missing seal or validator digest`;
  }
  if (d.signoffRequired && !d.signoffApprovalId) {
    return `Sealed deliverable '${d.deliverableId}' missing required signoffApprovalId`;
  }
  const recomputedSeal = computeSealedSha256({
    artifactSha256: d.artifactSha256,
    validatorsSha256: d.validatorsSha256,
    signoffApprovalId: d.signoffApprovalId,
    externalEffectRef: d.externalEffectRef,
  });
  if (recomputedSeal !== d.sealedSha256) {
    return `Deliverable '${d.deliverableId}' sealed_sha256 integrity mismatch`;
  }
  if (vault) {
    return verifyDeliverableVaultIntegrity(d, vault);
  }
  return null;
}

export function evaluateDoneGuard(
  deliverables: readonly BotDeliverableRecord[],
  steps: readonly BotRunStepRecord[],
  vault?: ArtifactVault,
): DoneGuardEvaluation {
  const reasons: string[] = [];

  const unfinishedSteps = steps.filter((s) => !FINISHED_STEP_STATES.has(s.state));
  if (unfinishedSteps.length > 0) {
    reasons.push(
      `${unfinishedSteps.length} step(s) not finished (${unfinishedSteps.map((s) => `${s.stepId}:${s.state}`).join(", ")})`,
    );
  }

  const requiredDeliverables = deliverables.filter(
    (d) => d.required && !(d.receiptState === "INVALID" && d.supersededBy !== null),
  );
  if (requiredDeliverables.length === 0) {
    reasons.push("No required sealed deliverable exists; prose completion is forbidden");
  }

  for (const d of requiredDeliverables) {
    const err = isSealedDeliverableValid(d, vault);
    if (err) reasons.push(err);
  }

  const succeededSideEffects = steps.filter((s) => s.sideEffect && s.state === "succeeded");
  for (const step of succeededSideEffects) {
    const expectedType: DeliverableType =
      step.kind === "af_delegate" ? "af_run" : "external_effect";
    const boundReceipt = deliverables.find(
      (d) =>
        d.required &&
        d.issuer === "desk" &&
        d.type === expectedType &&
        d.stepId === step.stepId &&
        isSealedDeliverableValid(d, vault) === null,
    );
    if (!boundReceipt) {
      reasons.push(
        `Side-effect step '${step.stepId}' succeeded without a Desk-issued SEALED ${expectedType} receipt bound to stepId`,
      );
    }
  }

  return { allowed: reasons.length === 0, reasons };
}

const BOT_RUNTIME_TABLES = ["bot_runs", "bot_run_steps", "bot_deliverables"] as const;

export function ensureBotRuntimeSchema(db: DatabaseSync): void {
  db.exec("PRAGMA foreign_keys = ON;");
  ensureBotRunEventsSchema(db);
  bootstrapBotSchemaIfMissing(db, BOT_RUNTIME_TABLES, (database) => {
    database.exec(`
    CREATE TABLE IF NOT EXISTS bot_runs (
      run_id TEXT PRIMARY KEY CHECK (length(trim(run_id)) > 0),
      bot_id TEXT NOT NULL CHECK (length(trim(bot_id)) > 0),
      domain TEXT NOT NULL CHECK (domain IN (
        'research','browser_ops','studio','inbox','calendar',
        'finance','crm','hardware','custom'
      )),
      parent_run_id TEXT REFERENCES bot_runs(run_id),
      chain_id TEXT NOT NULL CHECK (length(trim(chain_id)) > 0),
      routine_id TEXT,
      studio_id TEXT,
      root_principal TEXT NOT NULL CHECK (length(trim(root_principal)) > 0),
      taint INTEGER NOT NULL CHECK (taint IN (0, 1)),
      authority_ceiling INTEGER NOT NULL CHECK (authority_ceiling BETWEEN 0 AND 3),
      policy_epoch INTEGER NOT NULL CHECK (policy_epoch >= 1),
      state TEXT NOT NULL CHECK (state IN (
        'QUEUED','PRECHECK','QUIET_SKIP','RUNNING','WAITING_APPROVAL','WAITING_HUMAN_WALL',
        'WAITING_DELEGATION','VERIFYING','AWAITING_SIGNOFF','DONE','NEEDS_YOU','FAILED',
        'CANCELLED','ESTOPPED'
      )),
      consecutive_failures INTEGER NOT NULL DEFAULT 0 CHECK (consecutive_failures >= 0),
      token_budget INTEGER NOT NULL CHECK (token_budget > 0),
      tokens_used INTEGER NOT NULL DEFAULT 0 CHECK (tokens_used >= 0),
      last_event_seq INTEGER NOT NULL DEFAULT 0 CHECK (last_event_seq >= 0),
      last_event_sha256 TEXT NOT NULL DEFAULT '${GENESIS_EVENT_SHA256}',
      created_at INTEGER NOT NULL CHECK (created_at >= 0),
      updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
      finished_at INTEGER
    );

    CREATE TABLE IF NOT EXISTS bot_run_steps (
      step_id TEXT PRIMARY KEY CHECK (length(trim(step_id)) > 0),
      run_id TEXT NOT NULL REFERENCES bot_runs(run_id),
      seq INTEGER NOT NULL CHECK (seq >= 1),
      kind TEXT NOT NULL CHECK (kind IN ('llm_turn','tool','precheck','validate','af_delegate','wait')),
      action_class TEXT,
      side_effect INTEGER NOT NULL DEFAULT 0 CHECK (side_effect IN (0, 1)),
      idempotency_key TEXT UNIQUE,
      state TEXT NOT NULL CHECK (state IN (
        'planned','gated','executing','succeeded','failed','uncertain','skipped','blocked_wall'
      )),
      input_sha256 TEXT,
      output_sha256 TEXT,
      output_ref TEXT,
      approval_id TEXT,
      memory_pack_sha256 TEXT,
      started_at INTEGER,
      ended_at INTEGER,
      CHECK (
        side_effect = 1 OR (
          kind != 'af_delegate'
          AND (
            action_class IS NULL
            OR (
              substr(lower(trim(action_class, ' ' || char(9) || char(10) || char(13))), 1, 6) != 'write_'
              AND lower(trim(action_class, ' ' || char(9) || char(10) || char(13))) NOT IN (
                'send','financial','destructive','credential_fill','af_delegate','bot_contact'
              )
              AND substr(lower(trim(action_class, ' ' || char(9) || char(10) || char(13))), 1, 5) != 'send:'
              AND substr(lower(trim(action_class, ' ' || char(9) || char(10) || char(13))), 1, 10) != 'financial:'
              AND substr(lower(trim(action_class, ' ' || char(9) || char(10) || char(13))), 1, 12) != 'destructive:'
              AND substr(lower(trim(action_class, ' ' || char(9) || char(10) || char(13))), 1, 16) != 'credential_fill:'
              AND substr(lower(trim(action_class, ' ' || char(9) || char(10) || char(13))), 1, 12) != 'af_delegate:'
              AND substr(lower(trim(action_class, ' ' || char(9) || char(10) || char(13))), 1, 12) != 'bot_contact:'
            )
          )
        )
      ),
      UNIQUE (run_id, seq)
    );

    CREATE TABLE IF NOT EXISTS bot_deliverables (
      deliverable_id TEXT PRIMARY KEY CHECK (length(trim(deliverable_id)) > 0),
      run_id TEXT NOT NULL REFERENCES bot_runs(run_id),
      bot_id TEXT NOT NULL CHECK (length(trim(bot_id)) > 0),
      step_id TEXT REFERENCES bot_run_steps(step_id),
      issuer TEXT NOT NULL DEFAULT 'bot' CHECK (issuer IN ('bot','desk')),
      type TEXT NOT NULL CHECK (type IN (
        'csv','pdf','media','image_set','email_draft','post_draft','research_report',
        'ledger_entry','skill_patch','external_effect','af_run','bot_page','calendar_ics'
      )),
      artifact_sha256 TEXT NOT NULL,
      bytes INTEGER NOT NULL CHECK (bytes >= 0),
      vault_ref TEXT NOT NULL CHECK (length(trim(vault_ref)) > 0),
      receipt_state TEXT NOT NULL CHECK (receipt_state IN (
        'DRAFT','VALIDATED','INVALID','SIGNED_OFF','SEALED'
      )),
      required INTEGER NOT NULL DEFAULT 1 CHECK (required IN (0, 1)),
      validators_json TEXT,
      validators_sha256 TEXT,
      signoff_required INTEGER NOT NULL CHECK (signoff_required IN (0, 1)),
      signoff_approval_id TEXT,
      external_effect_ref TEXT,
      superseded_by TEXT REFERENCES bot_deliverables(deliverable_id),
      sealed_sha256 TEXT,
      sealed_at INTEGER
    );

    CREATE UNIQUE INDEX IF NOT EXISTS bot_deliverables_unique_step_desk
      ON bot_deliverables(run_id, step_id)
      WHERE step_id IS NOT NULL AND issuer = 'desk' AND receipt_state != 'INVALID';

    CREATE UNIQUE INDEX IF NOT EXISTS bot_deliverables_unique_effect_ref
      ON bot_deliverables(external_effect_ref)
      WHERE external_effect_ref IS NOT NULL;
  `);
  });
}

interface RawRunRow {
  readonly run_id: string;
  readonly bot_id: string;
  readonly domain: BotRunDomain;
  readonly parent_run_id: string | null;
  readonly chain_id: string;
  readonly routine_id: string | null;
  readonly studio_id: string | null;
  readonly root_principal: string;
  readonly taint: number;
  readonly authority_ceiling: number;
  readonly policy_epoch: number;
  readonly state: BotRunState;
  readonly consecutive_failures: number;
  readonly token_budget: number;
  readonly tokens_used: number;
  readonly last_event_seq: number;
  readonly last_event_sha256: string;
  readonly created_at: number;
  readonly updated_at: number;
  readonly finished_at: number | null;
}

interface RawStepRow {
  readonly step_id: string;
  readonly run_id: string;
  readonly seq: number;
  readonly kind: BotStepKind;
  readonly action_class: string | null;
  readonly side_effect: number;
  readonly idempotency_key: string | null;
  readonly state: BotStepState;
  readonly input_sha256: string | null;
  readonly output_sha256: string | null;
  readonly output_ref: string | null;
  readonly approval_id: string | null;
  readonly memory_pack_sha256: string | null;
  readonly started_at: number | null;
  readonly ended_at: number | null;
}

interface RawDeliverableRow {
  readonly deliverable_id: string;
  readonly run_id: string;
  readonly bot_id: string;
  readonly step_id: string | null;
  readonly issuer: DeliverableIssuer;
  readonly type: DeliverableType;
  readonly artifact_sha256: string;
  readonly bytes: number;
  readonly vault_ref: string;
  readonly receipt_state: ReceiptState;
  readonly required: number;
  readonly validators_json: string | null;
  readonly validators_sha256: string | null;
  readonly signoff_required: number;
  readonly signoff_approval_id: string | null;
  readonly external_effect_ref: string | null;
  readonly superseded_by: string | null;
  readonly sealed_sha256: string | null;
  readonly sealed_at: number | null;
}

function mapRunRow(row: RawRunRow): BotRunRecord {
  return Object.freeze({
    runId: row.run_id,
    botId: row.bot_id,
    domain: row.domain,
    parentRunId: row.parent_run_id,
    chainId: row.chain_id,
    routineId: row.routine_id,
    studioId: row.studio_id,
    rootPrincipal: row.root_principal,
    taint: row.taint === 1,
    authorityCeiling: row.authority_ceiling,
    policyEpoch: row.policy_epoch,
    state: row.state,
    consecutiveFailures: row.consecutive_failures,
    tokenBudget: row.token_budget,
    tokensUsed: row.tokens_used,
    lastEventSeq: row.last_event_seq,
    lastEventSha256: row.last_event_sha256,
    createdAt: row.created_at,
    updatedAt: row.updated_at,
    finishedAt: row.finished_at,
  });
}

function mapStepRow(row: RawStepRow): BotRunStepRecord {
  return Object.freeze({
    stepId: row.step_id,
    runId: row.run_id,
    seq: row.seq,
    kind: row.kind,
    actionClass: row.action_class,
    sideEffect: row.side_effect === 1,
    idempotencyKey: row.idempotency_key,
    state: row.state,
    inputSha256: row.input_sha256,
    outputSha256: row.output_sha256,
    outputRef: row.output_ref,
    approvalId: row.approval_id,
    memoryPackSha256: row.memory_pack_sha256,
    startedAt: row.started_at,
    endedAt: row.ended_at,
  });
}

function mapDeliverableRow(row: RawDeliverableRow): BotDeliverableRecord {
  return Object.freeze({
    deliverableId: row.deliverable_id,
    runId: row.run_id,
    botId: row.bot_id,
    stepId: row.step_id,
    issuer: row.issuer,
    type: row.type,
    artifactSha256: row.artifact_sha256,
    bytes: row.bytes,
    vaultRef: row.vault_ref,
    receiptState: row.receipt_state,
    required: row.required === 1,
    validatorsJson: row.validators_json,
    validatorsSha256: row.validators_sha256,
    signoffRequired: row.signoff_required === 1,
    signoffApprovalId: row.signoff_approval_id,
    externalEffectRef: row.external_effect_ref,
    supersededBy: row.superseded_by,
    sealedSha256: row.sealed_sha256,
    sealedAt: row.sealed_at,
  });
}

export interface BotRunRuntimeOptions {
  readonly vault: ArtifactVault;
  readonly approvalConsumer: ApprovalConsumePort;
  readonly validators?: DeliverableValidatorRegistry;
  readonly maxConsecutiveFailures?: number;
  readonly now?: () => number;
  readonly onEvent?: (topic: string, event: BotRunEventRecord) => void;
  readonly skipSchemaInit?: boolean;
}

export class BotRunRuntime {
  private readonly db: DatabaseSync;
  readonly #eventLog: BotRunEventLog;
  private readonly vault: ArtifactVault;
  private readonly approvalConsumer: ApprovalConsumePort;
  private readonly validators: DeliverableValidatorRegistry;
  readonly maxConsecutiveFailures: number;
  private readonly now: () => number;
  private readonly onEvent?: (topic: string, event: BotRunEventRecord) => void;
  private inTransactionDepth = 0;
  readonly #deferredExternalEvents: Array<{ topic: string; record: BotRunEventRecord }> = [];

  constructor(db: DatabaseSync, opts: BotRunRuntimeOptions) {
    const cap = opts.maxConsecutiveFailures ?? DEFAULT_RUNTIME_MAX_CONSECUTIVE_FAILURES;
    if (!Number.isInteger(cap) || cap < 1 || cap > 10) {
      throw new Error("maxConsecutiveFailures must be an integer between 1 and 10");
    }
    if (!opts.approvalConsumer || typeof opts.approvalConsumer.consume !== "function") {
      throw new Error("BotRunRuntime requires an ApprovalConsumePort");
    }
    this.db = db;
    this.now = opts.now ?? Date.now;
    this.vault = opts.vault;
    this.approvalConsumer = opts.approvalConsumer;
    this.validators = opts.validators ?? createDefaultValidatorRegistry();
    this.maxConsecutiveFailures = cap;
    this.onEvent = opts.onEvent;
    this.db.exec("PRAGMA foreign_keys = ON;");
    if (!opts.skipSchemaInit) {
      ensureBotRuntimeSchema(this.db);
    }
    this.#eventLog = new BotRunEventLog(this.db, {
      now: this.now,
      skipSchemaInit: opts.skipSchemaInit,
    });
  }

  flushDeferredEvents(): number {
    if (this.db.isTransaction) {
      throw new Error("Cannot flush deferred events while SQLite transaction is still active");
    }
    const items = this.#deferredExternalEvents.splice(0, this.#deferredExternalEvents.length);
    if (this.onEvent) {
      for (const item of items) {
        try {
          this.onEvent(item.topic, item.record);
        } catch (err) {
          console.error("Bot run event callback failed", err);
        }
      }
    }
    return items.length;
  }

  discardDeferredEvents(): number {
    return this.#deferredExternalEvents.splice(0, this.#deferredExternalEvents.length).length;
  }

  private runInTransaction<T>(fn: () => T): T {
    const localEvents: Array<{ topic: string; record: BotRunEventRecord }> = [];
    const prevQueue = this.pendingEventQueue;
    const isOutermost = this.inTransactionDepth === 0;
    this.pendingEventQueue = localEvents;
    this.inTransactionDepth += 1;
    let result: T;
    let registeredPostCommit = false;
    try {
      result = runInSavepointTx(this.db, () => {
        const inner = fn();
        if (isOutermost && localEvents.length > 0 && this.onEvent) {
          const snapshot = localEvents.slice();
          const onEvent = this.onEvent;
          registeredPostCommit = registerPostCommitHook(this.db, () => {
            for (const item of snapshot) {
              try {
                onEvent(item.topic, item.record);
              } catch (err) {
                console.error("Bot run post-commit event callback failed", err);
              }
            }
          });
        }
        return inner;
      });
    } finally {
      this.inTransactionDepth -= 1;
      this.pendingEventQueue = prevQueue;
    }
    if (!isOutermost && prevQueue) {
      prevQueue.push(...localEvents);
    } else if (isOutermost && localEvents.length > 0 && this.onEvent && !registeredPostCommit) {
      this.#deferredExternalEvents.push(...localEvents);
    }
    return result;
  }

  private pendingEventQueue: Array<{ topic: string; record: BotRunEventRecord }> | null = null;

  private consumeApprovalOrThrow(request: ApprovalConsumeRequest): void {
    const result = this.approvalConsumer.consume(request);
    if (!result.consumed) {
      throw new ApprovalRejectedError(request.approvalId, result.reason);
    }
  }

  private emit(runId: string, type: string, payload: unknown, at?: number): BotRunEventRecord {
    const record = this.#eventLog.append(runId, type, payload, at);
    this.db
      .prepare("UPDATE bot_runs SET last_event_seq = ?, last_event_sha256 = ? WHERE run_id = ?")
      .run(record.seq, record.sha256, runId);
    if (this.pendingEventQueue) {
      this.pendingEventQueue.push({ topic: `bot.run.${runId}`, record });
    } else if (this.onEvent) {
      this.onEvent(`bot.run.${runId}`, record);
    }
    return record;
  }

  listRunEvents(runId: string): readonly BotRunEventRecord[] {
    return this.#eventLog.list(runId);
  }

  appendEvent(runId: string, type: string, payload: unknown): BotRunEventRecord {
    return this.runInTransaction(() => {
      this.requireRun(runId);
      return this.emit(runId, type, payload);
    });
  }

  verifyRunEventChain(runId: string): EventChainVerificationResult {
    const run = this.requireRun(runId);
    return this.#eventLog.verifyChain(runId, {
      expectedSeq: run.lastEventSeq,
      expectedHeadSha256: run.lastEventSha256,
    });
  }

  createRun(rawInput: CreateBotRunInput): BotRunRecord {
    const input = CreateBotRunInputSchema.parse(rawInput);
    return this.runInTransaction(() => {
      const ts = this.now();
      this.db
        .prepare(
          `INSERT INTO bot_runs (
            run_id, bot_id, domain, parent_run_id, chain_id, routine_id, studio_id,
            root_principal, taint, authority_ceiling, policy_epoch, state,
            consecutive_failures, token_budget, tokens_used, last_event_seq, last_event_sha256,
            created_at, updated_at, finished_at
          ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'QUEUED', 0, ?, 0, 0, ?, ?, ?, NULL)`,
        )
        .run(
          input.runId,
          input.botId,
          input.domain,
          input.parentRunId ?? null,
          input.chainId,
          input.routineId ?? null,
          input.studioId ?? null,
          input.rootPrincipal,
          input.taint ? 1 : 0,
          input.authorityCeiling,
          input.policyEpoch,
          input.tokenBudget,
          GENESIS_EVENT_SHA256,
          ts,
          ts,
        );
      this.emit(
        input.runId,
        "run.created",
        { botId: input.botId, domain: input.domain, state: "QUEUED" },
        ts,
      );
      return this.requireRun(input.runId);
    });
  }

  getRun(runId: string): BotRunRecord | null {
    const row = this.db.prepare("SELECT * FROM bot_runs WHERE run_id = ?").get(runId) as
      | RawRunRow
      | undefined;
    return row ? mapRunRow(row) : null;
  }

  requireRun(runId: string): BotRunRecord {
    const run = this.getRun(runId);
    if (!run) throw new Error(`BotRun '${runId}' not found`);
    return run;
  }

  listSteps(runId: string): readonly BotRunStepRecord[] {
    const rows = this.db
      .prepare("SELECT * FROM bot_run_steps WHERE run_id = ? ORDER BY seq ASC")
      .all(runId) as unknown as RawStepRow[];
    return Object.freeze(rows.map(mapStepRow));
  }

  getStep(stepId: string): BotRunStepRecord | null {
    const row = this.db.prepare("SELECT * FROM bot_run_steps WHERE step_id = ?").get(stepId) as
      | RawStepRow
      | undefined;
    return row ? mapStepRow(row) : null;
  }

  listDeliverables(runId: string): readonly BotDeliverableRecord[] {
    const rows = this.db
      .prepare("SELECT * FROM bot_deliverables WHERE run_id = ? ORDER BY deliverable_id ASC")
      .all(runId) as unknown as RawDeliverableRow[];
    return Object.freeze(rows.map(mapDeliverableRow));
  }

  getDeliverable(deliverableId: string): BotDeliverableRecord | null {
    const row = this.db
      .prepare("SELECT * FROM bot_deliverables WHERE deliverable_id = ?")
      .get(deliverableId) as RawDeliverableRow | undefined;
    return row ? mapDeliverableRow(row) : null;
  }

  transitionRun(
    runId: string,
    to: BotRunState,
    opts: {
      readonly reasonCode?: string;
      readonly approvalId?: string;
      readonly metadata?: Record<string, unknown>;
    } = {},
  ): BotRunRecord {
    return this.runInTransaction(() => {
      const current = this.requireRun(runId);
      if (!canTransitionRunState(current.state, to)) {
        throw new InvalidRunTransitionError(current.state, to);
      }

      const isNeedsYouResume =
        current.state === "NEEDS_YOU" && (to === "RUNNING" || to === "AWAITING_SIGNOFF");
      const ts = this.now();
      let cleanApprovalId: string | undefined;
      if (isNeedsYouResume) {
        cleanApprovalId = opts.approvalId?.trim();
        if (!cleanApprovalId || cleanApprovalId.length === 0) {
          throw new InvalidRunTransitionError(
            current.state,
            to,
            "Explicit approvalId is required to resume from NEEDS_YOU",
          );
        }
        this.consumeApprovalOrThrow({
          approvalId: cleanApprovalId,
          botId: current.botId,
          runId: current.runId,
          actionClass: "resume_run",
          payloadSha256: computeNeedsYouResumePayloadSha256({
            runId: current.runId,
            to,
            lastEventSeq: current.lastEventSeq,
            lastEventSha256: current.lastEventSha256,
          }),
          policyEpoch: current.policyEpoch,
          nowMs: ts,
        });
      }

      if (to === "DONE") {
        const guard = evaluateDoneGuard(
          this.listDeliverables(runId),
          this.listSteps(runId),
          this.vault,
        );
        if (!guard.allowed) {
          throw new DoneGuardViolationError(guard.reasons);
        }
      }

      const finishedAt = TERMINAL_BOT_RUN_STATES.has(to) ? ts : null;
      const nextFailures = isNeedsYouResume ? 0 : current.consecutiveFailures;
      this.db
        .prepare(
          "UPDATE bot_runs SET state = ?, consecutive_failures = ?, updated_at = ?, finished_at = ? WHERE run_id = ?",
        )
        .run(to, nextFailures, ts, finishedAt, runId);

      this.emit(
        runId,
        "run.state_changed",
        {
          from: current.state,
          to,
          ...(cleanApprovalId ? { approvalId: cleanApprovalId } : {}),
          ...(opts.reasonCode ? { reasonCode: opts.reasonCode } : {}),
          ...(opts.metadata ? { metadata: opts.metadata } : {}),
        },
        ts,
      );
      return this.requireRun(runId);
    });
  }

  planStep(input: {
    readonly stepId: string;
    readonly runId: string;
    readonly kind: BotStepKind;
    readonly actionClass?: string;
    readonly sideEffect?: boolean;
    readonly idempotencyKey?: string;
    readonly inputSha256?: string;
    readonly approvalId?: string;
    readonly memoryPackSha256?: string;
  }): BotRunStepRecord {
    return this.runInTransaction(() => {
      const run = this.requireRun(input.runId);
      if (TERMINAL_BOT_RUN_STATES.has(run.state)) {
        throw new Error(`Cannot plan step on terminal run '${run.runId}' (${run.state})`);
      }
      const maxRow = this.db
        .prepare("SELECT MAX(seq) AS max_seq FROM bot_run_steps WHERE run_id = ?")
        .get(input.runId) as { readonly max_seq: number | null } | undefined;
      const seq = (maxRow?.max_seq ?? 0) + 1;
      const effectiveSideEffect =
        Boolean(input.sideEffect) || isSideEffectStep(input.kind, input.actionClass);

      this.db
        .prepare(
          `INSERT INTO bot_run_steps (
            step_id, run_id, seq, kind, action_class, side_effect, idempotency_key,
            state, input_sha256, output_sha256, output_ref, approval_id, memory_pack_sha256,
            started_at, ended_at
          ) VALUES (?, ?, ?, ?, ?, ?, ?, 'planned', ?, NULL, NULL, ?, ?, NULL, NULL)`,
        )
        .run(
          input.stepId,
          input.runId,
          seq,
          input.kind,
          input.actionClass ?? null,
          effectiveSideEffect ? 1 : 0,
          input.idempotencyKey ?? null,
          input.inputSha256 ?? null,
          input.approvalId ?? null,
          input.memoryPackSha256 ?? null,
        );

      this.emit(input.runId, "step.planned", {
        stepId: input.stepId,
        seq,
        kind: input.kind,
        sideEffect: effectiveSideEffect,
      });
      const created = this.getStep(input.stepId);
      if (!created) throw new Error("Failed to reload planned step");
      return created;
    });
  }

  private isEstopEngaged(): boolean {
    const table = this.db
      .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'desk_flags'")
      .get();
    if (!table) return false;
    const row = this.db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
      | { value?: string }
      | undefined;
    if (row === undefined) return false;
    return row.value !== "0";
  }

  startStep(stepId: string): BotRunStepRecord {
    return this.runInTransaction(() => {
      if (this.isEstopEngaged()) {
        throw new Error("Cannot execute step while emergency stop is active");
      }
      const step = this.getStep(stepId);
      if (!step) throw new Error(`Step '${stepId}' not found`);
      if (step.state === "uncertain") {
        throw new Error(`Step '${stepId}' is uncertain after crash and must not be re-executed`);
      }
      if (step.state !== "planned" && step.state !== "gated") {
        throw new Error(`Step '${stepId}' cannot transition from '${step.state}' to 'executing'`);
      }
      const run = this.requireRun(step.runId);
      const allowedState =
        run.state === "RUNNING" ||
        (step.kind === "precheck" && run.state === "PRECHECK") ||
        (step.kind === "validate" && run.state === "VERIFYING");
      if (!allowedState) {
        throw new Error(`Cannot execute step while run '${run.runId}' is ${run.state}`);
      }
      const ts = this.now();
      this.db
        .prepare("UPDATE bot_run_steps SET state = 'executing', started_at = ? WHERE step_id = ?")
        .run(ts, stepId);
      this.emit(
        step.runId,
        "step.started",
        { stepId, kind: step.kind, sideEffect: step.sideEffect },
        ts,
      );
      const updated = this.getStep(stepId);
      if (!updated) throw new Error("Failed to reload executing step");
      return updated;
    });
  }

  completeStep(
    stepId: string,
    result: { readonly outputSha256?: string; readonly outputRef?: string } = {},
  ): BotRunStepRecord {
    return this.runInTransaction(() => {
      const step = this.getStep(stepId);
      if (!step) throw new Error(`Step '${stepId}' not found`);
      const run = this.requireRun(step.runId);
      if (TERMINAL_BOT_RUN_STATES.has(run.state)) {
        throw new Error(`Cannot complete step on terminal run '${run.runId}' (${run.state})`);
      }
      if (step.state !== "executing") {
        throw new Error(`Step '${stepId}' must be executing to complete (is '${step.state}')`);
      }
      const ts = this.now();
      this.db
        .prepare(
          "UPDATE bot_run_steps SET state = 'succeeded', output_sha256 = ?, output_ref = ?, ended_at = ? WHERE step_id = ?",
        )
        .run(result.outputSha256 ?? null, result.outputRef ?? null, ts, stepId);
      this.emit(
        step.runId,
        "step.succeeded",
        {
          stepId,
          ...(result.outputSha256 ? { outputSha256: result.outputSha256 } : {}),
          ...(result.outputRef ? { outputRef: result.outputRef } : {}),
        },
        ts,
      );
      const updated = this.getStep(stepId);
      if (!updated) throw new Error("Failed to reload succeeded step");
      return updated;
    });
  }

  failStep(
    stepId: string,
    gateId: string,
    rawExcerpt: string,
  ): {
    readonly step: BotRunStepRecord;
    readonly run: BotRunRecord;
    readonly circuitBreakerTripped: boolean;
    readonly evidence: FailureEvidencePacket;
  } {
    return this.runInTransaction(() => {
      const step = this.getStep(stepId);
      if (!step) throw new Error(`Step '${stepId}' not found`);
      const run = this.requireRun(step.runId);
      if (TERMINAL_BOT_RUN_STATES.has(run.state)) {
        throw new Error(`Cannot fail step on terminal run '${run.runId}' (${run.state})`);
      }
      if (step.state !== "executing" && step.state !== "planned" && step.state !== "gated") {
        throw new Error(`Step '${stepId}' cannot fail from state '${step.state}'`);
      }
      const ts = this.now();
      this.db
        .prepare("UPDATE bot_run_steps SET state = 'failed', ended_at = ? WHERE step_id = ?")
        .run(ts, stepId);

      const failure = this.recordFailure(step.runId, gateId, rawExcerpt, stepId);
      const updatedStep = this.getStep(stepId);
      if (!updatedStep) throw new Error("Failed to reload failed step");
      return {
        step: updatedStep,
        run: failure.run,
        circuitBreakerTripped: failure.circuitBreakerTripped,
        evidence: failure.evidence,
      };
    });
  }

  markStepUncertain(stepId: string, reasonCode: string): BotRunStepRecord {
    return this.runInTransaction(() => {
      const step = this.getStep(stepId);
      if (!step) throw new Error(`Step '${stepId}' not found`);
      const run = this.requireRun(step.runId);
      if (TERMINAL_BOT_RUN_STATES.has(run.state)) {
        throw new Error(`Cannot mark step uncertain on terminal run '${run.runId}' (${run.state})`);
      }
      if (step.state === "uncertain") {
        return step;
      }
      if (step.state !== "executing" && step.state !== "planned" && step.state !== "gated") {
        throw new Error(`Step '${stepId}' cannot become uncertain from state '${step.state}'`);
      }
      const ts = this.now();
      this.db
        .prepare("UPDATE bot_run_steps SET state = 'uncertain', ended_at = ? WHERE step_id = ?")
        .run(ts, stepId);
      this.emit(
        step.runId,
        "step.uncertain",
        { stepId, idempotencyKey: step.idempotencyKey, reasonCode },
        ts,
      );
      const updatedStep = this.getStep(stepId);
      if (!updatedStep) throw new Error("Failed to reload uncertain step");
      return updatedStep;
    });
  }

  reconcileUncertainStep(
    stepId: string,
    outcome: "succeeded" | "failed" | "skipped",
    approvalId: string,
  ): BotRunStepRecord {
    const cleanApproval = approvalId.trim();
    if (cleanApproval.length === 0) {
      throw new Error("Reconciling an uncertain step requires an explicit approvalId");
    }
    return this.runInTransaction(() => {
      const step = this.getStep(stepId);
      if (!step) throw new Error(`Step '${stepId}' not found`);
      const run = this.requireRun(step.runId);
      if (TERMINAL_BOT_RUN_STATES.has(run.state)) {
        throw new Error(`Cannot reconcile step on terminal run '${run.runId}' (${run.state})`);
      }
      if (step.state !== "uncertain") {
        throw new Error(`Step '${stepId}' is '${step.state}', not 'uncertain'`);
      }
      const ts = this.now();
      this.consumeApprovalOrThrow({
        approvalId: cleanApproval,
        botId: run.botId,
        runId: run.runId,
        actionClass: "uncertain_step_reconcile",
        payloadSha256: computeUncertainStepReconcilePayloadSha256({
          runId: run.runId,
          stepId: step.stepId,
          outcome,
        }),
        policyEpoch: run.policyEpoch,
        nowMs: ts,
      });
      this.db
        .prepare(
          "UPDATE bot_run_steps SET state = ?, approval_id = ?, ended_at = ? WHERE step_id = ?",
        )
        .run(outcome, cleanApproval, ts, stepId);
      this.emit(
        step.runId,
        "step.uncertain_reconciled",
        { stepId, outcome, approvalId: cleanApproval },
        ts,
      );
      const updated = this.getStep(stepId);
      if (!updated) throw new Error("Failed to reload reconciled step");
      return updated;
    });
  }

  recordFailure(
    runId: string,
    gateId: string,
    rawExcerpt: string,
    stepId?: string,
  ): {
    readonly run: BotRunRecord;
    readonly circuitBreakerTripped: boolean;
    readonly evidence: FailureEvidencePacket;
  } {
    return this.runInTransaction(() => {
      const run = this.requireRun(runId);
      const ts = this.now();
      const evidence = sanitizeFailureEvidencePacket(gateId, rawExcerpt, ts, stepId);
      if (TERMINAL_BOT_RUN_STATES.has(run.state)) {
        return { run, circuitBreakerTripped: false, evidence };
      }
      const nextFailures = run.consecutiveFailures + 1;
      const tripped = nextFailures >= this.maxConsecutiveFailures;
      const nextState: BotRunState = tripped ? "NEEDS_YOU" : run.state;
      this.db
        .prepare(
          "UPDATE bot_runs SET consecutive_failures = ?, state = ?, updated_at = ? WHERE run_id = ?",
        )
        .run(nextFailures, nextState, ts, runId);

      this.emit(
        runId,
        tripped ? "run.circuit_breaker_tripped" : "run.failure_recorded",
        {
          reasonCode: tripped ? "consecutive_failure_cap" : "failure_recorded",
          consecutiveFailures: nextFailures,
          maxConsecutiveFailures: this.maxConsecutiveFailures,
          evidence,
        },
        ts,
      );
      return {
        run: this.requireRun(runId),
        circuitBreakerTripped: tripped,
        evidence,
      };
    });
  }

  resolveNeedsYou(
    runId: string,
    resolution: "resume" | "cancel" | "fail",
    approvalId?: string,
  ): BotRunRecord {
    return this.runInTransaction(() => {
      const run = this.requireRun(runId);
      if (run.state !== "NEEDS_YOU") {
        throw new InvalidRunTransitionError(run.state, "RUNNING", "Run is not in NEEDS_YOU");
      }
      if (resolution === "cancel") {
        return this.transitionRun(runId, "CANCELLED", { reasonCode: "human_cancelled" });
      }
      if (resolution === "fail") {
        return this.transitionRun(runId, "FAILED", { reasonCode: "human_rejected" });
      }
      if (!approvalId || approvalId.trim().length === 0) {
        throw new Error("Resuming a NEEDS_YOU run requires an explicit approvalId");
      }
      return this.transitionRun(runId, "RUNNING", {
        approvalId,
        reasonCode: "human_approved_resume",
      });
    });
  }

  recordTokenUsage(runId: string, deltaTokens: number): BotRunRecord {
    if (!Number.isInteger(deltaTokens) || deltaTokens < 0) {
      throw new Error("deltaTokens must be a non-negative integer");
    }
    return this.runInTransaction(() => {
      const run = this.requireRun(runId);
      if (TERMINAL_BOT_RUN_STATES.has(run.state)) return run;
      const nextUsed = run.tokensUsed + deltaTokens;
      const exhausted = nextUsed >= run.tokenBudget;
      const nextState: BotRunState = exhausted ? "NEEDS_YOU" : run.state;
      const ts = this.now();
      this.db
        .prepare("UPDATE bot_runs SET tokens_used = ?, state = ?, updated_at = ? WHERE run_id = ?")
        .run(nextUsed, nextState, ts, runId);
      if (exhausted) {
        this.emit(
          runId,
          "run.token_budget_exhausted",
          {
            reasonCode: "token_budget_exhausted",
            tokensUsed: nextUsed,
            tokenBudget: run.tokenBudget,
          },
          ts,
        );
      }
      return this.requireRun(runId);
    });
  }

  recordHarnessProse(
    runId: string,
    stepId: string,
    text: string,
    claimsDone = false,
  ): BotRunRecord {
    return this.runInTransaction(() => {
      const run = this.requireRun(runId);
      if (TERMINAL_BOT_RUN_STATES.has(run.state)) {
        throw new Error(`Cannot record harness prose on terminal run '${runId}' (${run.state})`);
      }
      const digest = sha256Hex(text);
      this.emit(runId, "harness.prose_observed", {
        stepId,
        textSha256: digest,
        claimsDone,
        ignoredAsCompletionSignal: true,
      });
      return this.requireRun(runId);
    });
  }

  registerDeliverableDraft(input: {
    readonly deliverableId: string;
    readonly runId: string;
    readonly type: DeliverableType;
    readonly vaultRef: string;
    readonly artifactSha256: string;
    readonly required?: boolean;
    readonly signoffRequired?: boolean;
    readonly issuer?: DeliverableIssuer;
    readonly stepId?: string;
    readonly supersedesDeliverableId?: string;
  }): BotDeliverableRecord {
    return this.runInTransaction(() => {
      const run = this.requireRun(input.runId);
      if (TERMINAL_BOT_RUN_STATES.has(run.state)) {
        throw new Error(`Cannot register deliverable on terminal run '${run.runId}'`);
      }
      const validatedType = DeliverableTypeSchema.parse(input.type);
      const issuer: DeliverableIssuer = input.issuer ?? "bot";
      if (DESK_ONLY_DELIVERABLE_TYPES.has(validatedType)) {
        if (issuer !== "desk") {
          throw new Error(
            `Deliverable type '${validatedType}' is Desk-issued only; bot self-reporting is forbidden`,
          );
        }
        if (!input.stepId || input.stepId.trim().length === 0) {
          throw new Error(
            `Desk-issued deliverable '${validatedType}' must bind to a concrete stepId`,
          );
        }
      }
      const boundStepId = input.stepId?.trim() || null;
      if (boundStepId) {
        const step = this.getStep(boundStepId);
        if (!step || step.runId !== run.runId) {
          throw new Error(`Bound step '${boundStepId}' does not belong to run '${run.runId}'`);
        }
      }

      const supersedesId = input.supersedesDeliverableId?.trim() || null;
      let supersededPrior: BotDeliverableRecord | null = null;
      if (supersedesId) {
        const prior = this.getDeliverable(supersedesId);
        if (!prior || prior.runId !== run.runId) {
          throw new Error(
            `Superseded deliverable '${supersedesId}' not found in run '${run.runId}'`,
          );
        }
        if (prior.receiptState !== "INVALID") {
          throw new Error(`Can only supersede INVALID deliverable (found '${prior.receiptState}')`);
        }
        if (prior.type !== validatedType) {
          throw new Error(
            `Superseded deliverable type '${prior.type}' does not match '${validatedType}'`,
          );
        }
        if (prior.issuer !== issuer) {
          throw new Error(
            `Superseded deliverable issuer '${prior.issuer}' does not match '${issuer}'`,
          );
        }
        if (prior.stepId !== boundStepId) {
          throw new Error(
            `Superseded deliverable stepId '${prior.stepId ?? ""}' does not match '${boundStepId ?? ""}'`,
          );
        }
        if (prior.supersededBy !== null) {
          throw new Error(`Deliverable '${supersedesId}' was already superseded`);
        }
        supersededPrior = prior;
      }

      const blob = this.vault.get(input.vaultRef);
      if (!blob) {
        throw new ReceiptTamperError(`Artifact vaultRef '${input.vaultRef}' not found`);
      }
      const normalizedArtifactSha256 = input.artifactSha256.toLowerCase();
      if (
        !verifyDeliverableVaultBinding({
          type: validatedType,
          expectedArtifactSha256: normalizedArtifactSha256,
          vaultRef: input.vaultRef,
          blob,
        })
      ) {
        throw new ReceiptTamperError(
          `Artifact SHA-256 mismatch at draft registration for '${input.deliverableId}'`,
        );
      }
      const signoffRequired =
        DEFAULT_SIGNOFF_REQUIRED[validatedType] || Boolean(input.signoffRequired);
      const required = (supersededPrior?.required ?? false) || (input.required ?? true);

      this.db
        .prepare(
          `INSERT INTO bot_deliverables (
            deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256, bytes, vault_ref,
            receipt_state, required, validators_json, validators_sha256,
            signoff_required, signoff_approval_id, external_effect_ref, superseded_by, sealed_sha256, sealed_at
          ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'DRAFT', ?, NULL, NULL, ?, NULL, NULL, NULL, NULL, NULL)`,
        )
        .run(
          input.deliverableId,
          input.runId,
          run.botId,
          boundStepId,
          issuer,
          validatedType,
          normalizedArtifactSha256,
          blob.bytes.byteLength,
          input.vaultRef,
          required ? 1 : 0,
          signoffRequired ? 1 : 0,
        );

      if (supersedesId) {
        this.db
          .prepare("UPDATE bot_deliverables SET superseded_by = ? WHERE deliverable_id = ?")
          .run(input.deliverableId, supersedesId);
      }

      this.emit(input.runId, "deliverable.draft_registered", {
        deliverableId: input.deliverableId,
        type: validatedType,
        issuer,
        ...(boundStepId ? { stepId: boundStepId } : {}),
        ...(supersedesId ? { supersedesDeliverableId: supersedesId } : {}),
        artifactSha256: normalizedArtifactSha256,
        required,
        signoffRequired,
      });
      const created = this.getDeliverable(input.deliverableId);
      if (!created) throw new Error("Failed to reload deliverable draft");
      return created;
    });
  }

  validateDeliverable(
    deliverableId: string,
    spec?: Readonly<Record<string, unknown>>,
  ): {
    readonly deliverable: BotDeliverableRecord;
    readonly result: ValidatorResult;
    readonly circuitBreakerTripped: boolean;
  } {
    return this.runInTransaction(() => {
      const deliverable = this.getDeliverable(deliverableId);
      if (!deliverable) throw new Error(`Deliverable '${deliverableId}' not found`);
      const run = this.requireRun(deliverable.runId);
      if (TERMINAL_BOT_RUN_STATES.has(run.state)) {
        throw new Error(
          `Cannot validate deliverable on terminal run '${run.runId}' (${run.state})`,
        );
      }
      if (deliverable.receiptState !== "DRAFT") {
        throw new Error(
          `Deliverable '${deliverableId}' must be in DRAFT to validate (is ${deliverable.receiptState}); create a new deliverable row for revisions`,
        );
      }
      const blob = this.vault.get(deliverable.vaultRef);
      if (!blob) {
        throw new ReceiptTamperError(
          `Vault blob '${deliverable.vaultRef}' missing during validation`,
        );
      }
      if (
        !verifyDeliverableVaultBinding({
          type: deliverable.type,
          expectedArtifactSha256: deliverable.artifactSha256,
          vaultRef: deliverable.vaultRef,
          blob,
        })
      ) {
        throw new ReceiptTamperError(
          `Artifact bytes changed before validation for '${deliverableId}'`,
        );
      }

      const result = this.validators.validate({
        type: deliverable.type,
        artifactSha256: deliverable.type === "af_run" ? blob.sha256 : deliverable.artifactSha256,
        vaultRef: deliverable.vaultRef,
        bytes: blob.bytes,
        expectedStepId: deliverable.stepId,
        vault: this.vault,
        spec,
      });
      const validatorsJson = JSON.stringify(result);
      const validatorsSha256 = sha256Hex(validatorsJson);
      const nextState: ReceiptState = result.pass ? "VALIDATED" : "INVALID";
      const validatedEffectRef =
        result.pass && deliverable.type === "external_effect"
          ? typeof result.metadata?.receiptId === "string"
            ? result.metadata.receiptId
            : null
          : result.pass && deliverable.type === "af_run"
            ? typeof result.metadata?.afRunId === "string"
              ? result.metadata.afRunId
              : null
            : null;

      this.db
        .prepare(
          "UPDATE bot_deliverables SET receipt_state = ?, validators_json = ?, validators_sha256 = ?, external_effect_ref = COALESCE(?, external_effect_ref) WHERE deliverable_id = ?",
        )
        .run(nextState, validatorsJson, validatorsSha256, validatedEffectRef, deliverableId);

      this.emit(deliverable.runId, "deliverable.validated", {
        deliverableId,
        receiptState: nextState,
        validatorId: result.validatorId,
        validatorsSha256,
        findingsCount: result.findings.length,
      });

      let circuitBreakerTripped = false;
      if (!result.pass) {
        const summary = result.findings.map((f) => `${f.code}: ${f.message}`).join("; ");
        const failOutcome = this.recordFailure(deliverable.runId, result.validatorId, summary);
        circuitBreakerTripped = failOutcome.circuitBreakerTripped;
      }

      const updated = this.getDeliverable(deliverableId);
      if (!updated) throw new Error("Failed to reload validated deliverable");
      return { deliverable: updated, result, circuitBreakerTripped };
    });
  }

  signOffDeliverable(deliverableId: string, signoffApprovalId: string): BotDeliverableRecord {
    const cleanApproval = signoffApprovalId.trim();
    if (cleanApproval.length === 0) {
      throw new Error("signoffApprovalId must be non-empty");
    }
    return this.runInTransaction(() => {
      const deliverable = this.getDeliverable(deliverableId);
      if (!deliverable) throw new Error(`Deliverable '${deliverableId}' not found`);
      const run = this.requireRun(deliverable.runId);
      if (TERMINAL_BOT_RUN_STATES.has(run.state)) {
        throw new Error(
          `Cannot sign off deliverable on terminal run '${run.runId}' (${run.state})`,
        );
      }
      if (deliverable.receiptState !== "VALIDATED") {
        throw new Error(
          `Deliverable '${deliverableId}' must be VALIDATED before sign-off (is ${deliverable.receiptState})`,
        );
      }
      const blob = this.vault.get(deliverable.vaultRef);
      if (
        !blob ||
        !verifyDeliverableVaultBinding({
          type: deliverable.type,
          expectedArtifactSha256: deliverable.artifactSha256,
          vaultRef: deliverable.vaultRef,
          blob,
        })
      ) {
        throw new ReceiptTamperError(
          `Artifact tampered before sign-off for deliverable '${deliverableId}'`,
        );
      }
      const ts = this.now();
      this.consumeApprovalOrThrow({
        approvalId: cleanApproval,
        botId: run.botId,
        runId: run.runId,
        actionClass: "deliverable_signoff",
        payloadSha256: deliverable.artifactSha256,
        policyEpoch: run.policyEpoch,
        nowMs: ts,
      });
      this.db
        .prepare(
          "UPDATE bot_deliverables SET receipt_state = 'SIGNED_OFF', signoff_approval_id = ? WHERE deliverable_id = ?",
        )
        .run(cleanApproval, deliverableId);

      this.emit(
        deliverable.runId,
        "deliverable.signed_off",
        {
          deliverableId,
          signoffApprovalId: cleanApproval,
        },
        ts,
      );
      const updated = this.getDeliverable(deliverableId);
      if (!updated) throw new Error("Failed to reload signed-off deliverable");
      return updated;
    });
  }

  sealDeliverable(deliverableId: string, externalEffectRef?: string): BotDeliverableRecord {
    return this.runInTransaction(() => {
      const deliverable = this.getDeliverable(deliverableId);
      if (!deliverable) throw new Error(`Deliverable '${deliverableId}' not found`);
      const run = this.requireRun(deliverable.runId);
      if (TERMINAL_BOT_RUN_STATES.has(run.state)) {
        throw new Error(`Cannot seal deliverable on terminal run '${run.runId}' (${run.state})`);
      }
      if (deliverable.signoffRequired && deliverable.receiptState !== "SIGNED_OFF") {
        throw new Error(
          `Deliverable '${deliverableId}' requires SIGNED_OFF before SEALED (is ${deliverable.receiptState})`,
        );
      }
      if (!deliverable.signoffRequired && deliverable.receiptState !== "VALIDATED") {
        throw new Error(
          `Deliverable '${deliverableId}' requires VALIDATED before SEALED (is ${deliverable.receiptState})`,
        );
      }
      if (!deliverable.validatorsSha256) {
        throw new Error(`Deliverable '${deliverableId}' missing validatorsSha256`);
      }

      const integrityErr = verifyDeliverableVaultIntegrity(deliverable, this.vault);
      if (integrityErr) {
        throw new ReceiptTamperError(integrityErr);
      }

      const requestedRef = externalEffectRef?.trim() || null;
      if (
        deliverable.externalEffectRef &&
        requestedRef &&
        requestedRef !== deliverable.externalEffectRef
      ) {
        throw new ReceiptTamperError(
          `externalEffectRef '${requestedRef}' conflicts with validated ref '${deliverable.externalEffectRef}'`,
        );
      }
      const resolvedExternalRef = deliverable.externalEffectRef || requestedRef || null;
      const sealedSha256 = computeSealedSha256({
        artifactSha256: deliverable.artifactSha256,
        validatorsSha256: deliverable.validatorsSha256,
        signoffApprovalId: deliverable.signoffApprovalId,
        externalEffectRef: resolvedExternalRef,
      });
      const ts = this.now();

      this.db
        .prepare(
          "UPDATE bot_deliverables SET receipt_state = 'SEALED', external_effect_ref = ?, sealed_sha256 = ?, sealed_at = ? WHERE deliverable_id = ?",
        )
        .run(resolvedExternalRef, sealedSha256, ts, deliverableId);

      if (deliverable.required && run.state !== "NEEDS_YOU") {
        this.db
          .prepare("UPDATE bot_runs SET consecutive_failures = 0, updated_at = ? WHERE run_id = ?")
          .run(ts, deliverable.runId);
      }

      this.emit(
        deliverable.runId,
        "deliverable.sealed",
        {
          deliverableId,
          sealedSha256,
          artifactSha256: deliverable.artifactSha256,
          required: deliverable.required,
        },
        ts,
      );
      const updated = this.getDeliverable(deliverableId);
      if (!updated) throw new Error("Failed to reload sealed deliverable");
      return updated;
    });
  }

  private hasSubmittedAfDelegation(runId: string, stepId: string): boolean {
    const table = this.db
      .prepare(
        "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'af_delegations'",
      )
      .get();
    if (!table) return false;
    const row = this.db
      .prepare(
        `SELECT 1 AS hit
           FROM af_delegations
          WHERE run_id = ?
            AND step_id = ?
            AND af_run_id IS NOT NULL
            AND trim(af_run_id) != ''
          LIMIT 1`,
      )
      .get(runId, stepId);
    return Boolean(row);
  }

  recoverAfterCrash(runIdFilter?: string): CrashRecoveryReport {
    return this.runInTransaction(() => {
      const hasDelegationsTable = Boolean(
        this.db
          .prepare(
            "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'af_delegations'",
          )
          .get(),
      );
      const delegationClause = hasDelegationsTable
        ? ` OR (s.kind = 'af_delegate' AND s.state IN ('planned', 'gated') AND EXISTS (
             SELECT 1 FROM af_delegations d
              WHERE d.run_id = s.run_id
                AND d.step_id = s.step_id
                AND d.status IN ('PENDING', 'SUBMITTED', 'RUNNING')
           ))`
        : "";
      const execQuery = runIdFilter
        ? `SELECT s.* FROM bot_run_steps s WHERE (s.state = 'executing'${delegationClause}) AND s.run_id = ? ORDER BY s.run_id, s.seq ASC`
        : `SELECT s.* FROM bot_run_steps s WHERE s.state = 'executing'${delegationClause} ORDER BY s.run_id, s.seq ASC`;
      const executingRows = (runIdFilter
        ? this.db.prepare(execQuery).all(runIdFilter)
        : this.db.prepare(execQuery).all()) as unknown as RawStepRow[];

      const markedUncertainStepIds: string[] = [];
      const requeuedStepIds: string[] = [];
      const escalatedRunIds = new Set<string>();
      const ts = this.now();

      for (const rawStep of executingRows) {
        const step = mapStepRow(rawStep);
        const run = this.requireRun(step.runId);
        const isTerminal = TERMINAL_BOT_RUN_STATES.has(run.state);

        if (step.sideEffect) {
          if (
            !isTerminal &&
            step.kind === "af_delegate" &&
            this.hasSubmittedAfDelegation(step.runId, step.stepId)
          ) {
            if (step.state !== "executing") {
              this.db
                .prepare(
                  "UPDATE bot_run_steps SET state = 'executing', started_at = COALESCE(started_at, ?) WHERE step_id = ?",
                )
                .run(ts, step.stepId);
            }
            if (run.state !== "WAITING_DELEGATION") {
              this.db
                .prepare(
                  "UPDATE bot_runs SET state = 'WAITING_DELEGATION', updated_at = ? WHERE run_id = ?",
                )
                .run(ts, step.runId);
              this.emit(
                step.runId,
                "run.state_changed",
                {
                  from: run.state,
                  to: "WAITING_DELEGATION",
                  reasonCode: "crash_recovered_active_delegation",
                },
                ts,
              );
            }
            continue;
          }
          if (hasDelegationsTable && step.kind === "af_delegate") {
            this.db
              .prepare(
                `UPDATE af_delegations
                    SET status = 'FAILED', observed_at = COALESCE(observed_at, ?)
                  WHERE run_id = ?
                    AND step_id = ?
                    AND status = 'PENDING'
                    AND (af_run_id IS NULL OR trim(af_run_id) = '')`,
              )
              .run(ts, step.runId, step.stepId);
          }
          this.db
            .prepare("UPDATE bot_run_steps SET state = 'uncertain', ended_at = ? WHERE step_id = ?")
            .run(ts, step.stepId);
          markedUncertainStepIds.push(step.stepId);
          this.emit(
            step.runId,
            "step.crash_uncertain",
            {
              stepId: step.stepId,
              idempotencyKey: step.idempotencyKey,
              runStateAtRecovery: run.state,
            },
            ts,
          );
        } else if (!isTerminal) {
          this.db
            .prepare(
              "UPDATE bot_run_steps SET state = 'planned', started_at = NULL WHERE step_id = ?",
            )
            .run(step.stepId);
          requeuedStepIds.push(step.stepId);
          this.emit(
            step.runId,
            "step.crash_requeued",
            { stepId: step.stepId, idempotencyKey: step.idempotencyKey },
            ts,
          );
        }
      }

      const uncertainRunsQuery = runIdFilter
        ? "SELECT DISTINCT run_id FROM bot_run_steps WHERE state = 'uncertain' AND run_id = ?"
        : "SELECT DISTINCT run_id FROM bot_run_steps WHERE state = 'uncertain'";
      const uncertainRunRows = (runIdFilter
        ? this.db.prepare(uncertainRunsQuery).all(runIdFilter)
        : this.db.prepare(uncertainRunsQuery).all()) as unknown as Array<{
        readonly run_id: string;
      }>;

      for (const row of uncertainRunRows) {
        const run = this.requireRun(row.run_id);
        if (TERMINAL_BOT_RUN_STATES.has(run.state) || run.state === "NEEDS_YOU") continue;
        this.db
          .prepare("UPDATE bot_runs SET state = 'NEEDS_YOU', updated_at = ? WHERE run_id = ?")
          .run(ts, row.run_id);
        this.emit(
          row.run_id,
          "run.state_changed",
          { from: run.state, to: "NEEDS_YOU", reasonCode: "crash_uncertain_side_effect" },
          ts,
        );
        escalatedRunIds.add(row.run_id);
      }

      return {
        markedUncertainStepIds,
        requeuedStepIds,
        escalatedRunIds: [...escalatedRunIds],
      };
    });
  }
}
