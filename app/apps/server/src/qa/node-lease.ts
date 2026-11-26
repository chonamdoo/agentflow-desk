import { randomUUID } from "node:crypto";
import type {
  QaAttempt,
  QaNodeClaimRequest,
  QaNodeClaimResponse,
  QaNodeHeartbeatResponse,
  QaNodeReportRequest,
  QaPlatform,
} from "@codeden/contracts";
import { and, asc, eq, inArray } from "drizzle-orm";
import type { Db } from "../db/client";
import { qaAttempts, qaNodes, qaRequests } from "../db/schema-qa";
import { badRequest, conflict, forbidden, notFound, ServiceError } from "../services/errors";
import type { QaArtifactStore, StoreQaArtifactResult } from "./artifact-store";
import type { QaService, ReportQaAttemptResult } from "./service";

export class QaNodeUnauthorizedError extends Error {
  readonly code = "qa_node_unauthorized" as const;
  readonly status = 401 as const;

  constructor(message: string) {
    super(message);
    this.name = "QaNodeUnauthorizedError";
  }
}

export const DEFAULT_QA_LEASE_TTL_MS = 60_000;
export const DEFAULT_QA_LEASE_SWEEP_INTERVAL_MS = 5_000;

const ALL_PLATFORMS: readonly QaPlatform[] = ["android", "ios"];
const SAFE_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/;

export interface QaNodeRecord {
  readonly nodeId: string;
  readonly sessionId: string;
  readonly label: string;
  readonly platforms: readonly QaPlatform[];
  readonly projectIds: readonly string[];
  readonly state: "active" | "revoked";
  readonly lastSeenAt: string | null;
  readonly createdAt: string;
  readonly updatedAt: string;
}

export interface QaNodeLeaseManagerOptions {
  readonly db: Db;
  readonly qaService: QaService;
  readonly artifactStore: QaArtifactStore;
  readonly leaseTtlMs?: number;
  readonly monotonicNowMs?: () => number;
  readonly wallNowMs?: () => number;
  readonly newLeaseId?: () => string;
  readonly newNodeId?: () => string;
  readonly dispatchEnabled?: boolean | (() => boolean);
}

export interface QaNodeLeaseTargetInput {
  readonly leaseId: string;
  readonly requestId?: string;
  readonly platform?: QaPlatform;
  readonly attempt?: number;
}

export interface QaNodeStartedResponse {
  readonly ok: true;
  readonly requestId: string;
  readonly platform: QaPlatform;
  readonly attempt: number;
  readonly state: "running";
  readonly cancelRequested: boolean;
  readonly leaseExpiresInMs: number;
}

export interface QaNodeUploadArtifactInput {
  readonly requestId: string;
  readonly platform: QaPlatform;
  readonly attempt: number;
  readonly artifactId: string;
  readonly kind: string;
  readonly leaseId: string;
  readonly bytes: Uint8Array;
  readonly expectedSha256?: string;
  readonly expectedBytes?: number;
}

export interface QaNodeReportInput extends QaNodeReportRequest {
  readonly requestId?: string;
  readonly platform?: QaPlatform;
  readonly attempt?: number;
}

export interface QaLeaseSweepResult {
  readonly expiredPreStart: number;
  readonly expiredRunning: number;
}

interface ActiveLeaseDeadline {
  readonly leaseId: string;
  readonly nodeId: string;
  deadlineMonoMs: number;
}

function attemptKey(requestId: string, platform: QaPlatform, attempt: number): string {
  return `${requestId}\0${platform}\0${attempt}`;
}

function parseJsonStringArray<T extends string>(raw: string | null): T[] {
  if (!raw) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed)
      ? parsed.filter((item): item is T => typeof item === "string")
      : [];
  } catch {
    return [];
  }
}

