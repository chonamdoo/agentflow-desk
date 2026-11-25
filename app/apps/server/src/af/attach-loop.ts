import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, rmSync, unlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type {
  AfAttachBackoffSettings,
  AutonomyLevel,
  InboxItem,
  ReasoningEffort,
  RunnerEvent,
  Session,
} from "@codeden/contracts";
import { readScopeStatus } from "@codeden/providers";
import type { McpTokenStore } from "../mcp/tokens";
import { errorMessage } from "../services/errors";
import { type RunnerPort, runnerErrorCode } from "../services/runner-port";
import {
  isAfScopeSupportedProvider,
  type SessionLauncher,
  unsupportedAfScopeMessage,
} from "../services/sessions/launcher";
import type { SessionRepo, StoredStartMeta } from "../services/sessions/repo";
import type { AfInvoker } from "./invoke";
import type { ProjectionCardRecord, ProjectionDb } from "./projection-db";
import { isLoginShellPathApplied, resolveLockedAfPath } from "./tools";

export interface AfAttachLoopDeps {
  readonly invoker: AfInvoker;
  readonly db: ProjectionDb;
  readonly runner: RunnerPort;
  readonly tokens: McpTokenStore;
  readonly launcher: Pick<SessionLauncher, "sessionOptions">;
  readonly repo?: SessionRepo;
  readonly stateRoot?: string;
  readonly getHostId?: () => string;
  readonly isProjectionReady?: () => boolean;
  readonly getBackoffSettings?: () => Partial<AfAttachBackoffSettings> | undefined;
  readonly onBackoffChanged?: () => void;
  readonly log?: (message: string) => void;
}

export interface AfAttachLoopOptions {
  readonly pollIntervalMs?: number;
  readonly fastExitThresholdMs?: number;
  readonly maxFastExits?: number;
  readonly backoffMs?: number;
  readonly lockedAfPath?: string;
  readonly statusDir?: string;
  readonly isLoginShellApplied?: () => boolean;
  readonly allowFakeAfScope?: boolean;
  readonly sessionOptionsBackoffBaseMs?: number;
  readonly sessionOptionsBackoffMaxMs?: number;
  readonly sessionOptionsMaxRetries?: number;
  readonly now?: () => number;
}

