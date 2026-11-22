import { createHash } from "node:crypto";
import type { InboxItem, ListInboxQuery } from "@codeden/contracts";
import {
  GITHUB_API,
  parseMerged,
  prApiRequest,
  rateLimitWait,
  withAbort,
  withDeadline,
} from "./pr-observer-github";
import type { ProjectionCardRecord, ProjectionDb } from "./projection-db";
import type { AfInvokerLike } from "./routes-table";

export { resolvePrApiUrl } from "./pr-observer-github";

const AF_WRITE_TIMEOUT_MS = 60_000;
const DEFAULT_POLL_INTERVAL_MS = 60_000;
const DEFAULT_UNREACHABLE_THRESHOLD_MS = 600_000;
const DEFAULT_SECONDARY_LIMIT_WAIT_MS = 60_000;
const DEFAULT_REQUEST_TIMEOUT_MS = 15_000;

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
  backoffUntil?: number;
  rateLimitedUntil?: number;
  lastError?: string;
  inboxRaised?: boolean;
  observedMergePending?: boolean;
}

interface CardPollState extends PrPollState {
  authScope?: string;
  requestUrl?: string;
  pendingEtag?: string;
  failureWaitSince?: number;
  failureWaitMs: number;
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
}

export interface AfPrObserverOptions {
  readonly pollIntervalMs?: number;
  readonly unreachableThresholdMs?: number;
  readonly secondaryLimitWaitMs?: number;
  readonly requestTimeoutMs?: number;
  readonly githubBaseUrl?: string;
  readonly now?: () => number;
}

type PollOutcome = "polled" | "merged" | "skipped" | "backedOff";

function pausedFailureTime(state: CardPollState, now: number): number {
  if (state.failureWaitSince === undefined || state.rateLimitedUntil === undefined) return 0;
  return Math.max(0, Math.min(now, state.rateLimitedUntil) - state.failureWaitSince);
}

function setRateLimit(state: CardPollState, until: number | undefined, now: number): void {
  if (state.rateLimitedUntil === until) return;
  state.failureWaitMs += pausedFailureTime(state, now);
  state.rateLimitedUntil = until;
  state.failureWaitSince =
    state.firstFailureAt !== undefined && until !== undefined && until > now ? now : undefined;
}

export class AfPrObserver {
  private timer: NodeJS.Timeout | undefined;
  private abortController = new AbortController();
  private scanning = false;
  private readonly ticks = new Set<Promise<PrObserverTickResult>>();
  private readonly activeCards = new Set<string>();
  private readonly states = new Map<string, CardPollState>();
  private readonly ghRequests = new Map<string, Promise<unknown>>();
  private readonly rateLimits = new Map<string, number>();
  private readonly pollIntervalMs: number;
  private readonly requestTimeoutMs: number;
  readonly unreachableThresholdMs: number;

  constructor(
    readonly deps: AfPrObserverDeps,
    readonly options: AfPrObserverOptions = {},
  ) {
    this.pollIntervalMs = options.pollIntervalMs ?? DEFAULT_POLL_INTERVAL_MS;
    this.requestTimeoutMs = options.requestTimeoutMs ?? DEFAULT_REQUEST_TIMEOUT_MS;
    this.unreachableThresholdMs =
      options.unreachableThresholdMs ?? DEFAULT_UNREACHABLE_THRESHOLD_MS;
  }

  start(): void {
    if (this.timer) return;
    if (this.abortController.signal.aborted) this.abortController = new AbortController();
    this.timer = setInterval(() => {
      void this.runTick(true).catch((err) => {
        this.deps.log?.(`PR observer tick failed: ${String(err)}`);
      });
    }, this.pollIntervalMs);
    this.timer.unref();
  }

  async stop(): Promise<void> {
    clearInterval(this.timer);
    this.timer = undefined;
    this.abortController.abort();
    await Promise.allSettled(this.ticks);
  }

  now(): number {
    return this.options.now?.() ?? Date.now();
  }

  getBackoffStates(): ReadonlyArray<PrPollState> {
    return Array.from(this.states.values());
  }

  getPollState(project: string, run: string): PrPollState | undefined {
    return this.states.get(`${project}:${run}`);
  }

