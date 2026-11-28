import {
  type CreateQaRequestBody,
  computeQaOverallVerdict,
  type QaArtifact,
  type QaAttempt,
  type QaJobResult,
  type QaPlatform,
  type QaPlatformSummary,
  type QaRequest,
  type QaRequestListResponse,
  type QaRequestSummary,
  QaRequestSummarySchema,
  type QaResultEvent,
  type QaSummaryIntegrity,
  type QaSummaryTests,
  type QaTestResult,
  type QaVerdict,
  selectLatestQaAttemptsByPlatform,
} from "@codeden/contracts";
import { and, asc, desc, eq, inArray, isNull, max, sql } from "drizzle-orm";
import type { ProjectionDb } from "../af/projection-db";
import type { Db } from "../db/client";
import { qaArtifacts, qaAttempts, qaRequests } from "../db/schema-qa";
import type { EventStore } from "../events/store";
import { badRequest, conflict, forbidden, notFound } from "../services/errors";
import type { QaArtifactStore } from "./artifact-store";
import {
  computeQaPayloadSha256,
  computeQaResultSha256,
  DEFAULT_QA_SUITE_CATALOG,
  formatAppQaRunId,
  normalizeRequiredPlatforms,
  type QaRawTestResult,
  type QaSuiteCatalog,
  type QaSuitePlatformConfig,
  verifyQaReportBinding,
} from "./binding";

const GIT_COMMIT_SHA_RE = /^[0-9a-f]{7,40}$/i;
const SAFE_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/;
const SHA256_HEX_RE = /^[0-9a-f]{64}$/;
const SUMMARY_CODE_RE = /^[A-Za-z0-9_.-]{1,64}$/;
const SUMMARY_TEST_ID_RE = /^[A-Za-z0-9_.:/-]{1,120}$/;
const MAX_FAILED_REQUIRED_IDS = 10;

export type QaActorKind =
  | "desktop_owner"
  | "mobile_owner"
  | "mobile_readonly"
  | "bot"
  | "pm"
  | "slack"
  | "mcp"
  | "qa_node";

export interface QaActor {
  readonly kind: QaActorKind;
  readonly id: string;
}

export interface QaDispatchTarget {
  readonly requestId: string;
  readonly platform: QaPlatform;
  readonly attempt: number;
}

export interface QaServiceOptions {
  readonly db: Db;
  readonly artifactStore: QaArtifactStore;
  readonly getProjectionDb: () => ProjectionDb | null | undefined;
  readonly catalog?: QaSuiteCatalog | (() => QaSuiteCatalog);
  readonly eventStore?: EventStore;
  readonly onQaResult?: (event: QaResultEvent) => void;
  readonly dispatchEnabled?: boolean | (() => boolean);
  readonly onDispatchRequested?: (target: QaDispatchTarget) => void;
  readonly onCancelRunning?: (target: QaDispatchTarget) => void;
  readonly now?: () => number;
}

export interface ReportQaAttemptInput {
  readonly requestId: string;
  readonly platform: QaPlatform;
  readonly attempt: number;
  readonly status: string;
  readonly code?: string | null;
  readonly builtCommitSha?: string | null;
  readonly artifactSha256?: string | null;
  readonly installedSha256?: string | null;
  readonly appQaRunId?: string | null;
  readonly deviceId?: string | null;
  readonly deviceName?: string | null;
  readonly osVersion?: string | null;
  readonly requiredTestIds: readonly string[];
  readonly tests: readonly QaRawTestResult[];
  readonly summaryJson?: string | null;
  readonly failedStep?: string | null;
  readonly resultSha256?: string;
  readonly artifactIds: readonly string[];
  readonly reportedSuiteVersion?: string | null;
}

export interface ReportQaAttemptResult {
  readonly status: 200;
  readonly deduplicated: boolean;
  readonly attempt: QaAttempt;
}

export interface ScopedQaRequestSummaryInput {
  readonly requestId: string;
  readonly readableProjectIds: readonly string[];
}

export interface QaSummaryReadPort {
  getScopedRequestSummary(input: ScopedQaRequestSummaryInput): QaRequestSummary | null;
}

export function createQaSummaryReadPort(service: QaService): QaSummaryReadPort {
  return {
    getScopedRequestSummary: (input) => service.getScopedRequestSummary(input),
  };
}

function isHumanOwner(actor: QaActor): boolean {
  return actor.kind === "desktop_owner" || actor.kind === "mobile_owner";
}

function assertHumanOwner(actor: QaActor, action: string): void {
  if (actor.kind === "mobile_readonly") {
    throw forbidden(`Read-only mobile session cannot ${action}`, "mobile_scope_denied");
  }
  if (!isHumanOwner(actor)) {
    throw forbidden(`Only human owners can ${action}`, "human_owner_required");
  }
}

function assertDraftCreator(actor: QaActor): void {
  if (actor.kind === "mobile_readonly") {
    throw forbidden("Read-only mobile session cannot create QA requests", "mobile_scope_denied");
  }
  if (
    actor.kind !== "desktop_owner" &&
    actor.kind !== "mobile_owner" &&
    actor.kind !== "bot" &&
    actor.kind !== "pm"
  ) {
    throw forbidden("Actor is not permitted to create QA requests", "qa_scope_denied");
  }
}

function assertSafeId(value: string, label: string, code = "bad_request"): void {
  if (!SAFE_ID_RE.test(value) || value.includes("..")) {
    throw badRequest(`Invalid ${label}`, code);
  }
}

function safeParseJsonArray<T>(raw: string | null): T[] {
  if (!raw) return [];
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch (err) {
    console.error("qa-service: invalid JSON array column", err);
    return [];
  }
  return Array.isArray(parsed) ? (parsed as T[]) : [];
}

function sanitizeSummaryCode(rawCode: string | null): string | null {
  if (typeof rawCode !== "string") return null;
  return SUMMARY_CODE_RE.test(rawCode) ? rawCode : null;
}