function mapNodeRow(row: typeof qaNodes.$inferSelect): QaNodeRecord {
  const platforms = parseJsonStringArray<QaPlatform>(row.platformsJson).filter(
    (p): p is QaPlatform => p === "android" || p === "ios",
  );
  return {
    nodeId: row.nodeId,
    sessionId: row.sessionId,
    label: row.label,
    platforms: platforms.length > 0 ? platforms : [...ALL_PLATFORMS],
    projectIds: parseJsonStringArray<string>(row.projectIdsJson),
    state: row.state,
    lastSeenAt: row.lastSeenAt,
    createdAt: row.createdAt,
    updatedAt: row.updatedAt,
  };
}

function assertSafeId(value: string, label: string): void {
  if (!SAFE_ID_RE.test(value) || value.includes("..")) {
    throw badRequest(`Invalid ${label}`);
  }
}

export class QaNodeLeaseManager {
  private readonly db: Db;
  private readonly qaService: QaService;
  private readonly artifactStore: QaArtifactStore;
  private readonly leaseTtlMs: number;
  private readonly monotonicNowMs: () => number;
  private readonly wallNowMs: () => number;
  private readonly newLeaseId: () => string;
  private readonly newNodeId: () => string;
  private readonly resolveDispatchEnabled: () => boolean;
  private readonly activeDeadlines = new Map<string, ActiveLeaseDeadline>();
  private sweepTimer: ReturnType<typeof setInterval> | undefined;

  constructor(opts: QaNodeLeaseManagerOptions) {
    this.db = opts.db;
    this.qaService = opts.qaService;
    this.artifactStore = opts.artifactStore;
    this.leaseTtlMs = opts.leaseTtlMs ?? DEFAULT_QA_LEASE_TTL_MS;
    this.monotonicNowMs = opts.monotonicNowMs ?? (() => Math.trunc(performance.now()));
    this.wallNowMs = opts.wallNowMs ?? (() => Date.now());
    this.newLeaseId = opts.newLeaseId ?? (() => `lease_${randomUUID()}`);
    this.newNodeId = opts.newNodeId ?? (() => `qa-node-${randomUUID()}`);
    const dispatchEnabled = opts.dispatchEnabled;
    this.resolveDispatchEnabled =
      typeof dispatchEnabled === "function"
        ? dispatchEnabled
        : dispatchEnabled !== undefined
          ? () => dispatchEnabled
          : () => this.qaService.isDispatchEnabled();
  }

  start(intervalMs = DEFAULT_QA_LEASE_SWEEP_INTERVAL_MS): void {
    this.rearmLeasesOnStartup();
    if (this.sweepTimer) return;
    this.sweepTimer = setInterval(() => {
      this.sweepExpiredLeases();
    }, intervalMs);
    this.sweepTimer.unref?.();
  }

  stop(): void {
    if (this.sweepTimer) {
      clearInterval(this.sweepTimer);
      this.sweepTimer = undefined;
    }
  }

  rearmLeasesOnStartup(): number {
    const nowMono = this.monotonicNowMs();
    const nextDeadline = nowMono + this.leaseTtlMs;
    const rows = this.db
      .select()
      .from(qaAttempts)
      .where(inArray(qaAttempts.state, ["leased", "running"]))
      .all();

    let rearmed = 0;
    for (const row of rows) {
      if (!row.leaseId || !row.leasedByNodeId) continue;
      const key = attemptKey(row.requestId, row.platform, row.attempt);
      this.activeDeadlines.set(key, {
        leaseId: row.leaseId,
        nodeId: row.leasedByNodeId,
        deadlineMonoMs: nextDeadline,
      });
      this.db
        .update(qaAttempts)
        .set({ leaseExpiresMonoMs: nextDeadline })
        .where(
          and(
            eq(qaAttempts.requestId, row.requestId),
            eq(qaAttempts.platform, row.platform),
            eq(qaAttempts.attempt, row.attempt),
          ),
        )
        .run();
      rearmed += 1;
    }
    return rearmed;
  }