  tick(): Promise<PrObserverTickResult> {
    return this.runTick(false);
  }

  private async runTick(scheduled: boolean): Promise<PrObserverTickResult> {
    const tick = this.pollBoard(this.abortController.signal, scheduled);
    this.ticks.add(tick);
    try {
      return await tick;
    } finally {
      this.ticks.delete(tick);
    }
  }

  private async pollBoard(signal: AbortSignal, scheduled: boolean): Promise<PrObserverTickResult> {
    const result: PrObserverTickResult = {
      polledCards: [],
      mergedCards: [],
      skippedCards: [],
      backedOffCards: [],
    };
    if (signal.aborted || this.scanning) return result;

    const polls = new Map<string, Promise<PollOutcome>>();
    this.scanning = true;
    try {
      const refresh = this.deps.refreshBoard;
      if (refresh) await withAbort(signal, () => refresh(signal));
      if (signal.aborted) return result;
      const db = typeof this.deps.db === "function" ? this.deps.db() : this.deps.db;
      if (!db) return result;

      const now = this.now();
      const projects = new Map(db.getProjects().map(({ id, path }) => [id, path]));
      const currentRuns = new Set<string>();
      for (const [scope, until] of this.rateLimits) {
        if (until <= now) this.rateLimits.delete(scope);
      }
      for (const card of db.getCards()) {
        if (card.card_state !== "PR_OPEN" || !card.run) continue;
        const key = `${card.project}:${card.run}`;
        currentRuns.add(key);
        let state = this.states.get(key);
        if (!state || state.cardKey !== card.key) {
          state = {
            compositeKey: key,
            project: card.project,
            cardKey: card.key,
            run: card.run,
            consecutiveFailures: 0,
            failureWaitMs: 0,
          };
          this.states.set(key, state);
        }
        this.notify(card, state, now);
        if (this.activeCards.has(key)) continue;
        if (now < (state.backoffUntil ?? 0)) {
          result.backedOffCards.push(key);
          continue;
        }
        if (!scheduled && now - (state.lastPolledAt ?? -Infinity) < this.pollIntervalMs) {
          result.skippedCards.push(key);
          continue;
        }
        this.activeCards.add(key);
        const poll = this.pollCard(db, state, projects.get(card.project), signal);
        polls.set(
          key,
          poll.finally(() => this.activeCards.delete(key)),
        );
      }
      for (const key of this.states.keys()) {
        if (!currentRuns.has(key)) this.states.delete(key);
      }
    } catch (error) {
      if (!signal.aborted) throw error;
    } finally {
      this.scanning = false;
    }

    const outcomes = await Promise.all(polls.values());
    for (const [index, key] of [...polls.keys()].entries()) {
      const outcome = outcomes[index];
      if (outcome === "polled" || outcome === "merged") result.polledCards.push(key);
      if (outcome === "merged") result.mergedCards.push(key);
      if (outcome === "skipped") result.skippedCards.push(key);
      if (outcome === "backedOff") result.backedOffCards.push(key);
    }
    return result;
  }

