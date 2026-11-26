import { tmpdir } from "node:os";
import type { AfProgressSettings, InboxItem, JsonValue, ListInboxQuery } from "@codeden/contracts";
import type { ProjectionCardRecord, ProjectionDb, ProjectionRunRecord } from "./projection-db";
import type { AfInvokeFn } from "./routes-table";

export const DEFAULT_PROGRESS_POLL_INTERVAL_MS = 5_000;
export const DEFAULT_CONTROLLER_TIMEOUT_MS = 600_000;
export const DEFAULT_PROVIDER_BACKOFF_DEADLINE_MS = 30 * 60_000;
export const DEFAULT_CI_DEADLINE_MS = 60 * 60_000;
export const DEFAULT_WORKER_TURN_DEADLINE_MS = 30 * 60_000;
export const DEFAULT_MAX_RETRIES = 3;
export const DEFAULT_MAX_CONCURRENT_RUNS = 4;

const ALLOWED_CONTROLLER_VERBS = new Set(["continue", "run-tasks"]);

export interface AfProgressLoopDeps {
  readonly db: ProjectionDb;
  readonly invoker: { readonly af: AfInvokeFn };
  readonly localHostId?: string | (() => string | null | Promise<string | null>);
  readonly getHostId?: () => string | Promise<string>;
  readonly isProjectionReady?: () => boolean;
  readonly getProgressSettings?: () => Partial<AfProgressSettings> | undefined;
  readonly getRunningWorkerTurnStartedAt?: (project: string, run: string) => number | null;
  readonly onProgressCompleted?: () => void;
  readonly onDeadlineChanged?: () => void;
  readonly onProviderBackoffHint?: (input: {
    readonly projectId: string;
    readonly run: string;
    readonly retryAtSec: number;
  }) => void;
  readonly log?: (message: string) => void;
}

export interface AfProgressLoopOptions {
  readonly pollIntervalMs?: number;
  readonly controllerTimeoutMs?: number;
  readonly providerBackoffDeadlineMs?: number;
  readonly ciDeadlineMs?: number;
  readonly workerTurnDeadlineMs?: number;
  readonly maxRetries?: number;
  readonly maxConcurrentRuns?: number;
  readonly now?: () => number;
}

export interface AfProgressTickResult {
  readonly startedControllerRuns: string[];
  readonly startedRetryRuns: string[];
  readonly cappedRetryRuns: string[];
  readonly skippedRuns: string[];
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function isSafeToken(value: unknown): value is string {
  return (
    typeof value === "string" &&
    value.length > 0 &&
    !value.startsWith("-") &&
    !/[\s\0\p{Cc}]/u.test(value)
  );
}

function resolveControllerVerb(argv: readonly string[]): string | undefined {
  for (let i = 0; i < argv.length; i += 1) {
    const token = argv[i];
    if (!token || token === "--") return undefined;
    if (token === "--project") {
      i += 1;
      continue;
    }
    if (token.startsWith("-")) continue;
    return token;
  }
  return undefined;
}

function validateControllerArgv(raw: unknown): string[] | null {
  if (!Array.isArray(raw) || raw.length === 0) return null;
  for (const item of raw) {
    if (typeof item !== "string" || item.length === 0 || item.includes("\0")) return null;
  }
  const verb = resolveControllerVerb(raw);
  if (!verb || !ALLOWED_CONTROLLER_VERBS.has(verb)) return null;
  return [...raw];
}

function buildAbortResolution(
  project: string,
  cardKey: string,
  card: ProjectionCardRecord | undefined,
  run: string,
  extra: Record<string, JsonValue>,
): JsonValue {
  const originCardId =
    typeof card?.origin === "string" && card.origin.startsWith("card:")
      ? card.origin.slice("card:".length)
      : undefined;
  let op: "abort" | "abort-run" = "abort-run";
  let endpoint = "/api/af/abort-run";
  let body: JsonValue = { project, run };
  if (originCardId && /^[A-Za-z0-9_-]{1,64}$/.test(originCardId)) {
    op = "abort";
    endpoint = "/api/af/abort";
    body = { project, card: originCardId };
  }
  return {
    af: {
      op,
      endpoint,
      body,
      project,
      cardKey,
      run,
      ...extra,
    },
  } as JsonValue;
}

export class AfProgressLoop {
  private readonly shutdown = new AbortController();
  private readonly inFlightRuns = new Map<string, Promise<void>>();
  private readonly attemptedRetries = new Map<string, string>();
  private readonly suppressedControllers = new Map<string, string>();
  private readonly notifiedBackoffHints = new Set<string>();
  private lastDeadlineSignature = "";
  private inFlightTick: Promise<AfProgressTickResult> | undefined;
  private timer: ReturnType<typeof setInterval> | undefined;
  private cachedHostId: string | undefined;
  private projectRoundRobinOffset = 0;
  private readonly roundRobinOffsetByProject = new Map<string, number>();