interface WorkerExitInfo {
  readonly exitCode?: number | null;
  readonly stderrTail?: string;
  readonly exitedAt: number;
  readonly workerMonotonicMs?: number;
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

export interface ScopeRefusalRecord {
  readonly compositeKey: string;
  readonly project: string;
  readonly cardKey: string;
  readonly run: string;
  readonly provider: string;
  readonly code: "unsupported";
  readonly message: string;
  readonly at: number;
}

interface CardIdentity {
  readonly project: string;
  readonly cardKey: string;
  readonly run?: string;
}

interface SessionOptionsFailureState {
  readonly compositeKey: string;
  readonly run: string;
  readonly consecutiveFailures: number;
  readonly nextRetryAt: number;
  readonly permanent: boolean;
  readonly lastError: string;
}

const DEFAULT_SESSION_OPTIONS_BACKOFF_BASE_MS = 5_000;
const DEFAULT_SESSION_OPTIONS_BACKOFF_MAX_MS = 300_000;
const DEFAULT_SESSION_OPTIONS_MAX_RETRIES = 5;

export interface ListInboxQuery {
  readonly status?: string | string[];
  readonly projectId?: string | null;
  readonly sessionId?: string | null;
}

function asStringArray(value: unknown): string[] | undefined {
  if (!Array.isArray(value) || value.length === 0) return undefined;
  return value.every((item) => typeof item === "string" && item.length > 0) ? value : undefined;
}

function resolveCardProvider(
  card: ProjectionCardRecord,
  runRecord: { row: Record<string, unknown> } | null,
): string {
  const fromRun = runRecord?.row?.provider;
  if (typeof fromRun === "string" && fromRun.trim().length > 0) return fromRun.trim();
  if (typeof card.provider === "string" && card.provider.trim().length > 0) {
    return card.provider.trim();
  }
  return "claude";
}

function resolveCardExecArgs(
  db: ProjectionDb,
  card: ProjectionCardRecord,
  runRecord: { row: Record<string, unknown> } | null,
): string[] | undefined {
  const fromRun = asStringArray(runRecord?.row?.exec_args);
  if (fromRun) return fromRun;
  const boardMeta = db.getBoardMeta(card.project);
  const matchingReq = boardMeta?.requests?.find((r) => {
    const reqId =
      typeof r.request_id === "string" ? r.request_id : typeof r.id === "string" ? r.id : undefined;
    return (card.request_id && reqId === card.request_id) || (card.run && r.run === card.run);
  });
  const fromReq = asStringArray(matchingReq?.exec_args);
  if (fromReq) return fromReq;
  return asStringArray(card.exec_args);
}

function readFlagValue(
  execArgs: readonly string[],
  index: number,
  names: readonly string[],
): { value: string; nextIndex: number } | null {
  const token = execArgs[index];
  if (!token) return null;
  for (const name of names) {
    if (token === name) {
      const next = execArgs[index + 1];
      return next !== undefined ? { value: next, nextIndex: index + 1 } : null;
    }
    if (token.startsWith(`${name}=`)) {
      return { value: token.slice(name.length + 1), nextIndex: index };
    }
  }
  return null;
}

function unquoteTomlString(raw: string): string {
  const trimmed = raw.trim();
  if (
    trimmed.length >= 2 &&
    ((trimmed.startsWith('"') && trimmed.endsWith('"')) ||
      (trimmed.startsWith("'") && trimmed.endsWith("'")))
  ) {
    return trimmed.slice(1, -1);
  }
  return trimmed;
}

function deriveOptionsFromExecArgs(execArgs: readonly string[] | undefined): {
  model?: string;
  effort?: ReasoningEffort;
  autonomy?: AutonomyLevel;
} {
  if (!execArgs || execArgs.length === 0) return {};
  let model: string | undefined;
  let effort: ReasoningEffort | undefined;
  let autonomy: AutonomyLevel | undefined;
  let codexApproval: string | undefined;
  let codexSandbox: string | undefined;
  let codexNetworkAccess: boolean | undefined;
  const efforts = new Set<string>(["minimal", "low", "medium", "high", "xhigh", "max"]);

  for (let i = 0; i < execArgs.length; i += 1) {
    const modelArg = readFlagValue(execArgs, i, ["--model", "-m"]);
    if (modelArg) {
      model = modelArg.value;
      i = modelArg.nextIndex;
      continue;
    }
    const effortArg = readFlagValue(execArgs, i, ["--effort"]);
    if (effortArg) {
      if (efforts.has(effortArg.value)) effort = effortArg.value as ReasoningEffort;
      i = effortArg.nextIndex;
      continue;
    }
    const permArg = readFlagValue(execArgs, i, ["--permission-mode"]);
    if (permArg) {
      if (permArg.value === "acceptEdits") autonomy = "auto";
      else if (permArg.value === "bypassPermissions") autonomy = "full";
      else if (permArg.value === "default") autonomy = "supervised";
      i = permArg.nextIndex;
      continue;
    }
    const approvalArg = readFlagValue(execArgs, i, ["--ask-for-approval", "-a"]);
    if (approvalArg) {
      codexApproval = approvalArg.value;
      i = approvalArg.nextIndex;
      continue;
    }
    const sandboxArg = readFlagValue(execArgs, i, ["--sandbox", "-s"]);
    if (sandboxArg) {
      codexSandbox = sandboxArg.value;
      i = sandboxArg.nextIndex;
      continue;
    }
    const configArg = readFlagValue(execArgs, i, ["--config", "-c"]);
    if (configArg) {
      i = configArg.nextIndex;
      const kv = configArg.value;
      const eqIdx = kv.indexOf("=");
      if (eqIdx > 0) {
        const key = kv.slice(0, eqIdx).trim();
        const val = unquoteTomlString(kv.slice(eqIdx + 1));
        if (key === "model_reasoning_effort" && efforts.has(val)) {
          effort = val as ReasoningEffort;
        } else if (key === "sandbox_workspace_write.network_access") {
          if (val === "true") codexNetworkAccess = true;
          else if (val === "false") codexNetworkAccess = false;
        }
      }
    }
  }

  if (autonomy === undefined && (codexApproval !== undefined || codexSandbox !== undefined)) {
    if (codexSandbox === "read-only" || codexApproval === "never") {
      autonomy = "read_only";
    } else if (codexApproval === "untrusted") {
      autonomy = "supervised";
    } else if (codexApproval === "on-request" || codexSandbox === "workspace-write") {
      autonomy = codexNetworkAccess ? "full" : "auto";
    }
  }

  return {
    ...(model ? { model } : {}),
    ...(effort ? { effort } : {}),
    ...(autonomy ? { autonomy } : {}),
  };
}

export class AfAttachLoop {
  private timer: NodeJS.Timeout | undefined;
  private cachedHostId: string | null = null;
  private readonly shutdown = new AbortController();
  private inFlightTick: Promise<AttachTickResult> | undefined;
  private readonly backoffStates = new Map<string, CardBackoffState>();
  private readonly sessionOptionsFailures = new Map<string, SessionOptionsFailureState>();
  private readonly scopeRefusals = new Map<string, ScopeRefusalRecord>();
  private readonly inFlightLaunches = new Set<string>();
  private readonly sessionToCardMap = new Map<string, string>();
  private readonly cardToSessionMap = new Map<string, string>();
  private readonly sessionStatusFiles = new Map<string, string>();
  private readonly workerStarts = new Map<string, { observedAt: number; monotonicMs?: number }>();
  private readonly sessionTokens = new Map<string, string>();
  private readonly cardDetails = new Map<string, CardIdentity>();
  private readonly statusDir: string;
  private readonly ownStatusDir: boolean;

