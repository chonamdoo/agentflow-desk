import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, unlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { InboxItem, RunnerEvent, Session } from "@codeden/contracts";
import { readScopeStatus } from "@codeden/providers";
import type { McpTokenStore } from "../mcp/tokens";
import { errorMessage } from "../services/errors";
import { type RunnerPort, runnerErrorCode } from "../services/runner-port";
import type { SessionLauncher } from "../services/sessions/launcher";
import type { SessionRepo } from "../services/sessions/repo";
import type { AfInvoker } from "./invoke";
import type { ProjectionCardRecord, ProjectionDb } from "./projection-db";
import { resolveLockedAfPath } from "./tools";

export interface AfAttachLoopDeps {
  readonly invoker: AfInvoker;
  readonly db: ProjectionDb;
  readonly runner: RunnerPort;
  readonly tokens: McpTokenStore;
  readonly launcher: Pick<SessionLauncher, "sessionOptions">;
  readonly repo?: SessionRepo;
  readonly stateRoot?: string;
  readonly log?: (message: string) => void;
}

export interface AfAttachLoopOptions {
  readonly pollIntervalMs?: number;
  readonly fastExitThresholdMs?: number;
  readonly maxFastExits?: number;
  readonly backoffMs?: number;
  readonly lockedAfPath?: string;
  readonly statusDir?: string;
}

export interface WorkerExitInfo {
  readonly exitCode?: number | null;
  readonly stderrTail?: string;
  readonly durationMs?: number;
  readonly exitedAt?: number;
}

export interface CardBackoffState {
  readonly compositeKey: string;
  readonly project: string;
  readonly cardKey: string;
  readonly run?: string;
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

interface CardIdentity {
  readonly project: string;
  readonly cardKey: string;
  readonly run?: string;
}

export class AfAttachLoop {
  private timer: NodeJS.Timeout | undefined;
  private cachedHostId: string | null = null;
  private tickInFlight = false;
  private readonly backoffStates = new Map<string, CardBackoffState>();
  private readonly inFlightLaunches = new Set<string>();
  private readonly sessionToCardMap = new Map<string, string>();
  private readonly cardToSessionMap = new Map<string, string>();
  private readonly sessionStartTimes = new Map<string, number>();
  private readonly sessionStatusFiles = new Map<string, string>();
  private readonly sessionTokens = new Map<string, string>();
  private readonly processedExitsForSession = new Set<string>();
  private readonly cardDetails = new Map<string, CardIdentity>();
  private readonly statusDir: string;

  constructor(
    readonly deps: AfAttachLoopDeps,
    readonly options: AfAttachLoopOptions = {},
  ) {
    this.statusDir = options.statusDir ?? join(tmpdir(), `af-attach-${randomUUID().slice(0, 8)}`);
    mkdirSync(this.statusDir, { recursive: true, mode: 0o700 });
  }

  start(): void {
    if (this.timer) return;
    this.timer = setInterval(() => {
      void this.tick().catch(() => undefined);
    }, this.options.pollIntervalMs ?? 5_000);
    this.timer.unref?.();
  }

  stop(): void {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = undefined;
    }
  }

  isBackedOff(compositeKey: string, now = Date.now()): boolean {
    const state = this.backoffStates.get(compositeKey);
    if (!state?.backoffUntil) return false;
    return now < state.backoffUntil;
  }

  resetBackoff(project: string, cardKey: string): void {
    const compositeKey = `${project}:${cardKey}`;
    this.backoffStates.delete(compositeKey);
  }

  getBackoffStates(): CardBackoffState[] {
    return Array.from(this.backoffStates.values());
  }

  async tick(): Promise<AttachTickResult> {
    if (this.tickInFlight) {
      return { attachedCardKeys: [], skippedCardKeys: [], backedOffCardKeys: [] };
    }
    this.tickInFlight = true;
    try {
      return await this.doTick();
    } finally {
      this.tickInFlight = false;
    }
  }

