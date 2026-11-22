import type { InboxItem, JsonValue, ListInboxQuery } from "@codeden/contracts";
import type { AfBoardPrRow, ProjectionCardRecord, ProjectionDb } from "./projection-db";
import type { AfCall, AfInvokeFn, AfInvokerLike } from "./routes-table";

const AF_WRITE_TIMEOUT_MS = 60_000;
const DEFAULT_POLL_INTERVAL_MS = 60_000;
const DEFAULT_UNREACHABLE_THRESHOLD_MS = 600_000;
const DEFAULT_SECONDARY_LIMIT_WAIT_MS = 60_000;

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
  forceNextPoll?: boolean;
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
  readonly fetch?: typeof fetch;
  readonly githubToken?:
    | string
    | (() => string | null | undefined | Promise<string | null | undefined>);
  readonly getProjectPath?: (projectId: string) => string | undefined | Promise<string | undefined>;
  readonly log?: (message: string) => void;
  readonly inbox?: { put: (item: InboxItem) => void };
  readonly onInboxRaise?: (item: InboxItem) => void;
}

export interface AfPrObserverOptions {
  readonly pollIntervalMs?: number;
  readonly unreachableThresholdMs?: number;
  readonly secondaryLimitWaitMs?: number;
  readonly githubBaseUrl?: string;
  readonly now?: () => number;
}

export function resolvePrApiUrl(url: string, baseUrl?: string): string {
  const trimmedBase = baseUrl ? baseUrl.replace(/\/+$/, "") : undefined;
  if (url.includes("/repos/")) {
    if (trimmedBase && url.startsWith("https://api.github.com")) {
      return url.replace("https://api.github.com", trimmedBase);
    }
    return url;
  }
  const m = url.match(/github\.com\/([^/]+)\/([^/]+)\/pull(?:s)?\/(\d+)/i);
  if (m?.[1] && m[2] && m[3]) {
    const base = trimmedBase ?? "https://api.github.com";
    return `${base}/repos/${m[1]}/${m[2]}/pulls/${m[3]}`;
  }
  return url;
}

function parseWaitMs(res: Response, fallbackMs: number): number {
  const retryAfter = res.headers.get("retry-after");
  if (retryAfter) {
    const sec = Number(retryAfter);
    if (!Number.isNaN(sec) && sec >= 0) {
      return sec * 1000;
    }
  }
  const resetEpoch = res.headers.get("x-ratelimit-reset");
  if (resetEpoch) {
    const epochSec = Number(resetEpoch);
    if (!Number.isNaN(epochSec) && epochSec > 0) {
      const diff = epochSec * 1000 - Date.now();
      if (diff > 0) return diff;
    }
  }
  return fallbackMs;
}

async function checkRateLimit(
  res: Response,
  fallbackMs: number,
): Promise<{ limited: boolean; waitMs: number }> {
  if (res.status === 429) {
    return { limited: true, waitMs: parseWaitMs(res, fallbackMs) };
  }
  if (res.status === 403) {
    const remaining = res.headers.get("x-ratelimit-remaining");
    const retryAfter = res.headers.get("retry-after");
    if (remaining === "0" || retryAfter !== null) {
      return { limited: true, waitMs: parseWaitMs(res, fallbackMs) };
    }
    try {
      const cloned = res.clone();
      const text = await cloned.text();
      if (/secondary rate limit|abuse detection/i.test(text)) {
        return { limited: true, waitMs: parseWaitMs(res, fallbackMs) };
      }
    } catch {
      return { limited: false, waitMs: 0 };
    }
  }
  return { limited: false, waitMs: 0 };
}

function isPrMerged(data: unknown): boolean {
  if (!data || typeof data !== "object" || Array.isArray(data)) {
    return false;
  }
  const record = data as Record<string, unknown>;
  if (record.merged === true) {
    return true;
  }
  if (typeof record.merged_at === "string" && record.merged_at.length > 0) {
    return true;
  }
  return false;
}

export class AfPrObserver {
  private timer: NodeJS.Timeout | undefined;
  private tickInFlight = false;
  private readonly states = new Map<string, PrPollState>();
  private readonly nowFn: () => number;

  constructor(
    readonly deps: AfPrObserverDeps,
    readonly options: AfPrObserverOptions = {},
  ) {
    this.nowFn = options.now ?? (() => Date.now());
  }

  start(): void {
    if (this.timer) return;
    const interval = this.options.pollIntervalMs ?? DEFAULT_POLL_INTERVAL_MS;
    this.timer = setInterval(() => {
      void this.tick().catch((err) => {
        this.deps.log?.(
          `pr observer tick error: ${err instanceof Error ? err.message : String(err)}`,
        );
      });
    }, interval);
    this.timer.unref?.();
  }