  registerNode(input: {
    readonly sessionId: string;
    readonly label: string;
    readonly platforms?: readonly QaPlatform[];
    readonly projectIds?: readonly string[];
  }): QaNodeRecord {
    const existing = this.getNodeBySessionId(input.sessionId);
    if (existing && existing.state === "active") {
      return existing;
    }
    const nowIso = new Date(this.wallNowMs()).toISOString();
    const platforms =
      input.platforms && input.platforms.length > 0
        ? [...new Set(input.platforms)]
        : [...ALL_PLATFORMS];
    const projectIds = input.projectIds ? [...new Set(input.projectIds)] : [];
    const nodeId = this.newNodeId();
    const label = input.label.trim() || "QA Node";

    this.db
      .insert(qaNodes)
      .values({
        nodeId,
        sessionId: input.sessionId,
        label,
        platformsJson: JSON.stringify(platforms),
        projectIdsJson: JSON.stringify(projectIds),
        state: "active",
        lastSeenAt: nowIso,
        createdAt: nowIso,
        updatedAt: nowIso,
      })
      .run();

    const stored = this.getNodeBySessionId(input.sessionId);
    if (!stored) {
      throw conflict(`Failed to register QA node for session ${input.sessionId}`);
    }
    return stored;
  }

  getNodeBySessionId(sessionId: string): QaNodeRecord | null {
    const row = this.db.select().from(qaNodes).where(eq(qaNodes.sessionId, sessionId)).get();
    return row ? mapNodeRow(row) : null;
  }

  listNodes(): QaNodeRecord[] {
    return this.db.select().from(qaNodes).orderBy(asc(qaNodes.createdAt)).all().map(mapNodeRow);
  }

  revokeNodeBySessionId(sessionId: string): boolean {
    const nowIso = new Date(this.wallNowMs()).toISOString();
    const res = this.db
      .update(qaNodes)
      .set({ state: "revoked", updatedAt: nowIso })
      .where(eq(qaNodes.sessionId, sessionId))
      .run();
    return res.changes > 0;
  }

  revokeAllNodes(): void {
    const nowIso = new Date(this.wallNowMs()).toISOString();
    this.db.update(qaNodes).set({ state: "revoked", updatedAt: nowIso }).run();
  }

  sweepExpiredLeases(): QaLeaseSweepResult {
    const nowMono = this.monotonicNowMs();
    const nowIso = new Date(this.wallNowMs()).toISOString();
    const rows = this.db
      .select()
      .from(qaAttempts)
      .where(inArray(qaAttempts.state, ["leased", "running"]))
      .all();

    const liveKeys = new Set<string>();
    let expiredPreStart = 0;
    let expiredRunning = 0;

    for (const row of rows) {
      const key = attemptKey(row.requestId, row.platform, row.attempt);
      liveKeys.add(key);

      let tracked = this.activeDeadlines.get(key);
      if (!tracked || tracked.leaseId !== row.leaseId) {
        if (!row.leaseId || !row.leasedByNodeId) continue;
        tracked = {
          leaseId: row.leaseId,
          nodeId: row.leasedByNodeId,
          deadlineMonoMs:
            typeof row.leaseExpiresMonoMs === "number"
              ? row.leaseExpiresMonoMs
              : nowMono + this.leaseTtlMs,
        };
        this.activeDeadlines.set(key, tracked);
      }

      if (nowMono < tracked.deadlineMonoMs) continue;

      this.activeDeadlines.delete(key);
      if (row.state === "leased") {
        const nextState = row.stopRequestedAt !== null ? "cancelled" : "queued";
        this.db
          .update(qaAttempts)
          .set({
            state: nextState,
            leaseId: null,
            leasedByNodeId: null,
            leaseGrantedAt: null,
            leaseExpiresMonoMs: null,
            updatedAt: nowIso,
          })
          .where(
            and(
              eq(qaAttempts.requestId, row.requestId),
              eq(qaAttempts.platform, row.platform),
              eq(qaAttempts.attempt, row.attempt),
              eq(qaAttempts.state, "leased"),
              eq(qaAttempts.leaseId, tracked.leaseId),
            ),
          )
          .run();
        expiredPreStart += 1;
      } else if (row.state === "running") {
        this.qaService.markAttemptUnknown(
          row.requestId,
          row.platform,
          row.attempt,
          "lease_expired",
        );
        expiredRunning += 1;
      }
    }

    for (const key of this.activeDeadlines.keys()) {
      if (!liveKeys.has(key)) {
        this.activeDeadlines.delete(key);
      }
    }

    return { expiredPreStart, expiredRunning };
  }

