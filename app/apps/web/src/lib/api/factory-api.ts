import {
  AutonomyMode,
  type FactoryAdmitRequest,
  FactoryDigestCreated,
  type FactoryDigestSummary,
  type FactoryDismissRequest,
  FactoryDrainStatus,
  type FactoryFileFollowUpRequest,
  FactoryFollowUp,
  type FactoryItem,
  FactoryItemResponse,
  FactoryItemStage,
  type FactoryLesson,
  FactoryLessonResponse,
  FactoryLimits,
  FactoryLoop,
  FactoryLoopState,
  type FactoryRetryMode,
  type FactoryRetryOptions,
  FactoryScorecard,
  type FactorySetTypeRequest,
  type FactorySpecDecisionRequest,
  FactorySpendToday,
  type FactorySpotCheckRequestInit,
  FactorySpotCheckResponse,
  FactoryStartThrottle,
  FactoryStatus,
  FactoryTuning,
  FactoryWorkerRefusal,
  FactoryWorkItem,
  fromServerLimitsPayload,
  GitHubPrRef,
  type GlobalKillSwitchRequest,
  GlobalKillSwitchResponse,
  GlobalKillSwitchSettings,
  type GlobalStopSetting,
  isFactoryMode,
  type KillSwitchMode,
  type KillSwitchRequestInit,
  KillSwitchResponse,
  type PipelineStep,
  PostMergeState,
  ProjectStopSetting,
  type PutVisionRequest,
  PutVisionResponse,
  type ScorecardDays,
  type SetAutonomyModeRequestInit,
  SetAutonomyModeResponse,
  SPOT_CHECK_PENDING_MAX,
  SPOT_CHECK_RECENT_MAX,
  SpecApproval,
  SpotCheck,
  type SpotCheckEntry,
  specHeld,
  spotCheckShare,
  Timestamp,
  VisionResponse,
  WorkType,
} from "@codeden/contracts";
import { z } from "zod";
import { ApiRequestError, type Fetcher } from "./http";

/**
 * `/api/projects/:id/{autonomy,vision,kill-switch,factory/*}` and `/api/factory/kill-switch`
 * (§10.1, experimental): autonomy modes, the vision, the software/dark factory panel, its
 * items and controls.
 */