function emptySummaryTests(): QaSummaryTests {
  return {
    total: 0,
    pass: 0,
    fail: 0,
    blocked: 0,
    unknown: 0,
    failedRequiredIds: [],
    omittedFailedCount: 0,
  };
}

function buildSummaryTests(
  requiredTestIdsJson: string | null,
  testsJson: string | null,
): QaSummaryTests {
  const requiredSet = new Set(
    safeParseJsonArray<unknown>(requiredTestIdsJson).filter(
      (id): id is string => typeof id === "string",
    ),
  );
  const rawTests = safeParseJsonArray<unknown>(testsJson);
  let total = 0;
  let pass = 0;
  let fail = 0;
  let blocked = 0;
  let unknown = 0;
  const failedRequiredIds: string[] = [];
  const seenFailedIds = new Set<string>();
  let omittedFailedCount = 0;

  for (const item of rawTests) {
    if (typeof item !== "object" || item === null) continue;
    const candidate = item as { readonly id?: unknown; readonly status?: unknown };
    const status = candidate.status;
    total += 1;
    if (status === "PASS") {
      pass += 1;
      continue;
    }
    if (status === "FAIL") {
      fail += 1;
    } else if (status === "BLOCKED") {
      blocked += 1;
    } else {
      unknown += 1;
      continue;
    }

    const id = candidate.id;
    if (
      typeof id === "string" &&
      requiredSet.has(id) &&
      SUMMARY_TEST_ID_RE.test(id) &&
      !seenFailedIds.has(id) &&
      failedRequiredIds.length < MAX_FAILED_REQUIRED_IDS
    ) {
      seenFailedIds.add(id);
      failedRequiredIds.push(id);
    } else {
      omittedFailedCount += 1;
    }
  }

  return {
    total,
    pass,
    fail,
    blocked,
    unknown,
    failedRequiredIds,
    omittedFailedCount,
  };
}

function evaluateAttemptIntegrity(
  state: QaAttempt["state"],
  verdict: QaVerdict | null,
  resultSha256: string | null,
): { readonly integrity: QaSummaryIntegrity; readonly effectiveVerdict: QaVerdict | null } {
  const hasFullResult = verdict !== null && resultSha256 !== null;
  const hasAnyResult = verdict !== null || resultSha256 !== null;

  if (state === "reported") {
    if (!hasFullResult) {
      return { integrity: "state_result_conflict", effectiveVerdict: null };
    }
    return { integrity: "ok", effectiveVerdict: verdict };
  }

  if (state === "unknown") {
    return { integrity: "ok", effectiveVerdict: null };
  }

  if (hasAnyResult) {
    return { integrity: "state_result_conflict", effectiveVerdict: null };
  }
  return { integrity: "ok", effectiveVerdict: null };
}

function parseJsonArray<T>(raw: string | null): T[] {
  if (!raw) return [];
  const parsed: unknown = JSON.parse(raw);
  return Array.isArray(parsed) ? (parsed as T[]) : [];
}

function samePlatforms(a: readonly QaPlatform[], b: readonly QaPlatform[]): boolean {
  const normA = normalizeRequiredPlatforms(a);
  const normB = normalizeRequiredPlatforms(b);
  if (normA.length !== normB.length) return false;
  return normA.every((value, idx) => value === normB[idx]);
}

function selectEvidencePath(
  requestId: string,
  platform: QaPlatform,
  attempt: number,
  artifacts: readonly QaArtifact[],
): string {
  const primary =
    artifacts.find((art) => art.kind === "report") ??
    artifacts.find((art) => art.kind === "summary_json") ??
    artifacts[0];
  if (primary) {
    return `/api/qa/requests/${encodeURIComponent(requestId)}/jobs/${platform}/${attempt}/artifacts/${encodeURIComponent(primary.artifactId)}`;
  }
  return `/api/qa/requests/${encodeURIComponent(requestId)}?platform=${platform}&attempt=${attempt}`;
}

export class QaService {
  private readonly db: Db;
  private readonly artifactStore: QaArtifactStore;
  private readonly getProjectionDb: () => ProjectionDb | null | undefined;
  private readonly resolveCatalog: () => QaSuiteCatalog;
  private readonly eventStore?: EventStore;
  private readonly onQaResult?: (event: QaResultEvent) => void;
  private readonly resolveDispatchEnabled: () => boolean;
  private readonly onDispatchRequested?: (target: QaDispatchTarget) => void;
  private readonly onCancelRunning?: (target: QaDispatchTarget) => void;
  private readonly now: () => number;

  constructor(opts: QaServiceOptions) {
    this.db = opts.db;
    this.artifactStore = opts.artifactStore;
    this.getProjectionDb = opts.getProjectionDb;
    const catalog = opts.catalog;
    this.resolveCatalog =
      typeof catalog === "function" ? catalog : () => catalog ?? DEFAULT_QA_SUITE_CATALOG;
    this.eventStore = opts.eventStore;
    this.onQaResult = opts.onQaResult;
    const dispatchEnabled = opts.dispatchEnabled;
    this.resolveDispatchEnabled =
      typeof dispatchEnabled === "function" ? dispatchEnabled : () => dispatchEnabled ?? true;
    this.onDispatchRequested = opts.onDispatchRequested;
    this.onCancelRunning = opts.onCancelRunning;
    this.now = opts.now ?? (() => Date.now());
  }

  isDispatchEnabled(): boolean {
    return this.resolveDispatchEnabled();
  }

  getSuitePlatformConfig(suiteId: string, platform: QaPlatform): QaSuitePlatformConfig | null {
    const entry = this.resolveCatalog()[suiteId];
    return entry?.platforms[platform] ?? null;
  }

  getOverallVerdict(request: QaRequest): QaVerdict | "queued" {
    return computeQaOverallVerdict(request.requiredPlatforms, request.attempts);
  }