  private async doTick(): Promise<AttachTickResult> {
    const attachedCardKeys: string[] = [];
    const skippedCardKeys: string[] = [];
    const backedOffCardKeys: string[] = [];

    if (!this.cachedHostId) {
      const res = await this.deps.invoker.af({
        argv: ["host", "id"],
        kind: "read",
        cwd: tmpdir(),
      });
      this.cachedHostId = res.stdout.trim();
    }
    const localHostId = this.cachedHostId;

    const hostedSessions = await this.getHostedSessionIds();
    if (!hostedSessions) {
      return { attachedCardKeys, skippedCardKeys, backedOffCardKeys };
    }

    for (const [key, state] of this.backoffStates.entries()) {
      const card = this.deps.db.getCard(state.project, state.cardKey);
      if (card?.card_state !== "IDLE" || card.host !== localHostId) {
        this.backoffStates.delete(key);
      }
    }

    const allCards = this.deps.db.getCards();
    const idleLocalCards = allCards.filter(
      (c) => c.card_state === "IDLE" && c.host === localHostId,
    );

    const lockedAfPath = await this.resolveAfPath();
    if (!lockedAfPath) {
      return { attachedCardKeys, skippedCardKeys, backedOffCardKeys };
    }

    const now = Date.now();

    for (const card of idleLocalCards) {
      const compositeKey = `${card.project}:${card.key}`;
      this.cardDetails.set(compositeKey, {
        project: card.project,
        cardKey: card.key,
        run: card.run ?? undefined,
      });

      if (this.inFlightLaunches.has(compositeKey)) {
        skippedCardKeys.push(compositeKey);
        continue;
      }

      if (this.isBackedOff(compositeKey, now)) {
        backedOffCardKeys.push(compositeKey);
        continue;
      }

      if (this.isWorkerLive(card, compositeKey, hostedSessions)) {
        skippedCardKeys.push(compositeKey);
        continue;
      }

      const runRecord = card.run ? this.deps.db.getRun(card.project, card.run) : null;
      const worktree = runRecord?.row?.worktree;
      if (!worktree || typeof worktree !== "string" || !existsSync(worktree)) {
        skippedCardKeys.push(compositeKey);
        continue;
      }

      this.inFlightLaunches.add(compositeKey);
      try {
        const attached = await this.launchWorkerForCard(
          card,
          compositeKey,
          worktree,
          runRecord,
          lockedAfPath,
        );
        if (attached) {
          attachedCardKeys.push(compositeKey);
        } else {
          skippedCardKeys.push(compositeKey);
        }
      } finally {
        this.inFlightLaunches.delete(compositeKey);
      }
    }

    return { attachedCardKeys, skippedCardKeys, backedOffCardKeys };
  }

  private isWorkerLive(
    card: ProjectionCardRecord,
    compositeKey: string,
    hostedSessions: Set<string>,
  ): boolean {
    const currentSessionId = this.cardToSessionMap.get(compositeKey);
    if (currentSessionId) {
      if (hostedSessions.has(currentSessionId)) {
        return true;
      }
      if (this.deps.repo) {
        const s = this.deps.repo.find(currentSessionId)?.session;
        if (s && (s.status === "running" || s.status === "starting" || s.status === "idle")) {
          return true;
        }
      }
    }

    if (this.deps.repo) {
      const allSessions = this.deps.repo.list();
      const match = allSessions.find(
        (s) =>
          s.workKey === card.key &&
          (s.status === "running" ||
            s.status === "starting" ||
            s.status === "idle" ||
            hostedSessions.has(s.id)),
      );
      if (match) return true;
    }

    return false;
  }

