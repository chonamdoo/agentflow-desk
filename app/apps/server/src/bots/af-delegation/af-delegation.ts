import { createHash } from "node:crypto";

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
  ownerApprovalId?: string;
}

export interface OwnerApprovalGrant {
  approvalId: string;
  botId: string;
  repoId: string;
  taskSha256: string;
  expiresAt?: number;
}

export type OwnerApprovalVerifier = (input: {
  approvalId: string;
  botId: string;
  repoId: string;
  taskSha256: string;
}) => boolean | Promise<boolean>;

export interface AfSubmitResult {
  afRunId: string;
}

export interface AfFreshStatusRead {
  afRunId: string;
  fresh: boolean;
  state: "running" | "done" | "failed" | "needs_you" | "cancelled";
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
    repoId: string;
    task: string;
    acceptance: string;
    taskSha256: string;
  }): Promise<AfSubmitResult>;
  readRunStatus(afRunId: string): Promise<AfFreshStatusRead>;
  cancelRun?(afRunId: string): Promise<void> | void;
}

export interface TamperGateVerdict {
  passed: boolean;
  verdictSha256: string;
  reasons?: string[];
}

export interface TamperGatePort {
  evaluate(input: { afRunId: string; diffSnapshot: string }): Promise<TamperGateVerdict>;
}

export interface AfRunDeliverableReceipt {
  type: "af_run";
  delegationId: string;
  afRunId: string;
  headCommit: string;
  runDoneEventSha256: string;
  tamperVerdictSha256: string;
  artifactSha256: string;
  evidence: {
    diffSummary: string;
    scopeExecOutputSha256: string;
    visualEvidenceSha256?: string;
  };
}