  getScopedRequestSummary(input: ScopedQaRequestSummaryInput): QaRequestSummary | null {
    assertSafeId(input.requestId, "requestId", "invalid_request_id");

    const projectIds = [...new Set(input.readableProjectIds)];
    const projectFilter =
      projectIds.length > 0 ? inArray(qaRequests.projectId, projectIds) : sql`1 = 0`;

    const requestRow = this.db
      .select({
        requestId: qaRequests.requestId,
        commitSha: qaRequests.commitSha,
        suiteId: qaRequests.suiteId,
        suiteVersion: qaRequests.suiteVersion,
        requiredPlatformsJson: qaRequests.requiredPlatformsJson,
        state: qaRequests.state,
        approvedAt: qaRequests.approvedAt,
      })
      .from(qaRequests)
      .where(and(eq(qaRequests.requestId, input.requestId), projectFilter))
      .get();

    if (!requestRow) return null;

    const requiredPlatforms = parseJsonArray<QaPlatform>(requestRow.requiredPlatformsJson);
    const requiredPlatformSet = new Set<QaPlatform>(requiredPlatforms);

    const attemptRows = this.db
      .select({
        platform: qaAttempts.platform,
        attempt: qaAttempts.attempt,
        state: qaAttempts.state,
        verdict: qaAttempts.verdict,
        code: qaAttempts.code,
        builtCommitSha: qaAttempts.builtCommitSha,
        requiredTestIdsJson: qaAttempts.requiredTestIdsJson,
        testsJson: qaAttempts.testsJson,
        resultSha256: qaAttempts.resultSha256,
        failedStep: qaAttempts.failedStep,
      })
      .from(qaAttempts)
      .where(eq(qaAttempts.requestId, requestRow.requestId))
      .orderBy(asc(qaAttempts.platform), asc(qaAttempts.attempt))
      .all();

    const requiredAttemptRows = attemptRows.filter((row) => requiredPlatformSet.has(row.platform));
    const latestByPlatform = selectLatestQaAttemptsByPlatform(requiredAttemptRows);

    const platforms: QaPlatformSummary[] = [];
    const latestForOverall: Array<Pick<QaAttempt, "platform" | "attempt" | "state" | "result">> =
      [];

    for (const platform of requiredPlatforms) {
      const latest = latestByPlatform.get(platform);
      if (!latest) {
        platforms.push({
          platform,
          attempt: null,
          state: "none",
          verdict: null,
          integrity: "ok",
          code: null,
          hasFailedStep: false,
          tests: emptySummaryTests(),
          evidence: {
            resultSha256: null,
            builtCommitSha: null,
          },
        });
        continue;
      }

      const { integrity, effectiveVerdict } = evaluateAttemptIntegrity(
        latest.state,
        latest.verdict,
        latest.resultSha256,
      );

      platforms.push({
        platform,
        attempt: latest.attempt,
        state: latest.state,
        verdict: effectiveVerdict,
        integrity,
        code: sanitizeSummaryCode(latest.code),
        hasFailedStep: typeof latest.failedStep === "string" && latest.failedStep.length > 0,
        tests: buildSummaryTests(latest.requiredTestIdsJson, latest.testsJson),
        evidence: {
          resultSha256:
            latest.resultSha256 && SHA256_HEX_RE.test(latest.resultSha256)
              ? latest.resultSha256
              : null,
          builtCommitSha:
            latest.builtCommitSha && GIT_COMMIT_SHA_RE.test(latest.builtCommitSha)
              ? latest.builtCommitSha
              : null,
        },
      });

      latestForOverall.push({
        platform: latest.platform,
        attempt: latest.attempt,
        state: latest.state,
        result:
          integrity === "ok" && latest.state === "reported" && effectiveVerdict !== null
            ? ({ status: effectiveVerdict } as QaJobResult)
            : null,
      });
    }

    const hasIntegrityError = platforms.some((p) => p.integrity === "state_result_conflict");
    const overallVerdict = hasIntegrityError
      ? "integrity_error"
      : computeQaOverallVerdict(requiredPlatforms, latestForOverall);

    const undeterminedPlatforms = platforms
      .filter((p) => p.verdict !== "PASS" && p.verdict !== "FAIL" && p.verdict !== "BLOCKED")
      .map((p) => p.platform);

    return QaRequestSummarySchema.parse({
      requestId: requestRow.requestId,
      commitSha: requestRow.commitSha,
      suiteId: requestRow.suiteId,
      suiteVersion: requestRow.suiteVersion,
      requiredPlatforms,
      requestState: requestRow.state,
      executionApproved: requestRow.approvedAt !== null,
      platforms,
      overall: {
        verdict: overallVerdict,
        undeterminedPlatforms,
      },
      isAfRunDone: false,
    });
  }