export interface FactoryApi {
  status(projectId: string): Promise<FactoryStatus>;
  /** One work item with what it cost so far. */
  item(projectId: string, itemId: string): Promise<FactoryItemResponse>;
  /**
   * The scorecard: first-pass merges, revise rounds, reverts, cost and time to merge by builder
   * and reviewer (provider and model) over the work that finished in the last `days`.
   */
  scorecard(projectId: string, days: ScorecardDays): Promise<FactoryScorecard>;
  /**
   * Switch mode (and save limits). Factory modes need a GitHub project (409
   * `not_a_github_project`), a vision file (409 `vision_required`) and limits with a daily
   * budget (400 `limits_required` / `budget_required`).
   */
  setMode(projectId: string, req: SetAutonomyModeRequestInit): Promise<SetAutonomyModeResponse>;
  vision(projectId: string, opts?: { signal?: AbortSignal }): Promise<VisionResponse>;
  saveVision(
    projectId: string,
    vision: string,
    opts?: { expectedRev?: string; signal?: AbortSignal },
  ): Promise<PutVisionResponse>;
  killSwitch(
    scope: { projectId: string },
    on: boolean,
    opts?: { mode?: KillSwitchMode; drainLimitMin?: number | null },
  ): Promise<KillSwitchResponse | ProjectStopSetting>;
  getGlobalKillSwitch(): Promise<GlobalStopSetting>;
  setGlobalKillSwitch(command: GlobalKillSwitchRequest | { on: false }): Promise<GlobalStopSetting>;
  /** Clear a pause and the failure count, and cancel a drain. */
  resume(projectId: string): Promise<FactoryLoop | ProjectStopSetting>;
  /** Run one loop step now ("Check now"); returns the fresh status. */
  tick(projectId: string): Promise<FactoryStatus>;
  /**
   * Dark factory: start a scout round now, skipping the interval and the backlog threshold;
   * returns the fresh status. 409 `scout_unavailable` says why it can't (as
   * `status.scout.runNowBlockedBy` does).
   */
  runScout(projectId: string): Promise<FactoryStatus>;
  /** Today's digest, now (also raised in the inbox). */
  digest(projectId: string): Promise<FactoryDigestSummary>;
  /** Let an issue from an untrusted author in (it is never merged automatically). */
  admit(projectId: string, req: FactoryAdmitRequest): Promise<FactoryItem>;
  /** Move an item that hasn't started to another pipeline. */
  setType(projectId: string, req: FactorySetTypeRequest): Promise<FactoryItem>;
  /**
   * Run a stopped item again: with its PR open, a fresh review of that PR (`rereview`, the
   * default then); otherwise, or with `rebuild`, from the first step. 409 `no_open_pr` when a
   * re-review is asked for without an open PR.
   */
  retry(projectId: string, itemId: string, opts?: FactoryRetryOptions): Promise<FactoryItem>;
  /**
   * Dismiss a failed item without an open PR: it is rejected with the reason. 409 `pr_open`
   * while its PR is open, `not_failed` for other stages.
   */
  dismiss(projectId: string, itemId: string, req?: FactoryDismissRequest): Promise<FactoryItem>;
  /**
   * Approve a feature's spec that waits for approval, or ask for changes to it (the builder
   * revises its analysis). 409 `spec_not_pending` when its spec doesn't wait.
   */
  decideSpec(
    projectId: string,
    itemId: string,
    req: FactorySpecDecisionRequest,
  ): Promise<FactoryItem>;
  /**
   * Forget one of the lessons the factory's reviewers recorded: it leaves the briefs and is never
   * learned again. 404 `lesson_not_found`.
   */
  forgetLesson(projectId: string, lessonId: string): Promise<FactoryLesson>;
  /**
   * "File issue": file one review follow-up of a merged item (by its position in `followUps`),
   * or link it to the open issue with the same title. Filing it again changes nothing; 400
   * `no_follow_up` when there is no such follow-up.
   */
  fileFollowUp(projectId: string, itemId: string, index: number): Promise<FactoryItem>;
  /**
   * "Dismiss" on the scout's held list: the review follow-up leaves it without an issue (the item
   * keeps it for "File issue"). 409 `follow_up_filed` once it has an issue.
   */
  dismissFollowUp(projectId: string, itemId: string, index: number): Promise<FactoryItem>;
  /**
   * A person's spot-check of a merge: Looks good, or Found a problem with a note (filed as a
   * follow-up issue unless `fileIssue: false`). The verdict is recorded even when GitHub doesn't
   * take the issue (`issueError`). 409 `spot_check_not_pending` when none waits.
   */
  spotCheck(
    projectId: string,
    itemId: string,
    req: FactorySpotCheckRequestInit,
  ): Promise<FactorySpotCheckResponse>;
  /**
   * "File issue": the follow-up issue of a spot-check problem recorded without one. 409
   * `spot_check_not_problem` or `spot_check_issue_filed`.
   */
  fileSpotCheckIssue(projectId: string, itemId: string): Promise<FactorySpotCheckResponse>;
}

const enc = encodeURIComponent;

export function parseVisionConflictError(error: unknown, projectId: string): VisionResponse | null {
  if (!(error instanceof ApiRequestError)) return null;
  if (error.status !== 409 || error.code !== "vision_conflict") return null;
  const parsed = VisionResponse.safeParse(error.conflictBody);
  if (!parsed.success || parsed.data.projectId !== projectId) return null;
  return parsed.data;
}

export class FactoryNotConnectedError extends Error {
  readonly reason: string;
  constructor(
    reason: string,
    readonly startThrottle: FactoryStartThrottle | null = null,
    readonly workerRefusal: FactoryWorkerRefusal | null = null,
  ) {
    super(`Factory worker not attached: ${reason}`);
    this.name = "FactoryNotConnectedError";
    this.reason = reason;
  }
}

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function detachedWorkerReason(v: unknown): string | null {
  if (!isRecord(v) || !isRecord(v.worker)) return null;
  if (v.worker.attached !== false) return null;
  return typeof v.worker.reason === "string" ? v.worker.reason : "";
}

function isAttachedWorker(v: unknown): boolean {
  return isRecord(v) && isRecord(v.worker) && v.worker.attached === true;
}

function parseOptionalTimestamp(v: unknown): string | null {
  if (typeof v !== "string") return null;
  const parsed = Timestamp.safeParse(v);
  return parsed.success ? parsed.data : null;
}

function factoryWip(openPrs: number, { maxOpenPrs }: FactoryLimits) {
  return { openPrs, limit: Math.max(1, maxOpenPrs), holding: openPrs >= maxOpenPrs };
}

function adaptFactoryLimits(raw: unknown): FactoryLimits {
  const parsed = FactoryLimits.safeParse(fromServerLimitsPayload(raw));
  return parsed.success ? parsed.data : FactoryLimits.parse({});
}

