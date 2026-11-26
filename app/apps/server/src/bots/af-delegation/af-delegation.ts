import { createHash } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import {
  AF_DELEGATION_REQUEST_ID_NAMESPACE,
  computeAfRunCompositeSha256 as computeCanonicalAfRunCompositeSha256,
} from "@codeden/contracts/bots";
import { scopeTierForProvider } from "@codeden/providers";
import { type PersistedEstopPort, readPersistedEstopFailClosed } from "../box/harness-gate";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";

export { AF_DELEGATION_REQUEST_ID_NAMESPACE };

const HEX_40_RE = /^[0-9a-f]{40}$/i;
const HEX_64_RE = /^[0-9a-f]{64}$/i;
const INTERNAL_ALLOW_SELF_REPORT = Symbol("af_delegation_allow_self_report");

function assertVitestOnly(): void {
  if (process.env.VITEST !== "true") {
    throw new Error("AfDelegationManager test override is forbidden outside VITEST");
  }
}

export const AF_SCOPED_WORKER_PROVIDERS = ["claude", "codex"] as const;
export type AfScopedWorkerProvider = (typeof AF_SCOPED_WORKER_PROVIDERS)[number];
export const DEFAULT_AF_DELEGATION_COMPOSITION = "core-stage1@1";

export function isAfScopedWorkerProvider(value: string): value is AfScopedWorkerProvider {
  return (value === "claude" || value === "codex") && scopeTierForProvider(value) === "scoped";
}

export type AfSubmitErrorKind = "deterministic_refusal" | "uncertain_transport";

export class AfSubmitError extends Error {
  readonly kind: AfSubmitErrorKind;
  readonly reasonCode: string;
  readonly exitCode: number | null;
  readonly timedOut: boolean;

  constructor(input: {
    readonly kind: AfSubmitErrorKind;
    readonly reasonCode: string;
    readonly message: string;
    readonly exitCode?: number | null;
    readonly timedOut?: boolean;
  }) {
    super(input.message);
    this.name = "AfSubmitError";
    this.kind = input.kind;
    this.reasonCode = input.reasonCode;
    this.exitCode = input.exitCode ?? null;
    this.timedOut = input.timedOut ?? false;
  }
}

export type AfDelegationStatus =
  | "PENDING"
  | "SUBMITTED"
  | "RUNNING"
  | "DONE_VERIFIED"
  | "FAILED"
  | "NEEDS_YOU"
  | "CANCELLED";

export interface AfDelegationRequest {
  botId: string;
  runId: string;
  stepId: string;
  repoId: string;
  allowedRepoIds: ReadonlySet<string> | readonly string[];
  task: string;
  acceptance: string;
  taint: 0 | 1;
  autonomyLevel: 0 | 1 | 2 | 3;
  provenance?: string;
  requireOwnerApproval?: boolean;
  ownerApprovalId?: string;
  composition?: string;
  workerProvider?: AfScopedWorkerProvider;
  workerModel?: string;
  workerEffort?: string;
  managed?: boolean;
}

const AUTOMATION_DELEGATION_PROVENANCES = new Set([
  "schedule",
  "cron",
  "watch",
  "webhook",
  "mcp_event",
  "email",
  "channel",
  "automation",
  "trigger",
  "ledger",
  "external",
]);

function isAutomationDelegationProvenance(provenance: string | undefined): boolean {
  if (!provenance) return false;
  const norm = provenance.trim().toLowerCase();
  if (AUTOMATION_DELEGATION_PROVENANCES.has(norm)) return true;
  return (
    norm.startsWith("watch") ||
    norm.startsWith("schedule") ||
    norm.startsWith("cron") ||
    norm.startsWith("webhook") ||
    norm.startsWith("automation") ||
    norm.startsWith("trigger") ||
    norm.startsWith("channel:")
  );
}

export interface OwnerApprovalGrant {
  approvalId: string;
  botId: string;
  repoId: string;
  taskSha256: string;
  runId?: string;
  stepId?: string;
  expiresAt?: number;
}

export type OwnerApprovalVerifier = (input: {
  approvalId: string;
  botId: string;
  runId: string;
  stepId: string;
  repoId: string;
  taskSha256: string;
}) => boolean | Promise<boolean>;

export interface AfSubmitResult {
  afRunId: string;
}

export interface AfFreshStatusRead {
  afRunId: string;
  repoId: string;
  fresh: boolean;
  state: "running" | "done" | "failed" | "needs_you" | "cancelled";
  baseCommit?: string;
  headCommitSha?: string;
  headCommit?: string;
  runDoneEventSha256?: string;
  diffSnapshot?: string;
  evidence?: {
    diffSummary: string;
    scopeExecOutputSha256: string;
    visualEvidenceSha256?: string;
  };
}

export interface ControlBridgePort {
  submitRun(input: {
    requestId: string;
    stepId?: string;
    repoId: string;
    task: string;
    acceptance: string;
    taskSha256: string;
    composition?: string;
    workerProvider?: AfScopedWorkerProvider;
    workerModel?: string;
    workerEffort?: string;
    managed?: boolean;
  }): Promise<AfSubmitResult>;
  readRunStatus(afRunId: string): Promise<AfFreshStatusRead>;
}

export interface TamperGateVerdict {
  passed: boolean;
  baseCommit: string;
  headCommit: string;
  ruleVersion: string;
  resultSha256: string;
  reasons?: string[];
}

export interface TamperGatePort {
  evaluate(input: {
    afRunId: string;
    diffSnapshot: string;
    baseCommit?: string;
    headCommit: string;
  }): Promise<TamperGateVerdict>;
}

export interface AfRunValidatorPayload {
  stepId: string;
  afRunId: string;
  repoId: string;
  headCommitSha: string;
  runDoneEventSha256: string;
  tamperVerdictSha256: string;
  scopeExecOutputSha256: string;
  compositeArtifactSha256: string;
}