  constructor(
    readonly deps: AfProgressLoopDeps,
    readonly options: AfProgressLoopOptions = {},
  ) {}

  now(): number {
    return this.options.now ? this.options.now() : Date.now();
  }

  isBOff(): boolean {
    return process.env.AFDESK_B_OFF === "1";
  }

  resolveSettings(): AfProgressSettings {
    const fromHost = this.deps.getProgressSettings?.();
    return {
      providerBackoffDeadlineMs:
        this.options.providerBackoffDeadlineMs ??
        fromHost?.providerBackoffDeadlineMs ??
        DEFAULT_PROVIDER_BACKOFF_DEADLINE_MS,
      ciDeadlineMs: this.options.ciDeadlineMs ?? fromHost?.ciDeadlineMs ?? DEFAULT_CI_DEADLINE_MS,
      workerTurnDeadlineMs:
        this.options.workerTurnDeadlineMs ??
        fromHost?.workerTurnDeadlineMs ??
        DEFAULT_WORKER_TURN_DEADLINE_MS,
      maxRetries: this.options.maxRetries ?? fromHost?.maxRetries ?? DEFAULT_MAX_RETRIES,
    };
  }

  getRunningWorkerTurnStartedAt(project: string, run: string): number | null {
    return this.deps.getRunningWorkerTurnStartedAt?.(project, run) ?? null;
  }

  inFlightCount(): number {
    return this.inFlightRuns.size;
  }

  private resolveMaxConcurrentRuns(): number {
    const raw = this.options.maxConcurrentRuns;
    if (typeof raw === "number" && Number.isFinite(raw) && raw >= 1) {
      return Math.floor(raw);
    }
    return DEFAULT_MAX_CONCURRENT_RUNS;
  }

  async waitForInFlight(): Promise<void> {
    await Promise.allSettled(this.inFlightRuns.values());
  }

  start(): void {
    if (this.timer || this.shutdown.signal.aborted) return;
    const intervalMs = this.options.pollIntervalMs ?? DEFAULT_PROGRESS_POLL_INTERVAL_MS;
    this.timer = setInterval(() => {
      void this.tick().catch((error) => {
        this.deps.log?.(`progress loop: tick error: ${errorMessage(error)}`);
      });
    }, intervalMs);
    this.timer.unref?.();
    void this.tick().catch((error) => {
      this.deps.log?.(`progress loop: initial tick error: ${errorMessage(error)}`);
    });
  }

  async stop(): Promise<void> {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = undefined;
    }
    this.shutdown.abort();
    await this.inFlightTick?.catch(() => undefined);
    await Promise.allSettled(this.inFlightRuns.values());
  }

  async tick(): Promise<AfProgressTickResult> {
    if (this.inFlightTick || this.shutdown.signal.aborted) {
      return {
        startedControllerRuns: [],
        startedRetryRuns: [],
        cappedRetryRuns: [],
        skippedRuns: [],
      };
    }
    if (this.deps.isProjectionReady?.() === false || !this.deps.db.isInitialized()) {
      return {
        startedControllerRuns: [],
        startedRetryRuns: [],
        cappedRetryRuns: [],
        skippedRuns: [],
      };
    }
    this.inFlightTick = this.doTick();
    try {
      return await this.inFlightTick;
    } finally {
      this.inFlightTick = undefined;
    }
  }