  /**
   * Creates a `draft` QA request deriving `commitSha` strictly from the server's `af` projection
   * (`prs[].sha`). Identical `(requestId, payload)` replays return the existing request (200);
   * conflicting payloads reject with 409.
   */
  createRequest(input: CreateQaRequestBody, actor: QaActor): QaRequest {
    assertDraftCreator(actor);
    assertSafeId(input.requestId, "requestId");
    assertSafeId(input.projectId, "projectId");
    assertSafeId(input.afRun, "afRun");
    const requiredPlatforms = normalizeRequiredPlatforms(input.requiredPlatforms);
    if (requiredPlatforms.length === 0) {
      throw badRequest("At least one required platform must be specified");
    }

    const catalogEntry = this.resolveCatalog()[input.suiteId];
    const suiteVersion = catalogEntry?.suiteVersion ?? "v1";

    const existingRow = this.db
      .select()
      .from(qaRequests)
      .where(eq(qaRequests.requestId, input.requestId))
      .get();

    const projected = this.readProjectionForRun(input.projectId, input.afRun);

    if (existingRow) {
      const existingPlatforms = parseJsonArray<QaPlatform>(existingRow.requiredPlatformsJson);
      const inputsMatch =
        existingRow.projectId === input.projectId &&
        existingRow.afRun === input.afRun &&
        existingRow.suiteId === input.suiteId &&
        existingRow.suiteVersion === suiteVersion &&
        samePlatforms(existingPlatforms, requiredPlatforms) &&
        (projected === null ||
          projected.commitSha.toLowerCase() === existingRow.commitSha.toLowerCase());
      if (inputsMatch) {
        return this.hydrateRequest(existingRow);
      }
      throw conflict(
        `QA request ${input.requestId} already exists with a different payload`,
        "request_id_conflict",
      );
    }

    if (!projected) {
      throw conflict(
        `Run ${input.afRun} in project ${input.projectId} has no pushed PR commit SHA in af projection`,
        "pr_commit_missing",
      );
    }

    const payloadSha256 = computeQaPayloadSha256({
      projectId: input.projectId,
      afRun: input.afRun,
      commitSha: projected.commitSha,
      suiteId: input.suiteId,
      suiteVersion,
      requiredPlatforms,
    });
    const nowIso = new Date(this.now()).toISOString();

    this.db
      .insert(qaRequests)
      .values({
        requestId: input.requestId,
        projectId: input.projectId,
        afRun: input.afRun,
        cardKey: projected.cardKey,
        afRequestId: projected.afRequestId,
        commitSha: projected.commitSha,
        suiteId: input.suiteId,
        suiteVersion,
        requiredPlatformsJson: JSON.stringify(requiredPlatforms),
        payloadSha256,
        state: "draft",
        requestedBy: `${actor.kind}:${actor.id}`,
        approvedBy: null,
        approvedAt: null,
        createdAt: nowIso,
        updatedAt: nowIso,
      })
      .onConflictDoNothing()
      .run();

    const stored = this.db
      .select()
      .from(qaRequests)
      .where(eq(qaRequests.requestId, input.requestId))
      .get();
    if (!stored) {
      throw conflict(`Failed to persist QA request ${input.requestId}`);
    }
    if (stored.payloadSha256 !== payloadSha256) {
      throw conflict(
        `QA request ${input.requestId} already exists with a different payload`,
        "request_id_conflict",
      );
    }
    return this.hydrateRequest(stored);
  }

  /**
   * Human-owner-only approval using an idempotent state CAS (`draft -> approved`).
   * Allowed in `boot-hold`: records approval and queues attempts while deferring dispatch.
   */
  approveRequest(requestId: string, expectedPayloadSha256: string, actor: QaActor): QaRequest {
    assertHumanOwner(actor, "approve QA requests");
    assertSafeId(requestId, "requestId");

    const nowIso = new Date(this.now()).toISOString();
    const approver = `${actor.kind}:${actor.id}`;
    const createdTargets: QaDispatchTarget[] = [];

    const hydrated = this.db.transaction((tx) => {
      const existing = tx
        .select()
        .from(qaRequests)
        .where(eq(qaRequests.requestId, requestId))
        .get();
      if (!existing) {
        throw notFound(`QA request not found: ${requestId}`);
      }
      if (existing.payloadSha256 !== expectedPayloadSha256) {
        throw conflict("QA request payload hash mismatch", "payload_mismatch");
      }
      if (existing.state === "closed") {
        throw conflict(`QA request ${requestId} is closed`, "request_closed");
      }

      const cas = tx
        .update(qaRequests)
        .set({
          state: "approved",
          approvedBy: approver,
          approvedAt: nowIso,
          updatedAt: nowIso,
        })
        .where(
          and(
            eq(qaRequests.requestId, requestId),
            eq(qaRequests.state, "draft"),
            eq(qaRequests.payloadSha256, expectedPayloadSha256),
          ),
        )
        .run();

      if (cas.changes === 1) {
        const platforms = parseJsonArray<QaPlatform>(existing.requiredPlatformsJson);
        for (const platform of platforms) {
          tx.insert(qaAttempts)
            .values({
              requestId,
              platform,
              attempt: 1,
              cause: "initial",
              state: "queued",
              createdAt: nowIso,
              updatedAt: nowIso,
            })
            .onConflictDoNothing()
            .run();
          createdTargets.push({ requestId, platform, attempt: 1 });
        }
      }

      const latest = tx.select().from(qaRequests).where(eq(qaRequests.requestId, requestId)).get();
      if (!latest) {
        throw notFound(`QA request not found: ${requestId}`);
      }
      return this.hydrateRequestFromDb(tx, latest);
    });

    if (createdTargets.length > 0 && this.isDispatchEnabled()) {
      for (const target of createdTargets) {
        this.onDispatchRequested?.(target);
      }
    }

    return hydrated;
  }

  listRequests(filter?: { projectId?: string; afRun?: string }): QaRequestListResponse {
    const conditions = [];
    if (filter?.projectId) {
      conditions.push(eq(qaRequests.projectId, filter.projectId));
    }
    if (filter?.afRun) {
      conditions.push(eq(qaRequests.afRun, filter.afRun));
    }
    const rows =
      conditions.length === 0
        ? this.db.select().from(qaRequests).orderBy(desc(qaRequests.createdAt)).all()
        : this.db
            .select()
            .from(qaRequests)
            .where(and(...conditions))
            .orderBy(desc(qaRequests.createdAt))
            .all();
    return {
      requests: rows.map((row) => this.hydrateRequest(row)),
    };
  }

  getRequest(requestId: string): QaRequest {
    assertSafeId(requestId, "requestId");
    const row = this.db.select().from(qaRequests).where(eq(qaRequests.requestId, requestId)).get();
    if (!row) {
      throw notFound(`QA request not found: ${requestId}`);
    }
    return this.hydrateRequest(row);
  }