function mapRustItemStage(rawStage: unknown): FactoryWorkItem["stage"] {
  if (rawStage === "queued") return "backlog";
  if (rawStage === "ready") return "verifying";
  if (rawStage === "held") return "escalated";
  const parsed = FactoryItemStage.safeParse(rawStage);
  return parsed.success ? parsed.data : "candidate";
}

function adaptSpecApproval(raw: unknown, updatedAt: unknown): SpecApproval | null {
  if (!isRecord(raw)) return null;
  const by = typeof raw.by === "string" ? (raw.by === "auto" ? "auto" : "user") : null;
  const parsed = SpecApproval.safeParse({
    ...raw,
    requestedAt: raw.requestedAt ?? updatedAt,
    by,
  });
  return parsed.success ? parsed.data : null;
}

function parseOpenPr(raw: unknown): GitHubPrRef | null {
  if (!isRecord(raw)) return null;
  const parsed = GitHubPrRef.safeParse({ ...raw, state: "open" });
  return parsed.success ? parsed.data : null;
}

function heldRetryInfo(
  rawStage: unknown,
  dataObj: Record<string, unknown>,
): { heldRetry: FactoryRetryMode | null; pr: GitHubPrRef | null } {
  if (rawStage !== "held" || !isRecord(dataObj.previous)) {
    return { heldRetry: null, pr: null };
  }
  const previous = dataObj.previous;
  if (previous.stage === "verifying") {
    if (previous.pr === null) return { heldRetry: "rebuild", pr: null };
    const pr = parseOpenPr(previous.pr);
    return pr ? { heldRetry: "rereview", pr } : { heldRetry: null, pr: null };
  }
  if (previous.stage === "ready") {
    const pr = parseOpenPr(previous.pr);
    return pr ? { heldRetry: "rereview", pr } : { heldRetry: null, pr: null };
  }
  if (
    previous.stage === "building" &&
    previous.run === null &&
    previous.run_confirmed_absent === true
  ) {
    return { heldRetry: "rebuild", pr: null };
  }
  return { heldRetry: null, pr: null };
}

const RUST_STEPS: Record<string, FactoryWorkItem["step"]> = {
  candidate: "intake",
  ignored: "ignored",
  queued: "queued",
  building: "implement",
  verifying: "review",
  publishing: "review",
  gates: "review",
  ci: "review",
  ready: "merge",
  watching: "merge",
  merged: "done",
  reverted: "stopped",
  rejected: "stopped",
  failed: "stopped",
};

function rustStopReason(data: Record<string, unknown>): string | null {
  if (data.stage === "failed" && data.aborted_by_human === true) return "aborted_by_human";
  const code = data.stage === "failed" ? data.code : data.reason;
  return typeof code === "string" && code.length > 0 ? code : null;
}

function parseOptionalPostMerge(raw: unknown): PostMergeState | null {
  if (!isRecord(raw)) return null;
  const parsed = PostMergeState.safeParse(raw);
  return parsed.success ? parsed.data : null;
}

