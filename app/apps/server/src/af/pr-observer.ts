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
  observedMergeFailures: number;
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
  private readonly outageTimers = new Map<string, NodeJS.Timeout>();
  private readonly inboxChangeListeners = new Set<() => void>();
  private dbUnsubscribe: (() => void) | undefined;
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

  onInboxChange(listener: () => void): () => void {
    this.inboxChangeListeners.add(listener);
    return () => {
      this.inboxChangeListeners.delete(listener);
    };
  }

  start(): void {
    if (this.timer) return;
    if (this.abortController.signal.aborted) this.abortController = new AbortController();
    const db = this.resolveDb();
    if (db && typeof db.onChange === "function" && !this.dbUnsubscribe) {
      this.dbUnsubscribe = db.onChange(() => this.handleProjectionChange());
    }
    this.timer = setInterval(() => {
      void this.runTick(true).catch((err) => {
        this.deps.log?.(`PR observer tick failed: ${String(err)}`);
      });
    }, this.pollIntervalMs);
    this.timer.unref();
    const now = this.now();
    for (const state of this.states.values()) {
      this.scheduleOutageCheck(state, now);
    }
  }

  async stop(): Promise<void> {
    clearInterval(this.timer);
    this.timer = undefined;
    this.dbUnsubscribe?.();
    this.dbUnsubscribe = undefined;
    for (const timer of this.outageTimers.values()) {
      clearTimeout(timer);
    }
    this.outageTimers.clear();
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
      const db = this.resolveDb();
      if (!db) return result;

      const now = this.now();
      const projects = new Map(db.getProjects().map(({ id, path }) => [id, path]));
      const currentRuns = new Set<string>();
      let outageCleared = false;
      for (const [scope, until] of this.rateLimits) {
        if (until <= now) this.rateLimits.delete(scope);
      }
      for (const card of db.getCards()) {
        if (card.card_state !== "PR_OPEN" || !card.run) continue;
        const key = `${card.project}:${card.run}`;
        currentRuns.add(key);
        let state = this.states.get(key);
        if (!state || state.cardKey !== card.key) {
          if (state) {
            if (state.inboxRaised === true || this.isUnreachableAt(state, now)) {
              outageCleared = true;
            }
            this.clearOutageTimer(key);
          }
          state = {
            compositeKey: key,
            project: card.project,
            cardKey: card.key,
            run: card.run,
            consecutiveFailures: 0,
            observedMergeFailures: 0,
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
      for (const [key, state] of this.states) {
        if (!currentRuns.has(key)) {
          if (state.inboxRaised === true || this.isUnreachableAt(state, now)) {
            outageCleared = true;
          }
          this.clearOutageTimer(key);
          this.states.delete(key);
        }
      }
      if (outageCleared) this.emitInboxChange();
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
      const now = this.now();
      const until = this.rateLimits.get(scope);
      if (scope !== state.authScope || request.url.href !== state.requestUrl) {
        state.etag = undefined;
        state.pendingEtag = undefined;
        state.observedMergePending = false;
        state.observedMergeFailures = 0;
      }
      state.authScope = scope;
      state.requestUrl = request.url.href;
      setRateLimit(state, until, now);
      if (now < (until ?? 0)) return "backedOff";
      state.lastPolledAt = now;
      const observation = await this.readGithub(request, state, token, scope, signal);
      if (observation !== "merged") return observation;

      signal.throwIfAborted();
      const current = db.getCard(state.project, state.cardKey);
      if (current?.card_state !== "PR_OPEN" || current.run !== state.run) return "polled";
      try {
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
      } catch (error) {
        if (signal.aborted) return "skipped";
        this.recordObservedMergeFailure(state, error);
        return "polled";
      }
      this.recordObservedMergeSuccess(state);
      return "merged";
    } catch (error) {
      if (signal.aborted || this.states.get(state.compositeKey) !== state) return "skipped";
      this.recordGithubFailure(state, error);
      const current = db.getCard(state.project, state.cardKey);
      if (current) this.notify(current, state, this.now());
      return "polled";
    }
  }

  private resolveDb(): ProjectionDb | null | undefined {
    return typeof this.deps.db === "function" ? this.deps.db() : this.deps.db;
  }

  private emitInboxChange(): void {
    try {
      this.deps.onInboxChange?.();
    } catch (error) {
      this.deps.log?.(`PR observer inbox callback failed: ${String(error)}`);
    }
    for (const listener of [...this.inboxChangeListeners]) {
      try {
        listener();
      } catch (error) {
        this.deps.log?.(`PR observer inbox listener failed: ${String(error)}`);
      }
    }
  }

  private clearOutageTimer(key: string): void {
    const existing = this.outageTimers.get(key);
    if (!existing) return;
    clearTimeout(existing);
    this.outageTimers.delete(key);
  }

  private scheduleOutageCheck(state: CardPollState, now: number): void {
    this.clearOutageTimer(state.compositeKey);
    if (!this.timer || state.inboxRaised || state.firstFailureAt === undefined) return;
    const elapsed =
      now - state.firstFailureAt - state.failureWaitMs - pausedFailureTime(state, now);
    const remaining = this.unreachableThresholdMs + 1 - elapsed;
    const ratePause =
      state.rateLimitedUntil !== undefined && state.rateLimitedUntil > now
        ? state.rateLimitedUntil - now
        : 0;
    const delay = Math.min(Math.max(1, remaining + ratePause), 2_147_483_647);
    const timer = setTimeout(() => {
      if (this.outageTimers.get(state.compositeKey) === timer) {
        this.outageTimers.delete(state.compositeKey);
      }
      if (this.abortController.signal.aborted || this.states.get(state.compositeKey) !== state) {
        return;
      }
      const db = this.resolveDb();
      if (!db) return;
      const currentNow = this.now();
      const card = db.getCard(state.project, state.cardKey);
      if (card?.card_state !== "PR_OPEN" || card.run !== state.run) {
        this.handleProjectionChange();
        return;
      }
      this.notify(card, state, currentNow);
      if (!state.inboxRaised && state.firstFailureAt !== undefined) {
        this.scheduleOutageCheck(state, currentNow);
      }
    }, delay);
    timer.unref();
    this.outageTimers.set(state.compositeKey, timer);
  }

  private pruneStaleStates(db: ProjectionDb, now: number): boolean {
    let outageCleared = false;
    for (const [key, state] of this.states) {
      const card = db.getCard(state.project, state.cardKey);
      if (card?.card_state === "PR_OPEN" && card.run === state.run) continue;
      if (state.inboxRaised === true || this.isUnreachableAt(state, now)) {
        outageCleared = true;
      }
      this.clearOutageTimer(key);
      this.states.delete(key);
    }
    return outageCleared;
  }

  private handleProjectionChange(): void {
    if (this.abortController.signal.aborted) return;
    try {
      const db = this.resolveDb();
      if (!db) return;
      if (this.pruneStaleStates(db, this.now())) {
        this.emitInboxChange();
      }
    } catch (error) {
      this.deps.log?.(`PR observer projection sync failed: ${String(error)}`);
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
        const until = Math.max(this.rateLimits.get(scope) ?? 0, now + wait);
        this.rateLimits.set(scope, until);
        for (const tracked of this.states.values()) {
          if (tracked.authScope === scope) {
            setRateLimit(tracked, until, now);
            this.scheduleOutageCheck(tracked, now);
          }
        }
        return "polled";
      }
      if (response.status === 304) {
        if (state.observedMergePending) {
          this.recordGithubReachable(state);
          return "merged";
        }
        if (!state.etag) throw new Error("GitHub returned 304 without a validated ETag");
        this.recordOpenSuccess(state, state.etag);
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
        this.recordGithubReachable(state);
        return "merged";
      }
      if (state.observedMergePending) {
        throw new Error("GitHub no longer reports the previously observed merge");
      }
      this.recordOpenSuccess(state, etag);
      return "polled";
    });
  }

  private isUnreachableAt(state: CardPollState, now: number): boolean {
    const failedAt = state.firstFailureAt;
    if (failedAt === undefined) return false;
    const duration = now - failedAt - state.failureWaitMs - pausedFailureTime(state, now);
    return duration > this.unreachableThresholdMs;
  }

  private recordGithubReachable(state: CardPollState): void {
    if (this.states.get(state.compositeKey) !== state) return;
    const hadOutage = state.inboxRaised === true || this.isUnreachableAt(state, this.now());
    this.clearOutageTimer(state.compositeKey);
    state.consecutiveFailures = 0;
    state.firstFailureAt = undefined;
    state.lastFailureAt = undefined;
    state.lastError = undefined;
    state.backoffUntil = undefined;
    state.failureWaitSince = undefined;
    state.failureWaitMs = 0;
    state.inboxRaised = false;
    if (hadOutage) this.emitInboxChange();
  }

  private recordOpenSuccess(state: CardPollState, etag: string | undefined): void {
    if (this.states.get(state.compositeKey) !== state) return;
    state.etag = etag;
    state.observedMergePending = false;
    state.pendingEtag = undefined;
    state.observedMergeFailures = 0;
    this.recordGithubReachable(state);
  }

  private recordObservedMergeSuccess(state: CardPollState): void {
    if (this.states.get(state.compositeKey) !== state) return;
    state.etag = state.pendingEtag;
    state.observedMergePending = false;
    state.pendingEtag = undefined;
    state.observedMergeFailures = 0;
    state.backoffUntil = undefined;
  }

  private recordObservedMergeFailure(state: CardPollState, error: unknown): void {
    if (this.states.get(state.compositeKey) !== state) return;
    const now = this.now();
    const factor = 2 ** Math.min(state.observedMergeFailures, 6);
    state.observedMergeFailures += 1;
    state.backoffUntil = now + this.pollIntervalMs * factor;
    this.deps.log?.(
      `Observed merge failed for ${state.project}/${state.run}: ${error instanceof Error ? error.message : String(error)}`,
    );
  }

  private recordGithubFailure(state: CardPollState, error: unknown): void {
    if (this.states.get(state.compositeKey) !== state) return;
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
    this.scheduleOutageCheck(state, now);
    if (state.inboxRaised) this.emitInboxChange();
  }

  private notify(card: ProjectionCardRecord, state: CardPollState, now: number): void {
    if (state.inboxRaised) return;
    const item = this.unreachableItem(card, state, now);
    if (!item) return;
    state.inboxRaised = true;
    this.clearOutageTimer(state.compositeKey);
    this.deps.onInboxRaise?.(item);
    this.deps.inbox?.put(item);
    this.emitInboxChange();
  }

  private unreachableItem(
    card: ProjectionCardRecord,
    state: CardPollState,
    now: number,
  ): InboxItem | undefined {
    const failedAt = state.firstFailureAt;
    if (failedAt === undefined || card.card_state !== "PR_OPEN" || card.run !== state.run) return;
    if (!this.isUnreachableAt(state, now)) return;
    return {
      id: `af:${state.project}:${state.cardKey}:${state.run}:pr_unreachable`,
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