  constructor(
    readonly deps: AfAttachLoopDeps,
    readonly options: AfAttachLoopOptions = {},
  ) {
    if (options.statusDir) {
      this.statusDir = options.statusDir;
      this.ownStatusDir = false;
      mkdirSync(this.statusDir, { recursive: true, mode: 0o700 });
    } else {
      this.statusDir = mkdtempSync(join(tmpdir(), "af-attach-"));
      this.ownStatusDir = true;
    }
  }

  start(): void {
    if (this.timer || this.shutdown.signal.aborted) return;
    this.timer = setInterval(() => {
      void this.tick().catch((err) => {
        this.deps.log?.(`attach loop: tick error: ${errorMessage(err)}`);
      });
    }, this.options.pollIntervalMs ?? 5_000);
    this.timer.unref?.();
  }

  async stop(): Promise<void> {
    this.shutdown.abort();
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = undefined;
    }
    await this.inFlightTick?.catch(() => {});
    this.removeUnusedStatusDir();
  }

  private removeUnusedStatusDir(): void {
    if (this.ownStatusDir && this.sessionStatusFiles.size === 0 && existsSync(this.statusDir)) {
      try {
        rmSync(this.statusDir, { recursive: true, force: true });
      } catch {}
    }
  }

  now(): number {
    return this.options.now ? this.options.now() : Date.now();
  }

  get localHostId(): string | null {
    return this.cachedHostId;
  }

  resolveBackoffSettings(): AfAttachBackoffSettings {
    const fromHost = this.deps.getBackoffSettings?.();
    return {
      fastExitThresholdMs:
        this.options.fastExitThresholdMs ?? fromHost?.fastExitThresholdMs ?? 10_000,
      maxFastExits: this.options.maxFastExits ?? fromHost?.maxFastExits ?? 3,
      backoffMs: this.options.backoffMs ?? fromHost?.backoffMs ?? 300_000,
    };
  }

  isBackoffEnabled(cfg = this.resolveBackoffSettings()): boolean {
    return (
      process.env.AFDESK_B_OFF !== "1" &&
      cfg.fastExitThresholdMs > 0 &&
      cfg.maxFastExits > 0 &&
      cfg.backoffMs > 0
    );
  }

  isBackedOff(compositeKey: string, currentTime = this.now()): boolean {
    if (!this.isBackoffEnabled()) return false;
    const state = this.backoffStates.get(compositeKey);
    if (!state?.backoffUntil) return false;
    return currentTime < state.backoffUntil;
  }

  resetBackoff(project: string, cardKey: string): void {
    const compositeKey = `${project}:${cardKey}`;
    this.deleteBackoffState(compositeKey);
  }

  getBackoffStates(): CardBackoffState[] {
    return Array.from(this.backoffStates.values());
  }

  getScopeRefusals(): ScopeRefusalRecord[] {
    return Array.from(this.scopeRefusals.values());
  }

  getSessionOptionsFailureStates(): SessionOptionsFailureState[] {
    return Array.from(this.sessionOptionsFailures.values());
  }

  private deleteBackoffState(compositeKey: string): void {
    const hadDeadline = this.backoffStates.get(compositeKey)?.backoffUntil !== undefined;
    this.backoffStates.delete(compositeKey);
    if (hadDeadline) this.deps.onBackoffChanged?.();
  }