  private async doTick(): Promise<AfProgressTickResult> {
    const startedControllerRuns: string[] = [];
    const startedRetryRuns: string[] = [];
    const cappedRetryRuns: string[] = [];
    const skippedRuns: string[] = [];

    const localHostId = await this.resolveLocalHostId();
    if (this.shutdown.signal.aborted || this.deps.isProjectionReady?.() === false) {
      return { startedControllerRuns, startedRetryRuns, cappedRetryRuns, skippedRuns };
    }

    const cfg = this.resolveSettings();
    const maxConcurrentRuns = this.resolveMaxConcurrentRuns();
    const bOff = this.isBOff();
    const retryCapEnabled = !bOff && cfg.maxRetries > 0;
    const nowMs = this.now();
    const seenLiveBackoffKeys = new Set<string>();
    const seenLiveControllerKeys = new Set<string>();
    const seenProjectIds = new Set<string>();
    const unreadableProjectIds = new Set<string>();
    let completedFullScan = true;

    const projects = this.deps.db.getProjects();
    const projectStartIndex =
      projects.length > 0 ? this.projectRoundRobinOffset % projects.length : 0;
    const orderedProjects =
      projectStartIndex === 0
        ? projects
        : [...projects.slice(projectStartIndex), ...projects.slice(0, projectStartIndex)];
    if (projects.length > 1) {
      this.projectRoundRobinOffset = (projectStartIndex + 1) % projects.length;
    } else {
      this.projectRoundRobinOffset = 0;
    }

    for (const project of orderedProjects) {
      if (this.shutdown.signal.aborted || this.deps.isProjectionReady?.() === false) {
        completedFullScan = false;
        break;
      }
      if (!this.deps.db.canReadProjectSnapshot(project.id)) {
        unreadableProjectIds.add(project.id);
        continue;
      }
      seenProjectIds.add(project.id);

      const cardByRun = new Map<string, ProjectionCardRecord>();
      for (const card of this.deps.db.getCards(project.id)) {
        if (card.run) cardByRun.set(card.run, card);
      }

      const runs = this.deps.db.getRuns(project.id);
      const prevOffset = this.roundRobinOffsetByProject.get(project.id) ?? 0;
      const startIndex = runs.length > 0 ? prevOffset % runs.length : 0;
      let lastLaunchedRunIndex = -1;

      for (let idx = 0; idx < runs.length; idx += 1) {
        const originalIndex = (startIndex + idx) % runs.length;
        const runRecord = runs[originalIndex];
        if (!runRecord) continue;
        if (this.shutdown.signal.aborted || this.deps.isProjectionReady?.() === false) {
          completedFullScan = false;
          break;
        }
        const compositeKey = `${project.id}:${runRecord.run}`;
        const row = runRecord.row;
        const waiting = row.waiting;

        if (row.desired !== "live" || row.intent_pending === true) {
          this.attemptedRetries.delete(compositeKey);
          this.suppressedControllers.delete(compositeKey);
          continue;
        }

        const card = cardByRun.get(runRecord.run);
        const effectiveHost =
          (typeof row.host === "string" && row.host.length > 0 ? row.host : undefined) ??
          (typeof card?.host === "string" && card.host.length > 0 ? card.host : undefined);
        if (effectiveHost && (!localHostId || effectiveHost !== localHostId)) {
          continue;
        }

        if (!waiting) {
          this.attemptedRetries.delete(compositeKey);
          this.suppressedControllers.delete(compositeKey);
          continue;
        }

        if (waiting.kind === "controller") {
          seenLiveControllerKeys.add(compositeKey);
          this.attemptedRetries.delete(compositeKey);
          if (this.inFlightRuns.has(compositeKey)) {
            skippedRuns.push(compositeKey);
            continue;
          }
          const argv = validateControllerArgv(waiting.argv);
          if (!argv) {
            skippedRuns.push(compositeKey);
            continue;
          }
          const controllerToken = `${waiting.since}:${argv.join("\0")}`;
          if (this.suppressedControllers.get(compositeKey) === controllerToken) {
            skippedRuns.push(compositeKey);
            continue;
          }
          if (this.inFlightRuns.size >= maxConcurrentRuns) {
            skippedRuns.push(compositeKey);
            continue;
          }
          this.launchAfCall(compositeKey, project.path, argv, { controllerToken });
          startedControllerRuns.push(compositeKey);
          lastLaunchedRunIndex = originalIndex;
          continue;
        }

        this.suppressedControllers.delete(compositeKey);

        if (waiting.kind === "provider_backoff") {
          seenLiveBackoffKeys.add(compositeKey);
          if (!bOff && this.deps.onProviderBackoffHint) {
            const retryAtSec =
              typeof waiting.retry_at === "number" && Number.isFinite(waiting.retry_at)
                ? waiting.retry_at
                : 0;
            const hintKey = `${compositeKey}:${waiting.since ?? ""}:${retryAtSec}`;
            if (!this.notifiedBackoffHints.has(hintKey)) {
              this.notifiedBackoffHints.add(hintKey);
              this.deps.onProviderBackoffHint({
                projectId: project.id,
                run: runRecord.run,
                retryAtSec,
              });
            }
          }
          const retries =
            typeof waiting.retries === "number" && Number.isFinite(waiting.retries)
              ? waiting.retries
              : 0;
          if (retryCapEnabled && retries >= cfg.maxRetries) {
            cappedRetryRuns.push(compositeKey);
            continue;
          }
          if (this.inFlightRuns.has(compositeKey)) {
            skippedRuns.push(compositeKey);
            continue;
          }
          if (
            typeof waiting.retry_at !== "number" ||
            !Number.isFinite(waiting.retry_at) ||
            waiting.retry_at <= 0 ||
            nowMs < waiting.retry_at * 1_000
          ) {
            skippedRuns.push(compositeKey);
            continue;
          }
          const retryToken = `${waiting.since}:${waiting.retry_at}:${retries}`;
          if (this.attemptedRetries.get(compositeKey) === retryToken) {
            skippedRuns.push(compositeKey);
            continue;
          }
          const explicitArgv = validateControllerArgv(waiting.argv);
          const fallbackArgv = isSafeToken(runRecord.run)
            ? ["continue", "--run", runRecord.run]
            : null;
          const argv = explicitArgv ?? fallbackArgv;
          if (!argv) {
            skippedRuns.push(compositeKey);
            continue;
          }
          if (this.inFlightRuns.size >= maxConcurrentRuns) {
            skippedRuns.push(compositeKey);
            continue;
          }
          this.attemptedRetries.set(compositeKey, retryToken);
          this.launchAfCall(compositeKey, project.path, argv, { retryToken });
          startedRetryRuns.push(compositeKey);
          lastLaunchedRunIndex = originalIndex;
          continue;
        }

        this.attemptedRetries.delete(compositeKey);
      }

      if (runs.length <= 1) {
        this.roundRobinOffsetByProject.delete(project.id);
      } else if (lastLaunchedRunIndex >= 0) {
        this.roundRobinOffsetByProject.set(project.id, (lastLaunchedRunIndex + 1) % runs.length);
      }
    }

    if (completedFullScan) {
      const isUnreadableKey = (compositeKey: string): boolean => {
        const sep = compositeKey.indexOf(":");
        return sep >= 0 && unreadableProjectIds.has(compositeKey.slice(0, sep));
      };
      for (const key of this.attemptedRetries.keys()) {
        if (!seenLiveBackoffKeys.has(key) && !isUnreadableKey(key)) {
          this.attemptedRetries.delete(key);
        }
      }
      for (const hintKey of this.notifiedBackoffHints) {
        const prefix = hintKey.split(":").slice(0, 2).join(":");
        if (!seenLiveBackoffKeys.has(prefix) && !isUnreadableKey(prefix)) {
          this.notifiedBackoffHints.delete(hintKey);
        }
      }
      for (const key of this.suppressedControllers.keys()) {
        if (!seenLiveControllerKeys.has(key) && !isUnreadableKey(key)) {
          this.suppressedControllers.delete(key);
        }
      }
      for (const projectId of this.roundRobinOffsetByProject.keys()) {
        if (!seenProjectIds.has(projectId) && !unreadableProjectIds.has(projectId)) {
          this.roundRobinOffsetByProject.delete(projectId);
        }
      }
    }

    if (this.deps.onDeadlineChanged) {
      const activeIds = getWaitDeadlineInboxItems(this, this.deps.db, nowMs)
        .map((item) => item.id)
        .sort()
        .join("|");
      if (activeIds !== this.lastDeadlineSignature) {
        this.lastDeadlineSignature = activeIds;
        this.deps.onDeadlineChanged();
      }
    }

    return { startedControllerRuns, startedRetryRuns, cappedRetryRuns, skippedRuns };
  }