function adaptRustWorkItem(entry: unknown): FactoryWorkItem | null {
  if (!isRecord(entry) || typeof entry.id !== "string" || entry.id.length === 0) return null;
  const stateObj = isRecord(entry.item) ? entry.item : {};
  const dataObj = isRecord(stateObj.data) ? stateObj.data : {};
  const rawStage = entry.stage ?? dataObj.stage ?? stateObj.stage;
  const stage = mapRustItemStage(rawStage);
  const held = heldRetryInfo(rawStage, dataObj);
  const workKey =
    typeof entry.workKey === "string" && entry.workKey.length > 0
      ? entry.workKey
      : typeof stateObj.work_key === "string" && stateObj.work_key.length > 0
        ? stateObj.work_key
        : `item:${entry.id}`;
  const rawIssue = isRecord(stateObj.issue) ? stateObj.issue : null;
  const issueNumber =
    rawIssue &&
    typeof rawIssue.number === "number" &&
    Number.isInteger(rawIssue.number) &&
    rawIssue.number > 0
      ? rawIssue.number
      : null;
  const repo =
    rawIssue && typeof rawIssue.repo === "string" && /^[\w.-]+\/[\w.-]+$/.test(rawIssue.repo)
      ? rawIssue.repo
      : "local";
  const issue =
    issueNumber !== null && rawIssue
      ? {
          number: issueNumber,
          url:
            typeof rawIssue.url === "string" && /^https?:\/\//.test(rawIssue.url)
              ? rawIssue.url
              : `https://github.com/${repo}/issues/${issueNumber}`,
        }
      : null;
  const title =
    typeof stateObj.title === "string" && stateObj.title.length > 0
      ? stateObj.title
      : rawIssue && typeof rawIssue.title === "string" && rawIssue.title.length > 0
        ? rawIssue.title
        : workKey;
  const trustRaw = stateObj.trust;
  const trust =
    trustRaw === "admitted" || trustRaw === "untrusted" || trustRaw === "trusted"
      ? trustRaw
      : "trusted";
  const workType =
    typeof stateObj.work_type === "string" && stateObj.work_type ? stateObj.work_type : null;
  const type = WorkType.safeParse(workType);
  const previous = isRecord(dataObj.previous) ? dataObj.previous : {};
  const stepStage = rawStage === "held" ? previous.stage : (stateObj.step ?? rawStage);
  const specState = adaptSpecApproval(stateObj.specApproval, entry.updatedAt)?.state ?? null;
  const designing =
    type.data === "feature" &&
    stepStage === "building" &&
    specHeld({ specApproval: specState === null ? null : { state: specState } });
  const parsed = FactoryWorkItem.safeParse({
    id: entry.id,
    title,
    workKey,
    issue,
    pr: held.pr,
    score: null,
    sessionId: null,
    stage,
    heldRetry: held.heldRetry,
    step: designing ? "analyze" : typeof stepStage === "string" ? RUST_STEPS[stepStage] : undefined,
    attempts: typeof stateObj.fixAttempts === "number" ? stateObj.fixAttempts : 0,
    maxFixAttempts:
      typeof stateObj.maxFixAttempts === "number" ? stateObj.maxFixAttempts : undefined,
    type: type.success ? type.data : null,
    workType,
    trust,
    author: rawIssue && typeof rawIssue.author === "string" ? rawIssue.author : null,
    source: workKey.startsWith("issue:") || workKey.startsWith("issue-") ? "issue" : "discovery",
    reason:
      typeof stateObj.reason === "string" && stateObj.reason
        ? stateObj.reason
        : rustStopReason(dataObj),
    note: typeof stateObj.note === "string" ? stateObj.note : null,
    specApproval: specState,
    postMerge: parseOptionalPostMerge(stateObj.postMerge),
    updatedAt: parseOptionalTimestamp(entry.updatedAt) ?? new Date().toISOString(),
  });
  return parsed.success ? parsed.data : null;
}

export type AdaptedFactoryItemResponse = FactoryItemResponse & { serverStep?: PipelineStep };

export function getFactoryItemServerStep(
  data: FactoryItemResponse | undefined,
): PipelineStep | undefined {
  if (!data || !("serverStep" in data)) return undefined;
  const candidate = (data as AdaptedFactoryItemResponse).serverStep;
  return typeof candidate === "string" ? candidate : undefined;
}

export function adaptFactoryItemResponse(raw: unknown): AdaptedFactoryItemResponse {
  const whole = FactoryItemResponse.safeParse(
    isRecord(raw) && isRecord(raw.item)
      ? {
          ...raw,
          item: {
            ...raw.item,
            stage: mapRustItemStage(raw.item.stage),
            specApproval: adaptSpecApproval(raw.item.specApproval, raw.updatedAt),
            postMerge: parseOptionalPostMerge(raw.item.postMerge),
          },
        }
      : raw,
  );
  if (whole.success) return whole.data;
  const work = isRecord(raw) && typeof raw.id === "string" ? adaptRustWorkItem(raw) : null;
  if (!isRecord(raw) || !isRecord(raw.item) || !work) return FactoryItemResponse.parse(raw);
  const state = raw.item;
  const data = isRecord(state.data) ? state.data : {};
  const previous = isRecord(data.previous) ? data.previous : {};
  const openPr = data.pr ?? previous.pr;
  const run = data.run ?? previous.run;
  const pr = parseOpenPr(openPr);
  const type = WorkType.safeParse(state.work_type);
  const spotCheck = SpotCheck.safeParse(state.spotCheck);
  const followUps = z.array(FactoryFollowUp).safeParse(state.followUps);
  const parsed = FactoryItemResponse.parse({
    item: {
      ...work,
      projectId: raw.projectId,
      summary: "",
      area: null,
      acceptanceCriteria: [],
      type: type.success ? type.data : null,
      specApproval: adaptSpecApproval(state.specApproval, raw.updatedAt),
      runId: typeof run === "string" ? run : null,
      spotCheck: spotCheck.success ? spotCheck.data : null,
      followUps: followUps.success ? followUps.data : [],
      postMerge: parseOptionalPostMerge(state.postMerge),
      pr,
      builderSessionId: null,
      builderProvider: null,
      reviewerSessionId: null,
      reviewerProvider: null,
      reviewerNote: null,
      review: null,
      checks: [],
      mergeSha: typeof data.merge_sha === "string" ? data.merge_sha : null,
      revertOf: null,
      triageRequestedAt: null,
      createdAt: parseOptionalTimestamp(raw.createdAt) ?? work.updatedAt,
      mergedAt: null,
      finishedAt: null,
    },
    stageDurations: raw.stageDurations,
    totalDurationMs: raw.totalDurationMs,
  });
  return { ...parsed, serverStep: work.step };
}

