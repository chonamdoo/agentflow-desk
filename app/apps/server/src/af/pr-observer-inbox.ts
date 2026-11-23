import type { InboxItem, ListInboxQuery } from "@codeden/contracts";
import {
  type AfPrObserverDeps,
  backoffUntil,
  type CardPollState,
  pausedFailureTime,
  readObservedCard,
} from "./pr-observer-state";
import type { ProjectionCardRecord, ProjectionDb } from "./projection-db";

export class PrObserverInbox {
  private running = false;
  private readonly outageTimers = new Map<string, NodeJS.Timeout>();
  private readonly inboxChangeListeners = new Set<() => void>();
  private readonly pendingChanges = new Set<() => void>();

  constructor(
    private readonly deps: Pick<
      AfPrObserverDeps,
      "inbox" | "log" | "onInboxRaise" | "onInboxChange"
    >,
    private readonly unreachableThresholdMs: number,
    private readonly checkOutage: (state: CardPollState) => void,
  ) {
    if (deps.onInboxChange) this.inboxChangeListeners.add(() => deps.onInboxChange?.());
  }

  onChange(listener: () => void): () => void {
    this.inboxChangeListeners.add(listener);
    return () => {
      this.inboxChangeListeners.delete(listener);
      this.pendingChanges.delete(listener);
    };
  }

  emitChange(): void {
    for (const listener of this.inboxChangeListeners) this.pendingChanges.add(listener);
    this.retryChanges();
  }

  queueChange(listener: () => void): void {
    if (this.inboxChangeListeners.has(listener)) this.pendingChanges.add(listener);
  }

  retryChanges(): void {
    for (const listener of [...this.pendingChanges]) {
      if (!this.pendingChanges.has(listener)) continue;
      try {
        listener();
        this.pendingChanges.delete(listener);
      } catch (error) {
        this.deps.log?.(`PR observer inbox listener failed: ${String(error)}`);
      }
    }
  }

  clearTimer(key: string): void {
    const existing = this.outageTimers.get(key);
    if (!existing) return;
    clearTimeout(existing);
    this.outageTimers.delete(key);
  }

  schedule(state: CardPollState, now: number): void {
    this.clearTimer(state.compositeKey);
    if (!this.running || state.inboxRaised || state.firstFailureAt === undefined) return;
    const elapsed =
      now - state.firstFailureAt - state.failureWaitMs - pausedFailureTime(state, now);
    const remaining = this.unreachableThresholdMs + 1 - elapsed;
    const ratePause =
      state.rateLimitedUntil !== undefined && state.rateLimitedUntil > now
        ? state.rateLimitedUntil - now
        : 0;
    const delay = Math.min(Math.max(1, remaining + ratePause), 2_147_483_647);
    const timer = setTimeout(() => {
      if (this.outageTimers.get(state.compositeKey) !== timer) return;
      this.outageTimers.delete(state.compositeKey);
      try {
        this.checkOutage(state);
      } catch (error) {
        this.deps.log?.(`PR observer outage check failed: ${String(error)}`);
      }
    }, delay);
    timer.unref();
    this.outageTimers.set(state.compositeKey, timer);
  }

  start(states: Iterable<CardPollState>, now: number): void {
    this.running = true;
    for (const state of states) this.schedule(state, now);
  }

  stop(): void {
    this.running = false;
    for (const timer of this.outageTimers.values()) clearTimeout(timer);
    this.outageTimers.clear();
    this.pendingChanges.clear();
  }

  isUnreachableAt(state: CardPollState, now: number): boolean {
    const failedAt = state.firstFailureAt;
    if (failedAt === undefined) return false;
    const duration = now - failedAt - state.failureWaitMs - pausedFailureTime(state, now);
    return duration > this.unreachableThresholdMs;
  }

  recordReachable(state: CardPollState, now: number): void {
    const hadOutage = state.inboxRaised === true || this.isUnreachableAt(state, now);
    this.clearTimer(state.compositeKey);
    state.consecutiveFailures = 0;
    state.firstFailureAt = undefined;
    state.lastFailureAt = undefined;
    state.lastError = undefined;
    state.githubBackoffUntil = undefined;
    state.failureWaitSince = undefined;
    state.failureWaitMs = 0;
    state.inboxRaised = false;
    if (hadOutage) this.emitChange();
  }

  recordFailure(state: CardPollState, error: unknown, now: number, intervalMs: number): void {
    state.firstFailureAt ??= now;
    if (state.rateLimitedUntil !== undefined && now < state.rateLimitedUntil) {
      state.failureWaitSince ??= now;
    }
    state.lastFailureAt = now;
    state.lastError = error instanceof Error ? error.message : String(error);
    state.githubBackoffUntil = backoffUntil(now, intervalMs, state.consecutiveFailures);
    state.consecutiveFailures += 1;
    this.schedule(state, now);
    if (state.inboxRaised) this.emitChange();
  }

  notify(card: ProjectionCardRecord, state: CardPollState, now: number): void {
    if (state.inboxRaised) return;
    const item = this.unreachableItem(card, state, now);
    if (!item) return;
    state.inboxRaised = true;
    this.clearTimer(state.compositeKey);
    this.deps.onInboxRaise?.(item);
    this.deps.inbox?.put(item);
    this.emitChange();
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

  items(
    states: Iterable<CardPollState>,
    db: ProjectionDb,
    now: number,
    query?: ListInboxQuery,
  ): InboxItem[] {
    if (query?.sessionId || (query?.status !== undefined && query.status !== "open")) return [];
    const items: InboxItem[] = [];
    for (const state of states) {
      if (query?.projectId && query.projectId !== state.project) continue;
      const card = readObservedCard(db, state);
      if (!card) continue;
      const item = this.unreachableItem(card, state, now);
      if (item) items.push(item);
    }
    return items;
  }
}