  private launchAfCall(
    compositeKey: string,
    cwd: string,
    argv: string[],
    tokens?: { retryToken?: string; controllerToken?: string },
  ): void {
    const timeoutMs = this.options.controllerTimeoutMs ?? DEFAULT_CONTROLLER_TIMEOUT_MS;
    const retryToken = tokens?.retryToken;
    const controllerToken = tokens?.controllerToken;
    const task = (async () => {
      try {
        const res = await this.deps.invoker.af({
          argv,
          cwd,
          kind: "write",
          human: false,
          timeoutMs,
          signal: this.shutdown.signal,
        });
        if (
          res.code === 3 &&
          retryToken &&
          this.attemptedRetries.get(compositeKey) === retryToken
        ) {
          this.attemptedRetries.delete(compositeKey);
        }
        if (controllerToken) {
          if (res.code !== 0 && res.code !== 3 && !this.shutdown.signal.aborted) {
            this.suppressedControllers.set(compositeKey, controllerToken);
          } else if (this.suppressedControllers.get(compositeKey) === controllerToken) {
            this.suppressedControllers.delete(compositeKey);
          }
        }
        if (res.code !== 0 && res.code !== 2 && res.code !== 3 && !this.shutdown.signal.aborted) {
          this.deps.log?.(
            `progress loop: ${compositeKey} (${argv[0] ?? "af"}) exited ${res.code}${res.stderr ? `: ${res.stderr.trim()}` : ""}`,
          );
        }
      } catch (error) {
        if (controllerToken && !this.shutdown.signal.aborted) {
          this.suppressedControllers.set(compositeKey, controllerToken);
        }
        if (!this.shutdown.signal.aborted) {
          this.deps.log?.(`progress loop: ${compositeKey} failed: ${errorMessage(error)}`);
        }
      } finally {
        this.inFlightRuns.delete(compositeKey);
        if (!this.shutdown.signal.aborted) {
          this.deps.onProgressCompleted?.();
        }
      }
    })();
    this.inFlightRuns.set(compositeKey, task);
  }