function adaptRustSpotCheckEntry(raw: unknown): SpotCheckEntry | null {
  if (!isRecord(raw) || typeof raw.id !== "string" || !isRecord(raw.item)) return null;
  const check = SpotCheck.safeParse(raw.item.spotCheck);
  if (!check.success) return null;
  const work = adaptRustWorkItem(raw);
  const sampledPr = isRecord(raw.item.spotCheck) ? raw.item.spotCheck.pr : null;
  const rawPr = isRecord(raw.item.pr) ? raw.item.pr : isRecord(sampledPr) ? sampledPr : null;
  const pr = GitHubPrRef.safeParse(rawPr ? { ...rawPr, state: "merged" } : null);
  return {
    itemId: raw.id,
    title: work?.title ?? raw.id,
    pr: pr.success ? pr.data : null,
    issue: work?.issue ?? null,
    check: check.data,
    mergedAt: check.data.sampledAt,
    verdict: null,
  };
}

function adaptRustSpotChecks(summary: unknown, percent: number) {
  const source = isRecord(summary) ? summary : {};
  const count = (value: unknown) =>
    typeof value === "number" && Number.isInteger(value) && value >= 0 ? value : 0;
  const entries = (value: unknown) =>
    Array.isArray(value)
      ? value
          .map(adaptRustSpotCheckEntry)
          .filter((entry): entry is SpotCheckEntry => entry !== null)
      : [];
  return {
    percent,
    outstanding: count(source.outstanding),
    checked30d: count(source.checked30d),
    problems30d: count(source.problems30d),
    pending: entries(source.pending).slice(0, SPOT_CHECK_PENDING_MAX),
    recent: entries(source.recent).slice(0, SPOT_CHECK_RECENT_MAX),
  };
}

function latestDigest(digests: unknown): FactoryDigestSummary | null {
  const parsed = FactoryDigestCreated.safeParse(Array.isArray(digests) ? digests[0] : null);
  return parsed.success ? parsed.data.digest : null;
}

