import type { InboxItem } from "@codeden/contracts";
import type { PrObservation } from "./pr-observer-github";
import type { PrObserverMerge } from "./pr-observer-merge";
import type { ProjectionCardRecord, ProjectionDb } from "./projection-db";
import type { AfInvokerLike } from "./routes-table";

export interface PrPollState {
  readonly compositeKey: string;
  readonly project: string;
  readonly cardKey: string;
  readonly run: string;
  etag?: string;
  consecutiveFailures: number;
  firstFailureAt?: number;
  lastFailureAt?: number;
  lastPolledAt?: number;
  githubBackoffUntil?: number;
  afBackoffUntil?: number;
  afConsecutiveFailures: number;
  mergedEtag: string | null;
  rateLimitedUntil?: number;
  lastError?: string;
  inboxRaised?: boolean;
  observedMergePending?: boolean;
}

export interface CardPollState extends PrPollState {
  card: ProjectionCardRecord;
  authScope?: string;
  requestUrl?: string;
  failureWaitSince?: number;
  failureWaitMs: number;
}

export function readObservedCard(
  db: ProjectionDb,
  state: CardPollState,
): ProjectionCardRecord | undefined {
  const card = db.getCard(state.project, state.cardKey);
  if (!db.hasAuthoritativeProject(state.project)) return state.card;
  return card?.card_state === "PR_OPEN" && card.run === state.run ? card : undefined;
}

export interface PrObserverTickResult {
  readonly polledCards: string[];
  readonly mergedCards: string[];
  readonly skippedCards: string[];
  readonly backedOffCards: string[];
}

export interface AfPrObserverDeps {
  readonly invoker: AfInvokerLike;
  readonly db: ProjectionDb | (() => ProjectionDb | null | undefined);
  readonly refreshBoard?: (signal: AbortSignal) => Promise<void>;
  readonly fetch?: typeof fetch;
  readonly githubToken?:
    | string
    | (() => string | null | undefined | Promise<string | null | undefined>);
  readonly invalidateGithubToken?: (token: string) => void;
  readonly log?: (message: string) => void;
  readonly onInboxRaise?: (item: InboxItem) => void;
  readonly onInboxChange?: () => void;
}

export interface AfPrObserverOptions {
  readonly pollIntervalMs?: number;
  readonly unreachableThresholdMs?: number;
  readonly secondaryLimitWaitMs?: number;
  readonly requestTimeoutMs?: number;
  readonly githubBaseUrl?: string;
  readonly now?: () => number;
}

export type PollOutcome = "polled" | "merged" | "skipped" | "backedOff";

export function pausedFailureTime(state: CardPollState, now: number): number {
  if (state.failureWaitSince === undefined || state.rateLimitedUntil === undefined) return 0;
  return Math.max(0, Math.min(now, state.rateLimitedUntil) - state.failureWaitSince);
}

export function setRateLimit(state: CardPollState, until: number | undefined, now: number): void {
  if (state.rateLimitedUntil === until) return;
  state.failureWaitMs += pausedFailureTime(state, now);
  state.rateLimitedUntil = until;
  state.failureWaitSince =
    state.firstFailureAt !== undefined && until !== undefined && until > now ? now : undefined;
}

export function applyPrObservation(
  state: CardPollState,
  response: Exclude<PrObservation, { type: "rateLimited" }>,
  merge: PrObserverMerge,
): boolean {
  if (response.type === "pr") {
    state.etag = response.etag ?? undefined;
    state.mergedEtag = response.merged ? response.etag : null;
    state.observedMergePending = response.merged;
    if (!response.merged) merge.resetBackoff(state);
    return state.observedMergePending === true;
  }
  if (
    state.observedMergePending &&
    (!state.mergedEtag || !response.etag || response.etag !== state.mergedEtag)
  ) {
    state.etag = undefined;
    state.mergedEtag = null;
    throw new Error("GitHub returned 304 without the verified merged ETag");
  }
  return state.observedMergePending === true;
}

export function createCardPollState(
  compositeKey: string,
  card: ProjectionCardRecord,
): CardPollState {
  return {
    compositeKey,
    project: card.project,
    cardKey: card.key,
    card,
    run: card.run ?? "",
    consecutiveFailures: 0,
    afConsecutiveFailures: 0,
    mergedEtag: null,
    failureWaitMs: 0,
  };
}

export function backoffUntil(
  now: number,
  intervalMs: number,
  failures: number,
  maxDelayMs?: number,
): number {
  const delayMs = intervalMs * 2 ** Math.min(failures, 4);
  return now + (maxDelayMs === undefined ? delayMs : Math.min(delayMs, maxDelayMs));
}
