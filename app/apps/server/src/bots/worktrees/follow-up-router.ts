import { createHash, randomBytes } from "node:crypto";
import {
  CODING_STATUS_PROBE_TIMEOUT_MS,
  type CodingStatusProbeResult,
  CodingStatusProbeResultSchema,
  type FollowUpItem,
  MAX_FOLLOW_UPS_PER_WORKTREE,
  type ReadOnlyPtyViewDescriptor,
  ReadOnlyPtyViewDescriptorSchema,
  SafeIdentifierSchema,
} from "../../../../../packages/contracts/src/p45-worktrees";
import { type WorktreeStore, WorktreeStoreError } from "./worktree-store";

const UUIDV5_NAMESPACE_BYTES = Buffer.from("6ba7b8109dad11d180b400c04fd430c8", "hex");

export class FollowUpRouterError extends Error {
  readonly code:
    | "E_TAINTED_FOLLOWUP_APPROVAL_REQUIRED"
    | "E_APPROVAL_CAS_FAILED"
    | "E_RUN_NOT_TERMINAL"
    | "E_NO_QUEUED_FOLLOWUP"
    | "E_PTY_SESSION_MISMATCH"
    | "E_PTY_VIEWER_EXPIRED";

  constructor(
    code:
      | "E_TAINTED_FOLLOWUP_APPROVAL_REQUIRED"
      | "E_APPROVAL_CAS_FAILED"
      | "E_RUN_NOT_TERMINAL"
      | "E_NO_QUEUED_FOLLOWUP"
      | "E_PTY_SESSION_MISMATCH"
      | "E_PTY_VIEWER_EXPIRED",
    message: string,
  ) {
    super(message);
    this.name = "FollowUpRouterError";
    this.code = code;
  }
}

export interface ControlBridgeRunStatus {
  afRunId: string;
  state: "running" | "waiting" | "done" | "failed" | "aborted" | "unknown";
  terminal: boolean;
  runDoneEventSha256?: string;
  headCommitSha?: string;
}

export interface ControlBridgeStatusPort {
  readRunStatus(afRunId: string): Promise<ControlBridgeRunStatus>;
}

export interface FollowUpApprovalConsumePort {
  consumeFollowUpApproval(params: {
    approvalId: string;
    botId: string;
    worktreeId: string;
    repoId: string;
    briefSha256: string;
  }): Promise<boolean>;
}

export interface AfDelegationSubmitPort {
  submitNewRun(params: {
    requestId: string;
    botId: string;
    repoId: string;
    rawTask: string;
    rawAcceptance: string;
  }): Promise<{ afRunId: string }>;
}

export interface PtySessionRegistryPort {
  getLiveSession(
    sessionId: string,
  ): { sessionId: string; generation: number; alive: boolean } | null;
}

export function computeLosslessBriefSha256(
  repoId: string,
  rawTask: string,
  rawAcceptance: string,
): string {
  return createHash("sha256")
    .update(JSON.stringify([repoId, rawTask, rawAcceptance]), "utf8")
    .digest("hex");
}