  claimJob(sessionId: string, req: QaNodeClaimRequest = {}): QaNodeClaimResponse {
    this.sweepExpiredLeases();
    const node = this.requireActiveNode(sessionId);
    this.touchNode(node.nodeId);

    if (!this.resolveDispatchEnabled()) {
      return { job: null };
    }

    const allowedPlatforms = this.intersectPlatforms(node.platforms, req.platforms);
    if (allowedPlatforms.length === 0) {
      return { job: null };
    }
    const allowedProjects = this.intersectProjects(node.projectIds, req.projectIds);
    if (allowedProjects !== null && allowedProjects.length === 0) {
      return { job: null };
    }

    const nowMono = this.monotonicNowMs();
    const deadlineMonoMs = nowMono + this.leaseTtlMs;
    const nowIso = new Date(this.wallNowMs()).toISOString();

    const existingLeased = this.db
      .select()
      .from(qaAttempts)
      .where(and(eq(qaAttempts.state, "leased"), eq(qaAttempts.leasedByNodeId, node.nodeId)))
      .orderBy(asc(qaAttempts.createdAt))
      .all();

    for (const attemptRow of existingLeased) {
      if (!attemptRow.leaseId || attemptRow.stopRequestedAt !== null) continue;
      if (!allowedPlatforms.includes(attemptRow.platform)) continue;
      const reqRow = this.db
        .select()
        .from(qaRequests)
        .where(eq(qaRequests.requestId, attemptRow.requestId))
        .get();
      if (reqRow?.state !== "approved") continue;
      if (allowedProjects !== null && !allowedProjects.includes(reqRow.projectId)) continue;

      this.activeDeadlines.set(
        attemptKey(attemptRow.requestId, attemptRow.platform, attemptRow.attempt),
        {
          leaseId: attemptRow.leaseId,
          nodeId: node.nodeId,
          deadlineMonoMs,
        },
      );
      this.db
        .update(qaAttempts)
        .set({ leaseExpiresMonoMs: deadlineMonoMs, updatedAt: nowIso })
        .where(
          and(
            eq(qaAttempts.requestId, attemptRow.requestId),
            eq(qaAttempts.platform, attemptRow.platform),
            eq(qaAttempts.attempt, attemptRow.attempt),
            eq(qaAttempts.leaseId, attemptRow.leaseId),
          ),
        )
        .run();

      return {
        job: {
          requestId: reqRow.requestId,
          platform: attemptRow.platform,
          attempt: attemptRow.attempt,
          leaseId: attemptRow.leaseId,
          projectId: reqRow.projectId,
          afRun: reqRow.afRun,
          commitSha: reqRow.commitSha,
          suiteId: reqRow.suiteId,
          suiteVersion: reqRow.suiteVersion,
        },
      };
    }

    const claimed = this.db.transaction((tx) => {
      const queuedRows = tx
        .select()
        .from(qaAttempts)
        .where(eq(qaAttempts.state, "queued"))
        .orderBy(asc(qaAttempts.createdAt), asc(qaAttempts.attempt))
        .all();

      for (const candidate of queuedRows) {
        if (candidate.stopRequestedAt !== null) continue;
        if (!allowedPlatforms.includes(candidate.platform)) continue;
        const reqRow = tx
          .select()
          .from(qaRequests)
          .where(eq(qaRequests.requestId, candidate.requestId))
          .get();
        if (reqRow?.state !== "approved") continue;
        if (allowedProjects !== null && !allowedProjects.includes(reqRow.projectId)) continue;

        const leaseId = this.newLeaseId();
        const res = tx
          .update(qaAttempts)
          .set({
            state: "leased",
            leaseId,
            leasedByNodeId: node.nodeId,
            leaseGrantedAt: nowIso,
            leaseExpiresMonoMs: deadlineMonoMs,
            updatedAt: nowIso,
          })
          .where(
            and(
              eq(qaAttempts.requestId, candidate.requestId),
              eq(qaAttempts.platform, candidate.platform),
              eq(qaAttempts.attempt, candidate.attempt),
              eq(qaAttempts.state, "queued"),
            ),
          )
          .run();

        if (res.changes === 1) {
          return {
            requestId: reqRow.requestId,
            platform: candidate.platform,
            attempt: candidate.attempt,
            leaseId,
            projectId: reqRow.projectId,
            afRun: reqRow.afRun,
            commitSha: reqRow.commitSha,
            suiteId: reqRow.suiteId,
            suiteVersion: reqRow.suiteVersion,
          };
        }
      }
      return null;
    });

    if (claimed) {
      this.activeDeadlines.set(attemptKey(claimed.requestId, claimed.platform, claimed.attempt), {
        leaseId: claimed.leaseId,
        nodeId: node.nodeId,
        deadlineMonoMs,
      });
    }

    return { job: claimed };
  }