function adaptAttachedFactoryProjectState(v: unknown): FactoryStatus | null {
  if (!isRecord(v) || typeof v.projectId !== "string" || v.projectId.length === 0) return null;
  if (!isAttachedWorker(v)) return null;
  if (!("loop" in v) && !Array.isArray(v.items)) return null;

  const loopWrapper = isRecord(v.loop) ? v.loop : null;
  const innerLoop = loopWrapper && isRecord(loopWrapper.loop) ? loopWrapper.loop : loopWrapper;
  const rawState =
    typeof loopWrapper?.state === "string"
      ? loopWrapper.state
      : typeof v.state === "string"
        ? v.state
        : "idle";
  const mappedState = rawState === "ready" ? "verifying" : rawState;
  const loopStateParsed = FactoryLoopState.safeParse(mappedState);
  const loopState = loopStateParsed.success ? loopStateParsed.data : "idle";

  const modeParsed = AutonomyMode.safeParse(innerLoop?.mode);
  const mode = modeParsed.success ? modeParsed.data : "software_factory";
  const spendParsed = FactorySpendToday.safeParse(innerLoop?.spendToday);
  if (!spendParsed.success) return null;
  const spendToday = spendParsed.data;
  const startThrottle = FactoryStartThrottle.nullable().parse(v.startThrottle ?? null);
  const workerRefusal = FactoryWorkerRefusal.nullable().parse(v.workerRefusal ?? null);
  const rawDrain =
    v.drain !== undefined
      ? v.drain
      : loopWrapper?.drain !== undefined
        ? loopWrapper.drain
        : innerLoop?.drain !== undefined
          ? innerLoop.drain
          : null;
  const drainParsed = FactoryDrainStatus.nullable().safeParse(rawDrain);
  const drain = drainParsed.success ? drainParsed.data : null;
  const consecutiveFailures =
    typeof innerLoop?.consecutiveFailures === "number" &&
    Number.isInteger(innerLoop.consecutiveFailures) &&
    innerLoop.consecutiveFailures >= 0
      ? innerLoop.consecutiveFailures
      : 0;
  const mergesToday =
    typeof innerLoop?.mergesToday === "number" &&
    Number.isInteger(innerLoop.mergesToday) &&
    innerLoop.mergesToday >= 0
      ? innerLoop.mergesToday
      : 0;

  const items = Array.isArray(v.items)
    ? v.items.map(adaptRustWorkItem).filter((item): item is FactoryWorkItem => item !== null)
    : [];
  const backlog = items.filter((w) => w.stage === "candidate" || w.stage === "backlog");
  const inProgress = items.filter(
    (w) =>
      w.stage === "building" ||
      w.stage === "verifying" ||
      w.stage === "watching" ||
      w.stage === "escalated",
  );
  const recent = items.filter(
    (w) =>
      w.stage === "merged" ||
      w.stage === "reverted" ||
      w.stage === "rejected" ||
      w.stage === "failed",
  );
  const ignored = items.filter((w) => w.stage === "ignored");
  const limits = adaptFactoryLimits(innerLoop?.limits);
  const openPrs = items.filter((w) => w.stage === "verifying").length;

  const stopReason = typeof innerLoop?.reason === "string" ? innerLoop.reason : null;
  const globalKillSwitch = stopReason === "global_kill_switch";
  const killSwitch =
    typeof innerLoop?.killSwitch === "boolean"
      ? innerLoop.killSwitch
      : stopReason === "project_kill_switch" || (loopState === "stopped" && stopReason === null);

  const tuning = FactoryTuning.parse(innerLoop?.tuning ?? {});
  const spotChecks = adaptRustSpotChecks(v.spotCheckSummary, spotCheckShare(mode, tuning));

  return FactoryStatus.parse({
    projectId: v.projectId,
    mode,
    experimental: isFactoryMode(mode),
    loopState,
    drain,
    pausedReason: typeof innerLoop?.pausedReason === "string" ? innerLoop.pausedReason : null,
    killSwitch,
    globalKillSwitch,
    limits,
    tuning,
    wip: factoryWip(openPrs, limits),
    spotChecks,
    spendToday,
    startThrottle,
    workerRefusal,
    mergesToday,
    consecutiveFailures,
    activeSessions: inProgress.filter((w) => w.stage === "building").length,
    backlog,
    inProgress,
    mergeChecks: [],
    recent,
    ignored,
    visionExists: innerLoop?.pausedReason !== "vision_required",
    lastDigest: latestDigest(v.digests),
    lastTickAt:
      parseOptionalTimestamp(innerLoop?.lastPassAt) ??
      parseOptionalTimestamp(loopWrapper?.updatedAt),
  });
}

function parseFactoryStatus(v: unknown): { status: FactoryStatus; adapted: boolean } {
  const status = FactoryStatus.safeParse(v);
  if (status.success) return { status: status.data, adapted: false };
  const reason = detachedWorkerReason(v);
  if (reason !== null && isRecord(v)) {
    throw new FactoryNotConnectedError(
      reason,
      FactoryStartThrottle.nullable().parse(v.startThrottle ?? null),
      FactoryWorkerRefusal.nullable().parse(v.workerRefusal ?? null),
    );
  }
  const adapted = adaptAttachedFactoryProjectState(v);
  if (adapted) return { status: adapted, adapted: true };
  throw status.error;
}

const serverLimits = z.looseObject({
  dailyBudgetUsd: z.number().positive().nullish(),
  itemBudgetUsd: z.number().positive().nullish(),
  maxConcurrentBuilds: z.int().positive().optional(),
  consecutiveFailureLimit: z.int().positive().optional(),
});

const savedMode = SetAutonomyModeResponse.pick({ projectId: true, mode: true }).extend({
  ok: z.literal(true),
  autonomyMode: AutonomyMode,
  factoryLimits: serverLimits.transform(fromServerLimitsPayload).pipe(FactoryLimits).nullable(),
});

function toServerAutonomyRequest({ mode, limits, tuning }: SetAutonomyModeRequestInit) {
  return {
    mode,
    ...(limits
      ? {
          limits: {
            maxConcurrentBuilds: limits.maxConcurrentSessions,
            maxOpenPrs: limits.maxOpenPrs,
            dailyBudgetUsd: limits.dailyBudget?.usd,
            itemBudgetUsd: limits.itemBudget?.usd,
            consecutiveFailureLimit: limits.pauseAfterConsecutiveFailures,
            maxReviewableLines: limits.maxReviewableLines,
            maxReviewableFiles: limits.maxReviewableFiles,
            maxFixAttempts: limits.maxFixAttempts,
            protectedPaths: limits.protectedPaths,
            trustedAuthors: limits.trustedAuthors,
            intakeBatchLimit: limits.intakeBatchLimit,
            ciGraceSeconds: limits.ciGraceSeconds,
            mainCiWatchSeconds: limits.mainCiWatchSeconds,
            specApproval: limits.specApproval,
            postMergeWatch: limits.postMergeWatch,
          },
        }
      : {}),
    ...(tuning
      ? {
          tuning: {
            spotCheckPercent: tuning.spotCheckPercent,
            learnFromReviews: tuning.learnFromReviews,
          },
        }
      : {}),
  };
}