  private clearExpiredBackoffDeadlines(now: number): void {
    let changed = false;
    for (const [key, state] of this.backoffStates) {
      if (state.backoffUntil !== undefined && state.backoffUntil <= now) {
        this.backoffStates.set(key, { ...state, backoffUntil: undefined });
        changed = true;
      }
    }
    if (changed) this.deps.onBackoffChanged?.();
  }

  async tick(): Promise<AttachTickResult> {
    if (this.inFlightTick || this.shutdown.signal.aborted) {
      return { attachedCardKeys: [], skippedCardKeys: [], backedOffCardKeys: [] };
    }
    this.clearExpiredBackoffDeadlines(this.now());
    if (this.deps.isProjectionReady?.() === false) {
      return { attachedCardKeys: [], skippedCardKeys: [], backedOffCardKeys: [] };
    }
    this.inFlightTick = this.doTick();
    try {
      return await this.inFlightTick;
    } finally {
      this.inFlightTick = undefined;
    }
  }

  private async doTick(): Promise<AttachTickResult> {
    const attachedCardKeys: string[] = [];
    const skippedCardKeys: string[] = [];
    const backedOffCardKeys: string[] = [];
    const localHostId = await this.resolveLocalHostId();
    if (!localHostId || this.shutdown.signal.aborted) {
      return { attachedCardKeys, skippedCardKeys, backedOffCardKeys };
    }

    const statusRequestedAt = this.now();
    const statusRequestedMonotonicMs = Number(process.hrtime.bigint()) / 1e6;
    const hostedSessions = await this.getHostedSessionIds();
    if (
      !hostedSessions ||
      this.shutdown.signal.aborted ||
      this.deps.isProjectionReady?.() === false
    ) {
      return { attachedCardKeys, skippedCardKeys, backedOffCardKeys };
    }

    const backoffSettings = this.resolveBackoffSettings();
    const backoffEnabled = this.isBackoffEnabled(backoffSettings);
    for (const [key, state] of this.backoffStates.entries()) {
      if (!backoffEnabled) {
        this.deleteBackoffState(key);
        continue;
      }
      const card = this.deps.db.getCard(state.project, state.cardKey);
      if (
        !card ||
        card.host !== localHostId ||
        (card.run ?? undefined) !== state.run ||
        (card.card_state !== "IDLE" && card.card_state !== "WORKING")
      ) {
        this.deleteBackoffState(key);
        continue;
      }
      const sessionId = this.cardToSessionMap.get(key);
      if (!sessionId || !hostedSessions.has(sessionId)) continue;
      const start = this.workerStarts.get(sessionId);
      const elapsed =
        start?.monotonicMs !== undefined
          ? statusRequestedMonotonicMs - start.monotonicMs
          : start && statusRequestedAt - start.observedAt;
      if (elapsed !== undefined && elapsed > backoffSettings.fastExitThresholdMs) {
        this.deleteBackoffState(key);
      }
    }

    for (const [key, refusal] of this.scopeRefusals.entries()) {
      const card = this.deps.db.getCard(refusal.project, refusal.cardKey);
      if (
        !card ||
        card.host !== localHostId ||
        card.card_state !== "IDLE" ||
        (card.run ?? undefined) !== refusal.run
      ) {
        this.scopeRefusals.delete(key);
      }
    }

    for (const [key, failure] of this.sessionOptionsFailures.entries()) {
      const [project, ...cardKeyParts] = key.split(":");
      const cardKey = cardKeyParts.join(":");
      const card = project ? this.deps.db.getCard(project, cardKey) : undefined;
      if (
        !card ||
        card.host !== localHostId ||
        card.card_state !== "IDLE" ||
        (card.run ?? undefined) !== failure.run
      ) {
        this.sessionOptionsFailures.delete(key);
      }
    }

    if (this.cardDetails.size > 1000) {
      for (const key of this.cardDetails.keys()) {
        if (!this.backoffStates.has(key) && !this.cardToSessionMap.has(key)) {
          this.cardDetails.delete(key);
        }
      }
    }
    const tools = await this.resolveAfTools();
    if (!tools) {
      return { attachedCardKeys, skippedCardKeys, backedOffCardKeys };
    }

    const idleLocalCards = this.deps.db
      .getCards()
      .filter((c) => c.card_state === "IDLE" && c.host === localHostId);
    const currentTime = this.now();

    for (const card of idleLocalCards) {
      if (this.shutdown.signal.aborted || this.deps.isProjectionReady?.() === false) break;
      const currentCard = this.deps.db.getCard(card.project, card.key);
      if (
        !currentCard ||
        currentCard.run !== card.run ||
        currentCard.card_state !== "IDLE" ||
        currentCard.host !== localHostId
      ) {
        continue;
      }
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

      if (this.isBackedOff(compositeKey, currentTime)) {
        backedOffCardKeys.push(compositeKey);
        continue;
      }

      if (this.isSessionOptionsBackedOff(compositeKey, currentCard.run ?? undefined, currentTime)) {
        backedOffCardKeys.push(compositeKey);
        continue;
      }

      if (this.isLiveWorkerPresent(currentCard, compositeKey, hostedSessions)) {
        skippedCardKeys.push(compositeKey);
        continue;
      }

      if (!currentCard.run) {
        skippedCardKeys.push(compositeKey);
        continue;
      }

      const runRecord = this.deps.db.getRun(card.project, currentCard.run);
      const worktree = runRecord?.row?.worktree;
      if (!worktree || typeof worktree !== "string" || !existsSync(worktree)) {
        skippedCardKeys.push(compositeKey);
        continue;
      }

      this.inFlightLaunches.add(compositeKey);
      try {
        const attached = await this.launchWorkerForCard(
          currentCard,
          compositeKey,
          worktree,
          runRecord,
          tools,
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

  private async resolveLocalHostId(): Promise<string | null> {
    if (this.deps.getHostId) return this.deps.getHostId() || null;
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
    } catch (err) {
      this.deps.log?.(`attach loop: failed to resolve host id: ${errorMessage(err)}`);
    }
    return null;
  }

  private isLiveWorkerPresent(
    card: ProjectionCardRecord,
    compositeKey: string,
    hostedSessions: Set<string>,
  ): boolean {
    if (this.inFlightLaunches.has(compositeKey)) {
      return true;
    }

    const currentSessionId = this.cardToSessionMap.get(compositeKey);
    if (currentSessionId) {
      if (hostedSessions.has(currentSessionId)) {
        return true;
      }
      this.cleanupSession(currentSessionId, compositeKey);
      if (this.deps.repo) {
        try {
          this.deps.repo.update(currentSessionId, (s) => ({
            ...s,
            status: "stopped",
            endedAt: new Date(this.now()).toISOString(),
          }));
        } catch {}
      }
    }

    if (this.deps.repo && card.run) {
      const allSessions = this.deps.repo.list();
      const match = allSessions.find(
        (s) => s.projectId === card.project && s.af_run === card.run && hostedSessions.has(s.id),
      );
      if (match) {
        this.cardToSessionMap.set(compositeKey, match.id);
        this.sessionToCardMap.set(match.id, compositeKey);
        if (match.afScope?.statusFile)
          this.sessionStatusFiles.set(match.id, match.afScope.statusFile);
        return true;
      }
    }

    return false;
  }

  private async launchWorkerForCard(
    card: ProjectionCardRecord,
    compositeKey: string,
    worktree: string,
    runRecord: { row: Record<string, unknown> } | null,
    tools: { afPath: string; stateRoot: string },
  ): Promise<boolean> {
    const runId = typeof card.run === "string" && card.run.length > 0 ? card.run : undefined;
    if (!runId) return false;
    const providerId = resolveCardProvider(card, runRecord);
    if (
      !isAfScopeSupportedProvider(providerId, { allowFakeAfScope: this.options.allowFakeAfScope })
    ) {
      const message = unsupportedAfScopeMessage(providerId);
      this.scopeRefusals.set(compositeKey, {
        compositeKey,
        project: card.project,
        cardKey: card.key,
        run: runId,
        provider: providerId,
        code: "unsupported",
        message,
        at: this.now(),
      });
      this.deps.log?.(
        `attach loop: refused scoped worker for ${compositeKey} (run ${runId}): ${message}`,
      );
      return false;
    }
    this.scopeRefusals.delete(compositeKey);
    const sessionId = randomUUID();
    const statusFile = join(
      this.statusDir,
      `scope-${this.sanitize(card.project)}-${this.sanitize(runId)}-${sessionId}.json`,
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

    let taskStr: string | undefined;
    if (typeof runRecord?.row?.task === "string" && runRecord.row.task.length > 0) {
      taskStr = runRecord.row.task;
    } else if (
      rawAttempt &&
      typeof rawAttempt === "object" &&
      "task" in rawAttempt &&
      typeof (rawAttempt as { task: unknown }).task === "string" &&
      (rawAttempt as { task: string }).task.length > 0
    ) {
      taskStr = (rawAttempt as { task: string }).task;
    }

    const execArgs = resolveCardExecArgs(this.deps.db, card, runRecord);
    const derived = deriveOptionsFromExecArgs(execArgs);

    const afScope = {
      run: runId,
      ...(taskStr !== undefined ? { task: taskStr } : {}),
      attempt: attemptNum,
      statusFile,
      afPath: tools.afPath,
      ...(execArgs && execArgs.length > 0 ? { execArgs } : {}),
    };

    const nowIso = new Date(this.now()).toISOString();
    const rowModel = typeof runRecord?.row?.model === "string" ? runRecord.row.model : null;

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
      model: derived.model ?? rowModel,
      effort: derived.effort ?? null,
      autonomy: derived.autonomy ?? "supervised",
      planMode: false,
      resumeToken: null,
      runnerId: this.deps.runner.runnerId() ?? null,
      rootThreadId: null,
      title: card.title ?? card.key,
      af_run: afScope.run,
      afScope,
      createdAt: nowIso,
      updatedAt: nowIso,
    };

    const startMeta: StoredStartMeta = {
      workspaceMode: "existing",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
      af_run: afScope.run,
      afScope,
    };

    const token = this.deps.tokens.mint({
      role: session.role,
      sessionId: session.id,
      projectId: session.projectId,
    });

    let options: ReturnType<SessionLauncher["sessionOptions"]>;
    try {
      options = this.deps.launcher.sessionOptions(session, token, tools.stateRoot);
    } catch (error) {
      this.deps.tokens.revoke(token);
      const errMsg = errorMessage(error);
      this.recordSessionOptionsFailure(compositeKey, runId, errMsg);
      this.deps.log?.(`attach loop: refused session options for ${compositeKey}: ${errMsg}`);
      return false;
    }

    this.sessionOptionsFailures.delete(compositeKey);

    if (this.deps.repo) {
      try {
        this.deps.repo.create(session, startMeta);
      } catch (err) {
        this.deps.log?.(`attach loop: repo.create failed: ${errorMessage(err)}`);
      }
    }

    this.sessionToCardMap.set(sessionId, compositeKey);
    this.cardToSessionMap.set(compositeKey, sessionId);
    this.sessionStatusFiles.set(sessionId, statusFile);
    this.sessionTokens.set(sessionId, token);

    try {
      const result = await this.deps.runner.request(
        {
          name: "session.start",
          sessionId: session.id,
          providerId: session.provider,
          options,
          input: {
            text: "Resume work on the existing run in this worktree using the agent-flow entry skill. Start with `af status` and follow the current run's instructions.",
            attachments: [],
          },
        },
        60_000,
      );
      if (this.deps.repo) {
        try {
          this.deps.repo.update(session.id, (s) => ({
            ...s,
            status: s.status === "starting" ? "idle" : s.status,
            resumeToken: result.resumeToken ?? s.resumeToken,
            runnerId: this.deps.runner.runnerId() ?? s.runnerId,
          }));
        } catch {}
      }
      return true;
    } catch (error) {
      const code = runnerErrorCode(error);
      const trackedStatusFile = this.sessionStatusFiles.get(sessionId);
      const scopeStatus = trackedStatusFile ? readScopeStatus(trackedStatusFile) : null;
      const isRefused = code === "scope_refused" || scopeStatus?.scope === "refused";

      if (isRefused) {
        if (this.deps.repo) {
          try {
            this.deps.repo.update(session.id, (s) => ({
              ...s,
              status: "stopped",
              endedAt: new Date(this.now()).toISOString(),
            }));
          } catch {}
        }
        this.cleanupSession(sessionId, compositeKey, statusFile);
        return false;
      }

      if (code === "session_exists") {
        this.deps.tokens.revoke(token);
        this.sessionTokens.delete(sessionId);
        this.cardToSessionMap.delete(compositeKey);
        this.sessionToCardMap.delete(sessionId);
        this.sessionStatusFiles.delete(sessionId);
        this.workerStarts.delete(sessionId);
        if (existsSync(statusFile)) {
          try {
            unlinkSync(statusFile);
          } catch {}
        }
        return false;
      }

      if (code === "timeout") {
        return false;
      }

      if (code === "runner_unavailable" || code === "runner_disconnected" || code === "draining") {
        if (this.shutdown.signal.aborted) return false;
        if (this.deps.repo) {
          try {
            this.deps.repo.update(session.id, (s) => ({
              ...s,
              status: "stopped",
              endedAt: new Date(this.now()).toISOString(),
            }));
          } catch {}
        }
        this.cleanupSession(sessionId, compositeKey, statusFile);
        return false;
      }

      if (this.deps.repo) {
        try {
          this.deps.repo.update(session.id, (s) => ({
            ...s,
            status: "stopped",
            endedAt: new Date(this.now()).toISOString(),
          }));
        } catch {}
      }
      const errObj = error as { exitCode?: number; stderr?: string } | undefined;
      this.recordScopedExit(sessionId, compositeKey, {
        exitCode: typeof errObj?.exitCode === "number" ? errObj.exitCode : 1,
        stderrTail: typeof errObj?.stderr === "string" ? errObj.stderr : errorMessage(error),
        exitedAt: this.now(),
        workerMonotonicMs: Number(process.hrtime.bigint()) / 1e6,
      });
      this.cleanupSession(sessionId, compositeKey, statusFile);
      return false;
    }
  }

  handleProcessEvent(event: RunnerEvent, observedAt = this.now()): void {
    if (event.kind !== "session.process") return;
    const compositeKey = this.sessionToCardMap.get(event.sessionId);
    if (!compositeKey) return;

    if (event.state === "worker_started") {
      const statusFile = this.sessionStatusFiles.get(event.sessionId);
      const status = statusFile ? readScopeStatus(statusFile) : null;
      if (
        status?.scope === "admitted" &&
        (event.workerMonotonicMs !== undefined || Math.floor(status.admittedAt) <= observedAt) &&
        !this.workerStarts.has(event.sessionId)
      ) {
        this.workerStarts.set(event.sessionId, {
          observedAt,
          monotonicMs: event.workerMonotonicMs,
        });
      }
      return;
    }
    if (event.state !== "exited" && event.state !== "crashed") return;

    const statusFile = this.sessionStatusFiles.get(event.sessionId);
    const isStoppedOrRunnerExit = event.reason === "stopped" || event.reason === "runner_exit";

    if (!isStoppedOrRunnerExit) {
      const stderrTail = event.error?.detail ?? event.error?.message ?? "";
      this.recordScopedExit(event.sessionId, compositeKey, {
        exitCode:
          event.exitCode === undefined ? (event.state === "crashed" ? 1 : 0) : event.exitCode,
        stderrTail,
        exitedAt: observedAt,
        workerMonotonicMs: event.workerMonotonicMs,
      });
    }

    this.cleanupSession(event.sessionId, compositeKey, statusFile);
  }

  private recordScopedExit(sessionId: string, compositeKey: string, info: WorkerExitInfo): void {
    const cfg = this.resolveBackoffSettings();
    if (!this.isBackoffEnabled(cfg)) {
      this.deleteBackoffState(compositeKey);
      return;
    }
    const start = this.workerStarts.get(sessionId);
    if (!start) return;
    const elapsed =
      start.monotonicMs === undefined
        ? info.exitedAt - start.observedAt
        : (info.workerMonotonicMs ?? NaN) - start.monotonicMs;
    if (!(elapsed >= 0)) return;
    if (elapsed > cfg.fastExitThresholdMs) {
      this.deleteBackoffState(compositeKey);
      return;
    }
    this.recordWorkerExit(compositeKey, info, cfg);
  }

  private recordWorkerExit(
    compositeKey: string,
    info: WorkerExitInfo,
    cfg: AfAttachBackoffSettings,
  ): void {
    const existing = this.backoffStates.get(compositeKey);
    const consecutiveFastExits = (existing?.consecutiveFastExits ?? 0) + 1;
    const { maxFastExits, backoffMs } = cfg;
    const currentTime = this.now();
    const shouldBackoff = consecutiveFastExits >= maxFastExits;
    const backoffUntil = shouldBackoff ? currentTime + backoffMs : undefined;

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
      lastExitCode: info.exitCode === undefined ? 1 : info.exitCode,
      lastStderrTail: info.stderrTail ?? "",
      backoffUntil,
      lastStartedAt: existing?.lastStartedAt ?? currentTime,
      firstFailedAt: existing?.firstFailedAt ?? currentTime,
      lastFailedAt: currentTime,
    };
    this.backoffStates.set(compositeKey, newState);
    if (shouldBackoff) this.deps.onBackoffChanged?.();
  }

  private cleanupSession(sessionId: string, compositeKey?: string, statusFile?: string): void {
    const key = compositeKey ?? this.sessionToCardMap.get(sessionId);
    if (key && this.cardToSessionMap.get(key) === sessionId) {
      this.cardToSessionMap.delete(key);
    }
    this.sessionToCardMap.delete(sessionId);
    const targetStatusFile = statusFile ?? this.sessionStatusFiles.get(sessionId);
    this.sessionStatusFiles.delete(sessionId);
    this.workerStarts.delete(sessionId);
    this.deps.tokens.revokeSession(sessionId);
    this.sessionTokens.delete(sessionId);
    if (targetStatusFile && existsSync(targetStatusFile)) {
      try {
        unlinkSync(targetStatusFile);
      } catch {}
    }
    if (this.shutdown.signal.aborted) this.removeUnusedStatusDir();
  }

  private async getHostedSessionIds(): Promise<Set<string> | null> {
    try {
      const status = await this.deps.runner.request({ name: "runner.status" }, 10_000);
      if (status.draining) return null;
      return new Set(status.sessions.map((s) => s.sessionId));
    } catch (error) {
      this.deps.log?.(`attach loop: runner status failed: ${errorMessage(error)}`);
      return null;
    }
  }

  private async resolveAfTools(): Promise<{ afPath: string; stateRoot: string } | null> {
    try {
      const stateRoot = this.deps.stateRoot ?? (await this.deps.invoker.resolveStateRoot());
      if (!stateRoot) return null;
      const isApplied = this.options.isLoginShellApplied ?? isLoginShellPathApplied;
      const afPath =
        this.options.lockedAfPath ??
        resolveLockedAfPath(stateRoot, { isLoginShellApplied: isApplied });
      return { afPath, stateRoot };
    } catch {
      return null;
    }
  }

  private isSessionOptionsBackedOff(
    compositeKey: string,
    runId: string | undefined,
    currentTime: number,
  ): boolean {
    const state = this.sessionOptionsFailures.get(compositeKey);
    if (!state || state.run !== runId) return false;
    return state.permanent || currentTime < state.nextRetryAt;
  }

  private recordSessionOptionsFailure(compositeKey: string, run: string, lastError: string): void {
    const prev = this.sessionOptionsFailures.get(compositeKey);
    const consecutiveFailures = prev && prev.run === run ? prev.consecutiveFailures + 1 : 1;
    const maxRetries = Math.max(
      1,
      this.options.sessionOptionsMaxRetries ?? DEFAULT_SESSION_OPTIONS_MAX_RETRIES,
    );
    const baseMs = Math.max(
      0,
      this.options.sessionOptionsBackoffBaseMs ?? DEFAULT_SESSION_OPTIONS_BACKOFF_BASE_MS,
    );
    const maxMs = Math.max(
      baseMs,
      this.options.sessionOptionsBackoffMaxMs ?? DEFAULT_SESSION_OPTIONS_BACKOFF_MAX_MS,
    );
    const permanent = consecutiveFailures >= maxRetries;
    const delayMs = permanent ? 0 : Math.min(maxMs, baseMs * 2 ** (consecutiveFailures - 1));
    this.sessionOptionsFailures.set(compositeKey, {
      compositeKey,
      run,
      consecutiveFailures,
      nextRetryAt: this.now() + delayMs,
      permanent,
      lastError,
    });
  }

  private sanitize(segment: string): string {
    return segment.replace(/[^a-zA-Z0-9_-]/g, "_");
  }
}

export function getAttachFailedInboxItems(
  loop: AfAttachLoop,
  db: ProjectionDb,
  localHostId = loop.localHostId,
  now?: number,
  query?: ListInboxQuery,
): InboxItem[] {
  if (!loop.isBackoffEnabled()) return [];
  const currentTime = now ?? loop.now();
  const items: InboxItem[] = [];

  for (const state of loop.getBackoffStates()) {
    if (!state.backoffUntil || currentTime >= state.backoffUntil) {
      continue;
    }
    if (query?.projectId && state.project !== query.projectId) {
      continue;
    }
    if (query?.sessionId) {
      continue;
    }
    if (query?.status) {
      const allowedStatuses = Array.isArray(query.status) ? query.status : [query.status];
      if (!allowedStatuses.includes("open")) {
        continue;
      }
    }

    const card = db.getCard(state.project, state.cardKey);
    if (card?.card_state !== "IDLE" || (card.run ?? undefined) !== state.run) {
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
      requestId: card.request_id ?? null,
      issue: null,
      pr: null,
      automationRunId: null,
      attempts: state.consecutiveFastExits,
      createdAt: new Date(state.firstFailedAt ?? currentTime).toISOString(),
      updatedAt: new Date(state.lastFailedAt ?? currentTime).toISOString(),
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