  getAttempt(requestId: string, platform: QaPlatform, attempt: number): QaAttempt {
    assertSafeId(requestId, "requestId");
    const requestRow = this.db
      .select({ commitSha: qaRequests.commitSha })
      .from(qaRequests)
      .where(eq(qaRequests.requestId, requestId))
      .get();
    if (!requestRow) {
      throw notFound(`QA request not found: ${requestId}`);
    }
    const attemptRow = this.db
      .select()
      .from(qaAttempts)
      .where(
        and(
          eq(qaAttempts.requestId, requestId),
          eq(qaAttempts.platform, platform),
          eq(qaAttempts.attempt, attempt),
        ),
      )
      .get();
    if (!attemptRow) {
      throw notFound(`QA attempt not found: ${requestId}/${platform}/${attempt}`);
    }
    const artifacts = this.listAttemptArtifacts(this.db, requestId, platform, attempt);
    return this.mapAttemptRow(attemptRow, requestRow.commitSha, artifacts);
  }

  /**
   * Cancels a `queued` or pre-start `leased` attempt immediately; for `running`/`unknown`, sets
   * `stop_requested_at` (`cancelRequestedAt`) and waits for runner kill + device release (§8.6).
   */
  cancelAttempt(
    requestId: string,
    platform: QaPlatform,
    attempt: number,
    actor: QaActor,
  ): QaAttempt {
    assertHumanOwner(actor, "cancel QA jobs");
    assertSafeId(requestId, "requestId");

    const nowIso = new Date(this.now()).toISOString();
    let shouldNotifyRunning = false;

    const updated = this.db.transaction((tx) => {
      const requestRow = tx
        .select({ commitSha: qaRequests.commitSha })
        .from(qaRequests)
        .where(eq(qaRequests.requestId, requestId))
        .get();
      if (!requestRow) {
        throw notFound(`QA request not found: ${requestId}`);
      }

      const row = tx
        .select()
        .from(qaAttempts)
        .where(
          and(
            eq(qaAttempts.requestId, requestId),
            eq(qaAttempts.platform, platform),
            eq(qaAttempts.attempt, attempt),
          ),
        )
        .get();
      if (!row) {
        throw notFound(`QA attempt not found: ${requestId}/${platform}/${attempt}`);
      }
      if (row.state === "cancelled") {
        const artifacts = this.listAttemptArtifacts(tx, requestId, platform, attempt);
        return this.mapAttemptRow(row, requestRow.commitSha, artifacts);
      }
      if (row.state === "reported") {
        throw conflict("Cannot cancel an already reported QA attempt", "attempt_already_reported");
      }

      if (row.state === "queued" || row.state === "leased") {
        tx.update(qaAttempts)
          .set({
            state: "cancelled",
            stopRequestedAt: row.stopRequestedAt ?? nowIso,
            leaseId: null,
            leasedByNodeId: null,
            leaseGrantedAt: null,
            leaseExpiresMonoMs: null,
            updatedAt: nowIso,
          })
          .where(
            and(
              eq(qaAttempts.requestId, requestId),
              eq(qaAttempts.platform, platform),
              eq(qaAttempts.attempt, attempt),
            ),
          )
          .run();
      } else {
        shouldNotifyRunning = true;
        tx.update(qaAttempts)
          .set({
            stopRequestedAt: row.stopRequestedAt ?? nowIso,
            updatedAt: nowIso,
          })
          .where(
            and(
              eq(qaAttempts.requestId, requestId),
              eq(qaAttempts.platform, platform),
              eq(qaAttempts.attempt, attempt),
            ),
          )
          .run();
      }

      const fresh = tx
        .select()
        .from(qaAttempts)
        .where(
          and(
            eq(qaAttempts.requestId, requestId),
            eq(qaAttempts.platform, platform),
            eq(qaAttempts.attempt, attempt),
          ),
        )
        .get();
      if (!fresh) {
        throw notFound(`QA attempt not found: ${requestId}/${platform}/${attempt}`);
      }
      const artifacts = this.listAttemptArtifacts(tx, requestId, platform, attempt);
      return this.mapAttemptRow(fresh, requestRow.commitSha, artifacts);
    });

    if (shouldNotifyRunning) {
      this.onCancelRunning?.({ requestId, platform, attempt });
    }
    return updated;
  }

  /** Marks an attempt `cancelled` ONLY after the runner has killed the child & released the device. */
  confirmAttemptCancelled(requestId: string, platform: QaPlatform, attempt: number): QaAttempt {
    assertSafeId(requestId, "requestId");
    const nowIso = new Date(this.now()).toISOString();

    return this.db.transaction((tx) => {
      const requestRow = tx
        .select({ commitSha: qaRequests.commitSha })
        .from(qaRequests)
        .where(eq(qaRequests.requestId, requestId))
        .get();
      if (!requestRow) {
        throw notFound(`QA request not found: ${requestId}`);
      }
      const row = tx
        .select()
        .from(qaAttempts)
        .where(
          and(
            eq(qaAttempts.requestId, requestId),
            eq(qaAttempts.platform, platform),
            eq(qaAttempts.attempt, attempt),
          ),
        )
        .get();
      if (!row) {
        throw notFound(`QA attempt not found: ${requestId}/${platform}/${attempt}`);
      }
      if (row.state !== "reported" && row.state !== "cancelled") {
        tx.update(qaAttempts)
          .set({
            state: "cancelled",
            stopRequestedAt: row.stopRequestedAt ?? nowIso,
            leaseId: null,
            leasedByNodeId: null,
            updatedAt: nowIso,
          })
          .where(
            and(
              eq(qaAttempts.requestId, requestId),
              eq(qaAttempts.platform, platform),
              eq(qaAttempts.attempt, attempt),
            ),
          )
          .run();
      }
      const fresh = tx
        .select()
        .from(qaAttempts)
        .where(
          and(
            eq(qaAttempts.requestId, requestId),
            eq(qaAttempts.platform, platform),
            eq(qaAttempts.attempt, attempt),
          ),
        )
        .get();
      if (!fresh) {
        throw notFound(`QA attempt not found: ${requestId}/${platform}/${attempt}`);
      }
      const artifacts = this.listAttemptArtifacts(tx, requestId, platform, attempt);
      return this.mapAttemptRow(fresh, requestRow.commitSha, artifacts);
    });
  }