  stop(): void {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = undefined;
    }
  }

  now(): number {
    return this.nowFn();
  }

  getBackoffStates(): ReadonlyArray<PrPollState> {
    return Array.from(this.states.values());
  }

  getPollState(project: string, run: string): PrPollState | undefined {
    return this.states.get(`${project}:${run}`);
  }

  async tick(): Promise<PrObserverTickResult> {
    if (this.tickInFlight) {
      return { polledCards: [], mergedCards: [], skippedCards: [], backedOffCards: [] };
    }
    this.tickInFlight = true;
    try {
      const db = typeof this.deps.db === "function" ? this.deps.db() : this.deps.db;
      if (!db) {
        return { polledCards: [], mergedCards: [], skippedCards: [], backedOffCards: [] };
      }

      const now = this.now();
      const cards = db.getCards();
      const prOpenCards = cards.filter((c) => c.card_state === "PR_OPEN");
      const activeKeys = new Set<string>();

      const polledCards: string[] = [];
      const mergedCards: string[] = [];
      const skippedCards: string[] = [];
      const backedOffCards: string[] = [];

      for (const card of prOpenCards) {
        if (!card.run) continue;
        const stateKey = `${card.project}:${card.run}`;
        activeKeys.add(stateKey);

        let state = this.states.get(stateKey);
        if (!state) {
          state = {
            compositeKey: stateKey,
            project: card.project,
            cardKey: card.key,
            run: card.run,
            consecutiveFailures: 0,
          };
          this.states.set(stateKey, state);
        }

        if (state.rateLimitedUntil && now < state.rateLimitedUntil) {
          backedOffCards.push(stateKey);
          continue;
        }

        if (state.backoffUntil && now < state.backoffUntil) {
          backedOffCards.push(stateKey);
          continue;
        }

        const pollInterval = this.options.pollIntervalMs ?? DEFAULT_POLL_INTERVAL_MS;
        if (state.lastPolledAt && now - state.lastPolledAt < pollInterval && !state.forceNextPoll) {
          skippedCards.push(stateKey);
          continue;
        }

        state.forceNextPoll = false;

        const boardMeta = db.getBoardMeta(card.project);
        const prRow = boardMeta?.prs?.find((p) => p.run === card.run);
        if (!prRow?.url) {
          skippedCards.push(stateKey);
          continue;
        }

        const projects = db.getProjects();
        const projectRecord = projects.find((p) => p.id === card.project);
        const projectPath =
          projectRecord?.path ??
          (this.deps.getProjectPath ? await this.deps.getProjectPath(card.project) : undefined);
        if (!projectPath) {
          skippedCards.push(stateKey);
          continue;
        }

        polledCards.push(stateKey);
        state.lastPolledAt = now;

        const outcome = await this.pollGithub(card, prRow, state, projectPath, now);
        if (outcome.merged) {
          mergedCards.push(stateKey);
        }
      }

      for (const [key] of this.states) {
        if (!activeKeys.has(key)) {
          this.states.delete(key);
        }
      }

      return { polledCards, mergedCards, skippedCards, backedOffCards };
    } finally {
      this.tickInFlight = false;
    }
  }

  private async pollGithub(
    card: ProjectionCardRecord,
    prRow: AfBoardPrRow,
    state: PrPollState,
    projectPath: string,
    now: number,
  ): Promise<{ merged: boolean }> {
    const fetchFn = this.deps.fetch ?? globalThis.fetch;
    const requestUrl = resolvePrApiUrl(prRow.url, this.options.githubBaseUrl);
    const headers: Record<string, string> = {
      Accept: "application/vnd.github.v3+json",
      "User-Agent": "agentflow-desk",
    };
    if (state.etag) {
      headers["If-None-Match"] = state.etag;
    }
    const token =
      typeof this.deps.githubToken === "function"
        ? await this.deps.githubToken()
        : this.deps.githubToken;
    if (token) {
      headers.Authorization = `token ${token}`;
    }

    let response: Response;
    try {
      response = await fetchFn(requestUrl, {
        method: "GET",
        headers,
      });
    } catch (err) {
      this.handleFailure(card, state, err instanceof Error ? err.message : String(err), now);
      return { merged: false };
    }

    const fallbackWait = this.options.secondaryLimitWaitMs ?? DEFAULT_SECONDARY_LIMIT_WAIT_MS;
    const rateLimit = await checkRateLimit(response, fallbackWait);
    if (rateLimit.limited) {
      state.rateLimitedUntil = now + rateLimit.waitMs;
      return { merged: false };
    }

    if (response.status === 304) {
      state.consecutiveFailures = 0;
      state.firstFailureAt = undefined;
      state.lastFailureAt = undefined;
      state.backoffUntil = undefined;
      state.inboxRaised = false;
      return { merged: false };
    }

    if (!response.ok) {
      this.handleFailure(card, state, `HTTP ${response.status}: ${response.statusText}`, now);
      return { merged: false };
    }

    const etagHeader = response.headers.get("etag") ?? response.headers.get("ETag");
    if (etagHeader) {
      state.etag = etagHeader;
    }
    state.consecutiveFailures = 0;
    state.firstFailureAt = undefined;
    state.lastFailureAt = undefined;
    state.backoffUntil = undefined;
    state.inboxRaised = false;

    let data: unknown;
    try {
      data = await response.json();
    } catch (err) {
      this.handleFailure(
        card,
        state,
        `Failed to parse GitHub JSON: ${err instanceof Error ? err.message : String(err)}`,
        now,
      );
      return { merged: false };
    }

    const isMerged = isPrMerged(data);
    if (!isMerged) {
      return { merged: false };
    }

    if (!card.run) {
      return { merged: false };
    }

    await this.callAfMergeObserved(card.run, projectPath);
    return { merged: true };
  }

  private handleFailure(
    card: ProjectionCardRecord,
    state: PrPollState,
    errorText: string,
    now: number,
  ): void {
    if (state.consecutiveFailures === 0 || !state.firstFailureAt) {
      state.firstFailureAt = now;
    }
    state.consecutiveFailures += 1;
    state.lastFailureAt = now;
    state.lastError = errorText;

    const baseInterval = this.options.pollIntervalMs ?? DEFAULT_POLL_INTERVAL_MS;
    const factor = 2 ** Math.min(state.consecutiveFailures - 1, 6);
    state.backoffUntil = now + baseInterval * factor;

    const unreachableDuration = now - state.firstFailureAt;
    const unreachableThreshold =
      this.options.unreachableThresholdMs ?? DEFAULT_UNREACHABLE_THRESHOLD_MS;

    if (unreachableDuration >= unreachableThreshold && !state.inboxRaised) {
      state.inboxRaised = true;
      const item: InboxItem = {
        id: `af:${card.project}:${card.key}:pr_unreachable`,
        kind: "run_failed",
        status: "open",
        priority: "high",
        notify: "failure",
        title: `PR unreachable: ${card.title ?? card.key}`,
        body: `GitHub PR polling unreachable for >10m: ${errorText}`,
        projectId: card.project,
        sessionId: null,
        threadId: null,
        itemId: null,
        requestId: card.request_id ?? null,
        issue: null,
        pr: null,
        automationRunId: null,
        attempts: state.consecutiveFailures,
        createdAt: new Date(state.firstFailureAt).toISOString(),
        updatedAt: new Date(now).toISOString(),
        resolvedAt: null,
        resolution: {
          af: {
            project: card.project,
            cardKey: card.key,
            run: card.run,
            consecutiveFailures: state.consecutiveFailures,
            firstFailureAt: state.firstFailureAt,
            lastFailureAt: now,
            error: errorText,
          },
        } as unknown as JsonValue,
      };
      this.deps.onInboxRaise?.(item);
      this.deps.inbox?.put(item);
    }
  }

  private async callAfMergeObserved(run: string, projectPath: string): Promise<void> {
    const invokeFn: AfInvokeFn =
      typeof this.deps.invoker === "function"
        ? this.deps.invoker
        : "af" in this.deps.invoker
          ? (this.deps.invoker as { af: AfInvokeFn }).af
          : (this.deps.invoker as unknown as AfInvokeFn);

    const call: AfCall = {
      argv: ["merge", "--run", run, "--observed"],
      cwd: projectPath,
      kind: "write",
      human: false,
      timeoutMs: AF_WRITE_TIMEOUT_MS,
    };

    await invokeFn(call);
  }
}