  private async resolveLocalHostId(): Promise<string | null> {
    if (typeof this.deps.localHostId === "string" && this.deps.localHostId.length > 0) {
      return this.deps.localHostId;
    }
    if (typeof this.deps.localHostId === "function") {
      try {
        const resolved = await this.deps.localHostId();
        return resolved && resolved.length > 0 ? resolved : null;
      } catch (error) {
        this.deps.log?.(`progress loop: failed to resolve host id: ${errorMessage(error)}`);
        return null;
      }
    }
    if (this.deps.getHostId) {
      try {
        const resolved = await this.deps.getHostId();
        return resolved.length > 0 ? resolved : null;
      } catch (error) {
        this.deps.log?.(`progress loop: failed to resolve host id: ${errorMessage(error)}`);
        return null;
      }
    }
    if (this.cachedHostId) return this.cachedHostId;
    try {
      const res = await this.deps.invoker.af({
        argv: ["host", "id"],
        kind: "read",
        cwd: tmpdir(),
        signal: this.shutdown.signal,
      });
      if (res.code === 0) {
        const trimmed = res.stdout.trim();
        if (trimmed.length > 0) {
          this.cachedHostId = trimmed;
          return trimmed;
        }
      }
    } catch (error) {
      this.deps.log?.(`progress loop: failed to read host id: ${errorMessage(error)}`);
    }
    return null;
  }
}