  ackStarted(sessionId: string, input: QaNodeLeaseTargetInput): QaNodeStartedResponse {
    this.sweepExpiredLeases();
    const node = this.requireActiveNode(sessionId);
    this.touchNode(node.nodeId);

    const row = this.findAttemptForLease(input);
    if (!row) {
      throw conflict("Lease is invalid or expired (stale lease)", "stale_lease");
    }
    this.assertLeaseOwnedByNode(row, node.nodeId);

    const key = attemptKey(row.requestId, row.platform, row.attempt);
    const nowMono = this.monotonicNowMs();
    const deadlineMonoMs = nowMono + this.leaseTtlMs;
    const nowIso = new Date(this.wallNowMs()).toISOString();

    if (row.state === "cancelled") {
      this.activeDeadlines.delete(key);
      throw conflict("QA attempt is already cancelled", "attempt_cancelled");
    }
    if (row.state === "leased" && row.stopRequestedAt !== null) {
      this.db
        .update(qaAttempts)
        .set({
          state: "cancelled",
          leaseId: null,
          leasedByNodeId: null,
          leaseGrantedAt: null,
          leaseExpiresMonoMs: null,
          updatedAt: nowIso,
        })
        .where(
          and(
            eq(qaAttempts.requestId, row.requestId),
            eq(qaAttempts.platform, row.platform),
            eq(qaAttempts.attempt, row.attempt),
          ),
        )
        .run();
      this.activeDeadlines.delete(key);
      throw conflict("QA attempt was cancelled before start", "attempt_cancelled");
    }
    if (row.state === "leased") {
      const updated = this.db
        .update(qaAttempts)
        .set({
          state: "running",
          leaseExpiresMonoMs: deadlineMonoMs,
          updatedAt: nowIso,
        })
        .where(
          and(
            eq(qaAttempts.requestId, row.requestId),
            eq(qaAttempts.platform, row.platform),
            eq(qaAttempts.attempt, row.attempt),
            eq(qaAttempts.state, "leased"),
            eq(qaAttempts.leaseId, input.leaseId),
          ),
        )
        .run();
      if (updated.changes !== 1) {
        throw conflict("Lease is no longer active (stale lease)", "stale_lease");
      }
      this.activeDeadlines.set(key, {
        leaseId: input.leaseId,
        nodeId: node.nodeId,
        deadlineMonoMs,
      });
      return {
        ok: true,
        requestId: row.requestId,
        platform: row.platform,
        attempt: row.attempt,
        state: "running",
        cancelRequested: false,
        leaseExpiresInMs: this.leaseTtlMs,
      };
    }
    if (row.state === "running") {
      this.activeDeadlines.set(key, {
        leaseId: input.leaseId,
        nodeId: node.nodeId,
        deadlineMonoMs,
      });
      this.db
        .update(qaAttempts)
        .set({ leaseExpiresMonoMs: deadlineMonoMs, updatedAt: nowIso })
        .where(
          and(
            eq(qaAttempts.requestId, row.requestId),
            eq(qaAttempts.platform, row.platform),
            eq(qaAttempts.attempt, row.attempt),
          ),
        )
        .run();
      return {
        ok: true,
        requestId: row.requestId,
        platform: row.platform,
        attempt: row.attempt,
        state: "running",
        cancelRequested: row.stopRequestedAt !== null,
        leaseExpiresInMs: this.leaseTtlMs,
      };
    }

    throw conflict(`Cannot start QA attempt in state "${row.state}" (stale lease)`, "stale_lease");
  }

