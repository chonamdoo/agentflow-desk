import type { AfCard, AfOperationResult, AfProjectState, AfRun, AfState } from "@codeden/contracts";
import { ApiRequestError } from "@/lib/api/http";

export const DEFAULT_ABORT_REQUEST_DEADLINE_MS = 12_000;

export type PinnedAbortTarget =
  | {
      readonly kind: "run";
      readonly project: string;
      readonly run: string;
      readonly cardKey: string;
      readonly op: "abort-run";
      readonly body: { readonly project: string; readonly run: string };
    }
  | {
      readonly kind: "request";
      readonly project: string;
      readonly requestId: string;
      readonly cardKey: string;
      readonly op: "abort";
      readonly body: { readonly project: string; readonly request_id: string };
    };

export type AfRequestBannerKind =
  | "none"
  | "requesting"
  | "accepted"
  | "effective_unconfirmed"
  | "rejected"
  | "unknown";

export type AfRequestBannerReason =
  | "deadline"
  | "eof"
  | "disconnect"
  | "network"
  | "demoted"
  | "board_no_intent";

export interface AfRequestBannerRecord {
  readonly target: PinnedAbortTarget;
  readonly attemptId: number;
  readonly kind: AfRequestBannerKind;
  readonly exitCode?: number;
  readonly reason?: AfRequestBannerReason;
  readonly updatedAt: number;
  readonly boardShowsNoIntent: boolean;
}

export type AbortAttemptOutcome =
  | { readonly kind: "result"; readonly result: Partial<AfOperationResult> | null | undefined }
  | { readonly kind: "error"; readonly error: unknown };

export interface ParsedAbortStdout {
  readonly alreadyDone: boolean;
  readonly hasIntentDurabilityPending: boolean;
}

const REJECTED_EXIT_CODES = new Set([1, 2, 3, 78]);

export function resolvePinnedAbortTarget(
  projectId: string,
  card: Pick<AfCard, "key" | "run" | "request_id">,
): PinnedAbortTarget | null {
  if (typeof card.run === "string" && card.run.length > 0) {
    return {
      kind: "run",
      project: projectId,
      run: card.run,
      cardKey: card.key,
      op: "abort-run",
      body: { project: projectId, run: card.run },
    };
  }
  if (typeof card.request_id === "string" && card.request_id.length > 0) {
    return {
      kind: "request",
      project: projectId,
      requestId: card.request_id,
      cardKey: card.key,
      op: "abort",
      body: { project: projectId, request_id: card.request_id },
    };
  }
  return null;
}

export function pinnedTargetId(target: PinnedAbortTarget): string {
  return target.kind === "run" ? `run:${target.run}` : `request:${target.requestId}`;
}

function pendingItemIsIntentDurability(item: unknown): boolean {
  if (typeof item === "string") return item === "intent_durability";
  if (!item || typeof item !== "object") return false;
  const record = item as { what?: unknown; kind?: unknown; item?: unknown };
  return (
    record.what === "intent_durability" ||
    record.kind === "intent_durability" ||
    record.item === "intent_durability"
  );
}

function extractPendingEntries(parsed: Record<string, unknown>): unknown[] {
  if (Array.isArray(parsed.pending)) return parsed.pending;
  if (parsed.cleanup && typeof parsed.cleanup === "object") {
    const cleanup = parsed.cleanup as { pending?: unknown };
    if (Array.isArray(cleanup.pending)) return cleanup.pending;
  }
  return [];
}

function parseAbortStdout(stdout: string | undefined): ParsedAbortStdout {
  if (!stdout?.trim()) {
    return { alreadyDone: false, hasIntentDurabilityPending: false };
  }
  const candidates = [stdout.trim(), ...stdout.split(/\r?\n/).map((line) => line.trim())];
  let alreadyDone = false;
  let hasIntentDurabilityPending = false;
  for (const chunk of candidates) {
    if (!chunk.startsWith("{")) continue;
    let parsed: unknown;
    try {
      parsed = JSON.parse(chunk);
    } catch {
      continue;
    }
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) continue;
    const record = parsed as Record<string, unknown>;
    if (record.already === "done") {
      alreadyDone = true;
    }
    const pendingEntries = extractPendingEntries(record);
    if (pendingEntries.some(pendingItemIsIntentDurability)) {
      hasIntentDurabilityPending = true;
    }
  }
  return { alreadyDone, hasIntentDurabilityPending };
}