  private async launchWorkerForCard(
    card: ProjectionCardRecord,
    compositeKey: string,
    worktree: string,
    runRecord: { row: Record<string, unknown> } | null,
    lockedAfPath: string,
  ): Promise<boolean> {
    const sessionId = randomUUID();
    const runId = card.run ?? undefined;
    const statusFile = join(
      this.statusDir,
      `scope-${this.sanitize(card.project)}-${this.sanitize(runId ?? card.key)}-${sessionId}.json`,
    );

    const rawAttempt = runRecord?.row?.attempt;
    let attemptNum = 1;
    if (typeof rawAttempt === "number") {
      attemptNum = rawAttempt;
    } else if (rawAttempt && typeof rawAttempt === "object" && "n" in rawAttempt) {
      const nVal = Number((rawAttempt as { n: unknown }).n);
      if (!Number.isNaN(nVal) && nVal >= 1) attemptNum = nVal;
    } else if (typeof rawAttempt === "string") {
      const parsed = Number(rawAttempt);
      if (!Number.isNaN(parsed) && parsed >= 1) attemptNum = parsed;
    }

    let taskStr = card.key;
    if (typeof runRecord?.row?.task === "string") {
      taskStr = runRecord.row.task;
    } else if (
      rawAttempt &&
      typeof rawAttempt === "object" &&
      "task" in rawAttempt &&
      typeof (rawAttempt as { task: unknown }).task === "string"
    ) {
      taskStr = (rawAttempt as { task: string }).task;
    }

    const afScope = {
      run: (runId ?? card.key) as string,
      task: taskStr,
      attempt: attemptNum,
      statusFile,
      afPath: lockedAfPath,
    };

    const rawProvider = runRecord?.row?.provider ?? card.provider;
    const providerId = typeof rawProvider === "string" && rawProvider ? rawProvider : "claude";
    const nowIso = new Date().toISOString();

    const session: Session = {
      id: sessionId,
      role: "agent",
      startedBy: { kind: "user" },
      purpose: card.title ?? card.key,
      workKey: card.key,
      scope: { projectId: card.project },
      progress: null,
      parentSessionId: null,
      issue: null,
      pr: null,
      automationRunId: null,
      endedAt: null,
      status: "starting",
      cwd: worktree,
      worktreePath: worktree,
      branch: null,
      baseBranch: null,
      projectId: card.project,
      provider: providerId,
      model: typeof runRecord?.row?.model === "string" ? runRecord.row.model : null,
      effort: null,
      autonomy: "full",
      planMode: false,
      resumeToken: null,
      runnerId: this.deps.runner.runnerId() ?? null,
      rootThreadId: sessionId,
      title: card.title ?? card.key,
      af_run: afScope.run,
      afScope,
      createdAt: nowIso,
      updatedAt: nowIso,
    };

    const token = this.deps.tokens.mint({
      role: session.role,
      sessionId: session.id,
      projectId: session.projectId,
    });

    this.sessionToCardMap.set(sessionId, compositeKey);
    this.cardToSessionMap.set(compositeKey, sessionId);
    this.sessionStartTimes.set(sessionId, Date.now());
    this.sessionStatusFiles.set(sessionId, statusFile);
    this.sessionTokens.set(sessionId, token);

    const options = this.deps.launcher.sessionOptions(session, token);

    try {
      await this.deps.runner.request(
        {
          name: "session.start",
          sessionId: session.id,
          providerId: session.provider,
          options,
          input: undefined,
        },
        60_000,
      );
      return true;
    } catch (error) {
      const code = runnerErrorCode(error);
      const scopeStatus = existsSync(statusFile) ? readScopeStatus(statusFile) : null;
      const isRefused = code === "scope_refused" || scopeStatus?.scope === "refused";

      if (isRefused) {
        this.cleanupSession(sessionId, compositeKey, token, statusFile);
        return false;
      }

      const isTransient =
        code === "runner_unavailable" ||
        code === "request_timeout" ||
        code === "runner_disconnected" ||
        code === "session_exists";
      if (isTransient) {
        if (code === "session_exists") {
          this.deps.tokens.revoke(token);
        } else {
          this.cleanupSession(sessionId, compositeKey, token, statusFile);
        }
        return false;
      }

      this.cleanupSession(sessionId, compositeKey, token, statusFile);
      if (!this.processedExitsForSession.has(sessionId)) {
        this.processedExitsForSession.add(sessionId);
        const errObj = error as { exitCode?: number; stderr?: string } | undefined;
        const exitCode = typeof errObj?.exitCode === "number" ? errObj.exitCode : 1;
        const stderrTail = typeof errObj?.stderr === "string" ? errObj.stderr : errorMessage(error);
        this.recordWorkerExit(compositeKey, sessionId, {
          exitCode,
          stderrTail,
          durationMs: 0,
          exitedAt: Date.now(),
        });
      }
      return false;
    }
  }

  handleProcessEvent(event: RunnerEvent): void {
    if (event.kind !== "session.process") return;
    if (event.state !== "exited" && event.state !== "crashed") return;

    const compositeKey = this.sessionToCardMap.get(event.sessionId);
    if (!compositeKey) return;

    const statusFile = this.sessionStatusFiles.get(event.sessionId);
    const scopeStatus = statusFile && existsSync(statusFile) ? readScopeStatus(statusFile) : null;
    const isRefused = scopeStatus?.scope === "refused";
    const isStoppedOrRunnerExit = event.reason === "stopped" || event.reason === "runner_exit";

    if (
      !isRefused &&
      !isStoppedOrRunnerExit &&
      !this.processedExitsForSession.has(event.sessionId)
    ) {
      this.processedExitsForSession.add(event.sessionId);
      const startTime = this.sessionStartTimes.get(event.sessionId);
      const durationMs = startTime ? Math.max(0, Date.now() - startTime) : 0;
      if (durationMs <= (this.options.fastExitThresholdMs ?? 10_000)) {
        this.recordWorkerExit(compositeKey, event.sessionId, {
          exitCode: event.exitCode ?? (event.state === "crashed" ? 1 : 0),
          stderrTail: event.error?.message ?? "",
          durationMs,
          exitedAt: Date.now(),
        });
      } else {
        this.backoffStates.delete(compositeKey);
      }
    }

    if (this.cardToSessionMap.get(compositeKey) === event.sessionId) {
      this.cardToSessionMap.delete(compositeKey);
    }
    this.sessionToCardMap.delete(event.sessionId);
    this.sessionStartTimes.delete(event.sessionId);
    this.sessionStatusFiles.delete(event.sessionId);
    const token = this.sessionTokens.get(event.sessionId);
    if (token) {
      this.deps.tokens.revoke(token);
      this.sessionTokens.delete(event.sessionId);
    }
    if (statusFile && existsSync(statusFile)) {
      try {
        unlinkSync(statusFile);
      } catch {}
    }
  }