  private async pollCard(
    db: ProjectionDb,
    state: CardPollState,
    projectedPath: string | undefined,
    signal: AbortSignal,
  ): Promise<PollOutcome> {
    try {
      const pr = db.getBoardMeta(state.project)?.prs.find((row) => row.run === state.run);
      if (!pr) return "skipped";
      const request = prApiRequest(pr.url, this.options.githubBaseUrl);
      if (!request) throw new Error("Disallowed or invalid PR URL");

      const path =
        projectedPath ?? (await withAbort(signal, () => this.deps.getProjectPath?.(state.project)));
      if (!path) return "skipped";

      const token = request.url.origin === GITHUB_API ? await this.lookupToken(signal) : undefined;
      if (token && !/^[!-~]+$/.test(token)) {
        throw new Error("Invalid GitHub authentication token format");
      }
      const scope = token ? createHash("sha256").update(token).digest("hex") : "anonymous";
      const observation = await this.requestInScope(scope, signal, async () => {
        const now = this.now();
        const until = this.rateLimits.get(scope);
        if (scope !== state.authScope || request.url.href !== state.requestUrl) {
          state.etag = undefined;
          state.pendingEtag = undefined;
          state.observedMergePending = false;
        }
        state.authScope = scope;
        state.requestUrl = request.url.href;
        setRateLimit(state, until, now);
        if (now < (until ?? 0)) return "backedOff";
        state.lastPolledAt = now;
        return this.readGithub(request, state, token, scope, signal);
      });
      if (observation !== "merged") return observation;

      signal.throwIfAborted();
      const current = db.getCard(state.project, state.cardKey);
      if (current?.card_state !== "PR_OPEN" || current.run !== state.run) return "polled";
      const invoker = this.deps.invoker;
      const call = {
        argv: ["merge", "--run", state.run, "--observed"],
        cwd: path,
        kind: "write" as const,
        human: false,
        timeoutMs: AF_WRITE_TIMEOUT_MS,
        signal,
      };
      const result = await (typeof invoker === "function" ? invoker(call) : invoker.af(call));
      signal.throwIfAborted();
      if (result.code !== 0 || result.timedOut) {
        throw new Error(`af merge exited with code=${result.code} timedOut=${result.timedOut}`);
      }
      this.recordSuccess(state, state.pendingEtag);
      return "merged";
    } catch (error) {
      if (signal.aborted) return "skipped";
      this.recordFailure(state, error);
      const current = db.getCard(state.project, state.cardKey);
      if (current) this.notify(current, state, this.now());
      return "polled";
    }
  }

  private async lookupToken(signal: AbortSignal): Promise<string | null | undefined> {
    const lookup = this.deps.githubToken;
    if (typeof lookup !== "function") return lookup;
    return withDeadline(signal, this.requestTimeoutMs, async () => {
      try {
        return await lookup();
      } catch {
        this.deps.log?.("GitHub token lookup failed");
        return undefined;
      }
    });
  }

  private async requestInScope(
    scope: string,
    signal: AbortSignal,
    request: () => Promise<PollOutcome>,
  ): Promise<PollOutcome> {
    const previous = this.ghRequests.get(scope);
    const queued = withAbort(signal, async () => {
      if (previous) await Promise.allSettled([previous]);
      signal.throwIfAborted();
      return request();
    });
    this.ghRequests.set(scope, queued);
    try {
      return await queued;
    } finally {
      if (this.ghRequests.get(scope) === queued) this.ghRequests.delete(scope);
    }
  }

  private async readGithub(
    request: NonNullable<ReturnType<typeof prApiRequest>>,
    state: CardPollState,
    token: string | null | undefined,
    scope: string,
    signal: AbortSignal,
  ): Promise<PollOutcome> {
    return withDeadline(signal, this.requestTimeoutMs, async (requestSignal) => {
      const headers = new Headers({
        Accept: "application/vnd.github+json",
        "User-Agent": "agentflow-desk",
      });
      if (state.etag) headers.set("If-None-Match", state.etag);
      if (token) headers.set("Authorization", `token ${token}`);
      const fetchPr = this.deps.fetch ?? globalThis.fetch;
      const response = await fetchPr(request.url.href, {
        headers,
        redirect: "error",
        signal: requestSignal,
      });
      requestSignal.throwIfAborted();
      if (response.status === 401 && token) this.deps.invalidateGithubToken?.(token);
      const wait = await rateLimitWait(
        response,
        this.options.secondaryLimitWaitMs ?? DEFAULT_SECONDARY_LIMIT_WAIT_MS,
        () => this.now(),
      );
      requestSignal.throwIfAborted();
      if (wait !== undefined) {
        const now = this.now();
        const until = now + wait;
        this.rateLimits.set(scope, until);
        for (const tracked of this.states.values()) {
          if (tracked.authScope === scope) setRateLimit(tracked, until, now);
        }
        return "polled";
      }
      if (response.status === 304) {
        if (state.observedMergePending) return "merged";
        if (!state.etag) throw new Error("GitHub returned 304 without a validated ETag");
        this.recordSuccess(state, state.etag);
        return "polled";
      }
      if (response.status !== 200)
        throw new Error(`GitHub PR request returned HTTP ${response.status}`);

      const data: unknown = await response.json();
      requestSignal.throwIfAborted();
      const merged = parseMerged(data, request.number);
      const etag = response.headers.get("etag") ?? undefined;
      if (merged) {
        state.observedMergePending = true;
        state.pendingEtag = etag;
        return "merged";
      }
      if (state.observedMergePending) {
        throw new Error("GitHub no longer reports the previously observed merge");
      }
      this.recordSuccess(state, etag);
      return "polled";
    });
  }