  heartbeat(sessionId: string, input: QaNodeLeaseTargetInput): QaNodeHeartbeatResponse {
    this.sweepExpiredLeases();
    const node = this.requireActiveNode(sessionId);
    this.touchNode(node.nodeId);

    const row = this.findAttemptForLease(input);
    if (!row) {
      throw conflict("Lease is invalid or expired (stale lease)", "stale_lease");
    }
    this.assertLeaseOwnedByNode(row, node.nodeId);

    if (row.state === "cancelled") {
      throw conflict("QA attempt is already cancelled", "attempt_cancelled");
    }
    if (row.state !== "leased" && row.state !== "running") {
      throw conflict(`Lease is not active in state "${row.state}" (stale lease)`, "stale_lease");
    }

    const nowMono = this.monotonicNowMs();
    const deadlineMonoMs = nowMono + this.leaseTtlMs;
    const nowIso = new Date(this.wallNowMs()).toISOString();
    const key = attemptKey(row.requestId, row.platform, row.attempt);
    this.activeDeadlines.set(key, {
      leaseId: input.leaseId,
      nodeId: node.nodeId,
      deadlineMonoMs,
    });
    this.db
      .update(qaAttempts)
      .set({ leaseExpiresMonoMs: deadlineMonoMs, updatedAt: nowIso })
      .where(
        and(
          eq(qaAttempts.requestId, row.requestId),
          eq(qaAttempts.platform, row.platform),
          eq(qaAttempts.attempt, row.attempt),
        ),
      )
      .run();

    return {
      ok: true,
      cancelRequested: row.stopRequestedAt !== null,
      leaseExpiresInMs: this.leaseTtlMs,
    };
  }

  uploadArtifact(sessionId: string, input: QaNodeUploadArtifactInput): StoreQaArtifactResult {
    this.sweepExpiredLeases();
    const node = this.requireActiveNode(sessionId);
    this.touchNode(node.nodeId);
    assertSafeId(input.requestId, "requestId");
    assertSafeId(input.artifactId, "artifactId");

    const row = this.db
      .select()
      .from(qaAttempts)
      .where(
        and(
          eq(qaAttempts.requestId, input.requestId),
          eq(qaAttempts.platform, input.platform),
          eq(qaAttempts.attempt, input.attempt),
        ),
      )
      .get();
    if (!row) {
      throw notFound(`QA attempt not found: ${input.requestId}/${input.platform}/${input.attempt}`);
    }
    if (row.leaseId !== input.leaseId) {
      throw conflict("Artifact upload leaseId does not match attempt lease", "stale_lease");
    }
    this.assertLeaseOwnedByNode(row, node.nodeId);
    if (row.state === "cancelled") {
      throw conflict("Cannot upload artifacts for a cancelled QA attempt", "attempt_cancelled");
    }
    if (row.state !== "running" && row.state !== "unknown" && row.state !== "reported") {
      throw conflict(
        `Cannot upload artifacts before QA attempt has started (state: ${row.state})`,
        "invalid_attempt_state",
      );
    }

    return this.artifactStore.storeArtifact({
      requestId: input.requestId,
      platform: input.platform,
      attempt: input.attempt,
      artifactId: input.artifactId,
      kind: input.kind,
      bytes: input.bytes,
      expectedSha256: input.expectedSha256,
      expectedBytes: input.expectedBytes,
    });
  }