function formatDeadlineMinutes(ms: number): string {
  const mins = ms / 60_000;
  return Number.isInteger(mins) ? `${mins}m` : `${Math.round(ms / 1_000)}s`;
}

function collectRunDeadlineItems(
  loop: AfProgressLoop,
  project: string,
  runRecord: ProjectionRunRecord,
  card: ProjectionCardRecord | undefined,
  cfg: AfProgressSettings,
  nowMs: number,
  out: InboxItem[],
): void {
  const row = runRecord.row;
  if (row.desired !== "live" || row.intent_pending === true) return;

  const cardKey = card?.key ?? `run:${runRecord.run}`;
  const label = card?.title ?? cardKey;
  const requestId = card?.request_id ?? row.request_id ?? null;
  const waiting = row.waiting;

  if (waiting?.kind === "provider_backoff") {
    const retries =
      typeof waiting.retries === "number" && Number.isFinite(waiting.retries) ? waiting.retries : 0;
    const sinceMs =
      typeof waiting.since === "number" && Number.isFinite(waiting.since) && waiting.since > 0
        ? waiting.since * 1_000
        : null;

    if (cfg.maxRetries > 0 && retries >= cfg.maxRetries) {
      const createdIso = new Date(sinceMs ?? nowMs).toISOString();
      out.push({
        id: `af:${project}:${cardKey}:${runRecord.run}:wait_deadline:retry_cap`,
        kind: "run_failed",
        status: "open",
        priority: "high",
        notify: "failure",
        title: `Retry limit reached: ${label}`,
        body: `Provider retries reached the limit (${retries}/${cfg.maxRetries}) for ${cardKey}.`,
        projectId: project,
        sessionId: null,
        threadId: null,
        itemId: null,
        requestId,
        issue: null,
        pr: null,
        automationRunId: null,
        attempts: Math.max(1, retries),
        createdAt: createdIso,
        updatedAt: createdIso,
        resolvedAt: null,
        resolution: buildAbortResolution(project, cardKey, card, runRecord.run, {
          reason: "retry_cap",
          waitingKind: "provider_backoff",
          retries,
          maxRetries: cfg.maxRetries,
          since: waiting.since,
        }),
      });
    }

    if (
      cfg.providerBackoffDeadlineMs > 0 &&
      sinceMs !== null &&
      nowMs - sinceMs >= cfg.providerBackoffDeadlineMs
    ) {
      const createdIso = new Date(sinceMs).toISOString();
      out.push({
        id: `af:${project}:${cardKey}:${runRecord.run}:wait_deadline:provider_backoff`,
        kind: "run_failed",
        status: "open",
        priority: "high",
        notify: "failure",
        title: `Provider backoff deadline exceeded: ${label}`,
        body: `Run ${runRecord.run} waited in provider_backoff past the ${formatDeadlineMinutes(cfg.providerBackoffDeadlineMs)} deadline.`,
        projectId: project,
        sessionId: null,
        threadId: null,
        itemId: null,
        requestId,
        issue: null,
        pr: null,
        automationRunId: null,
        attempts: Math.max(1, retries),
        createdAt: createdIso,
        updatedAt: createdIso,
        resolvedAt: null,
        resolution: buildAbortResolution(project, cardKey, card, runRecord.run, {
          reason: "provider_backoff",
          waitingKind: "provider_backoff",
          since: waiting.since,
          deadlineMs: cfg.providerBackoffDeadlineMs,
        }),
      });
    }
  }

  if (waiting?.kind === "ci" && cfg.ciDeadlineMs > 0) {
    const sinceMs =
      typeof waiting.since === "number" && Number.isFinite(waiting.since) && waiting.since > 0
        ? waiting.since * 1_000
        : null;
    if (sinceMs !== null && nowMs - sinceMs >= cfg.ciDeadlineMs) {
      const createdIso = new Date(sinceMs).toISOString();
      out.push({
        id: `af:${project}:${cardKey}:${runRecord.run}:wait_deadline:ci`,
        kind: "run_failed",
        status: "open",
        priority: "high",
        notify: "failure",
        title: `CI wait deadline exceeded: ${label}`,
        body: `Run ${runRecord.run} waited for CI past the ${formatDeadlineMinutes(cfg.ciDeadlineMs)} deadline.`,
        projectId: project,
        sessionId: null,
        threadId: null,
        itemId: null,
        requestId,
        issue: null,
        pr: null,
        automationRunId: null,
        attempts: 1,
        createdAt: createdIso,
        updatedAt: createdIso,
        resolvedAt: null,
        resolution: buildAbortResolution(project, cardKey, card, runRecord.run, {
          reason: "ci",
          waitingKind: "ci",
          since: waiting.since,
          deadlineMs: cfg.ciDeadlineMs,
        }),
      });
    }
  }

  const effectiveState = card?.card_state ?? row.card_state;
  if (cfg.workerTurnDeadlineMs > 0 && effectiveState === "WORKING") {
    const startedAtMs = loop.getRunningWorkerTurnStartedAt(project, runRecord.run);
    if (startedAtMs !== null && nowMs - startedAtMs >= cfg.workerTurnDeadlineMs) {
      const createdIso = new Date(startedAtMs).toISOString();
      out.push({
        id: `af:${project}:${cardKey}:${runRecord.run}:wait_deadline:worker_turn`,
        kind: "run_failed",
        status: "open",
        priority: "high",
        notify: "failure",
        title: `Worker turn deadline exceeded: ${label}`,
        body: `Worker turn for ${cardKey} ran past the ${formatDeadlineMinutes(cfg.workerTurnDeadlineMs)} deadline.`,
        projectId: project,
        sessionId: null,
        threadId: null,
        itemId: null,
        requestId,
        issue: null,
        pr: null,
        automationRunId: null,
        attempts: 1,
        createdAt: createdIso,
        updatedAt: createdIso,
        resolvedAt: null,
        resolution: buildAbortResolution(project, cardKey, card, runRecord.run, {
          reason: "worker_turn",
          startedAt: startedAtMs,
          deadlineMs: cfg.workerTurnDeadlineMs,
        }),
      });
    }
  }
}

export function getWaitDeadlineInboxItems(
  loop: AfProgressLoop,
  db: ProjectionDb,
  now?: number,
  query?: ListInboxQuery,
): InboxItem[] {
  if (loop.isBOff()) return [];
  if (query?.sessionId) return [];
  if (query?.status !== undefined && query.status !== "open") return [];
  if (!db.isInitialized()) return [];

  const nowMs = now ?? loop.now();
  const cfg = loop.resolveSettings();
  const items: InboxItem[] = [];

  for (const project of db.getProjects()) {
    if (query?.projectId && query.projectId !== project.id) continue;
    if (!db.canReadProjectSnapshot(project.id)) continue;

    const cardByRun = new Map<string, ProjectionCardRecord>();
    for (const card of db.getCards(project.id)) {
      if (card.run) cardByRun.set(card.run, card);
    }

    for (const runRecord of db.getRuns(project.id)) {
      collectRunDeadlineItems(
        loop,
        project.id,
        runRecord,
        cardByRun.get(runRecord.run),
        cfg,
        nowMs,
        items,
      );
    }
  }

  return items;
}