  private recordSuccess(state: CardPollState, etag: string | undefined): void {
    state.etag = etag;
    state.observedMergePending = false;
    state.pendingEtag = undefined;
    state.consecutiveFailures = 0;
    state.firstFailureAt = undefined;
    state.lastFailureAt = undefined;
    state.lastError = undefined;
    state.backoffUntil = undefined;
    state.failureWaitSince = undefined;
    state.failureWaitMs = 0;
    state.inboxRaised = false;
  }

  private recordFailure(state: CardPollState, error: unknown): void {
    const now = this.now();
    state.firstFailureAt ??= now;
    if (state.rateLimitedUntil !== undefined && now < state.rateLimitedUntil) {
      state.failureWaitSince ??= now;
    }
    state.lastFailureAt = now;
    state.lastError = error instanceof Error ? error.message : String(error);
    const factor = 2 ** Math.min(state.consecutiveFailures, 6);
    state.consecutiveFailures += 1;
    state.backoffUntil = now + this.pollIntervalMs * factor;
  }

  private notify(card: ProjectionCardRecord, state: CardPollState, now: number): void {
    if (state.inboxRaised || (!this.deps.onInboxRaise && !this.deps.inbox)) return;
    const item = this.unreachableItem(card, state, now);
    if (!item) return;
    state.inboxRaised = true;
    this.deps.onInboxRaise?.(item);
    this.deps.inbox?.put(item);
  }

  private unreachableItem(
    card: ProjectionCardRecord,
    state: CardPollState,
    now: number,
  ): InboxItem | undefined {
    const failedAt = state.firstFailureAt;
    if (failedAt === undefined || card.card_state !== "PR_OPEN" || card.run !== state.run) return;
    const duration = now - failedAt - state.failureWaitMs - pausedFailureTime(state, now);
    if (duration <= this.unreachableThresholdMs) return;
    return {
      id: `af:${state.project}:${state.cardKey}:pr_unreachable`,
      kind: "run_failed",
      status: "open",
      priority: "high",
      notify: "failure",
      title: `PR unreachable: ${card.title ?? state.cardKey}`,
      body: `GitHub PR polling failed: ${state.lastError ?? "unreachable"}`,
      projectId: state.project,
      sessionId: null,
      threadId: null,
      itemId: null,
      requestId: card.request_id ?? null,
      issue: null,
      pr: null,
      automationRunId: null,
      attempts: state.consecutiveFailures,
      createdAt: new Date(failedAt).toISOString(),
      updatedAt: new Date(state.lastFailureAt ?? failedAt).toISOString(),
      resolvedAt: null,
      resolution: {
        af: {
          project: state.project,
          cardKey: state.cardKey,
          run: state.run,
          consecutiveFailures: state.consecutiveFailures,
          firstFailureAt: failedAt,
          lastFailureAt: state.lastFailureAt ?? failedAt,
          error: state.lastError ?? "",
        },
      },
    };
  }

  getUnreachableInboxItems(db: ProjectionDb, now: number, query?: ListInboxQuery): InboxItem[] {
    if (query?.sessionId || (query?.status !== undefined && query.status !== "open")) return [];
    const items: InboxItem[] = [];
    for (const state of this.states.values()) {
      if (query?.projectId && query.projectId !== state.project) continue;
      const card = db.getCard(state.project, state.cardKey);
      if (!card) continue;
      const item = this.unreachableItem(card, state, now);
      if (item) items.push(item);
    }
    return items;
  }
}

export function getPrUnreachableInboxItems(
  observer: AfPrObserver,
  db: ProjectionDb,
  now = observer.now(),
  query?: ListInboxQuery,
): InboxItem[] {
  return observer.getUnreachableInboxItems(db, now, query);
}