  reportResult(sessionId: string, input: QaNodeReportInput): ReportQaAttemptResult {
    this.sweepExpiredLeases();
    const node = this.requireActiveNode(sessionId);
    this.touchNode(node.nodeId);

    const row = this.findAttemptForLease({
      leaseId: input.leaseId,
      requestId: input.requestId,
      platform: input.platform,
      attempt: input.attempt,
    });
    if (!row) {
      throw conflict("Report leaseId is invalid or expired (stale lease)", "stale_lease");
    }
    this.assertLeaseOwnedByNode(row, node.nodeId);

    if (row.state === "cancelled") {
      throw conflict("QA attempt is already cancelled", "attempt_cancelled");
    }
    if (row.state !== "running" && row.state !== "unknown" && row.state !== "reported") {
      throw conflict(
        `QA attempt must be started before reporting (current state: ${row.state})`,
        "invalid_attempt_state",
      );
    }

    const summaryJson = this.resolveSummaryJsonFromArtifacts(
      row.requestId,
      row.platform,
      row.attempt,
      input.artifactIds,
    );

    const result = this.qaService.reportAttemptResult({
      requestId: row.requestId,
      platform: row.platform,
      attempt: row.attempt,
      status: input.status,
      code: input.code,
      builtCommitSha: input.builtCommitSha,
      artifactSha256: input.artifactSha256,
      installedSha256: input.installedSha256,
      appQaRunId: input.appQaRunId,
      deviceId: input.deviceId,
      deviceName: input.deviceName,
      osVersion: input.osVersion,
      requiredTestIds: input.requiredTestIds,
      tests: input.tests,
      summaryJson,
      failedStep: input.failedStep,
      resultSha256: input.resultSha256,
      artifactIds: input.artifactIds,
    });
    this.activeDeadlines.delete(attemptKey(row.requestId, row.platform, row.attempt));
    return result;
  }

  confirmCancel(sessionId: string, input: QaNodeLeaseTargetInput): QaAttempt {
    this.sweepExpiredLeases();
    const node = this.requireActiveNode(sessionId);
    this.touchNode(node.nodeId);

    const row = this.findAttemptForLease(input);
    if (!row) {
      throw conflict("Cancel-ack leaseId is invalid or expired (stale lease)", "stale_lease");
    }
    this.assertLeaseOwnedByNode(row, node.nodeId);

    if (row.state === "reported") {
      throw conflict("Cannot cancel an already reported QA attempt", "attempt_already_reported");
    }
    if (row.state === "cancelled") {
      return this.qaService.getAttempt(row.requestId, row.platform, row.attempt);
    }
    if (row.stopRequestedAt === null) {
      throw conflict(
        "Cancellation has not been requested for this QA attempt",
        "cancel_not_requested",
      );
    }

    const confirmed = this.qaService.confirmAttemptCancelled(
      row.requestId,
      row.platform,
      row.attempt,
    );
    this.activeDeadlines.delete(attemptKey(row.requestId, row.platform, row.attempt));
    return confirmed;
  }

  releaseUnstarted(sessionId: string, input: QaNodeLeaseTargetInput): QaAttempt {
    this.sweepExpiredLeases();
    const node = this.requireActiveNode(sessionId);
    this.touchNode(node.nodeId);

    const row = this.findAttemptForLease(input);
    if (!row) {
      throw conflict("Release leaseId is invalid or expired (stale lease)", "stale_lease");
    }
    this.assertLeaseOwnedByNode(row, node.nodeId);

    if (row.state !== "unknown") {
      throw conflict(
        `Only an unknown unstarted QA attempt can be released back to queued (state: ${row.state})`,
        "invalid_attempt_state",
      );
    }

    const nowIso = new Date(this.wallNowMs()).toISOString();
    const nextState = row.stopRequestedAt !== null ? "cancelled" : "queued";
    this.db
      .update(qaAttempts)
      .set({
        state: nextState,
        verdict: null,
        code: null,
        leaseId: null,
        leasedByNodeId: null,
        leaseGrantedAt: null,
        leaseExpiresMonoMs: null,
        updatedAt: nowIso,
      })
      .where(
        and(
          eq(qaAttempts.requestId, row.requestId),
          eq(qaAttempts.platform, row.platform),
          eq(qaAttempts.attempt, row.attempt),
          eq(qaAttempts.state, "unknown"),
        ),
      )
      .run();
    this.activeDeadlines.delete(attemptKey(row.requestId, row.platform, row.attempt));
    return this.qaService.getAttempt(row.requestId, row.platform, row.attempt);
  }