export interface AfDelegationRecord {
  delegationId: string;
  botId: string;
  runId: string;
  stepId: string;
  repoId: string;
  taskSha256: string;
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
      reason: "tainted_chain" | "repeat_failed_task" | "autonomy_requires_approval";
      taskSha256: string;
      repoId: string;
    }
  | {
      outcome: "denied";
      reason: "repo_not_allowed" | "estop_active" | "delegation_cancelled";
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

export interface AfDelegationManagerOptions {
  controlBridge: ControlBridgePort;
  tamperGate: TamperGatePort;
  verifyOwnerApproval?: OwnerApprovalVerifier;
  now?: () => number;
  allowSelfReportDoneForTest?: boolean;
}

function sha256Hex(parts: readonly string[]): string {
  const hash = createHash("sha256");
  for (const part of parts) {
    hash.update(part, "utf8");
    hash.update("\0", "utf8");
  }
  return hash.digest("hex");
}

function repoInScope(repoId: string, allowed: ReadonlySet<string> | readonly string[]): boolean {
  if (Array.isArray(allowed)) return allowed.includes(repoId);
  return (allowed as ReadonlySet<string>).has(repoId);
}

function normalizeTaskText(text: string): string {
  return text.trim().replace(/\s+/g, " ").toLowerCase();
}

export function computeTaskSha256(input: {
  repoId: string;
  task: string;
  acceptance: string;
}): string {
  return sha256Hex([
    input.repoId.trim(),
    normalizeTaskText(input.task),
    normalizeTaskText(input.acceptance),
  ]);
}

export class AfDelegationManager {
  private readonly records = new Map<string, AfDelegationRecord>();
  private readonly failedTaskKeys = new Set<string>();
  private readonly ownerApprovals = new Map<string, OwnerApprovalGrant>();
  private readonly consumedApprovalIds = new Set<string>();
  private readonly now: () => number;
  private estopped = false;
  private seq = 0;

  private markApprovalConsumed(approvalId: string): void {
    this.consumedApprovalIds.delete(approvalId);
    this.consumedApprovalIds.add(approvalId);
    while (this.consumedApprovalIds.size > 4096) {
      const oldest = this.consumedApprovalIds.values().next().value;
      if (oldest === undefined) break;
      this.consumedApprovalIds.delete(oldest);
    }
  }

  constructor(private readonly opts: AfDelegationManagerOptions) {
    this.now = opts.now ?? Date.now;
  }

  get(delegationId: string): AfDelegationRecord | undefined {
    const rec = this.records.get(delegationId);
    return rec ? { ...rec } : undefined;
  }

  registerOwnerApproval(grant: OwnerApprovalGrant): void {
    if (!grant.approvalId || !grant.botId || !grant.repoId || !grant.taskSha256) {
      throw new Error("Invalid owner approval grant");
    }
    this.ownerApprovals.set(grant.approvalId, { ...grant });
  }

  private async consumeOwnerApproval(input: {
    approvalId: string | undefined;
    botId: string;
    repoId: string;
    taskSha256: string;
  }): Promise<boolean> {
    if (!input.approvalId || this.consumedApprovalIds.has(input.approvalId)) return false;
    if (this.opts.verifyOwnerApproval) {
      const ok = Boolean(
        await this.opts.verifyOwnerApproval({
          approvalId: input.approvalId,
          botId: input.botId,
          repoId: input.repoId,
          taskSha256: input.taskSha256,
        }),
      );
      if (!ok || this.estopped || this.consumedApprovalIds.has(input.approvalId)) return false;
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
      grant.taskSha256 !== input.taskSha256
    ) {
      return false;
    }
    this.ownerApprovals.delete(input.approvalId);
    this.markApprovalConsumed(input.approvalId);
    return true;
  }

  async delegate(req: AfDelegationRequest): Promise<DelegationStartOutcome> {
    if (this.estopped) {
      return { outcome: "denied", reason: "estop_active" };
    }
    if (!req.repoId || !repoInScope(req.repoId, req.allowedRepoIds)) {
      return { outcome: "denied", reason: "repo_not_allowed" };
    }
    const taskSha256 = computeTaskSha256({
      repoId: req.repoId,
      task: req.task,
      acceptance: req.acceptance,
    });
    const repeatKey = `${req.botId}:${req.repoId}:${taskSha256}`;

    const requiredAskReason:
      | "tainted_chain"
      | "repeat_failed_task"
      | "autonomy_requires_approval"
      | null =
      req.taint === 1
        ? "tainted_chain"
        : this.failedTaskKeys.has(repeatKey)
          ? "repeat_failed_task"
          : req.autonomyLevel < 2
            ? "autonomy_requires_approval"
            : null;

    if (requiredAskReason !== null) {
      const approved = await this.consumeOwnerApproval({
        approvalId: req.ownerApprovalId,
        botId: req.botId,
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
      if (this.estopped) {
        return { outcome: "denied", reason: "estop_active" };
      }
    }

    this.seq += 1;
    const delegationId = `afdel_${this.seq}`;
    const record: AfDelegationRecord = {
      delegationId,
      botId: req.botId,
      runId: req.runId,
      stepId: req.stepId,
      repoId: req.repoId,
      taskSha256,
      taint: req.taint,
      afRunId: null,
      status: "PENDING",
      observedAt: null,
      runDoneEventSha256: null,
      tamperVerdictSha256: null,
      receipt: null,
    };
    this.records.set(delegationId, record);

    const submitted = await this.opts.controlBridge.submitRun({
      repoId: req.repoId,
      task: req.task,
      acceptance: req.acceptance,
      taskSha256,
    });
    record.afRunId = submitted.afRunId;
    record.observedAt = this.now();
    if (this.estopped) {
      record.status = "CANCELLED";
      this.notifyCancelRun(submitted.afRunId);
      return { outcome: "denied", reason: "estop_active" };
    }
    if (record.status === "CANCELLED") {
      this.notifyCancelRun(submitted.afRunId);
      return { outcome: "denied", reason: "delegation_cancelled" };
    }
    record.status = "RUNNING";
    return { outcome: "submitted", delegation: { ...record } };
  }

  private notifyCancelRun(afRunId: string | null): void {
    if (!afRunId || !this.opts.controlBridge.cancelRun) return;
    try {
      const res = this.opts.controlBridge.cancelRun(afRunId);
      if (res && typeof res.catch === "function") {
        void res.catch(() => {});
      }
    } catch {}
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
    if (this.estopped) {
      record.status = "CANCELLED";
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
    const record = this.records.get(delegationId);
    if (!record?.afRunId) {
      throw new Error(`Unknown or unsubmitted delegation: ${delegationId}`);
    }
    const preGuard = this.checkImmutableOrAborted(record);
    if (preGuard) return preGuard;

    if (this.opts.allowSelfReportDoneForTest && opts.botSelfReportedDone) {
      const receipt: AfRunDeliverableReceipt = {
        type: "af_run",
        delegationId: record.delegationId,
        afRunId: record.afRunId,
        headCommit: "unverified-self-report",
        runDoneEventSha256: "unverified",
        tamperVerdictSha256: "unverified",
        artifactSha256: sha256Hex([record.afRunId, "self-report"]),
        evidence: { diffSummary: "self-reported", scopeExecOutputSha256: "unverified" },
      };
      record.status = "DONE_VERIFIED";
      record.receipt = receipt;
      return { status: "DONE_VERIFIED", delegation: { ...record }, receipt };
    }

    const freshRead = await this.opts.controlBridge.readRunStatus(record.afRunId);
    record.observedAt = this.now();
    const postReadGuard = this.checkImmutableOrAborted(record);
    if (postReadGuard) return postReadGuard;

    if (!freshRead.fresh) {
      return {
        status: "RUNNING",
        delegation: { ...record },
        reason: "cached_read_not_accepted",
        countsTowardFailureStreak: false,
      };
    }

    const repeatKey = `${record.botId}:${record.repoId}:${record.taskSha256}`;

    if (freshRead.state === "running") {
      record.status = "RUNNING";
      return {
        status: "RUNNING",
        delegation: { ...record },
        reason: "af_run_still_running",
        countsTowardFailureStreak: false,
      };
    }

    if (freshRead.state === "failed" || freshRead.state === "cancelled") {
      record.status = freshRead.state === "cancelled" ? "CANCELLED" : "FAILED";
      this.failedTaskKeys.add(repeatKey);
      return {
        status: record.status,
        delegation: { ...record },
        reason: `af_run_${freshRead.state}`,
        countsTowardFailureStreak: freshRead.state === "failed",
      };
    }

    if (freshRead.state === "needs_you") {
      record.status = "NEEDS_YOU";
      this.failedTaskKeys.add(repeatKey);
      return {
        status: "NEEDS_YOU",
        delegation: { ...record },
        reason: "af_run_needs_you",
        countsTowardFailureStreak: true,
      };
    }

    if (
      !freshRead.headCommit ||
      !freshRead.runDoneEventSha256 ||
      !freshRead.evidence?.diffSummary ||
      !freshRead.evidence.scopeExecOutputSha256
    ) {
      record.status = "FAILED";
      this.failedTaskKeys.add(repeatKey);
      return {
        status: "FAILED",
        delegation: { ...record },
        reason: "missing_run_done_evidence",
        countsTowardFailureStreak: true,
      };
    }

    if (typeof freshRead.diffSnapshot !== "string" || freshRead.diffSnapshot.trim().length === 0) {
      record.status = "FAILED";
      this.failedTaskKeys.add(repeatKey);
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
    });
    const postTamperGuard = this.checkImmutableOrAborted(record);
    if (postTamperGuard) return postTamperGuard;

    if (!tamper.passed) {
      record.status = "FAILED";
      record.tamperVerdictSha256 = tamper.verdictSha256;
      this.failedTaskKeys.add(repeatKey);
      return {
        status: "FAILED",
        delegation: { ...record },
        reason: "tamper_gate_failed",
        countsTowardFailureStreak: true,
      };
    }

    const artifactSha256 = sha256Hex([
      record.afRunId,
      freshRead.headCommit,
      freshRead.runDoneEventSha256,
      tamper.verdictSha256,
    ]);
    const receipt: AfRunDeliverableReceipt = {
      type: "af_run",
      delegationId: record.delegationId,
      afRunId: record.afRunId,
      headCommit: freshRead.headCommit,
      runDoneEventSha256: freshRead.runDoneEventSha256,
      tamperVerdictSha256: tamper.verdictSha256,
      artifactSha256,
      evidence: freshRead.evidence,
    };
    record.status = "DONE_VERIFIED";
    record.runDoneEventSha256 = freshRead.runDoneEventSha256;
    record.tamperVerdictSha256 = tamper.verdictSha256;
    record.receipt = receipt;
    return { status: "DONE_VERIFIED", delegation: { ...record }, receipt };
  }

  cancelWaiting(delegationId: string): boolean {
    const rec = this.records.get(delegationId);
    if (!rec) return false;
    if (rec.status === "DONE_VERIFIED" || rec.status === "FAILED" || rec.status === "CANCELLED") {
      return false;
    }
    rec.status = "CANCELLED";
    this.notifyCancelRun(rec.afRunId);
    return true;
  }

  estop(): number {
    this.estopped = true;
    this.ownerApprovals.clear();
    let cancelled = 0;
    for (const rec of this.records.values()) {
      if (rec.status === "PENDING" || rec.status === "SUBMITTED" || rec.status === "RUNNING") {
        rec.status = "CANCELLED";
        this.notifyCancelRun(rec.afRunId);
        cancelled += 1;
      }
    }
    return cancelled;
  }

  clearEstop(): void {
    this.estopped = false;
  }
}