export function createRequestingBanner(
  target: PinnedAbortTarget,
  attemptId: number,
  now: number,
): AfRequestBannerRecord {
  return {
    target,
    attemptId,
    kind: "requesting",
    updatedAt: now,
    boardShowsNoIntent: false,
  };
}

function classifyExitCode(
  banner: AfRequestBannerRecord,
  code: number | null | undefined,
  stdout: string | undefined,
  timedOut: boolean | undefined,
  now: number,
): AfRequestBannerRecord {
  if (timedOut === true) {
    return {
      ...banner,
      kind: "unknown",
      reason: "deadline",
      updatedAt: now,
      boardShowsNoIntent: true,
    };
  }
  if (typeof code !== "number" || Number.isNaN(code)) {
    return {
      ...banner,
      kind: "unknown",
      reason: "eof",
      updatedAt: now,
      boardShowsNoIntent: true,
    };
  }
  if (code === 0) {
    const parsed = parseAbortStdout(stdout);
    if (parsed.alreadyDone) {
      return {
        ...banner,
        kind: "none",
        updatedAt: now,
        boardShowsNoIntent: false,
      };
    }
    return {
      ...banner,
      kind: "accepted",
      updatedAt: now,
      boardShowsNoIntent: false,
    };
  }
  if (code === 4) {
    const parsed = parseAbortStdout(stdout);
    if (parsed.hasIntentDurabilityPending) {
      return {
        ...banner,
        kind: "effective_unconfirmed",
        updatedAt: now,
        boardShowsNoIntent: false,
      };
    }
    return {
      ...banner,
      kind: "accepted",
      updatedAt: now,
      boardShowsNoIntent: false,
    };
  }
  if (REJECTED_EXIT_CODES.has(code)) {
    return {
      ...banner,
      kind: "rejected",
      exitCode: code,
      updatedAt: now,
      boardShowsNoIntent: false,
    };
  }
  return {
    ...banner,
    kind: "unknown",
    reason: code === 75 ? "network" : "eof",
    updatedAt: now,
    boardShowsNoIntent: true,
  };
}

export function applyAbortResponse(
  banner: AfRequestBannerRecord,
  attemptId: number,
  outcome: AbortAttemptOutcome,
  now: number,
): AfRequestBannerRecord {
  if (banner.attemptId !== attemptId || banner.kind !== "requesting") {
    return banner;
  }
  if (outcome.kind === "result") {
    if (!outcome.result || typeof outcome.result !== "object") {
      return {
        ...banner,
        kind: "unknown",
        reason: "eof",
        updatedAt: now,
        boardShowsNoIntent: true,
      };
    }
    return classifyExitCode(
      banner,
      outcome.result.code,
      outcome.result.stdout,
      outcome.result.timedOut,
      now,
    );
  }
  const err = outcome.error;
  if (err instanceof ApiRequestError) {
    if (err.timedOut) {
      return {
        ...banner,
        kind: "unknown",
        reason: "deadline",
        updatedAt: now,
        boardShowsNoIntent: true,
      };
    }
    if (typeof err.exitCode === "number") {
      return classifyExitCode(banner, err.exitCode, err.stdout, err.timedOut, now);
    }
    return {
      ...banner,
      kind: "unknown",
      reason: err.status === 0 ? "network" : "eof",
      updatedAt: now,
      boardShowsNoIntent: true,
    };
  }
  return {
    ...banner,
    kind: "unknown",
    reason: "network",
    updatedAt: now,
    boardShowsNoIntent: true,
  };
}

export function applyAbortDeadline(
  banner: AfRequestBannerRecord,
  attemptId: number,
  now: number,
): AfRequestBannerRecord {
  if (banner.attemptId !== attemptId || banner.kind !== "requesting") {
    return banner;
  }
  return {
    ...banner,
    kind: "unknown",
    reason: "deadline",
    updatedAt: now,
    boardShowsNoIntent: true,
  };
}

export function applyConnectivityChange(
  banner: AfRequestBannerRecord,
  reachable: boolean,
  now: number,
): AfRequestBannerRecord {
  if (!reachable && banner.kind === "effective_unconfirmed") {
    return {
      ...banner,
      kind: "unknown",
      reason: "disconnect",
      updatedAt: now,
      boardShowsNoIntent: false,
    };
  }
  return banner;
}