  /** Creates `attempt + 1` in `queued` while leaving all prior attempts and artifacts immutable. */
  rerunPlatform(requestId: string, platform: QaPlatform, actor: QaActor): QaAttempt {
    assertHumanOwner(actor, "rerun QA jobs");
    assertSafeId(requestId, "requestId");

    const nowIso = new Date(this.now()).toISOString();
    const created = this.db.transaction((tx) => {
      const requestRow = tx
        .select()
        .from(qaRequests)
        .where(eq(qaRequests.requestId, requestId))
        .get();
      if (!requestRow) {
        throw notFound(`QA request not found: ${requestId}`);
      }
      if (requestRow.state !== "approved") {
        throw conflict("QA request must be approved before rerun", "request_not_approved");
      }
      const requiredPlatforms = parseJsonArray<QaPlatform>(requestRow.requiredPlatformsJson);
      if (!requiredPlatforms.includes(platform)) {
        throw badRequest(`Platform ${platform} is not in request requiredPlatforms`);
      }

      const maxRow = tx
        .select({ maxAttempt: max(qaAttempts.attempt) })
        .from(qaAttempts)
        .where(and(eq(qaAttempts.requestId, requestId), eq(qaAttempts.platform, platform)))
        .get();
      const nextAttempt = (maxRow?.maxAttempt ?? 0) + 1;

      tx.insert(qaAttempts)
        .values({
          requestId,
          platform,
          attempt: nextAttempt,
          cause: "human_rerun",
          state: "queued",
          createdAt: nowIso,
          updatedAt: nowIso,
        })
        .run();

      const fresh = tx
        .select()
        .from(qaAttempts)
        .where(
          and(
            eq(qaAttempts.requestId, requestId),
            eq(qaAttempts.platform, platform),
            eq(qaAttempts.attempt, nextAttempt),
          ),
        )
        .get();
      if (!fresh) {
        throw conflict(`Failed to create rerun attempt for ${requestId}/${platform}`);
      }
      return this.mapAttemptRow(fresh, requestRow.commitSha, []);
    });

    if (this.isDispatchEnabled()) {
      this.onDispatchRequested?.({
        requestId,
        platform,
        attempt: created.attempt,
      });
    }
    return created;
  }

  /** Atomically transitions a `queued` attempt to `running` for the P0-b local runner. */
  markAttemptRunning(
    requestId: string,
    platform: QaPlatform,
    attempt: number,
  ): { readonly started: boolean; readonly attempt: QaAttempt } {
    assertSafeId(requestId, "requestId");
    const nowIso = new Date(this.now()).toISOString();

    return this.db.transaction((tx) => {
      const requestRow = tx
        .select({ commitSha: qaRequests.commitSha })
        .from(qaRequests)
        .where(eq(qaRequests.requestId, requestId))
        .get();
      if (!requestRow) {
        throw notFound(`QA request not found: ${requestId}`);
      }

      const res = tx
        .update(qaAttempts)
        .set({ state: "running", updatedAt: nowIso })
        .where(
          and(
            eq(qaAttempts.requestId, requestId),
            eq(qaAttempts.platform, platform),
            eq(qaAttempts.attempt, attempt),
            eq(qaAttempts.state, "queued"),
          ),
        )
        .run();

      const fresh = tx
        .select()
        .from(qaAttempts)
        .where(
          and(
            eq(qaAttempts.requestId, requestId),
            eq(qaAttempts.platform, platform),
            eq(qaAttempts.attempt, attempt),
          ),
        )
        .get();
      if (!fresh) {
        throw notFound(`QA attempt not found: ${requestId}/${platform}/${attempt}`);
      }
      const artifacts = this.listAttemptArtifacts(tx, requestId, platform, attempt);
      return {
        started: res.changes === 1,
        attempt: this.mapAttemptRow(fresh, requestRow.commitSha, artifacts),
      };
    });
  }

  /** Transitions an unfinished attempt to `unknown` and emits a `qa.result` notification event. */
  markAttemptUnknown(
    requestId: string,
    platform: QaPlatform,
    attempt: number,
    code = "execution_unknown",
  ): QaAttempt {
    assertSafeId(requestId, "requestId");
    const nowIso = new Date(this.now()).toISOString();

    const { requestRow, updatedAttempt, artifacts } = this.db.transaction((tx) => {
      const req = tx.select().from(qaRequests).where(eq(qaRequests.requestId, requestId)).get();
      if (!req) {
        throw notFound(`QA request not found: ${requestId}`);
      }
      const row = tx
        .select()
        .from(qaAttempts)
        .where(
          and(
            eq(qaAttempts.requestId, requestId),
            eq(qaAttempts.platform, platform),
            eq(qaAttempts.attempt, attempt),
          ),
        )
        .get();
      if (!row) {
        throw notFound(`QA attempt not found: ${requestId}/${platform}/${attempt}`);
      }
      if (row.state === "reported" || row.state === "cancelled") {
        const existingArtifacts = this.listAttemptArtifacts(tx, requestId, platform, attempt);
        return {
          requestRow: req,
          updatedAttempt: this.mapAttemptRow(row, req.commitSha, existingArtifacts),
          artifacts: existingArtifacts,
        };
      }

      tx.update(qaAttempts)
        .set({
          state: "unknown",
          verdict: "unknown",
          code,
          updatedAt: nowIso,
        })
        .where(
          and(
            eq(qaAttempts.requestId, requestId),
            eq(qaAttempts.platform, platform),
            eq(qaAttempts.attempt, attempt),
          ),
        )
        .run();

      const fresh = tx
        .select()
        .from(qaAttempts)
        .where(
          and(
            eq(qaAttempts.requestId, requestId),
            eq(qaAttempts.platform, platform),
            eq(qaAttempts.attempt, attempt),
          ),
        )
        .get();
      if (!fresh) {
        throw notFound(`QA attempt not found: ${requestId}/${platform}/${attempt}`);
      }
      const freshArtifacts = this.listAttemptArtifacts(tx, requestId, platform, attempt);
      return {
        requestRow: req,
        updatedAttempt: this.mapAttemptRow(fresh, req.commitSha, freshArtifacts),
        artifacts: freshArtifacts,
      };
    });

    if (updatedAttempt.state === "unknown") {
      this.emitQaResultEvent({
        requestId,
        projectId: requestRow.projectId,
        afRun: requestRow.afRun,
        cardKey: requestRow.cardKey,
        platform,
        attempt,
        status: "unknown",
        code,
        failedStep: null,
        evidencePath: selectEvidencePath(requestId, platform, attempt, artifacts),
        isAfRunDone: false,
      });
    }
    return updatedAttempt;
  }