function parseSavedMode(value: unknown): SetAutonomyModeResponse {
  if (!isRecord(value) || !("ok" in value || "autonomyMode" in value || "factoryLimits" in value)) {
    return SetAutonomyModeResponse.parse(value);
  }
  const { projectId, mode, autonomyMode, factoryLimits } = savedMode.parse(value);
  if (autonomyMode !== mode) throw new Error("The server returned conflicting modes");
  return {
    projectId,
    mode,
    limits: factoryLimits ?? FactoryLimits.parse({}),
    experimental: isFactoryMode(mode),
  };
}

const globalStopSetting = GlobalKillSwitchResponse.transform(({ killSwitch, revision }) => ({
  killSwitch,
  killSwitchRevision: revision,
}));

export function httpFactoryApi(http: Fetcher): FactoryApi {
  const { get, post, call } = http;
  const p = (id: string) => `/projects/${enc(id)}`;
  const item = (v: unknown) => adaptFactoryItemResponse(v).item;
  const getGlobalKillSwitch = async (): Promise<GlobalStopSetting> => {
    try {
      return globalStopSetting.parse(await get("/factory/kill-switch"));
    } catch (error) {
      if (!(error instanceof ApiRequestError) || (error.status !== 404 && error.status !== 405)) {
        throw error;
      }
      const { killSwitch } = GlobalKillSwitchSettings.parse(await get("/settings")).factory;
      return { killSwitch };
    }
  };
  const parseProjectSwitch = (v: unknown, id: string, on: boolean) => {
    const result = ProjectStopSetting.parse(v);
    if (result.projectId !== id || result.state !== (on ? "stopped" : "running")) {
      throw new Error("The server acknowledged a different project stop setting");
    }
    return result;
  };
  const enrichFromSnapshot = async (id: string, parsed: FactoryStatus): Promise<FactoryStatus> => {
    try {
      const snap = await get<unknown>("/snapshot");
      if (!isRecord(snap) || !Array.isArray(snap.projects)) return parsed;
      const proj = snap.projects.find((item) => isRecord(item) && item.id === id);
      if (!isRecord(proj)) return parsed;
      const limits = proj.factoryLimits ? adaptFactoryLimits(proj.factoryLimits) : parsed.limits;
      const globalKillSwitch =
        isRecord(snap.settings) &&
        isRecord(snap.settings.factory) &&
        typeof snap.settings.factory.killSwitch === "boolean"
          ? snap.settings.factory.killSwitch
          : parsed.globalKillSwitch;
      const killSwitch = typeof proj.killSwitch === "boolean" ? proj.killSwitch : parsed.killSwitch;
      const modeParsed = AutonomyMode.safeParse(proj.autonomyMode);
      const mode = modeParsed.success ? modeParsed.data : parsed.mode;
      return FactoryStatus.parse({
        ...parsed,
        limits,
        wip: factoryWip(parsed.wip.openPrs, limits),
        killSwitch,
        globalKillSwitch,
        loopState: killSwitch || globalKillSwitch ? "stopped" : parsed.loopState,
        mode,
        experimental: isFactoryMode(mode),
        spotChecks: { ...parsed.spotChecks, percent: spotCheckShare(mode, parsed.tuning) },
      });
    } catch {
      return parsed;
    }
  };
  const adaptFactoryStatus = async (id: string, raw: unknown): Promise<FactoryStatus> => {
    const { status, adapted } = parseFactoryStatus(raw);
    return adapted ? enrichFromSnapshot(id, status) : status;
  };
  return {
    status: async (id) => adaptFactoryStatus(id, await get<unknown>(`${p(id)}/factory`)),
    item: (id, itemId) => get(`${p(id)}/factory/items/${enc(itemId)}`, adaptFactoryItemResponse),
    scorecard: (id, days) =>
      get(`${p(id)}/factory/scorecard?days=${days}`, (v) => FactoryScorecard.parse(v)),
    setMode: async (id, req) => {
      const saved = parseSavedMode(
        await call<unknown>("PUT", `${p(id)}/autonomy`, toServerAutonomyRequest(req)),
      );
      if (saved.projectId !== id || saved.mode !== req.mode) {
        throw new Error("The server confirmed a different project or mode");
      }
      return saved;
    },
    vision: (id, opts) =>
      get(
        `${p(id)}/vision`,
        (v) => {
          const doc = VisionResponse.parse(v);
          if (doc.projectId !== id) throw new Error("Received another project's vision");
          return doc;
        },
        opts?.signal ? { signal: opts.signal } : undefined,
      ),
    saveVision: (id, vision, opts) => {
      const payload: PutVisionRequest =
        opts?.expectedRev !== undefined ? { vision, expectedRev: opts.expectedRev } : { vision };
      const headers =
        opts?.expectedRev !== undefined ? { "if-match": `"${opts.expectedRev}"` } : undefined;
      return call(
        "PUT",
        `${p(id)}/vision`,
        payload,
        (v) => {
          const doc = PutVisionResponse.parse(v);
          if (doc.projectId !== id || doc.vision !== vision) {
            throw new Error("The server acknowledged a different vision");
          }
          return doc;
        },
        headers || opts?.signal
          ? {
              ...(headers ? { headers } : {}),
              ...(opts?.signal ? { signal: opts.signal } : {}),
            }
          : undefined,
      );
    },
    killSwitch: async ({ projectId }, on, opts = {}) => {
      if (!on && (await getGlobalKillSwitch()).killSwitchRevision !== undefined) {
        const ack = await post<unknown>(`${p(projectId)}/factory/resume`, {});
        return parseProjectSwitch(ack, projectId, false);
      }
      const ack = await post<unknown>(`${p(projectId)}/kill-switch`, {
        on,
        ...opts,
      } satisfies KillSwitchRequestInit);
      const legacy = KillSwitchResponse.safeParse(ack);
      return legacy.success ? legacy.data : parseProjectSwitch(ack, projectId, on);
    },
    getGlobalKillSwitch,
    setGlobalKillSwitch: async (command) => {
      const ack = await post<unknown>(
        "/factory/kill-switch",
        "active" in command && command.active ? { active: true, on: true } : command,
      );
      if ("expectedRevision" in command) return globalStopSetting.parse(ack);
      const result = globalStopSetting.safeParse(ack);
      return result.success ? result.data : { killSwitch: KillSwitchResponse.parse(ack).on };
    },
    resume: async (id) => {
      const ack = await post<unknown>(`${p(id)}/factory/resume`, {});
      const legacy = FactoryLoop.safeParse(ack);
      return legacy.success ? legacy.data : parseProjectSwitch(ack, id, false);
    },
    tick: async (id) => adaptFactoryStatus(id, await post<unknown>(`${p(id)}/factory/tick`, {})),
    runScout: async (id) =>
      adaptFactoryStatus(id, await post<unknown>(`${p(id)}/factory/scout`, {})),
    digest: (id) =>
      post(`${p(id)}/factory/digest`, {}, (v) => FactoryDigestCreated.parse(v).digest),
    admit: (id, req) => post(`${p(id)}/factory/admit`, req, item),
    setType: (id, req) => post(`${p(id)}/factory/set-type`, req, item),
    retry: (id, itemId, opts) =>
      post(`${p(id)}/factory/items/${enc(itemId)}/retry`, opts ?? {}, item),
    dismiss: (id, itemId, req = {}) =>
      post(`${p(id)}/factory/items/${enc(itemId)}/dismiss`, req, item),
    decideSpec: (id, itemId, req) => post(`${p(id)}/factory/items/${enc(itemId)}/spec`, req, item),
    forgetLesson: (id, lessonId) =>
      call(
        "DELETE",
        `${p(id)}/factory/lessons/${enc(lessonId)}`,
        undefined,
        (v) => FactoryLessonResponse.parse(v).lesson,
      ),
    fileFollowUp: (id, itemId, index) =>
      post(
        `${p(id)}/factory/items/${enc(itemId)}/follow-ups/file`,
        { index } satisfies FactoryFileFollowUpRequest,
        item,
      ),
    dismissFollowUp: (id, itemId, index) =>
      post(
        `${p(id)}/factory/items/${enc(itemId)}/follow-ups/dismiss`,
        { index } satisfies FactoryFileFollowUpRequest,
        item,
      ),
    spotCheck: (id, itemId, req) =>
      post(`${p(id)}/factory/items/${enc(itemId)}/spot-check`, req, (v) =>
        FactorySpotCheckResponse.parse(v),
      ),
    fileSpotCheckIssue: (id, itemId) =>
      post(`${p(id)}/factory/items/${enc(itemId)}/spot-check/file-issue`, {}, (v) =>
        FactorySpotCheckResponse.parse(v),
      ),
  };
}
