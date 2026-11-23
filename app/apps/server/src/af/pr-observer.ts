import { createHash } from "node:crypto";
import type { InboxItem, ListInboxQuery } from "@codeden/contracts";
import {
  GITHUB_API,
  prApiRequest,
  readGithubPr,
  withAbort,
  withDeadline,
} from "./pr-observer-github";
import { PrObserverInbox } from "./pr-observer-inbox";
import { PrObserverMerge } from "./pr-observer-merge";
import {
  type AfPrObserverDeps,
  type AfPrObserverOptions,
  type CardPollState,
  type PollOutcome,
  type PrObserverTickResult,
  type PrPollState,
  readObservedCard,
  setRateLimit,
} from "./pr-observer-state";
import type { ProjectionDb } from "./projection-db";

export { resolvePrApiUrl } from "./pr-observer-github";
export type {
  AfPrObserverDeps,
  AfPrObserverOptions,
  PrObserverTickResult,
  PrPollState,
} from "./pr-observer-state";

const DEFAULT_POLL_INTERVAL_MS = 60_000;
const DEFAULT_UNREACHABLE_THRESHOLD_MS = 600_000;
const DEFAULT_SECONDARY_LIMIT_WAIT_MS = 60_000;
const DEFAULT_REQUEST_TIMEOUT_MS = 15_000;

