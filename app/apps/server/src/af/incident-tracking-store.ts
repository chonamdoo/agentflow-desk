import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import {
  AfIncidentApprovalRecord,
  type AfIncidentDraft,
  AfIncidentTrackingRecord,
  type AfIncidentTrackingUpdateRequest,
  SafeGithubPrUrl,
  SafeHexSha,
  SafeIssueRef,
  SafeSha256,
} from "@codeden/contracts";
import { badRequest, conflict } from "../services/errors";

interface IncidentTrackingFilePayload {
  schema: 1;
  tracking: Record<string, AfIncidentTrackingRecord>;
  approvals: Record<string, AfIncidentApprovalRecord>;
}

export interface IncidentTrackingStore {
  getTracking(draftId: string): AfIncidentTrackingRecord | null;
  listTracking(): Record<string, AfIncidentTrackingRecord>;
  upsertTracking(
    draft: AfIncidentDraft,
    update: AfIncidentTrackingUpdateRequest,
    nowIso?: string,
  ): AfIncidentTrackingRecord;
  recordLateOldKitReport(draftId: string, nowIso?: string): AfIncidentTrackingRecord;
  recordReopenEvaluation(
    draftId: string,
    decision: AfIncidentTrackingRecord["lastReopenDecision"],
    nowIso?: string,
  ): AfIncidentTrackingRecord;
  getApproval(draftId: string): AfIncidentApprovalRecord | null;
  listApprovals(): Record<string, AfIncidentApprovalRecord>;
  saveApproval(approval: AfIncidentApprovalRecord): void;
  clearApproval(draftId: string): void;
}

function emptyTrackingRecord(draftId: string, nowIso: string): AfIncidentTrackingRecord {
  return AfIncidentTrackingRecord.parse({
    draftId,
    updatedAt: nowIso,
  });
}

function validatePrAndReview(
  pullRequest: AfIncidentTrackingRecord["pullRequest"],
  review: AfIncidentTrackingRecord["independentReview"],
): void {
  if (pullRequest.url) {
    const parsedUrl = SafeGithubPrUrl.safeParse(pullRequest.url);
    if (!parsedUrl.success) {
      throw badRequest(parsedUrl.error.issues[0]?.message ?? "Invalid pull request URL");
    }
  }
  if (pullRequest.mergeSha && !SafeHexSha.safeParse(pullRequest.mergeSha).success) {
    throw badRequest("mergeSha must be a valid 7-64 char hex SHA");
  }
  if (review.reviewedSha && !SafeHexSha.safeParse(review.reviewedSha).success) {
    throw badRequest("reviewedSha must be a valid 7-64 char hex SHA");
  }
  const author = pullRequest.author?.trim().toLowerCase();
  const reviewer = review.reviewer?.trim().toLowerCase();
  if (review.verdict === "approved" && author && reviewer && author === reviewer) {
    throw conflict(
      "Author bot cannot approve or merge its own PR; independent review is required",
      "self_review_forbidden",
    );
  }
}

function validateRolloutFields(rollout: AfIncidentTrackingRecord["rollout"]): void {
  if (rollout.buildSha256 && !SafeSha256.safeParse(rollout.buildSha256).success) {
    throw badRequest("buildSha256 must be a 64 character hex SHA-256");
  }
  if (rollout.kitSha256 && !SafeSha256.safeParse(rollout.kitSha256).success) {
    throw badRequest("kitSha256 must be a 64 character hex SHA-256");
  }
  if (rollout.deskSha256 && !SafeSha256.safeParse(rollout.deskSha256).success) {
    throw badRequest("deskSha256 must be a 64 character hex SHA-256");
  }
}

function validateRepoTrack(track: AfIncidentTrackingRecord["coreTrack"]): void {
  if (!track) return;
  if (track.issueRef && !SafeIssueRef.safeParse(track.issueRef).success) {
    throw badRequest("Split track issueRef must have form <owner>/<repo>#<number>");
  }
  if (track.pullRequest.url && !SafeGithubPrUrl.safeParse(track.pullRequest.url).success) {
    throw badRequest("Split track pull request URL must be a GitHub pull request URL");
  }
  if (track.pullRequest.mergeSha && !SafeHexSha.safeParse(track.pullRequest.mergeSha).success) {
    throw badRequest("Split track mergeSha must be a valid hex SHA");
  }
  validateRolloutFields(track.rollout);
}