type BoardTargetTruth = "cancelled" | "aborting" | "done" | "live" | "missing";

function classifyRunRow(run: AfRun): BoardTargetTruth {
  const state = run.card_state.toUpperCase();
  if (run.desired === "done") return "done";
  if (state === "CANCELLED") return "cancelled";
  if (state === "ABORTING") return "aborting";
  if (run.desired === "aborted") {
    const pending = run.cleanup?.pending ?? [];
    return pending.length > 0 ? "aborting" : "cancelled";
  }
  if (run.desired === undefined && state === "MERGED") return "done";
  return "live";
}

function classifyCardRow(card: AfCard): BoardTargetTruth {
  const state = card.card_state.toUpperCase();
  if (state === "CANCELLED") return "cancelled";
  if (state === "ABORTING") return "aborting";
  if (state === "MERGED") return "done";
  return "live";
}

function inspectPinnedTargetOnBoard(
  target: PinnedAbortTarget,
  projectState: AfProjectState | undefined,
  afState: AfState | undefined,
): BoardTargetTruth {
  const runs =
    projectState?.runs ?? afState?.runs.filter((r) => r.project === target.project) ?? [];
  const cards =
    projectState?.cards ?? afState?.cards.filter((c) => c.project === target.project) ?? [];
  if (target.kind === "run") {
    const matchingRun = runs.find((row) => row.run === target.run);
    if (matchingRun) return classifyRunRow(matchingRun);
    const matchingCard = cards.find((card) => card.run === target.run);
    if (matchingCard) return classifyCardRow(matchingCard);
    return "missing";
  }
  const matchingRequest = projectState?.requests?.find(
    (req) => req.request_id === target.requestId,
  );
  if (matchingRequest) {
    if (matchingRequest.state === "cancelled") return "cancelled";
    if (matchingRequest.run) {
      const spawnedRun = runs.find((row) => row.run === matchingRequest.run);
      if (spawnedRun) return classifyRunRow(spawnedRun);
    }
  }
  const matchingCard = cards.find((card) => card.request_id === target.requestId);
  if (matchingCard) return classifyCardRow(matchingCard);
  return matchingRequest ? "live" : "missing";
}

export function reconcileBannerWithBoard(
  banner: AfRequestBannerRecord,
  projectState: AfProjectState | undefined,
  afState: AfState | undefined,
  reachable: boolean,
  now: number,
): AfRequestBannerRecord {
  if (!reachable) {
    return applyConnectivityChange(banner, false, now);
  }
  if (banner.kind === "none" || banner.kind === "requesting" || banner.kind === "accepted") {
    return banner;
  }
  const truth = inspectPinnedTargetOnBoard(banner.target, projectState, afState);
  if (truth === "cancelled") {
    if (banner.kind === "unknown" || banner.kind === "effective_unconfirmed") {
      return {
        ...banner,
        kind: "accepted",
        reason: undefined,
        updatedAt: now,
        boardShowsNoIntent: false,
      };
    }
    return banner;
  }
  if (truth === "done") {
    if (banner.kind === "unknown" || banner.kind === "effective_unconfirmed") {
      return {
        ...banner,
        kind: "none",
        reason: undefined,
        updatedAt: now,
        boardShowsNoIntent: false,
      };
    }
    return banner;
  }
  if (truth === "aborting") {
    if (banner.kind === "unknown") {
      return {
        ...banner,
        kind: "effective_unconfirmed",
        reason: undefined,
        updatedAt: now,
        boardShowsNoIntent: false,
      };
    }
    if (banner.kind === "effective_unconfirmed" && banner.boardShowsNoIntent) {
      return { ...banner, boardShowsNoIntent: false, updatedAt: now };
    }
    return banner;
  }
  if (truth === "live" || truth === "missing") {
    if (banner.kind === "effective_unconfirmed") {
      return {
        ...banner,
        kind: "unknown",
        reason: "demoted",
        updatedAt: now,
        boardShowsNoIntent: true,
      };
    }
    if (banner.kind === "unknown" && !banner.boardShowsNoIntent) {
      return { ...banner, boardShowsNoIntent: true, updatedAt: now };
    }
  }
  return banner;
}