export interface AfRunDeliverableReceipt {
  type: "af_run";
  delegationId: string;
  stepId: string;
  afRunId: string;
  repoId: string;
  headCommitSha: string;
  runDoneEventSha256: string;
  tamperVerdictSha256: string;
  scopeExecOutputSha256: string;
  compositeArtifactSha256: string;
  artifactSha256: string;
  evidence: {
    diffSummary: string;
    scopeExecOutputSha256: string;
    visualEvidenceSha256?: string;
  };
}

export interface AfDelegationRecord {
  delegationId: string;
  requestId: string;
  botId: string;
  runId: string;
  stepId: string;
  repoId: string;
  taskSha256: string;
  repeatFailedTaskKey: string;
  taint: 0 | 1;
  afRunId: string | null;
  status: AfDelegationStatus;
  observedAt: number | null;
  runDoneEventSha256: string | null;
  tamperVerdictSha256: string | null;
  receipt: AfRunDeliverableReceipt | null;
}

export type DelegationStartOutcome =
  | {
      outcome: "submitted";
      delegation: AfDelegationRecord;
    }
  | {
      outcome: "ask";
      reason:
        | "tainted_chain"
        | "repeat_failed_task"
        | "automation_requires_approval"
        | "autonomy_requires_approval";
      taskSha256: string;
      repoId: string;
    }
  | {
      outcome: "denied";
      reason:
        | "repo_not_allowed"
        | "estop_active"
        | "delegation_cancelled"
        | "idempotency_conflict"
        | "provider_not_af_scoped"
        | "invalid_delegation_options";
    }
  | {
      outcome: "failed";
      delegation: AfDelegationRecord;
      reasonCode: string;
      message: string;
    };

export type DelegationVerifyOutcome =
  | {
      status: "DONE_VERIFIED";
      delegation: AfDelegationRecord;
      receipt: AfRunDeliverableReceipt;
    }
  | {
      status: "RUNNING" | "FAILED" | "NEEDS_YOU" | "CANCELLED";
      delegation: AfDelegationRecord;
      reason: string;
      countsTowardFailureStreak: boolean;
    };

export interface AfDelegationStorePort {
  saveRecord(record: AfDelegationRecord): void;
  getRecord(delegationId: string): AfDelegationRecord | undefined;
  getRecordByRunStep(runId: string, stepId: string): AfDelegationRecord | undefined;
  listRecords(): AfDelegationRecord[];
  markFailedTaskKey(repeatKey: string): void;
  hasFailedTaskKey(repeatKey: string): boolean;
  saveApprovalGrant(grant: OwnerApprovalGrant): void;
  consumeApprovalGrant(input: {
    approvalId: string;
    botId: string;
    runId?: string;
    stepId?: string;
    repoId: string;
    taskSha256: string;
    now: number;
    requireRunStepBinding?: boolean;
  }): boolean;
  clearPendingApprovals(): void;
}

export class SqliteAfDelegationStore implements AfDelegationStorePort {
  private readonly db: DatabaseSync;
  private readonly ownsDb: boolean;
  private closed = false;

  constructor(dbOrPath: DatabaseSync | string, opts: { readonly skipSchemaInit?: boolean } = {}) {
    if (typeof dbOrPath === "string") {
      this.db = new DatabaseSync(dbOrPath);
      this.ownsDb = true;
    } else {
      this.db = dbOrPath;
      this.ownsDb = false;
    }
    bootstrapBotSchemaIfMissing(
      this.db,
      ["af_delegations", "af_delegation_failed_tasks", "af_delegation_approvals"],
      (database) => {
        database.exec(`
          CREATE TABLE IF NOT EXISTS af_delegations (
            delegation_id TEXT PRIMARY KEY,
            request_id TEXT NOT NULL UNIQUE,
            bot_id TEXT NOT NULL,
            run_id TEXT NOT NULL,
            step_id TEXT NOT NULL,
            repo_id TEXT NOT NULL,
            task_sha256 TEXT NOT NULL,
            repeat_failed_task_key TEXT NOT NULL,
            taint INTEGER NOT NULL CHECK (taint IN (0, 1)),
            af_run_id TEXT,
            status TEXT NOT NULL,
            observed_at INTEGER,
            run_done_event_sha256 TEXT,
            tamper_verdict_sha256 TEXT,
            receipt_json TEXT,
            UNIQUE(run_id, step_id)
          );
          CREATE TABLE IF NOT EXISTS af_delegation_failed_tasks (
            repeat_key TEXT PRIMARY KEY
          );
          CREATE TABLE IF NOT EXISTS af_delegation_approvals (
            approval_id TEXT PRIMARY KEY,
            bot_id TEXT NOT NULL,
            run_id TEXT,
            step_id TEXT,
            repo_id TEXT NOT NULL,
            task_sha256 TEXT NOT NULL,
            expires_at INTEGER,
            consumed_at INTEGER
          );
        `);
      },
      { skipSchemaInit: opts.skipSchemaInit },
    );
    if (!opts.skipSchemaInit) {
      const cols = this.db.prepare("PRAGMA table_info(af_delegation_approvals)").all() as Array<{
        readonly name: string;
      }>;
      const colNames = new Set(cols.map((c) => c.name));
      if (!colNames.has("run_id")) {
        this.db.exec("ALTER TABLE af_delegation_approvals ADD COLUMN run_id TEXT");
      }
      if (!colNames.has("step_id")) {
        this.db.exec("ALTER TABLE af_delegation_approvals ADD COLUMN step_id TEXT");
      }
    }
  }

  saveRecord(record: AfDelegationRecord): void {
    this.db
      .prepare(
        `INSERT INTO af_delegations (
          delegation_id, request_id, bot_id, run_id, step_id, repo_id,
          task_sha256, repeat_failed_task_key, taint, af_run_id, status,
          observed_at, run_done_event_sha256, tamper_verdict_sha256, receipt_json
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(delegation_id) DO UPDATE SET
          af_run_id = excluded.af_run_id,
          status = excluded.status,
          observed_at = excluded.observed_at,
          run_done_event_sha256 = excluded.run_done_event_sha256,
          tamper_verdict_sha256 = excluded.tamper_verdict_sha256,
          receipt_json = excluded.receipt_json`,
      )
      .run(
        record.delegationId,
        record.requestId,
        record.botId,
        record.runId,
        record.stepId,
        record.repoId,
        record.taskSha256,
        record.repeatFailedTaskKey,
        record.taint,
        record.afRunId,
        record.status,
        record.observedAt,
        record.runDoneEventSha256,
        record.tamperVerdictSha256,
        record.receipt ? JSON.stringify(record.receipt) : null,
      );
  }