  private recordWorkerExit(compositeKey: string, _sessionId: string, info: WorkerExitInfo): void {
    const existing = this.backoffStates.get(compositeKey);
    const consecutiveFastExits = (existing?.consecutiveFastExits ?? 0) + 1;
    const maxFastExits = this.options.maxFastExits ?? 3;
    const backoffMs = this.options.backoffMs ?? 300_000;
    const now = Date.now();
    const shouldBackoff = consecutiveFastExits >= maxFastExits;
    const backoffUntil = shouldBackoff ? now + backoffMs : undefined;

    const cardInfo = this.cardDetails.get(compositeKey);
    const project = cardInfo?.project ?? existing?.project ?? "";
    const cardKey = cardInfo?.cardKey ?? existing?.cardKey ?? "";
    const run = cardInfo?.run ?? existing?.run;

    const newState: CardBackoffState = {
      compositeKey,
      project,
      cardKey,
      run,
      consecutiveFastExits,
      lastExitCode: info.exitCode ?? 1,
      lastStderrTail: info.stderrTail ?? "",
      backoffUntil,
      lastStartedAt: existing?.lastStartedAt ?? now,
      firstFailedAt: existing?.firstFailedAt ?? now,
      lastFailedAt: now,
    };
    this.backoffStates.set(compositeKey, newState);
  }

  private cleanupSession(
    sessionId: string,
    compositeKey: string,
    token?: string,
    statusFile?: string,
  ): void {
    if (this.cardToSessionMap.get(compositeKey) === sessionId) {
      this.cardToSessionMap.delete(compositeKey);
    }
    this.sessionToCardMap.delete(sessionId);
    this.sessionStartTimes.delete(sessionId);
    this.sessionStatusFiles.delete(sessionId);
    if (token) {
      this.deps.tokens.revoke(token);
      this.sessionTokens.delete(sessionId);
    }
    if (statusFile && existsSync(statusFile)) {
      try {
        unlinkSync(statusFile);
      } catch {}
    }
  }

  private async getHostedSessionIds(): Promise<Set<string> | null> {
    try {
      const status = await this.deps.runner.request({ name: "runner.status" }, 10_000);
      return new Set(status.sessions.map((s) => s.sessionId));
    } catch (error) {
      this.deps.log?.(`attach loop: runner status failed: ${errorMessage(error)}`);
      return null;
    }
  }

  private async resolveAfPath(): Promise<string | null> {
    if (this.options.lockedAfPath) return this.options.lockedAfPath;
    try {
      const stateRoot = this.deps.stateRoot ?? (await this.deps.invoker.resolveStateRoot());
      if (!stateRoot) return null;
      return resolveLockedAfPath(stateRoot, {
        isLoginShellApplied: () => true,
      });
    } catch {
      return null;
    }
  }

  private sanitize(segment: string): string {
    return segment.replace(/[^a-zA-Z0-9_-]/g, "_");
  }
}

export function getAttachFailedInboxItems(
  loop: AfAttachLoop,
  db: ProjectionDb,
  localHostId?: string,
  now = Date.now(),
): InboxItem[] {
  const items: InboxItem[] = [];
  for (const state of loop.getBackoffStates()) {
    if (!state.backoffUntil || now >= state.backoffUntil) {
      continue;
    }
    const card = db.getCard(state.project, state.cardKey);
    if (card?.card_state !== "IDLE") {
      continue;
    }
    if (localHostId && card.host !== localHostId) {
      continue;
    }
    const id = `af:${state.project}:${state.cardKey}:attach_failed`;
    const title = `Attach failed for ${card.title ?? state.cardKey}`;
    const stderrText = state.lastStderrTail ? ` Stderr: ${state.lastStderrTail}` : "";
    const body =
      `Card ${state.cardKey} failed to attach ${state.consecutiveFastExits} consecutive times: exit code ${state.lastExitCode ?? "unknown"}.${stderrText}`.trim();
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
      requestId: null,
      issue: null,
      pr: null,
      automationRunId: null,
      attempts: state.consecutiveFastExits,
      createdAt: new Date(state.firstFailedAt ?? now).toISOString(),
      updatedAt: new Date(state.lastFailedAt ?? now).toISOString(),
      resolvedAt: null,
      resolution: {
        af: {
          project: state.project,
          cardKey: state.cardKey,
          ...(state.run ? { run: state.run } : {}),
          exitCode: state.lastExitCode ?? null,
          stderrTail: state.lastStderrTail ?? "",
          backoffUntil: state.backoffUntil,
        },
      },
    });
  }
  return items;
}