  /**
   * Verifies build/install binding (§8.4), re-verifies referenced disk artifacts (§8.7),
   * enforces first-recorded-result-wins (§8.6), and emits `qa.result` on non-PASS outcomes (§8.8).
   */
  reportAttemptResult(input: ReportQaAttemptInput): ReportQaAttemptResult {
    assertSafeId(input.requestId, "requestId");
    const requestRow = this.db
      .select()
      .from(qaRequests)
      .where(eq(qaRequests.requestId, input.requestId))
      .get();
    if (!requestRow) {
      throw notFound(`QA request not found: ${input.requestId}`);
    }

    const existingAttempt = this.db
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
    if (!existingAttempt) {
      throw notFound(`QA attempt not found: ${input.requestId}/${input.platform}/${input.attempt}`);
    }

    const resultSha256 =
      input.resultSha256 ??
      computeQaResultSha256({
        requestId: input.requestId,
        platform: input.platform,
        attempt: input.attempt,
        status: input.status,
        code: input.code ?? null,
        builtCommitSha: input.builtCommitSha ?? null,
        artifactSha256: input.artifactSha256 ?? null,
        installedSha256: input.installedSha256 ?? null,
        appQaRunId: input.appQaRunId ?? null,
        deviceId: input.deviceId ?? null,
        requiredTestIds: input.requiredTestIds,
        tests: input.tests,
        failedStep: input.failedStep ?? null,
        artifactIds: input.artifactIds,
      });

    if (existingAttempt.resultSha256 !== null) {
      if (existingAttempt.resultSha256 === resultSha256) {
        const artifacts = this.listAttemptArtifacts(
          this.db,
          input.requestId,
          input.platform,
          input.attempt,
        );
        return {
          status: 200,
          deduplicated: true,
          attempt: this.mapAttemptRow(existingAttempt, requestRow.commitSha, artifacts),
        };
      }
      throw conflict(
        "QA attempt result already recorded with a different digest",
        "result_conflict",
      );
    }

    if (existingAttempt.state === "cancelled") {
      throw conflict("QA attempt is already cancelled", "attempt_cancelled");
    }

    const platformCatalog = this.getSuitePlatformConfig(requestRow.suiteId, input.platform);
    const verified = verifyQaReportBinding(
      {
        requestId: input.requestId,
        platform: input.platform,
        attempt: input.attempt,
        expectedCommitSha: requestRow.commitSha,
        expectedSuiteVersion: requestRow.suiteVersion,
        expectedAppQaRunId: formatAppQaRunId(input.requestId, input.platform, input.attempt),
        ...(platformCatalog
          ? {
              catalogRequiredTestIds: platformCatalog.requiredTestIds,
              allowedDeviceIds: [platformCatalog.deviceId],
            }
          : {}),
      },
      {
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
        failedStep: input.failedStep,
        reportedSuiteVersion: input.reportedSuiteVersion,
      },
    );

    this.artifactStore.commitVerifiedAttemptResult({
      requestId: input.requestId,
      platform: input.platform,
      attempt: input.attempt,
      verdict: verified.verdict,
      code: verified.code,
      builtCommitSha: input.builtCommitSha ?? requestRow.commitSha,
      artifactSha256: input.artifactSha256 ?? null,
      installedSha256: input.installedSha256 ?? null,
      appQaRunId: input.appQaRunId ?? null,
      deviceId: input.deviceId ?? null,
      deviceName: input.deviceName ?? null,
      osVersion: input.osVersion ?? null,
      requiredTestIds: input.requiredTestIds,
      tests: verified.normalizedTests,
      summaryJson: input.summaryJson ?? null,
      resultSha256,
      failedStep: verified.failedStep,
      artifactIds: input.artifactIds,
    });

    const recorded = this.getAttempt(input.requestId, input.platform, input.attempt);

    if (
      verified.verdict === "FAIL" ||
      verified.verdict === "BLOCKED" ||
      verified.verdict === "unknown"
    ) {
      this.emitQaResultEvent({
        requestId: input.requestId,
        projectId: requestRow.projectId,
        afRun: requestRow.afRun,
        cardKey: requestRow.cardKey,
        platform: input.platform,
        attempt: input.attempt,
        status: verified.verdict,
        code: verified.code,
        failedStep: verified.failedStep,
        evidencePath: selectEvidencePath(
          input.requestId,
          input.platform,
          input.attempt,
          recorded.artifacts,
        ),
        isAfRunDone: false,
      });
    }

    return {
      status: 200,
      deduplicated: false,
      attempt: recorded,
    };
  }

  /** Dispatches all currently queued attempts when dispatch is enabled (used on normal boot / resume). */
  drainQueuedDispatch(): number {
    if (!this.isDispatchEnabled()) return 0;
    const queued = this.db
      .select({
        requestId: qaAttempts.requestId,
        platform: qaAttempts.platform,
        attempt: qaAttempts.attempt,
      })
      .from(qaAttempts)
      .where(eq(qaAttempts.state, "queued"))
      .orderBy(asc(qaAttempts.createdAt))
      .all();
    for (const target of queued) {
      this.onDispatchRequested?.(target);
    }
    return queued.length;
  }