  private mapRow(row: {
    delegation_id: string;
    request_id: string;
    bot_id: string;
    run_id: string;
    step_id: string;
    repo_id: string;
    task_sha256: string;
    repeat_failed_task_key: string;
    taint: number;
    af_run_id: string | null;
    status: AfDelegationStatus;
    observed_at: number | null;
    run_done_event_sha256: string | null;
    tamper_verdict_sha256: string | null;
    receipt_json: string | null;
  }): AfDelegationRecord {
    return {
      delegationId: row.delegation_id,
      requestId: row.request_id,
      botId: row.bot_id,
      runId: row.run_id,
      stepId: row.step_id,
      repoId: row.repo_id,
      taskSha256: row.task_sha256,
      repeatFailedTaskKey: row.repeat_failed_task_key,
      taint: row.taint === 1 ? 1 : 0,
      afRunId: row.af_run_id,
      status: row.status,
      observedAt: row.observed_at,
      runDoneEventSha256: row.run_done_event_sha256,
      tamperVerdictSha256: row.tamper_verdict_sha256,
      receipt: row.receipt_json ? (JSON.parse(row.receipt_json) as AfRunDeliverableReceipt) : null,
    };
  }

  getRecord(delegationId: string): AfDelegationRecord | undefined {
    const row = this.db
      .prepare("SELECT * FROM af_delegations WHERE delegation_id = ?")
      .get(delegationId) as Parameters<SqliteAfDelegationStore["mapRow"]>[0] | undefined;
    return row ? this.mapRow(row) : undefined;
  }

  getRecordByRunStep(runId: string, stepId: string): AfDelegationRecord | undefined {
    const row = this.db
      .prepare("SELECT * FROM af_delegations WHERE run_id = ? AND step_id = ?")
      .get(runId, stepId) as Parameters<SqliteAfDelegationStore["mapRow"]>[0] | undefined;
    return row ? this.mapRow(row) : undefined;
  }

  listRecords(): AfDelegationRecord[] {
    const rows = this.db.prepare("SELECT * FROM af_delegations").all() as Array<
      Parameters<SqliteAfDelegationStore["mapRow"]>[0]
    >;
    return rows.map((r) => this.mapRow(r));
  }

  markFailedTaskKey(repeatKey: string): void {
    this.db
      .prepare("INSERT OR IGNORE INTO af_delegation_failed_tasks(repeat_key) VALUES (?)")
      .run(repeatKey);
  }

  hasFailedTaskKey(repeatKey: string): boolean {
    const row = this.db
      .prepare("SELECT 1 AS found FROM af_delegation_failed_tasks WHERE repeat_key = ?")
      .get(repeatKey) as { found: number } | undefined;
    return Boolean(row);
  }

  saveApprovalGrant(grant: OwnerApprovalGrant): void {
    this.db
      .prepare(
        "INSERT INTO af_delegation_approvals(approval_id, bot_id, run_id, step_id, repo_id, task_sha256, expires_at, consumed_at) VALUES (?, ?, ?, ?, ?, ?, ?, NULL) ON CONFLICT(approval_id) DO NOTHING",
      )
      .run(
        grant.approvalId,
        grant.botId,
        grant.runId ?? null,
        grant.stepId ?? null,
        grant.repoId,
        grant.taskSha256,
        grant.expiresAt ?? null,
      );
  }

  consumeApprovalGrant(input: {
    approvalId: string;
    botId: string;
    runId?: string;
    stepId?: string;
    repoId: string;
    taskSha256: string;
    now: number;
    requireRunStepBinding?: boolean;
  }): boolean {
    const runClause =
      input.requireRunStepBinding === true
        ? "AND run_id IS NOT NULL AND run_id = ?"
        : "AND (run_id IS NULL OR run_id = ?)";
    const stepClause =
      input.requireRunStepBinding === true
        ? "AND step_id IS NOT NULL AND step_id = ?"
        : "AND (step_id IS NULL OR step_id = ?)";
    const res = this.db
      .prepare(
        `UPDATE af_delegation_approvals
         SET consumed_at = ?
         WHERE approval_id = ?
           AND bot_id = ?
           AND repo_id = ?
           AND task_sha256 = ?
           ${runClause}
           ${stepClause}
           AND consumed_at IS NULL
           AND (expires_at IS NULL OR expires_at > ?)`,
      )
      .run(
        input.now,
        input.approvalId,
        input.botId,
        input.repoId,
        input.taskSha256,
        input.runId ?? null,
        input.stepId ?? null,
        input.now,
      );
    return Number(res.changes) === 1;
  }

  clearPendingApprovals(): void {
    this.db.prepare("DELETE FROM af_delegation_approvals WHERE consumed_at IS NULL").run();
  }

  close(): void {
    if (!this.closed && this.ownsDb && this.db.isOpen) {
      this.closed = true;
      this.db.close();
    }
  }
}

export interface AfDelegationManagerOptions {
  controlBridge: ControlBridgePort;
  tamperGate: TamperGatePort;
  verifyOwnerApproval?: OwnerApprovalVerifier;
  store?: AfDelegationStorePort;
  persistedEstop?: PersistedEstopPort;
  now?: () => number;
}

interface InternalAfDelegationManagerOptions extends AfDelegationManagerOptions {
  [INTERNAL_ALLOW_SELF_REPORT]?: boolean;
}

function sha256JsonArray(parts: readonly string[]): string {
  return createHash("sha256").update(JSON.stringify(parts), "utf8").digest("hex");
}