function applyTrackingUpdate(
  current: AfIncidentTrackingRecord,
  draft: AfIncidentDraft,
  update: AfIncidentTrackingUpdateRequest,
  nowIso: string,
): AfIncidentTrackingRecord {
  const nextAssigned = update.assigned ?? current.assigned;
  if (nextAssigned && draft.status !== "confirmed") {
    throw conflict(
      "Only confirmed defects may be assigned by a human",
      "unconfirmed_defect_assignment_forbidden",
    );
  }

  const nextReproduction = update.reproduction ?? current.reproduction;
  if (nextReproduction.status === "reproduced") {
    if (
      !nextReproduction.condition.trim() ||
      !nextReproduction.baseSha?.trim() ||
      !nextReproduction.baseFailedTest?.trim()
    ) {
      throw badRequest(
        "Reproduced status requires condition, baseSha, and failing test evidence; otherwise keep unreproduced",
      );
    }
    if (!SafeHexSha.safeParse(nextReproduction.baseSha).success) {
      throw badRequest("baseSha must be a valid 7-64 char hex SHA");
    }
  }

  const nextFixVerification = update.fixVerification ?? current.fixVerification;
  if (nextFixVerification.fixSha && !SafeHexSha.safeParse(nextFixVerification.fixSha).success) {
    throw badRequest("fixSha must be a valid 7-64 char hex SHA");
  }

  const nextReview = update.independentReview ?? current.independentReview;
  const nextPr = update.pullRequest ?? current.pullRequest;
  validatePrAndReview(nextPr, nextReview);

  const nextRollout = update.rollout ?? current.rollout;
  validateRolloutFields(nextRollout);

  const nextCoreTrack = update.coreTrack !== undefined ? update.coreTrack : current.coreTrack;
  const nextDeskTrack = update.deskTrack !== undefined ? update.deskTrack : current.deskTrack;
  validateRepoTrack(nextCoreTrack);
  validateRepoTrack(nextDeskTrack);

  return AfIncidentTrackingRecord.parse({
    ...current,
    draftId: draft.draft_id,
    assigned: nextAssigned,
    assignedBy: nextAssigned
      ? (update.assignedBy ?? current.assignedBy ?? "human")
      : (update.assignedBy ?? null),
    assignedAt: nextAssigned ? (current.assignedAt ?? nowIso) : null,
    reproduction: nextReproduction,
    fixVerification: nextFixVerification,
    independentReview: nextReview,
    pullRequest: nextPr,
    rollout: nextRollout,
    coreTrack: nextCoreTrack,
    deskTrack: nextDeskTrack,
    updatedAt: nowIso,
  });
}

export class MemoryIncidentTrackingStore implements IncidentTrackingStore {
  private readonly tracking = new Map<string, AfIncidentTrackingRecord>();
  private readonly approvals = new Map<string, AfIncidentApprovalRecord>();

  getTracking(draftId: string): AfIncidentTrackingRecord | null {
    const rec = this.tracking.get(draftId);
    return rec ? structuredClone(rec) : null;
  }

  listTracking(): Record<string, AfIncidentTrackingRecord> {
    const out: Record<string, AfIncidentTrackingRecord> = {};
    for (const [key, value] of this.tracking.entries()) {
      out[key] = structuredClone(value);
    }
    return out;
  }

  upsertTracking(
    draft: AfIncidentDraft,
    update: AfIncidentTrackingUpdateRequest,
    nowIso = new Date().toISOString(),
  ): AfIncidentTrackingRecord {
    const current =
      this.tracking.get(draft.draft_id) ?? emptyTrackingRecord(draft.draft_id, nowIso);
    const next = applyTrackingUpdate(current, draft, update, nowIso);
    this.tracking.set(draft.draft_id, next);
    return structuredClone(next);
  }

  recordLateOldKitReport(
    draftId: string,
    nowIso = new Date().toISOString(),
  ): AfIncidentTrackingRecord {
    const current = this.tracking.get(draftId) ?? emptyTrackingRecord(draftId, nowIso);
    const next: AfIncidentTrackingRecord = {
      ...current,
      lateOldKitReports: current.lateOldKitReports + 1,
      lastReopenDecision: "aggregate_only",
      updatedAt: nowIso,
    };
    this.tracking.set(draftId, next);
    return structuredClone(next);
  }

  recordReopenEvaluation(
    draftId: string,
    decision: AfIncidentTrackingRecord["lastReopenDecision"],
    nowIso = new Date().toISOString(),
  ): AfIncidentTrackingRecord {
    const current = this.tracking.get(draftId) ?? emptyTrackingRecord(draftId, nowIso);
    const next: AfIncidentTrackingRecord = {
      ...current,
      lastReopenDecision: decision,
      updatedAt: nowIso,
    };
    this.tracking.set(draftId, next);
    return structuredClone(next);
  }

  getApproval(draftId: string): AfIncidentApprovalRecord | null {
    const rec = this.approvals.get(draftId);
    return rec ? structuredClone(rec) : null;
  }

  listApprovals(): Record<string, AfIncidentApprovalRecord> {
    const out: Record<string, AfIncidentApprovalRecord> = {};
    for (const [key, value] of this.approvals.entries()) {
      out[key] = structuredClone(value);
    }
    return out;
  }