  listRunningAttempts(): readonly QaDispatchTarget[] {
    return this.db
      .select({
        requestId: qaAttempts.requestId,
        platform: qaAttempts.platform,
        attempt: qaAttempts.attempt,
      })
      .from(qaAttempts)
      .where(
        and(
          eq(qaAttempts.state, "running"),
          isNull(qaAttempts.leasedByNodeId),
          isNull(qaAttempts.leaseId),
        ),
      )
      .all();
  }

  private emitQaResultEvent(payload: QaResultEvent): void {
    this.eventStore?.append([
      {
        sessionId: null,
        type: "qa.result",
        payload,
      },
    ]);
    this.onQaResult?.(payload);
  }

  private readProjectionForRun(
    projectId: string,
    afRun: string,
  ): {
    readonly commitSha: string;
    readonly cardKey: string;
    readonly afRequestId: string | null;
  } | null {
    const pdb = this.getProjectionDb();
    if (!pdb?.isInitialized()) return null;

    const boardMeta = pdb.getBoardMeta(projectId);
    const pr = boardMeta?.prs.find(
      (candidate) =>
        candidate.run === afRun &&
        typeof candidate.sha === "string" &&
        GIT_COMMIT_SHA_RE.test(candidate.sha),
    );
    if (!pr) return null;

    const card = pdb.getCards(projectId).find((candidate) => candidate.run === afRun);
    const runRecord = pdb.getRun(projectId, afRun);
    return {
      commitSha: pr.sha.toLowerCase(),
      cardKey: card?.key ?? `run:${afRun}`,
      afRequestId: runRecord?.row.request_id ?? card?.request_id ?? null,
    };
  }

  private hydrateRequest(row: typeof qaRequests.$inferSelect): QaRequest {
    return this.hydrateRequestFromDb(this.db, row);
  }

  private hydrateRequestFromDb(
    reader: Pick<Db, "select">,
    row: typeof qaRequests.$inferSelect,
  ): QaRequest {
    const attemptRows = reader
      .select()
      .from(qaAttempts)
      .where(eq(qaAttempts.requestId, row.requestId))
      .orderBy(asc(qaAttempts.platform), asc(qaAttempts.attempt))
      .all();

    const artifactRows = reader
      .select()
      .from(qaArtifacts)
      .where(eq(qaArtifacts.requestId, row.requestId))
      .orderBy(asc(qaArtifacts.createdAt))
      .all();

    const artifactsByKey = new Map<string, QaArtifact[]>();
    for (const art of artifactRows) {
      const key = `${art.platform}:${art.attempt}`;
      const list = artifactsByKey.get(key) ?? [];
      list.push({
        artifactId: art.artifactId,
        kind: art.kind,
        relPath: art.relativePath,
        sha256: art.sha256,
        bytes: art.bytes,
      });
      artifactsByKey.set(key, list);
    }

    const attempts = attemptRows.map((attemptRow) =>
      this.mapAttemptRow(
        attemptRow,
        row.commitSha,
        artifactsByKey.get(`${attemptRow.platform}:${attemptRow.attempt}`) ?? [],
      ),
    );

    return {
      requestId: row.requestId,
      projectId: row.projectId,
      afRun: row.afRun,
      cardKey: row.cardKey,
      afRequestId: row.afRequestId,
      commitSha: row.commitSha,
      suiteId: row.suiteId,
      suiteVersion: row.suiteVersion,
      requiredPlatforms: parseJsonArray<QaPlatform>(row.requiredPlatformsJson),
      payloadSha256: row.payloadSha256,
      state: row.state,
      approvedBy: row.approvedBy,
      approvedAt: row.approvedAt,
      attempts,
      isAfRunDone: false,
    };
  }

  private listAttemptArtifacts(
    reader: Pick<Db, "select">,
    requestId: string,
    platform: QaPlatform,
    attempt: number,
  ): QaArtifact[] {
    return reader
      .select()
      .from(qaArtifacts)
      .where(
        and(
          eq(qaArtifacts.requestId, requestId),
          eq(qaArtifacts.platform, platform),
          eq(qaArtifacts.attempt, attempt),
        ),
      )
      .orderBy(asc(qaArtifacts.createdAt))
      .all()
      .map((art) => ({
        artifactId: art.artifactId,
        kind: art.kind,
        relPath: art.relativePath,
        sha256: art.sha256,
        bytes: art.bytes,
      }));
  }

  private mapAttemptRow(
    row: typeof qaAttempts.$inferSelect,
    requestCommitSha: string,
    artifacts: readonly QaArtifact[],
  ): QaAttempt {
    let result: QaJobResult | null = null;
    if (row.verdict !== null && row.resultSha256 !== null) {
      result = {
        status: row.verdict,
        code: row.code,
        builtCommitSha: row.builtCommitSha ?? requestCommitSha,
        artifactSha256: row.artifactSha256,
        installedSha256: row.installedSha256,
        appQaRunId: row.appQaRunId,
        deviceId: row.deviceId,
        deviceName: row.deviceName,
        osVersion: row.osVersion,
        requiredTestIds: parseJsonArray<string>(row.requiredTestIdsJson),
        tests: parseJsonArray<QaTestResult>(row.testsJson),
        failedStep: row.failedStep,
        resultSha256: row.resultSha256,
        isAfRunDone: false,
      };
    }

    return {
      requestId: row.requestId,
      platform: row.platform,
      attempt: row.attempt,
      state: row.state,
      cause: row.cause,
      cancelRequestedAt: row.stopRequestedAt,
      result,
      artifacts: [...artifacts],
      isAfRunDone: false,
    };
  }
}