function repoInScope(repoId: string, allowed: ReadonlySet<string> | readonly string[]): boolean {
  if (Array.isArray(allowed)) return allowed.includes(repoId);
  return (allowed as ReadonlySet<string>).has(repoId);
}

function normalizeTaskText(text: string): string {
  return text.trim().replace(/\s+/g, " ").toLowerCase();
}

export function computeApprovalPayloadSha256(input: {
  repoId: string;
  task: string;
  acceptance: string;
}): string {
  return sha256JsonArray([input.repoId, input.task, input.acceptance]);
}

export function computeTaskSha256(input: {
  repoId: string;
  task: string;
  acceptance: string;
}): string {
  return computeApprovalPayloadSha256(input);
}

export function computeRepeatFailedTaskKey(input: {
  botId: string;
  repoId: string;
  task: string;
  acceptance: string;
}): string {
  return sha256JsonArray([
    input.botId,
    input.repoId.trim(),
    normalizeTaskText(input.task),
    normalizeTaskText(input.acceptance),
  ]);
}

const AF_DELEGATION_NAMESPACE_BYTES = Buffer.from(
  AF_DELEGATION_REQUEST_ID_NAMESPACE.replace(/-/g, ""),
  "hex",
);

export function computeDelegationRequestId(runId: string, stepId: string): string {
  const hash = createHash("sha1")
    .update(AF_DELEGATION_NAMESPACE_BYTES)
    .update(`${runId}:${stepId}`, "utf8")
    .digest();
  const bytes = Buffer.from(hash.subarray(0, 16));
  bytes[6] = ((bytes[6] ?? 0) & 0x0f) | 0x50;
  bytes[8] = ((bytes[8] ?? 0) & 0x3f) | 0x80;
  const hex = bytes.toString("hex");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20, 32)}`;
}

export function computeAfRunCompositeSha256(parts: {
  readonly afRunId: string;
  readonly headCommitSha: string;
  readonly runDoneEventSha256: string;
  readonly scopeExecOutputSha256: string;
}): string {
  return computeCanonicalAfRunCompositeSha256({
    afRunId: parts.afRunId,
    headCommitSha: parts.headCommitSha.toLowerCase(),
    runDoneEventSha256: parts.runDoneEventSha256.toLowerCase(),
    scopeExecOutputSha256: parts.scopeExecOutputSha256.toLowerCase(),
  });
}

export function computeAfRunArtifactSha256(parts: {
  readonly stepId: string;
  readonly afRunId: string;
  readonly repoId: string;
  readonly headCommitSha: string;
  readonly runDoneEventSha256: string;
  readonly tamperVerdictSha256: string;
  readonly scopeExecOutputSha256: string;
  readonly compositeArtifactSha256: string;
}): string {
  return sha256JsonArray([
    parts.stepId,
    parts.afRunId,
    parts.repoId,
    parts.headCommitSha.toLowerCase(),
    parts.runDoneEventSha256.toLowerCase(),
    parts.tamperVerdictSha256.toLowerCase(),
    parts.scopeExecOutputSha256.toLowerCase(),
    parts.compositeArtifactSha256.toLowerCase(),
  ]);
}

export function toAfRunValidatorPayload(receipt: AfRunDeliverableReceipt): AfRunValidatorPayload {
  return {
    stepId: receipt.stepId,
    afRunId: receipt.afRunId,
    repoId: receipt.repoId,
    headCommitSha: receipt.headCommitSha.toLowerCase(),
    runDoneEventSha256: receipt.runDoneEventSha256.toLowerCase(),
    tamperVerdictSha256: receipt.tamperVerdictSha256.toLowerCase(),
    scopeExecOutputSha256: receipt.scopeExecOutputSha256.toLowerCase(),
    compositeArtifactSha256: receipt.compositeArtifactSha256.toLowerCase(),
  };
}

export class AfDelegationManager {
  private readonly records = new Map<string, AfDelegationRecord>();
  private readonly runStepIndex = new Map<string, string>();
  private readonly inFlightRunSteps = new Set<string>();
  private readonly failedTaskKeys = new Set<string>();
  private readonly ownerApprovals = new Map<string, OwnerApprovalGrant>();
  private readonly consumedApprovalIds = new Set<string>();
  private readonly store: AfDelegationStorePort | undefined;
  private readonly persistedEstop: PersistedEstopPort | undefined;
  private readonly allowSelfReportDone: boolean;
  private readonly now: () => number;
  private estopped = false;
  private estopEpoch = 0;
  private localEstopDirty = false;
  private seq = 0;

  constructor(private readonly opts: AfDelegationManagerOptions) {
    const internal = opts as InternalAfDelegationManagerOptions;
    this.now = opts.now ?? Date.now;
    this.store = opts.store;
    this.persistedEstop = opts.persistedEstop;
    this.allowSelfReportDone = internal[INTERNAL_ALLOW_SELF_REPORT] === true;
    if (this.persistedEstop) {
      const boot = readPersistedEstopFailClosed(this.persistedEstop);
      this.estopped = boot.estopped;
      this.estopEpoch = boot.estopEpoch;
    }
    if (this.store) {
      for (const rec of this.store.listRecords()) {
        this.records.set(rec.delegationId, rec);
        this.runStepIndex.set(`${rec.runId}\0${rec.stepId}`, rec.delegationId);
        const match = /^afdel_(\d+)$/.exec(rec.delegationId);
        if (match?.[1]) {
          const n = Number.parseInt(match[1], 10);
          if (n > this.seq) this.seq = n;
        }
      }
    }
  }

  private syncPersistedEstop(): void {
    if (!this.persistedEstop) return;
    const snap = readPersistedEstopFailClosed(this.persistedEstop);
    if (snap.estopEpoch > this.estopEpoch) {
      this.estopEpoch = snap.estopEpoch;
    }
    if (snap.estopped) {
      this.estopped = true;
    } else if (!this.localEstopDirty && snap.estopEpoch >= this.estopEpoch) {
      this.estopped = false;
    }
  }

  private persistRecord(record: AfDelegationRecord): void {
    this.records.set(record.delegationId, record);
    this.runStepIndex.set(`${record.runId}\0${record.stepId}`, record.delegationId);
    this.store?.saveRecord(record);
  }

  private markFailedTask(repeatKey: string): void {
    this.failedTaskKeys.add(repeatKey);
    this.store?.markFailedTaskKey(repeatKey);
  }

  private hasFailedTask(repeatKey: string): boolean {
    return this.failedTaskKeys.has(repeatKey) || Boolean(this.store?.hasFailedTaskKey(repeatKey));
  }

  private markApprovalConsumed(approvalId: string): void {
    this.consumedApprovalIds.delete(approvalId);
    this.consumedApprovalIds.add(approvalId);
    while (this.consumedApprovalIds.size > 4096) {
      const oldest = this.consumedApprovalIds.values().next().value;
      if (oldest === undefined) break;
      this.consumedApprovalIds.delete(oldest);
    }
  }

  get(delegationId: string): AfDelegationRecord | undefined {
    const rec = this.records.get(delegationId) ?? this.store?.getRecord(delegationId);
    if (rec && !this.records.has(delegationId)) {
      this.records.set(delegationId, rec);
      this.runStepIndex.set(`${rec.runId}\0${rec.stepId}`, rec.delegationId);
    }
    return rec ? { ...rec } : undefined;
  }

  registerOwnerApproval(grant: OwnerApprovalGrant): void {
    if (!grant.approvalId || !grant.botId || !grant.repoId || !grant.taskSha256) {
      throw new Error("Invalid owner approval grant");
    }
    if (this.store) {
      this.store.saveApprovalGrant(grant);
    } else {
      this.ownerApprovals.set(grant.approvalId, { ...grant });
    }
  }

  private async consumeOwnerApproval(input: {
    approvalId: string | undefined;
    botId: string;
    runId: string;
    stepId: string;
    repoId: string;
    taskSha256: string;
  }): Promise<boolean> {
    if (!input.approvalId || this.consumedApprovalIds.has(input.approvalId)) return false;
    if (this.opts.verifyOwnerApproval) {
      const ok = Boolean(
        await this.opts.verifyOwnerApproval({
          approvalId: input.approvalId,
          botId: input.botId,
          runId: input.runId,
          stepId: input.stepId,
          repoId: input.repoId,
          taskSha256: input.taskSha256,
        }),
      );
      this.syncPersistedEstop();
      if (!ok || this.estopped || this.consumedApprovalIds.has(input.approvalId)) return false;
      this.markApprovalConsumed(input.approvalId);
      return true;
    }
    if (this.store) {
      const ok = this.store.consumeApprovalGrant({
        approvalId: input.approvalId,
        botId: input.botId,
        runId: input.runId,
        stepId: input.stepId,
        repoId: input.repoId,
        taskSha256: input.taskSha256,
        now: this.now(),
      });
      if (!ok) return false;
      this.markApprovalConsumed(input.approvalId);
      return true;
    }
    const grant = this.ownerApprovals.get(input.approvalId);
    if (!grant) return false;
    if (grant.expiresAt !== undefined && this.now() >= grant.expiresAt) {
      this.ownerApprovals.delete(input.approvalId);
      return false;
    }
    if (
      grant.botId !== input.botId ||
      grant.repoId !== input.repoId ||
      grant.taskSha256 !== input.taskSha256 ||
      (grant.runId !== undefined && grant.runId !== input.runId) ||
      (grant.stepId !== undefined && grant.stepId !== input.stepId)
    ) {
      return false;
    }
    this.ownerApprovals.delete(input.approvalId);
    this.markApprovalConsumed(input.approvalId);
    return true;
  }

  private async submitDelegationRecord(
    record: AfDelegationRecord,
    req: AfDelegationRequest,
    taskSha256: string,
    repeatKey: string,
  ): Promise<DelegationStartOutcome> {
    if (req.workerProvider !== undefined) {
      const trimmedProvider = String(req.workerProvider).trim();
      if (!isAfScopedWorkerProvider(trimmedProvider)) {
        record.status = "FAILED";
        record.observedAt = this.now();
        this.markFailedTask(repeatKey);
        this.persistRecord(record);
        return {
          outcome: "failed",
          delegation: { ...record },
          reasonCode: "provider_not_af_scoped",
          message: `af_delegate workerProvider "${trimmedProvider}" is not af-scoped (allowed: claude, codex)`,
        };
      }
    }

    let submitted: AfSubmitResult;
    try {
      submitted = await this.opts.controlBridge.submitRun({
        requestId: record.requestId,
        stepId: record.stepId,
        repoId: req.repoId,
        task: req.task,
        acceptance: req.acceptance,
        taskSha256,
        ...(req.composition !== undefined ? { composition: req.composition } : {}),
        ...(req.workerProvider !== undefined ? { workerProvider: req.workerProvider } : {}),
        ...(req.workerModel !== undefined ? { workerModel: req.workerModel } : {}),
        ...(req.workerEffort !== undefined ? { workerEffort: req.workerEffort } : {}),
        ...(req.managed !== undefined ? { managed: req.managed } : {}),
      });
    } catch (err) {
      if (err instanceof AfSubmitError && err.kind === "deterministic_refusal") {
        record.status = "FAILED";
        record.observedAt = this.now();
        this.markFailedTask(repeatKey);
        this.persistRecord(record);
        return {
          outcome: "failed",
          delegation: { ...record },
          reasonCode: err.reasonCode,
          message: err.message,
        };
      }
      throw err;
    }

    record.afRunId = submitted.afRunId;
    record.observedAt = this.now();
    this.syncPersistedEstop();
    if (this.estopped) {
      record.status = "CANCELLED";
      this.persistRecord(record);
      return { outcome: "denied", reason: "estop_active" };
    }
    if ((record.status as AfDelegationStatus) === "CANCELLED") {
      this.persistRecord(record);
      return { outcome: "denied", reason: "delegation_cancelled" };
    }
    record.status = "RUNNING";
    this.persistRecord(record);
    return { outcome: "submitted", delegation: { ...record } };
  }

  async delegate(req: AfDelegationRequest): Promise<DelegationStartOutcome> {
    this.syncPersistedEstop();
    if (this.estopped) {
      return { outcome: "denied", reason: "estop_active" };
    }
    if (!req.repoId || !repoInScope(req.repoId, req.allowedRepoIds)) {
      return { outcome: "denied", reason: "repo_not_allowed" };
    }
    if (req.workerProvider !== undefined) {
      const trimmedProvider = String(req.workerProvider).trim();
      if (!isAfScopedWorkerProvider(trimmedProvider)) {
        return { outcome: "denied", reason: "provider_not_af_scoped" };
      }
    }
    const trimmedComposition = req.composition?.trim() || DEFAULT_AF_DELEGATION_COMPOSITION;
    const trimmedModel = req.workerModel?.trim() || undefined;
    const trimmedEffort = req.workerEffort?.trim() || undefined;
    if (
      (trimmedEffort !== undefined && trimmedModel === undefined) ||
      ((trimmedComposition === "orchestrate@1" || trimmedModel !== undefined) &&
        req.managed !== true)
    ) {
      return { outcome: "denied", reason: "invalid_delegation_options" };
    }
    const taskSha256 = computeApprovalPayloadSha256({
      repoId: req.repoId,
      task: req.task,
      acceptance: req.acceptance,
    });
    const repeatKey = computeRepeatFailedTaskKey({
      botId: req.botId,
      repoId: req.repoId,
      task: req.task,
      acceptance: req.acceptance,
    });

    const runStepKey = `${req.runId}\0${req.stepId}`;
    if (this.inFlightRunSteps.has(runStepKey)) {
      return { outcome: "denied", reason: "idempotency_conflict" };
    }
    const existingId = this.runStepIndex.get(runStepKey);
    const existing =
      (existingId ? this.records.get(existingId) : undefined) ??
      this.store?.getRecordByRunStep(req.runId, req.stepId);
    if (existing) {
      if (
        existing.botId !== req.botId ||
        existing.repoId !== req.repoId ||
        existing.taskSha256 !== taskSha256
      ) {
        return { outcome: "denied", reason: "idempotency_conflict" };
      }
      if (existing.status === "CANCELLED") {
        return { outcome: "denied", reason: "delegation_cancelled" };
      }
      if (
        existing.status === "FAILED" ||
        existing.status === "NEEDS_YOU" ||
        existing.status === "PENDING"
      ) {
        return { outcome: "denied", reason: "idempotency_conflict" };
      }
      if (
        (existing.status === "RUNNING" || existing.status === "DONE_VERIFIED") &&
        existing.afRunId
      ) {
        this.records.set(existing.delegationId, existing);
        this.runStepIndex.set(runStepKey, existing.delegationId);
        return { outcome: "submitted", delegation: { ...existing } };
      }
    }

    this.inFlightRunSteps.add(runStepKey);
    try {
      const requiredAskReason:
        | "tainted_chain"
        | "repeat_failed_task"
        | "automation_requires_approval"
        | "autonomy_requires_approval" =
        req.taint === 1
          ? "tainted_chain"
          : this.hasFailedTask(repeatKey)
            ? "repeat_failed_task"
            : req.requireOwnerApproval || isAutomationDelegationProvenance(req.provenance)
              ? "automation_requires_approval"
              : "autonomy_requires_approval";

      {
        const approved = await this.consumeOwnerApproval({
          approvalId: req.ownerApprovalId,
          botId: req.botId,
          runId: req.runId,
          stepId: req.stepId,
          repoId: req.repoId,
          taskSha256,
        });
        if (!approved) {
          return {
            outcome: "ask",
            reason: requiredAskReason,
            taskSha256,
            repoId: req.repoId,
          };
        }
        this.syncPersistedEstop();
        if (this.estopped) {
          return { outcome: "denied", reason: "estop_active" };
        }
      }

      this.seq += 1;
      const delegationId = `afdel_${this.seq}`;
      const requestId = computeDelegationRequestId(req.runId, req.stepId);
      const record: AfDelegationRecord = {
        delegationId,
        requestId,
        botId: req.botId,
        runId: req.runId,
        stepId: req.stepId,
        repoId: req.repoId,
        taskSha256,
        repeatFailedTaskKey: repeatKey,
        taint: req.taint,
        afRunId: null,
        status: "PENDING",
        observedAt: null,
        runDoneEventSha256: null,
        tamperVerdictSha256: null,
        receipt: null,
      };
      this.persistRecord(record);

      return await this.submitDelegationRecord(record, req, taskSha256, repeatKey);
    } finally {
      this.inFlightRunSteps.delete(runStepKey);
    }
  }

  private checkImmutableOrAborted(record: AfDelegationRecord): DelegationVerifyOutcome | null {
    if (record.status === "DONE_VERIFIED" && record.receipt) {
      return {
        status: "DONE_VERIFIED",
        delegation: { ...record },
        receipt: record.receipt,
      };
    }
    if (record.status === "FAILED") {
      return {
        status: "FAILED",
        delegation: { ...record },
        reason: "delegation_already_failed",
        countsTowardFailureStreak: false,
      };
    }
    this.syncPersistedEstop();
    if (this.estopped) {
      record.status = "CANCELLED";
      this.persistRecord(record);
      return {
        status: "CANCELLED",
        delegation: { ...record },
        reason: "estop_active",
        countsTowardFailureStreak: false,
      };
    }
    if (record.status === "CANCELLED") {
      return {
        status: "CANCELLED",
        delegation: { ...record },
        reason: "delegation_cancelled",
        countsTowardFailureStreak: false,
      };
    }
    return null;
  }

  async verifyCompletion(
    delegationId: string,
    opts: { botSelfReportedDone?: boolean } = {},
  ): Promise<DelegationVerifyOutcome> {
    const record = this.records.get(delegationId) ?? this.store?.getRecord(delegationId);
    if (!record?.afRunId) {
      throw new Error(`Unknown or unsubmitted delegation: ${delegationId}`);
    }
    if (!this.records.has(delegationId)) {
      this.records.set(delegationId, record);
    }
    const preGuard = this.checkImmutableOrAborted(record);
    if (preGuard) return preGuard;

    if (this.allowSelfReportDone && opts.botSelfReportedDone) {
      const fakeScopeSha = "0".repeat(64);
      const fakeRunDoneSha = "0".repeat(64);
      const fakeTamperSha = "0".repeat(64);
      const fakeHead = "0".repeat(40);
      const compositeArtifactSha256 = computeAfRunCompositeSha256({
        afRunId: record.afRunId,
        headCommitSha: fakeHead,
        runDoneEventSha256: fakeRunDoneSha,
        scopeExecOutputSha256: fakeScopeSha,
      });
      const artifactSha256 = computeAfRunArtifactSha256({
        stepId: record.stepId,
        afRunId: record.afRunId,
        repoId: record.repoId,
        headCommitSha: fakeHead,
        runDoneEventSha256: fakeRunDoneSha,
        tamperVerdictSha256: fakeTamperSha,
        scopeExecOutputSha256: fakeScopeSha,
        compositeArtifactSha256,
      });
      const receipt: AfRunDeliverableReceipt = {
        type: "af_run",
        delegationId: record.delegationId,
        stepId: record.stepId,
        afRunId: record.afRunId,
        repoId: record.repoId,
        headCommitSha: fakeHead,
        runDoneEventSha256: fakeRunDoneSha,
        tamperVerdictSha256: fakeTamperSha,
        scopeExecOutputSha256: fakeScopeSha,
        compositeArtifactSha256,
        artifactSha256,
        evidence: { diffSummary: "self-reported", scopeExecOutputSha256: fakeScopeSha },
      };
      record.status = "DONE_VERIFIED";
      record.receipt = receipt;
      this.persistRecord(record);
      return { status: "DONE_VERIFIED", delegation: { ...record }, receipt };
    }

    const freshRead = await this.opts.controlBridge.readRunStatus(record.afRunId);
    record.observedAt = this.now();
    const postReadGuard = this.checkImmutableOrAborted(record);
    if (postReadGuard) return postReadGuard;

    const repeatKey = record.repeatFailedTaskKey;

    if (freshRead.afRunId !== record.afRunId) {
      record.status = "FAILED";
      this.markFailedTask(repeatKey);
      this.persistRecord(record);
      return {
        status: "FAILED",
        delegation: { ...record },
        reason: "af_run_id_mismatch",
        countsTowardFailureStreak: true,
      };
    }

    if (!freshRead.repoId || freshRead.repoId !== record.repoId) {
      record.status = "FAILED";
      this.markFailedTask(repeatKey);
      this.persistRecord(record);
      return {
        status: "FAILED",
        delegation: { ...record },
        reason: "af_repo_id_mismatch",
        countsTowardFailureStreak: true,
      };
    }

    if (!freshRead.fresh) {
      this.persistRecord(record);
      return {
        status: "RUNNING",
        delegation: { ...record },
        reason: "cached_read_not_accepted",
        countsTowardFailureStreak: false,
      };
    }

    if (freshRead.state === "running") {
      record.status = "RUNNING";
      this.persistRecord(record);
      return {
        status: "RUNNING",
        delegation: { ...record },
        reason: "af_run_still_running",
        countsTowardFailureStreak: false,
      };
    }

    if (freshRead.state === "failed" || freshRead.state === "cancelled") {
      record.status = freshRead.state === "cancelled" ? "CANCELLED" : "FAILED";
      this.markFailedTask(repeatKey);
      this.persistRecord(record);
      return {
        status: record.status,
        delegation: { ...record },
        reason: `af_run_${freshRead.state}`,
        countsTowardFailureStreak: freshRead.state === "failed",
      };
    }

    if (freshRead.state === "needs_you") {
      record.status = "NEEDS_YOU";
      this.markFailedTask(repeatKey);
      this.persistRecord(record);
      return {
        status: "NEEDS_YOU",
        delegation: { ...record },
        reason: "af_run_needs_you",
        countsTowardFailureStreak: true,
      };
    }

    const headCommitSha = (freshRead.headCommitSha ?? freshRead.headCommit ?? "").toLowerCase();
    if (
      !headCommitSha ||
      !freshRead.runDoneEventSha256 ||
      !freshRead.evidence?.diffSummary ||
      !freshRead.evidence.scopeExecOutputSha256
    ) {
      record.status = "FAILED";
      this.markFailedTask(repeatKey);
      this.persistRecord(record);
      return {
        status: "FAILED",
        delegation: { ...record },
        reason: "missing_run_done_evidence",
        countsTowardFailureStreak: true,
      };
    }

    if (
      !HEX_40_RE.test(headCommitSha) ||
      !HEX_64_RE.test(freshRead.runDoneEventSha256) ||
      !HEX_64_RE.test(freshRead.evidence.scopeExecOutputSha256)
    ) {
      record.status = "FAILED";
      this.markFailedTask(repeatKey);
      this.persistRecord(record);
      return {
        status: "FAILED",
        delegation: { ...record },
        reason: "invalid_run_done_evidence",
        countsTowardFailureStreak: true,
      };
    }

    if (typeof freshRead.diffSnapshot !== "string" || freshRead.diffSnapshot.trim().length === 0) {
      record.status = "FAILED";
      this.markFailedTask(repeatKey);
      this.persistRecord(record);
      return {
        status: "FAILED",
        delegation: { ...record },
        reason: "missing_diff_snapshot",
        countsTowardFailureStreak: true,
      };
    }

    const tamper = await this.opts.tamperGate.evaluate({
      afRunId: record.afRunId,
      diffSnapshot: freshRead.diffSnapshot,
      baseCommit: freshRead.baseCommit,
      headCommit: headCommitSha,
    });
    const postTamperGuard = this.checkImmutableOrAborted(record);
    if (postTamperGuard) return postTamperGuard;

    if (
      !HEX_40_RE.test(tamper.baseCommit) ||
      !HEX_40_RE.test(tamper.headCommit) ||
      !tamper.ruleVersion ||
      !HEX_64_RE.test(tamper.resultSha256)
    ) {
      record.status = "FAILED";
      this.markFailedTask(repeatKey);
      this.persistRecord(record);
      return {
        status: "FAILED",
        delegation: { ...record },
        reason: "invalid_tamper_verdict",
        countsTowardFailureStreak: true,
      };
    }

    if (
      freshRead.baseCommit &&
      tamper.baseCommit.toLowerCase() !== freshRead.baseCommit.toLowerCase()
    ) {
      record.status = "FAILED";
      record.tamperVerdictSha256 = tamper.resultSha256.toLowerCase();
      this.markFailedTask(repeatKey);
      this.persistRecord(record);
      return {
        status: "FAILED",
        delegation: { ...record },
        reason: "tamper_base_commit_mismatch",
        countsTowardFailureStreak: true,
      };
    }

    if (tamper.headCommit.toLowerCase() !== headCommitSha) {
      record.status = "FAILED";
      record.tamperVerdictSha256 = tamper.resultSha256.toLowerCase();
      this.markFailedTask(repeatKey);
      this.persistRecord(record);
      return {
        status: "FAILED",
        delegation: { ...record },
        reason: "tamper_head_commit_mismatch",
        countsTowardFailureStreak: true,
      };
    }

    if (!tamper.passed) {
      record.status = "FAILED";
      record.tamperVerdictSha256 = tamper.resultSha256.toLowerCase();
      this.markFailedTask(repeatKey);
      this.persistRecord(record);
      return {
        status: "FAILED",
        delegation: { ...record },
        reason: "tamper_gate_failed",
        countsTowardFailureStreak: true,
      };
    }

    const runDoneEventSha256 = freshRead.runDoneEventSha256.toLowerCase();
    const tamperVerdictSha256 = tamper.resultSha256.toLowerCase();
    const scopeExecOutputSha256 = freshRead.evidence.scopeExecOutputSha256.toLowerCase();
    const compositeArtifactSha256 = computeAfRunCompositeSha256({
      afRunId: record.afRunId,
      headCommitSha,
      runDoneEventSha256,
      scopeExecOutputSha256,
    });
    const artifactSha256 = computeAfRunArtifactSha256({
      stepId: record.stepId,
      afRunId: record.afRunId,
      repoId: record.repoId,
      headCommitSha,
      runDoneEventSha256,
      tamperVerdictSha256,
      scopeExecOutputSha256,
      compositeArtifactSha256,
    });
    const receipt: AfRunDeliverableReceipt = {
      type: "af_run",
      delegationId: record.delegationId,
      stepId: record.stepId,
      afRunId: record.afRunId,
      repoId: record.repoId,
      headCommitSha,
      runDoneEventSha256,
      tamperVerdictSha256,
      scopeExecOutputSha256,
      compositeArtifactSha256,
      artifactSha256,
      evidence: {
        ...freshRead.evidence,
        scopeExecOutputSha256,
      },
    };
    record.status = "DONE_VERIFIED";
    record.runDoneEventSha256 = runDoneEventSha256;
    record.tamperVerdictSha256 = tamperVerdictSha256;
    record.receipt = receipt;
    this.persistRecord(record);
    return { status: "DONE_VERIFIED", delegation: { ...record }, receipt };
  }

  markPendingUncertain(delegationId: string): AfDelegationRecord | undefined {
    const rec = this.records.get(delegationId) ?? this.store?.getRecord(delegationId);
    if (!rec || rec.afRunId !== null || rec.status !== "PENDING") return undefined;
    rec.status = "NEEDS_YOU";
    rec.observedAt = this.now();
    this.persistRecord(rec);
    return { ...rec };
  }

  cancelWaiting(delegationId: string): boolean {
    const rec = this.records.get(delegationId) ?? this.store?.getRecord(delegationId);
    if (!rec) return false;
    if (rec.status === "DONE_VERIFIED" || rec.status === "FAILED" || rec.status === "CANCELLED") {
      return false;
    }
    rec.status = "CANCELLED";
    this.persistRecord(rec);
    return true;
  }

  estop(): number {
    this.syncPersistedEstop();
    this.estopped = true;
    this.estopEpoch += 1;
    this.ownerApprovals.clear();
    this.store?.clearPendingApprovals();
    if (this.persistedEstop) {
      if (!this.persistedEstop.writeEstopState) {
        this.localEstopDirty = true;
      } else {
        try {
          this.persistedEstop.writeEstopState({
            estopped: true,
            estopEpoch: this.estopEpoch,
          });
          this.localEstopDirty = false;
        } catch {
          this.localEstopDirty = true;
        }
      }
    }
    let cancelled = 0;
    for (const rec of this.records.values()) {
      if (rec.status === "PENDING" || rec.status === "SUBMITTED" || rec.status === "RUNNING") {
        rec.status = "CANCELLED";
        this.persistRecord(rec);
        cancelled += 1;
      }
    }
    return cancelled;
  }

  clearEstop(): void {
    this.syncPersistedEstop();
    this.persistedEstop?.writeEstopState?.({
      estopped: false,
      estopEpoch: this.estopEpoch,
    });
    this.localEstopDirty = false;
    this.estopped = false;
  }
}

export function createAfDelegationManagerForTest(
  opts: AfDelegationManagerOptions,
  overrides: { allowSelfReportDone?: boolean } = {},
): AfDelegationManager {
  assertVitestOnly();
  const internal: InternalAfDelegationManagerOptions = {
    ...opts,
    [INTERNAL_ALLOW_SELF_REPORT]: overrides.allowSelfReportDone === true,
  };
  return new AfDelegationManager(internal);
}