  private requireActiveNode(sessionId: string): QaNodeRecord {
    const node = this.getNodeBySessionId(sessionId);
    if (node?.state !== "active") {
      throw new QaNodeUnauthorizedError("QA node session is not registered or has been revoked.");
    }
    return node;
  }

  private touchNode(nodeId: string): void {
    const nowIso = new Date(this.wallNowMs()).toISOString();
    this.db
      .update(qaNodes)
      .set({ lastSeenAt: nowIso, updatedAt: nowIso })
      .where(eq(qaNodes.nodeId, nodeId))
      .run();
  }

  private resolveSummaryJsonFromArtifacts(
    requestId: string,
    platform: QaPlatform,
    attempt: number,
    artifactIds: readonly string[],
  ): string | null {
    for (const artifactId of artifactIds) {
      try {
        const { artifact, bytes } = this.artifactStore.readArtifact(
          requestId,
          platform,
          attempt,
          artifactId,
        );
        if (
          artifact.kind === "summary_json" ||
          artifact.artifactId.toLowerCase() === "summary.json"
        ) {
          return Buffer.from(bytes).toString("utf8");
        }
      } catch (error) {
        if (!(error instanceof ServiceError && error.status === 404)) {
          console.warn(
            `qa artifact read failed for ${requestId}/${platform}/${attempt}/${artifactId}:`,
            error instanceof Error ? error.message : String(error),
          );
        }
      }
    }
    return null;
  }

  private assertLeaseOwnedByNode(row: typeof qaAttempts.$inferSelect, nodeId: string): void {
    if (row.leasedByNodeId !== nodeId) {
      throw forbidden("Lease belongs to a different QA node", "lease_owner_mismatch");
    }
  }

  private findAttemptForLease(
    input: QaNodeLeaseTargetInput,
  ): typeof qaAttempts.$inferSelect | undefined {
    assertSafeId(input.leaseId, "leaseId");
    if (input.requestId !== undefined) {
      assertSafeId(input.requestId, "requestId");
    }
    const conditions = [eq(qaAttempts.leaseId, input.leaseId)];
    if (input.requestId !== undefined) {
      conditions.push(eq(qaAttempts.requestId, input.requestId));
    }
    if (input.platform !== undefined) {
      conditions.push(eq(qaAttempts.platform, input.platform));
    }
    if (input.attempt !== undefined) {
      conditions.push(eq(qaAttempts.attempt, input.attempt));
    }
    return this.db
      .select()
      .from(qaAttempts)
      .where(and(...conditions))
      .get();
  }

  private intersectPlatforms(
    nodePlatforms: readonly QaPlatform[],
    requested?: readonly QaPlatform[],
  ): QaPlatform[] {
    if (!requested || requested.length === 0) return [...nodePlatforms];
    const allowed = new Set(nodePlatforms);
    return [...new Set(requested.filter((p) => allowed.has(p)))];
  }

  private intersectProjects(
    nodeProjectIds: readonly string[],
    requested?: readonly string[],
  ): string[] | null {
    const hasNodeScope = nodeProjectIds.length > 0;
    const hasReqScope = requested !== undefined && requested.length > 0;
    if (!hasNodeScope && !hasReqScope) return null;
    if (hasNodeScope && !hasReqScope) return [...nodeProjectIds];
    if (!hasNodeScope && hasReqScope) return [...new Set(requested)];
    const allowed = new Set(nodeProjectIds);
    return [...new Set((requested ?? []).filter((id) => allowed.has(id)))];
  }
}
