import type { InboxItem } from "@codeden/contracts";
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
  readonly getProjectPath?: (projectId: string) => string | undefined | Promise<string | undefined>;
  readonly log?: (message: string) => void;
  readonly inbox?: { put: (item: InboxItem) => void };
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

export function backoffUntil(now: number, intervalMs: number, failures: number): number {
  return now + intervalMs * 2 ** Math.min(failures, 6);
}