  saveApproval(approval: AfIncidentApprovalRecord): void {
    this.approvals.set(approval.draft_id, AfIncidentApprovalRecord.parse(approval));
  }

  clearApproval(draftId: string): void {
    this.approvals.delete(draftId);
  }
}

export class FileIncidentTrackingStore implements IncidentTrackingStore {
  private readonly filePath: string;
  private cache: IncidentTrackingFilePayload | null = null;

  constructor(homeDir: string) {
    this.filePath = join(homeDir, "af-incident-tracking.json");
  }

  private load(): IncidentTrackingFilePayload {
    if (this.cache) return this.cache;
    if (!existsSync(this.filePath)) {
      this.cache = { schema: 1, tracking: {}, approvals: {} };
      return this.cache;
    }
    try {
      const raw = JSON.parse(
        readFileSync(this.filePath, "utf8"),
      ) as Partial<IncidentTrackingFilePayload>;
      const tracking: Record<string, AfIncidentTrackingRecord> = {};
      if (raw.tracking && typeof raw.tracking === "object") {
        for (const [key, val] of Object.entries(raw.tracking)) {
          const parsed = AfIncidentTrackingRecord.safeParse(val);
          if (parsed.success) tracking[key] = parsed.data;
        }
      }
      const approvals: Record<string, AfIncidentApprovalRecord> = {};
      if (raw.approvals && typeof raw.approvals === "object") {
        for (const [key, val] of Object.entries(raw.approvals)) {
          const parsed = AfIncidentApprovalRecord.safeParse(val);
          if (parsed.success) approvals[key] = parsed.data;
        }
      }
      this.cache = { schema: 1, tracking, approvals };
    } catch {
      this.cache = { schema: 1, tracking: {}, approvals: {} };
    }
    return this.cache;
  }

  private flush(): void {
    const payload = this.load();
    const dir = dirname(this.filePath);
    mkdirSync(dir, { recursive: true });
    const tmp = `${this.filePath}.${process.pid}.${randomUUID().slice(0, 8)}.tmp`;
    writeFileSync(tmp, JSON.stringify(payload, null, 2), { encoding: "utf8", mode: 0o600 });
    renameSync(tmp, this.filePath);
  }

  getTracking(draftId: string): AfIncidentTrackingRecord | null {
    const rec = this.load().tracking[draftId];
    return rec ? structuredClone(rec) : null;
  }

  listTracking(): Record<string, AfIncidentTrackingRecord> {
    return structuredClone(this.load().tracking);
  }

  upsertTracking(
    draft: AfIncidentDraft,
    update: AfIncidentTrackingUpdateRequest,
    nowIso = new Date().toISOString(),
  ): AfIncidentTrackingRecord {
    const state = this.load();
    const current = state.tracking[draft.draft_id] ?? emptyTrackingRecord(draft.draft_id, nowIso);
    const next = applyTrackingUpdate(current, draft, update, nowIso);
    state.tracking[draft.draft_id] = next;
    this.flush();
    return structuredClone(next);
  }

  recordLateOldKitReport(
    draftId: string,
    nowIso = new Date().toISOString(),
  ): AfIncidentTrackingRecord {
    const state = this.load();
    const current = state.tracking[draftId] ?? emptyTrackingRecord(draftId, nowIso);
    const next: AfIncidentTrackingRecord = {
      ...current,
      lateOldKitReports: current.lateOldKitReports + 1,
      lastReopenDecision: "aggregate_only",
      updatedAt: nowIso,
    };
    state.tracking[draftId] = next;
    this.flush();
    return structuredClone(next);
  }

  recordReopenEvaluation(
    draftId: string,
    decision: AfIncidentTrackingRecord["lastReopenDecision"],
    nowIso = new Date().toISOString(),
  ): AfIncidentTrackingRecord {
    const state = this.load();
    const current = state.tracking[draftId] ?? emptyTrackingRecord(draftId, nowIso);
    const next: AfIncidentTrackingRecord = {
      ...current,
      lastReopenDecision: decision,
      updatedAt: nowIso,
    };
    state.tracking[draftId] = next;
    this.flush();
    return structuredClone(next);
  }

  getApproval(draftId: string): AfIncidentApprovalRecord | null {
    const rec = this.load().approvals[draftId];
    return rec ? structuredClone(rec) : null;
  }

  listApprovals(): Record<string, AfIncidentApprovalRecord> {
    return structuredClone(this.load().approvals);
  }

  saveApproval(approval: AfIncidentApprovalRecord): void {
    const state = this.load();
    state.approvals[approval.draft_id] = AfIncidentApprovalRecord.parse(approval);
    this.flush();
  }

  clearApproval(draftId: string): void {
    const state = this.load();
    if (draftId in state.approvals) {
      delete state.approvals[draftId];
      this.flush();
    }
  }
}