export function computeDeterministicDelegationRequestId(
  repoId: string,
  rawTask: string,
  rawAcceptance: string,
): string {
  const payload = Buffer.from(JSON.stringify([repoId, rawTask, rawAcceptance]), "utf8");
  const digest = createHash("sha1").update(UUIDV5_NAMESPACE_BYTES).update(payload).digest();
  const bytes = Buffer.from(digest.subarray(0, 16));
  const b6 = bytes[6] ?? 0;
  const b8 = bytes[8] ?? 0;
  bytes[6] = (b6 & 0x0f) | 0x50;
  bytes[8] = (b8 & 0x3f) | 0x80;
  const hex = bytes.toString("hex");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20, 32)}`;
}

export interface FollowUpRouterOptions {
  store: WorktreeStore;
  controlBridge: ControlBridgeStatusPort;
  approvalConsume: FollowUpApprovalConsumePort;
  delegationSubmit: AfDelegationSubmitPort;
  ptyRegistry?: PtySessionRegistryPort;
  probeTimeoutMs?: number;
  ptyViewerTtlMs?: number;
  clock?: () => number;
}

export class FollowUpRouter {
  private readonly store: WorktreeStore;
  private readonly controlBridge: ControlBridgeStatusPort;
  private readonly approvalConsume: FollowUpApprovalConsumePort;
  private readonly delegationSubmit: AfDelegationSubmitPort;
  private readonly ptyRegistry?: PtySessionRegistryPort;
  private readonly probeTimeoutMs: number;
  private readonly ptyViewerTtlMs: number;
  private readonly clock: () => number;
  private readonly statusCache = new Map<string, ControlBridgeRunStatus>();
  private readonly ptyViewers = new Map<string, ReadOnlyPtyViewDescriptor>();

  constructor(options: FollowUpRouterOptions) {
    this.store = options.store;
    this.controlBridge = options.controlBridge;
    this.approvalConsume = options.approvalConsume;
    this.delegationSubmit = options.delegationSubmit;
    this.ptyRegistry = options.ptyRegistry;
    this.probeTimeoutMs = options.probeTimeoutMs ?? CODING_STATUS_PROBE_TIMEOUT_MS;
    this.ptyViewerTtlMs = options.ptyViewerTtlMs ?? 5 * 60_000;
    this.clock = options.clock ?? (() => Date.now());
  }

  async probeCodingStatus(afRunId: string): Promise<CodingStatusProbeResult> {
    const safeRunId = SafeIdentifierSchema.parse(afRunId);
    const startedAt = this.clock();
    let timerId: ReturnType<typeof setTimeout> | null = null;
    const timeoutSentinel = Symbol("probe_timeout");

    try {
      const livePromise = this.controlBridge.readRunStatus(safeRunId).catch(() => null);
      const timeoutPromise = new Promise<typeof timeoutSentinel>((resolveTimeout) => {
        timerId = setTimeout(() => resolveTimeout(timeoutSentinel), this.probeTimeoutMs);
      });
      const raceWinner = await Promise.race([livePromise, timeoutPromise]);
      const endedAt = this.clock();
      const latencyMs = Math.max(0, endedAt - startedAt);

      if (raceWinner === timeoutSentinel || raceWinner === null) {
        const cached = this.statusCache.get(safeRunId);
        return CodingStatusProbeResultSchema.parse({
          afRunId: safeRunId,
          state: cached?.state ?? "unknown",
          terminal: cached?.terminal ?? false,
          runDoneEventSha256: cached?.runDoneEventSha256,
          headCommitSha: cached?.headCommitSha,
          staleProbe: true,
          probedAt: endedAt,
          latencyMs,
        });
      }

      this.statusCache.set(safeRunId, raceWinner);
      return CodingStatusProbeResultSchema.parse({
        afRunId: safeRunId,
        state: raceWinner.state,
        terminal: raceWinner.terminal,
        runDoneEventSha256: raceWinner.runDoneEventSha256,
        headCommitSha: raceWinner.headCommitSha,
        staleProbe: false,
        probedAt: endedAt,
        latencyMs,
      });
    } finally {
      if (timerId !== null) {
        clearTimeout(timerId);
      }
    }
  }

  async enqueueBotFollowUp(params: {
    worktreeId: string;
    botId: string;
    repoId: string;
    rawTask: string;
    rawAcceptance: string;
    taint: 0 | 1;
    approvalId?: string;
  }): Promise<{ item: FollowUpItem; deduplicated: boolean }> {
    const briefSha256 = computeLosslessBriefSha256(
      params.repoId,
      params.rawTask,
      params.rawAcceptance,
    );

    const preCheck = this.store.checkFollowUpEnqueue(params.worktreeId, briefSha256);
    if (preCheck.status === "duplicate") {
      return { item: preCheck.existing, deduplicated: true };
    }
    if (preCheck.status === "full") {
      throw new WorktreeStoreError(
        "E_FOLLOWUP_QUEUE_FULL",
        `Follow-up queue cap (${MAX_FOLLOW_UPS_PER_WORKTREE}) exceeded for worktree "${params.worktreeId}"`,
      );
    }

    if (params.taint === 1) {
      if (!params.approvalId || params.approvalId.trim().length === 0) {
        throw new FollowUpRouterError(
          "E_TAINTED_FOLLOWUP_APPROVAL_REQUIRED",
          "Tainted bot follow-up requires an owner approval CAS",
        );
      }
      const consumed = await this.approvalConsume.consumeFollowUpApproval({
        approvalId: params.approvalId,
        botId: params.botId,
        worktreeId: params.worktreeId,
        repoId: params.repoId,
        briefSha256,
      });
      if (!consumed) {
        throw new FollowUpRouterError(
          "E_APPROVAL_CAS_FAILED",
          `Owner approval CAS failed for follow-up "${params.approvalId}"`,
        );
      }
    }

    return this.store.enqueueFollowUp({
      worktreeId: params.worktreeId,
      botId: params.botId,
      repoId: params.repoId,
      rawTask: params.rawTask,
      rawAcceptance: params.rawAcceptance,
      briefSha256,
      taint: params.taint,
      approvalId: params.approvalId ?? null,
    });
  }

  async drainNextFollowUpForNewDelegation(params: {
    worktreeId: string;
    priorAfRunId: string;
  }): Promise<{ followUp: FollowUpItem; requestId: string; delegatedAfRunId: string }> {
    const freshStatus = await this.controlBridge.readRunStatus(
      SafeIdentifierSchema.parse(params.priorAfRunId),
    );
    this.statusCache.set(freshStatus.afRunId, freshStatus);
    if (!freshStatus.terminal) {
      throw new FollowUpRouterError(
        "E_RUN_NOT_TERMINAL",
        `Prior af run "${freshStatus.afRunId}" is still "${freshStatus.state}"; refusing follow-up dispatch`,
      );
    }

    const queued = this.store.listQueuedFollowUps(params.worktreeId);
    const next = queued[0];
    if (!next) {
      throw new FollowUpRouterError(
        "E_NO_QUEUED_FOLLOWUP",
        `No queued follow-ups for worktree "${params.worktreeId}"`,
      );
    }

    const requestId =
      next.delegatedRequestId ??
      computeDeterministicDelegationRequestId(next.repoId, next.rawTask, next.rawAcceptance);

    this.store.beginDispatchFollowUp(next.followUpId, requestId);
    let submission: { afRunId: string };
    try {
      submission = await this.delegationSubmit.submitNewRun({
        requestId,
        botId: next.botId,
        repoId: next.repoId,
        rawTask: next.rawTask,
        rawAcceptance: next.rawAcceptance,
      });
    } catch (err) {
      this.store.rollbackDispatchFollowUp(next.followUpId);
      throw err;
    }

    const dispatched = this.store.completeDispatchFollowUp(next.followUpId);
    return {
      followUp: dispatched,
      requestId,
      delegatedAfRunId: submission.afRunId,
    };
  }

  createReadOnlyPtyViewDescriptor(params: {
    sessionId: string;
    generation: number;
  }): ReadOnlyPtyViewDescriptor {
    const safeSessionId = SafeIdentifierSchema.parse(params.sessionId);
    if (!this.ptyRegistry) {
      throw new FollowUpRouterError(
        "E_PTY_SESSION_MISMATCH",
        "PTY session registry is required to issue a verified read-only viewer token",
      );
    }
    const live = this.ptyRegistry.getLiveSession(safeSessionId);
    if (!live?.alive || live.generation !== params.generation) {
      throw new FollowUpRouterError(
        "E_PTY_SESSION_MISMATCH",
        `Live PTY session "${safeSessionId}" generation ${params.generation} mismatch`,
      );
    }
    const now = this.clock();
    const descriptor = ReadOnlyPtyViewDescriptorSchema.parse({
      viewerToken: `ptyv_${randomBytes(16).toString("hex")}`,
      sessionId: safeSessionId,
      generation: params.generation,
      mode: "read_only",
      issuedAt: now,
      expiresAt: now + this.ptyViewerTtlMs,
      detached: false,
    });
    this.ptyViewers.set(descriptor.viewerToken, descriptor);
    return { ...descriptor };
  }

  validateReadOnlyPtyViewer(viewerToken: string): ReadOnlyPtyViewDescriptor {
    const found = this.ptyViewers.get(viewerToken);
    if (!found || found.detached) {
      throw new FollowUpRouterError(
        "E_PTY_VIEWER_EXPIRED",
        "PTY viewer token is detached or unknown",
      );
    }
    if (this.clock() >= found.expiresAt) {
      this.ptyViewers.delete(viewerToken);
      throw new FollowUpRouterError("E_PTY_VIEWER_EXPIRED", "PTY viewer token expired");
    }
    if (!this.ptyRegistry) {
      throw new FollowUpRouterError(
        "E_PTY_SESSION_MISMATCH",
        "PTY session registry unavailable for viewer validation",
      );
    }
    const live = this.ptyRegistry.getLiveSession(found.sessionId);
    if (!live?.alive || live.generation !== found.generation) {
      throw new FollowUpRouterError(
        "E_PTY_SESSION_MISMATCH",
        `PTY session "${found.sessionId}" generation invalidated`,
      );
    }
    return { ...found };
  }

  detachReadOnlyPtyViewer(viewerToken: string): boolean {
    const found = this.ptyViewers.get(viewerToken);
    if (!found) {
      return false;
    }
    this.ptyViewers.set(viewerToken, { ...found, detached: true });
    return true;
  }
}