export function getPrUnreachableInboxItems(
  observer: AfPrObserver,
  db: ProjectionDb,
  now?: number,
  query?: ListInboxQuery,
): InboxItem[] {
  const currentTime = now ?? observer.now();
  const items: InboxItem[] = [];

  for (const state of observer.getBackoffStates()) {
    if (
      !state.inboxRaised &&
      (!state.firstFailureAt ||
        currentTime - state.firstFailureAt < DEFAULT_UNREACHABLE_THRESHOLD_MS)
    ) {
      continue;
    }
    if (query?.projectId && state.project !== query.projectId) {
      continue;
    }
    if (query?.sessionId) {
      continue;
    }
    if (query?.status) {
      const allowed = Array.isArray(query.status) ? query.status : [query.status];
      if (!allowed.includes("open")) continue;
    }

    const card = db.getCard(state.project, state.cardKey);
    if (card?.card_state !== "PR_OPEN") {
      continue;
    }

    items.push({
      id: `af:${state.project}:${state.cardKey}:pr_unreachable`,
      kind: "run_failed",
      status: "open",
      priority: "high",
      notify: "failure",
      title: `PR unreachable: ${card.title ?? state.cardKey}`,
      body: `GitHub PR polling unreachable for >10m: ${state.lastError ?? "unreachable"}`,
      projectId: state.project,
      sessionId: null,
      threadId: null,
      itemId: null,
      requestId: card.request_id ?? null,
      issue: null,
      pr: null,
      automationRunId: null,
      attempts: state.consecutiveFailures,
      createdAt: new Date(state.firstFailureAt ?? currentTime).toISOString(),
      updatedAt: new Date(state.lastFailureAt ?? currentTime).toISOString(),
      resolvedAt: null,
      resolution: {
        af: {
          project: state.project,
          cardKey: state.cardKey,
          ...(state.run ? { run: state.run } : {}),
          consecutiveFailures: state.consecutiveFailures,
          firstFailureAt: state.firstFailureAt,
          lastFailureAt: state.lastFailureAt,
          error: state.lastError,
        },
      } as unknown as JsonValue,
    });
  }

  return items;
}
