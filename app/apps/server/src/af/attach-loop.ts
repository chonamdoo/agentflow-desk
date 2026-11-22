import { randomUUID } from "node:crypto";
import { mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { InboxItem, ListInboxQuery, Session } from "@codeden/contracts";
import { readScopeStatus } from "@codeden/providers";
import type { McpTokenStore } from "../mcp/tokens";
import type { ProjectService } from "../services/projects/project-service";
import { type RunnerPort, runnerErrorCode } from "../services/runner-port";
import type { SessionLauncher } from "../services/sessions/launcher";
import type { SessionRepo, StoredStartMeta } from "../services/sessions/repo";
import type { SessionService } from "../services/sessions/session-service";
import type { AfInvoker } from "./invoke";
import type { ProjectionDb } from "./projection-db";
import { resolveLockedAfPath } from "./tools";

export interface AfAttachLoopDeps {
  readonly db: ProjectionDb;
  readonly invoker: AfInvoker;
  readonly repo: SessionRepo;
  readonly launcher: SessionLauncher;
  readonly runner?: RunnerPort;
  readonly tokens?: McpTokenStore;
  readonly sessions?: SessionService;
  readonly projects?: ProjectService;
  readonly stateRoot?: string;
  readonly log?: (msg: string) => void;
}

export interface AfAttachLoopOptions {
  readonly localHostId?: string;
  readonly pollIntervalMs?: number;
  readonly fastExitThresholdMs?: number;
  readonly maxFastExits?: number;
  readonly backoffMs?: number;
  readonly statusDir?: string;
  readonly lockedAfPath?: string;
  readonly cwd?: string;
  readonly now?: () => number;
  readonly disableControlLedgerLookupForTest?: boolean;
  readonly disableLiveWorkerCheckForTest?: boolean;
  readonly disableBackoffCheckForTest?: boolean;
  readonly disableCardStateCheckForTest?: boolean;
}

export interface WorkerExitInfo {
  readonly exitCode?: number | null;
  readonly stderrTail?: string;
  readonly durationMs?: number;
  readonly exitedAt?: number;
}

export interface CardBackoffState {
  readonly cardKey: string;
  readonly project: string;
  readonly consecutiveFastExits: number;
  readonly lastExitCode?: number | null;
  readonly lastStderrTail?: string;
  readonly backoffUntil?: number;
  readonly lastStartedAt?: number;
  readonly firstFailedAt?: number;
  readonly lastFailedAt?: number;
}

export interface AttachTickResult {
  readonly attachedCardKeys: string[];
  readonly skippedCardKeys: string[];
  readonly backedOffCardKeys: string[];
}

export class AfAttachLoop {
  private timer: NodeJS.Timeout | undefined;
  private cachedHostId: string | null = null;
  private readonly backoffStates = new Map<string, CardBackoffState>();
  private readonly inFlightLaunches = new Set<string>();
  private readonly sessionToCardMap = new Map<string, string>();
  private readonly cardToSessionMap = new Map<string, string>();
  private readonly activeSessionStarts = new Map<string, number>();
  private readonly statusDir: string;

  constructor(
    readonly deps: AfAttachLoopDeps,
    readonly options: AfAttachLoopOptions = {},
  ) {
    this.statusDir =
      options.statusDir ??
      (process.env.CODEDEN_HOME
        ? join(process.env.CODEDEN_HOME, "scope-status")
        : join(tmpdir(), "af-scope-status"));
    try {
      mkdirSync(this.statusDir, { recursive: true });
    } catch {
      void 0;
    }
  }

  private getNow(): number {
    return this.options.now ? this.options.now() : Date.now();
  }

  async resolveLocalHostId(): Promise<string | null> {
    if (this.cachedHostId) {
      return this.cachedHostId;
    }
    if (this.options.localHostId) {
      this.cachedHostId = this.options.localHostId;
      return this.cachedHostId;
    }
    try {
      const res = await this.deps.invoker.af({
        argv: ["host", "id"],
        kind: "read",
        cwd: this.options.cwd ?? process.cwd(),
      });
      if (res.code === 0 && res.stdout.trim().length > 0) {
        this.cachedHostId = res.stdout.trim();
        return this.cachedHostId;
      }
    } catch (err) {
      this.deps.log?.(`Failed to resolve local host id: ${String(err)}`);
    }
    return null;
  }

  private resolveAfPath(): string | undefined {
    if (this.options.lockedAfPath) {
      return this.options.lockedAfPath;
    }
    const stateRoot = this.deps.stateRoot ?? process.env.AGENT_FLOW_STATE_ROOT;
    if (!stateRoot) {
      return undefined;
    }
    try {
      return resolveLockedAfPath(stateRoot);
    } catch {
      return undefined;
    }
  }

  private getEffectiveRunner(): RunnerPort | undefined {
    if (this.deps.runner) {
      return this.deps.runner;
    }
    const launcherAny = this.deps.launcher as unknown as { deps?: { runner?: RunnerPort } };
    return launcherAny.deps?.runner;
  }

  private async getHostedSessionIds(): Promise<Set<string>> {
    const runner = this.getEffectiveRunner();
    if (!runner) {
      return new Set();
    }
    try {
      const status = await runner.request({ name: "runner.status" }, 5_000);
      const sessionList = (status as { sessions?: Array<{ sessionId: string }> }).sessions ?? [];
      return new Set(sessionList.map((s) => s.sessionId));
    } catch (err) {
      this.deps.log?.(`Failed to query runner status: ${String(err)}`);
      return new Set();
    }
  }

  private isLiveWorkerPresent(
    cardKey: string,
    runId: string,
    hostedSessionIds: Set<string>,
  ): boolean {
    if (this.options.disableLiveWorkerCheckForTest) {
      return false;
    }
    if (this.inFlightLaunches.has(cardKey)) {
      return true;
    }

    const trackedSessionId = this.cardToSessionMap.get(cardKey);
    if (trackedSessionId) {
      if (hostedSessionIds.has(trackedSessionId)) {
        return true;
      }
      if (this.deps.sessions?.launching.has(trackedSessionId)) {
        return true;
      }
      const existing = this.deps.repo.find(trackedSessionId)?.session;
      if (existing && (existing.status === "running" || existing.status === "starting")) {
        return true;
      }
    }

    const allSessions = this.deps.repo.list();
    for (const session of allSessions) {
      if (session.af_run === runId) {
        if (hostedSessionIds.has(session.id)) {
          this.cardToSessionMap.set(cardKey, session.id);
          this.sessionToCardMap.set(session.id, cardKey);
          return true;
        }
        if (this.deps.sessions?.launching.has(session.id)) {
          return true;
        }
        if (session.status === "running" || session.status === "starting") {
          return true;
        }
      }
    }

    return false;
  }

  start(): void {
    if (this.timer) {
      return;
    }
    const interval = this.options.pollIntervalMs ?? 1000;
    this.timer = setInterval(() => {
      void this.tick().catch((err) => {
        this.deps.log?.(`attach loop tick error: ${String(err)}`);
      });
    }, interval);
  }

  stop(): void {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = undefined;
    }
  }

  async tick(): Promise<AttachTickResult> {
    const localHostId = await this.resolveLocalHostId();
    if (!localHostId) {
      return { attachedCardKeys: [], skippedCardKeys: [], backedOffCardKeys: [] };
    }

    const attachedCardKeys: string[] = [];
    const skippedCardKeys: string[] = [];
    const backedOffCardKeys: string[] = [];

    if (this.options.disableControlLedgerLookupForTest) {
      const serverSessions = this.deps.repo.list();
      if (serverSessions.length === 0) {
        return { attachedCardKeys: [], skippedCardKeys: [], backedOffCardKeys: [] };
      }
    }

    const cards = this.deps.db.getCards();
    const hostedSessionIds = await this.getHostedSessionIds();
    const now = this.getNow();

    for (const card of cards) {
      const cardKey = `${card.project}:${card.key}`;

      const cardStateMatches =
        this.options.disableCardStateCheckForTest || card.card_state === "IDLE";
      if (!cardStateMatches) {
        skippedCardKeys.push(cardKey);
        continue;
      }

      if (!card.host || card.host !== localHostId) {
        skippedCardKeys.push(cardKey);
        continue;
      }

      if (!card.run) {
        skippedCardKeys.push(cardKey);
        continue;
      }

      const runRecord = this.deps.db.getRun(card.project, card.run);
      if (!runRecord) {
        skippedCardKeys.push(cardKey);
        continue;
      }

      const backoff = this.backoffStates.get(cardKey);
      if (
        !this.options.disableBackoffCheckForTest &&
        backoff?.backoffUntil &&
        now < backoff.backoffUntil
      ) {
        backedOffCardKeys.push(cardKey);
        skippedCardKeys.push(cardKey);
        continue;
      }

      if (this.isLiveWorkerPresent(cardKey, card.run, hostedSessionIds)) {
        skippedCardKeys.push(cardKey);
        continue;
      }

      this.inFlightLaunches.add(cardKey);
      const sessionId = randomUUID();
      const statusFile = join(
        this.statusDir,
        `status-${card.project}-${card.run}-${now}-${sessionId.slice(0, 8)}.json`,
      );
      const afPath = this.resolveAfPath();
      const attempt = runRecord.row.attempt?.n ?? 1;
      const task = runRecord.row.attempt?.task ?? "";
      const worktree = runRecord.row.worktree ?? null;
      if (worktree) {
        try {
          mkdirSync(worktree, { recursive: true });
        } catch {
          void 0;
        }
      }
      const rawProvider =
        typeof card.provider === "string" && card.provider.length > 0
          ? card.provider
          : typeof runRecord.row.provider === "string" && runRecord.row.provider.length > 0
            ? runRecord.row.provider
            : "claude";
      const provider = rawProvider;

      const session: Session = {
        id: sessionId,
        projectId: card.project,
        role: "agent",
        parentSessionId: null,
        startedBy: { kind: "user" },
        purpose: "work",
        workKey: `card:${card.key}`,
        scope: { projectId: card.project },
        progress: null,
        title: card.title ?? card.key,
        provider,
        model: null,
        effort: null,
        autonomy: "supervised",
        planMode: false,
        checks: null,
        status: "starting",
        cwd: worktree ?? ".",
        worktreePath: worktree,
        branch: null,
        baseBranch: null,
        issue: null,
        pr: null,
        resumeToken: null,
        runnerId: null,
        automationRunId: null,
        rootThreadId: null,
        createdAt: new Date(now).toISOString(),
        updatedAt: new Date(now).toISOString(),
        endedAt: null,
        af_run: card.run,
        afScope: {
          run: card.run,
          task,
          role: "worker",
          attempt,
          statusFile,
          ...(afPath ? { afPath } : {}),
        },
      };

      const startMeta: StoredStartMeta = {
        workspaceMode: worktree ? "existing" : "worktree",
        workspaceFallback: null,
        forced: null,
        queuedBehind: [],
        af_run: card.run,
        afScope: session.afScope,
      };

      this.deps.repo.create(session, startMeta);

      this.sessionToCardMap.set(sessionId, cardKey);
      this.cardToSessionMap.set(cardKey, sessionId);
      this.activeSessionStarts.set(sessionId, now);

      try {
        const launchPromise = this.deps.launcher.launch(sessionId, {
          workspace: worktree ? { mode: "existing", path: worktree } : { mode: "worktree" },
          input: undefined,
        });

        if (this.deps.sessions) {
          this.deps.sessions.launching.set(sessionId, launchPromise);
        }

        await launchPromise;

        const updatedSession = this.deps.repo.find(sessionId)?.session;
        const scopeStatus = readScopeStatus(statusFile);
        const isRefused = updatedSession?.status === "stopped" || scopeStatus?.scope === "refused";
        if (isRefused) {
          this.deps.log?.(`attach refused for ${cardKey}: scope gate refused`);
          this.cardToSessionMap.delete(cardKey);
          this.sessionToCardMap.delete(sessionId);
          this.activeSessionStarts.delete(sessionId);
          skippedCardKeys.push(cardKey);
        } else {
          attachedCardKeys.push(cardKey);
        }
      } catch (err) {
        const code = runnerErrorCode(err);
        const scopeStatus = readScopeStatus(statusFile);
        if (code === "scope_refused" || scopeStatus?.scope === "refused") {
          this.deps.log?.(`attach refused for ${cardKey}: scope_refused`);
          this.cardToSessionMap.delete(cardKey);
          this.sessionToCardMap.delete(sessionId);
          this.activeSessionStarts.delete(sessionId);
          skippedCardKeys.push(cardKey);
        } else {
          this.recordWorkerExit(cardKey, {
            exitCode: 1,
            stderrTail: err instanceof Error ? err.message : String(err),
            durationMs: 0,
            exitedAt: this.getNow(),
          });
          skippedCardKeys.push(cardKey);
        }
      } finally {
        this.inFlightLaunches.delete(cardKey);
        if (this.deps.sessions) {
          this.deps.sessions.launching.delete(sessionId);
        }
      }
    }

    return { attachedCardKeys, skippedCardKeys, backedOffCardKeys };
  }

  recordWorkerExit(cardKey: string, info: WorkerExitInfo = {}): void {
    const threshold = this.options.fastExitThresholdMs ?? 10_000;
    const maxFastExits = this.options.maxFastExits ?? 3;
    const backoffMs = this.options.backoffMs ?? 300_000;
    const now = this.getNow();

    const duration = info.durationMs ?? 0;
    const isFast = duration < threshold;
    const existing = this.backoffStates.get(cardKey);

    if (isFast) {
      const nextCount = (existing?.consecutiveFastExits ?? 0) + 1;
      const shouldBackoff = nextCount >= maxFastExits;
      const backoffUntil = shouldBackoff ? now + backoffMs : undefined;
      const firstFailedAt = existing?.firstFailedAt ?? now;
      const project = existing?.project ?? cardKey.split(":")[0] ?? "";

      this.backoffStates.set(cardKey, {
        cardKey,
        project,
        consecutiveFastExits: nextCount,
        lastExitCode: info.exitCode ?? null,
        lastStderrTail: info.stderrTail,
        backoffUntil,
        lastStartedAt: existing?.lastStartedAt,
        firstFailedAt,
        lastFailedAt: now,
      });
    } else {
      this.resetFastExit(cardKey);
    }
  }

  resetFastExit(cardKey: string): void {
    this.backoffStates.delete(cardKey);
  }

  getBackoffState(cardKey: string): CardBackoffState | undefined {
    return this.backoffStates.get(cardKey);
  }

  handleProcessEvent(event: {
    kind: string;
    sessionId: string;
    state?: string;
    exitCode?: number | null;
    error?: { message?: string; detail?: string };
  }): void {
    if (event.kind !== "session.process") {
      return;
    }
    if (event.state !== "exited" && event.state !== "crashed") {
      return;
    }

    const cardKey = this.sessionToCardMap.get(event.sessionId);
    if (!cardKey) {
      return;
    }

    const startedAt = this.activeSessionStarts.get(event.sessionId);
    const now = this.getNow();
    const durationMs = startedAt !== undefined ? Math.max(0, now - startedAt) : 0;
    const stderrTail = event.error?.detail ?? event.error?.message;

    this.recordWorkerExit(cardKey, {
      exitCode: event.exitCode,
      stderrTail,
      durationMs,
      exitedAt: now,
    });

    this.activeSessionStarts.delete(event.sessionId);
    this.sessionToCardMap.delete(event.sessionId);
    this.cardToSessionMap.delete(cardKey);
  }

  getAttachFailedInboxItems(query?: ListInboxQuery): InboxItem[] {
    if (query?.status !== undefined && query.status !== "open") {
      return [];
    }
    if (query?.sessionId) {
      return [];
    }
    const now = this.getNow();
    const maxFastExits = this.options.maxFastExits ?? 3;
    const items: InboxItem[] = [];

    for (const [cardKey, state] of this.backoffStates) {
      if (query?.projectId && state.project !== query.projectId) {
        continue;
      }
      if (state.consecutiveFastExits < maxFastExits) {
        continue;
      }
      if (!state.backoffUntil || now > state.backoffUntil) {
        continue;
      }

      const [project, key] = cardKey.split(":", 2);
      const card = this.deps.db.getCard(project ?? state.project, key ?? cardKey);
      const title = card?.title
        ? `Attach failed: ${card.title}`
        : `Attach failed: ${key ?? cardKey}`;
      const exitDetail =
        state.lastExitCode !== undefined && state.lastExitCode !== null
          ? `exit code ${state.lastExitCode}`
          : "process exited";
      const stderrMsg = state.lastStderrTail ? `\n${state.lastStderrTail}` : "";
      const body = `Worker exited ${state.consecutiveFastExits} consecutive times within ${Math.round((this.options.fastExitThresholdMs ?? 10_000) / 1000)}s (${exitDetail}). Attaching paused for ${Math.round((this.options.backoffMs ?? 300_000) / 60_000)} minutes.${stderrMsg}`;

      const id = `af:${state.project}:${key ?? cardKey}:attach_failed`;
      const createdAt = new Date(state.firstFailedAt ?? now).toISOString();
      const updatedAt = new Date(state.lastFailedAt ?? now).toISOString();

      items.push({
        id,
        kind: "attach_failed",
        status: "open",
        priority: "high",
        notify: "failure",
        title,
        body,
        projectId: state.project,
        sessionId: null,
        threadId: null,
        itemId: null,
        requestId: card?.request_id ?? null,
        issue: null,
        pr: null,
        automationRunId: null,
        attempts: state.consecutiveFastExits,
        createdAt,
        updatedAt,
        resolvedAt: null,
        resolution: {
          af: {
            op: "retry_attach",
            endpoint: "/api/af/act",
            project: state.project,
            cardKey: key ?? cardKey,
            ...(card?.run ? { run: card.run } : {}),
            lastExitCode: state.lastExitCode ?? null,
            lastStderrTail: state.lastStderrTail ?? null,
          },
        },
      });
    }

    return items;
  }
}

export function getAttachFailedInboxItems(loop: AfAttachLoop, query?: ListInboxQuery): InboxItem[] {
  return loop.getAttachFailedInboxItems(query);
}