export class AfPrObserver {
  private timer: NodeJS.Timeout | undefined;
  private abortController = new AbortController();
  private scanning = false;
  private readonly ticks = new Set<Promise<PrObserverTickResult>>();
  private readonly activeCards = new Set<string>();
  private readonly states = new Map<string, CardPollState>();
  private readonly inbox: PrObserverInbox;
  private readonly merge: PrObserverMerge;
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
    this.inbox = new PrObserverInbox(deps, this.unreachableThresholdMs, (state) =>
      this.checkOutage(state),
    );
    this.merge = new PrObserverMerge(deps.invoker, this.pollIntervalMs, () => this.now(), deps.log);
  }

  onInboxChange(listener: () => void): () => void {
    return this.inbox.onChange(listener);
  }

  queueInboxChange(listener: () => void): void {
    this.inbox.queueChange(listener);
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
    this.inbox.start(this.states.values(), this.now());
  }

  async stop(): Promise<void> {
    clearInterval(this.timer);
    this.timer = undefined;
    this.dbUnsubscribe?.();
    this.dbUnsubscribe = undefined;
    this.inbox.stop();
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
      const cards = db.getCards();
      this.inbox.retryChanges();
      const currentRuns = new Set<string>();
      let outageCleared = false;
      for (const [scope, until] of this.rateLimits) {
        if (until <= now) this.rateLimits.delete(scope);
      }
      for (const card of cards) {
        if (
          card.card_state !== "PR_OPEN" ||
          !card.run ||
          !db.canReadProjectSnapshot(card.project)
        ) {
          continue;
        }
        const key = `${card.project}:${card.run}`;
        let state = this.states.get(key);
        if (!state || state.cardKey !== card.key) {
          if (state && !db.hasAuthoritativeProject(card.project)) continue;
          if (state && this.removeState(state, now)) outageCleared = true;
          state = {
            compositeKey: key,
            project: card.project,
            cardKey: card.key,
            card,
            run: card.run,
            consecutiveFailures: 0,
            afConsecutiveFailures: 0,
            mergedEtag: null,
            failureWaitMs: 0,
          };
          this.states.set(key, state);
        }
        currentRuns.add(key);
        state.card = card;
        this.inbox.notify(card, state, now);
        if (this.activeCards.has(key)) continue;
        if (now < (state.githubBackoffUntil ?? 0)) {
          result.backedOffCards.push(key);
          continue;
        }
        if (!scheduled && now - (state.lastPolledAt ?? -Infinity) < this.pollIntervalMs) {
          result.skippedCards.push(key);
          continue;
        }
        this.activeCards.add(key);
        polls.set(key, this.pollCard(db, state, projects.get(card.project), signal));
      }
      for (const [key, state] of this.states) {
        if (currentRuns.has(key)) continue;
        if (!db.hasAuthoritativeProject(state.project)) {
          this.inbox.notify(state.card, state, now);
        } else if (this.removeState(state, now)) {
          outageCleared = true;
        }
      }
      if (outageCleared) this.inbox.emitChange();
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
    let outcome: PollOutcome = "skipped";
    try {
      const pr = db.getBoardMeta(state.project)?.prs.find((row) => row.run === state.run);
      if (!db.canReadProjectSnapshot(state.project) || !pr) return "skipped";

      const path =
        projectedPath ?? (await withAbort(signal, () => this.deps.getProjectPath?.(state.project)));
      if (!path) return "skipped";

      try {
        outcome = await this.observeGithub(pr.url, state, signal);
      } catch (error) {
        if (signal.aborted || this.states.get(state.compositeKey) !== state) return "skipped";
        outcome = "polled";
        this.inbox.recordFailure(state, error, this.now(), this.pollIntervalMs);
        const current = readObservedCard(db, state);
        if (current) this.inbox.notify(current, state, this.now());
        return outcome;
      }
      if (outcome !== "merged") return outcome;

      signal.throwIfAborted();
      const current = db.getCard(state.project, state.cardKey);
      if (
        !db.canReadProjectSnapshot(state.project) ||
        current?.card_state !== "PR_OPEN" ||
        current.run !== state.run
      ) {
        return "polled";
      }
      return this.merge.record(state, path, signal);
    } catch (error) {
      if (signal.aborted) return "skipped";
      this.deps.log?.(`PR observer local poll failed: ${String(error)}`);
      return outcome === "merged" ? "polled" : outcome;
    } finally {
      this.activeCards.delete(state.compositeKey);
    }
  }

  private async observeGithub(
    url: string,
    state: CardPollState,
    signal: AbortSignal,
  ): Promise<PollOutcome> {
    const request = prApiRequest(url, this.options.githubBaseUrl);
    if (!request) throw new Error("Disallowed or invalid PR URL");
    const token = request.url.origin === GITHUB_API ? await this.lookupToken(signal) : undefined;
    if (token && !/^[!-~]+$/.test(token)) {
      throw new Error("Invalid GitHub authentication token format");
    }
    const scope = token ? createHash("sha256").update(token).digest("hex") : "anonymous";
    const now = this.now();
    const until = this.rateLimits.get(scope);
    const changedPr = request.url.href !== state.requestUrl;
    if (scope !== state.authScope || changedPr) {
      state.etag = undefined;
      state.mergedEtag = null;
      state.observedMergePending = false;
    }
    if (changedPr) this.merge.resetBackoff(state);
    state.authScope = scope;
    state.requestUrl = request.url.href;
    setRateLimit(state, until, now);
    if (now < (until ?? 0)) return "backedOff";
    state.lastPolledAt = now;
    return this.readGithub(request, state, token, scope, signal);
  }

  private resolveDb(): ProjectionDb | null | undefined {
    return typeof this.deps.db === "function" ? this.deps.db() : this.deps.db;
  }

  private checkOutage(state: CardPollState): void {
    if (this.abortController.signal.aborted || this.states.get(state.compositeKey) !== state) {
      return;
    }
    const db = this.resolveDb();
    if (!db) return;
    const now = this.now();
    const card = readObservedCard(db, state);
    if (!card) {
      this.handleProjectionChange();
      return;
    }
    this.inbox.notify(card, state, now);
    if (!state.inboxRaised && state.firstFailureAt !== undefined) this.inbox.schedule(state, now);
  }

  private pruneStaleStates(db: ProjectionDb, now: number): boolean {
    let outageCleared = false;
    for (const state of this.states.values()) {
      const card = readObservedCard(db, state);
      if (card) {
        state.card = card;
      } else if (this.removeState(state, now)) {
        outageCleared = true;
      }
    }
    return outageCleared;
  }

  private removeState(state: CardPollState, now: number): boolean {
    this.inbox.clearTimer(state.compositeKey);
    this.states.delete(state.compositeKey);
    return state.inboxRaised === true || this.inbox.isUnreachableAt(state, now);
  }

  private handleProjectionChange(): void {
    if (this.abortController.signal.aborted) return;
    try {
      const db = this.resolveDb();
      if (!db) return;
      if (this.pruneStaleStates(db, this.now())) {
        this.inbox.emitChange();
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
    const response = await withDeadline(signal, this.requestTimeoutMs, (requestSignal) =>
      readGithubPr(
        request,
        {
          fetch: this.deps.fetch,
          invalidateGithubToken: this.deps.invalidateGithubToken,
          token,
          etag: state.etag,
          secondaryLimitWaitMs:
            this.options.secondaryLimitWaitMs ?? DEFAULT_SECONDARY_LIMIT_WAIT_MS,
          now: () => this.now(),
        },
        requestSignal,
      ),
    );
    signal.throwIfAborted();
    const now = this.now();
    if (response.type === "rateLimited") {
      const until = Math.max(this.rateLimits.get(scope) ?? 0, now + response.waitMs);
      this.rateLimits.set(scope, until);
      for (const tracked of this.states.values()) {
        if (tracked.authScope !== scope) continue;
        setRateLimit(tracked, until, now);
        this.inbox.schedule(tracked, now);
      }
      return "polled";
    }
    if (this.states.get(state.compositeKey) !== state) return "skipped";
    if (response.type === "pr") {
      state.etag = response.etag ?? undefined;
      state.mergedEtag = response.merged ? response.etag : null;
      state.observedMergePending = response.merged;
      if (!response.merged) this.merge.resetBackoff(state);
    } else if (
      state.observedMergePending &&
      (!state.mergedEtag || !response.etag || response.etag !== state.mergedEtag)
    ) {
      state.etag = undefined;
      state.mergedEtag = null;
      throw new Error("GitHub returned 304 without the verified merged ETag");
    }
    this.inbox.recordReachable(state, now);
    return state.observedMergePending ? "merged" : "polled";
  }

  getUnreachableInboxItems(db: ProjectionDb, now: number, query?: ListInboxQuery): InboxItem[] {
    return this.inbox.items(this.states.values(), db, now, query);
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
