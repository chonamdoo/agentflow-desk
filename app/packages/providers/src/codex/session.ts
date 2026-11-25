import type {
  AgentEvent,
  AutonomyLevel,
  ReasoningEffort,
  RuntimeResponse,
  SessionOptions,
  UserInput,
} from "@codeden/contracts";
import {
  type ProviderSession,
  ProviderSessionError,
  type SessionConfigChange,
  type WorkerStarted,
} from "../adapter";
import { ApprovalBroker } from "../approvals";
import { AsyncQueue } from "../async-queue";
import type { ResolvedCommand } from "../util/exec";
import { buildProviderEnv } from "../util/execution-envelope";
import { interruptWithDeadline } from "../util/interrupt";
import { explicitModel } from "../util/model";
import { readScopeStatus, scopedWorkerIsAlive } from "../util/scope";
import { handleServerRequest } from "./approvals";
import {
  codexConfigOverrides,
  codexEffort,
  codexPolicy,
  codexSandboxPolicy,
  toCodexInput,
} from "./config";
import { archiveThread, archiveThreadOnce, isThreadNotFound } from "./history";
import { CodexEventMapper } from "./mapper";
import { startAppServer } from "./process";
import type { ServerNotification } from "./protocol";
import type { Model, TurnStartParams } from "./protocol/v2";
import type { CodexRpc } from "./rpc";
import { openCodexThread, startTurn } from "./thread-open";
import { TurnStartWatch } from "./turn-start-watch";

export const DEFAULT_CODEX_IDLE_EVICT_MS = 2 * 60 * 1000;

export interface CodexSessionConfig {
  executable: ResolvedCommand;
  onWorkerStarted?: WorkerStarted;
  onModels?: (models: Model[]) => void;
  /** Reasoning efforts a model lists (from `model/list`), when known. */
  modelEfforts?: (model: string) => readonly ReasoningEffort[] | undefined;
  interruptTimeoutMs?: number;
  /** How long archiving the thread may take before the session moves on (`ARCHIVE_TIMEOUT_MS`). */
  archiveTimeoutMs?: number;
  /** How long `compact` waits for Codex to start its compaction turn (default 10 s). */
  turnStartTimeoutMs?: number;
  idleEvictTimeoutMs?: number;
}

/** Re-exported for callers that know it from here. */
export { codexEffort };

/**
 * A Codex session over `codex app-server` (§7.2): one app-server process and one thread per
 * session. If the process exits, the next `send()` restarts it and resumes the thread.
 *
 * The Codex apps list every thread in the user's Codex home as the user's own recents, so the
 * thread is archived whenever no turn of it runs: when a turn ends and when the session closes
 * (`./history`). Archiving unloads it, so the next `send()` unarchives and resumes it first,
 * whatever the archive answered: one that ran out of time may still have gone through. A
 * `turn/start` that finds the thread unloaded anyway reopens it and is tried once more. A
 * session whose agent spawned Codex sub-agents is only archived when it closes: unloading the
 * thread could cut off agents a later turn still talks to. A failed `turn/start` archives it
 * too, and so does an app-server that dies with the thread open (through a short-lived one).
 */
export class CodexSession implements ProviderSession {
  readonly events = new AsyncQueue<AgentEvent>();
  processExit: ProviderSession["processExit"];
  private readonly mapper: CodexEventMapper;
  private readonly broker: ApprovalBroker;
  private rpc: CodexRpc | undefined;
  private starting: Promise<CodexRpc> | undefined;
  private bootAbort: AbortController | undefined;
  private turnPending = false;
  private compacting = false;
  private idleTimer: ReturnType<typeof setTimeout> | undefined;
  private evictingRpc: CodexRpc | undefined;
  /** Model/effort changes from `configure`, applied on every following turn. */
  private nextTurn: SessionConfigChange = {};
  private autonomy: AutonomyLevel;
  private sandboxMismatchWarned = false;
  private closed = false;
  /** The model the thread started with (the user's Codex config when none was chosen). */
  private threadModel: string | undefined;
  private readonly filePaths = new Map<string, string[]>();
  /** The thread being archived (or archived) on `rpc` after its turn; true once archived. */
  private parked: { rpc: CodexRpc; archived: Promise<boolean> } | undefined;
  /** The app-server that has the thread open, if any. */
  private openedOn: CodexRpc | undefined;
  /** Root turns Codex starts (`turn/started` on the session's thread): `compact` waits on it. */
  private readonly rootTurns = new TurnStartWatch();

  constructor(
    private readonly opts: SessionOptions,
    private readonly config: CodexSessionConfig,
  ) {
    const emit = (event: AgentEvent) => {
      const rootTurnEnded =
        (event.type === "turn.completed" ||
          event.type === "turn.failed" ||
          event.type === "turn.interrupted") &&
        event.threadId === this.mapper.rootThreadId;
      if (rootTurnEnded) {
        this.turnPending = false;
        this.compacting = false;
        this.filePaths.clear();
      }
      this.events.push(event);
      if (rootTurnEnded) {
        this.park();
        this.scheduleIdleEvict();
      }
    };
    this.mapper = new CodexEventMapper(opts.sessionId, emit, {
      // An agent Stop cancelled before it ran started a turn after all: stop that too.
      stopTurn: (codexThreadId, turnId) => void this.stopSubagentTurn(codexThreadId, turnId),
    });
    this.mapper.codexThreadId = opts.resumeToken;
    this.broker = new ApprovalBroker(emit);
    this.autonomy = opts.autonomy;
  }

  /** Start the app-server and the thread. Called by the adapter before returning the session. */
  async start(): Promise<void> {
    this.events.push({ type: "thread.started", thread: { id: this.mapper.rootThreadId } });
    await this.ensureServer();
  }

  resumeToken(): string | undefined {
    return this.mapper.codexThreadId;
  }

  /** Model/effort applied from the next `turn/start` on (Codex takes both per turn). */
  async configure(change: SessionConfigChange): Promise<void> {
    this.nextTurn = { ...this.nextTurn, ...change };
  }

  /**
   * Autonomy from the next `turn/start` on, as approval-policy and sandbox overrides. A running
   * turn keeps the policy it started with (the app-server fixes it per turn).
   */
  async setAutonomy(level: AutonomyLevel): Promise<void> {
    this.autonomy = level;
    this.sandboxMismatchWarned = false;
  }

  hasLiveWorker(): boolean {
    return this.liveWorkerRpc() !== undefined;
  }

  get internalCounts(): { filePaths: number; openItems: number; hasRpc: boolean } {
    return {
      filePaths: this.filePaths.size,
      openItems: this.mapper.openItemCount,
      hasRpc: Boolean(this.rpc && !this.rpc.isClosed),
    };
  }

  async send(input: UserInput, options?: { requireLiveWorker: boolean }): Promise<void> {
    const liveRpc = options?.requireLiveWorker ? this.liveWorkerRpc() : undefined;
    if (options?.requireLiveWorker && !liveRpc) {
      throw new ProviderSessionError(
        "af_no_live_worker",
        "Cannot send queued message: af session has no live worker",
      );
    }
    if (this.closed) throw new ProviderSessionError("closed", "Session is closed");
    if (this.turnPending || this.mapper.currentTurnId) {
      throw new ProviderSessionError("turn_running", "A turn is already running");
    }
    this.clearIdleTimer();
    this.turnPending = true;
    try {
      const rpc = liveRpc ?? (await this.ensureServer());
      await this.unpark(rpc);
      const model = await this.turnModel(rpc);
      const inUse = model ?? explicitModel(this.opts.model) ?? this.threadModel;
      const effort = codexEffort(
        this.nextTurn.effort !== undefined ? (this.nextTurn.effort ?? undefined) : this.opts.effort,
        inUse ? this.config.modelEfforts?.(inUse) : undefined,
      );
      const clientUserMessageId = this.mapper.clientMessageId(input);
      const params: TurnStartParams = {
        threadId: this.threadId(),
        input: toCodexInput(input),
        ...(clientUserMessageId ? { clientUserMessageId } : {}),
        ...(effort ? { effort } : {}),
        ...(model !== undefined ? { model } : {}),
        ...this.policyOverride(),
      };
      const res = await startTurn(rpc, params, async () => {
        await this.openThread(rpc);
        return this.threadId();
      });
      this.mapper.beginTurn(res.turn.id);
    } catch (error) {
      this.turnPending = false;
      // No turn started (a failed start): the thread may be open again, so archive it.
      if (!this.mapper.currentTurnId) {
        this.park();
        this.scheduleIdleEvict();
      }
      throw error;
    }
  }

  /**
   * Compact the thread now (`thread/compact/start`): Codex runs it as a turn of its own, which
   * arrives as `turn/started`, a `contextCompaction` item and `turn/completed`. Resolves once that
   * turn has started; when Codex accepts the request but starts no turn in time, the session is
   * free again and it rejects, so a compaction that never came can't hold the session.
   */
  async compact(): Promise<void> {
    if (this.closed) throw new ProviderSessionError("closed", "Session is closed");
    if (this.turnPending || this.mapper.currentTurnId) {
      throw new ProviderSessionError("turn_running", "A turn is already running");
    }
    this.clearIdleTimer();
    this.turnPending = true;
    this.compacting = true;
    try {
      const rpc = await this.ensureServer();
      await this.unpark(rpc);
      const before = this.rootTurns.count;
      await rpc.request("thread/compact/start", { threadId: this.threadId() });
      const timeoutMs = this.config.turnStartTimeoutMs ?? 10_000;
      if (!(await this.rootTurns.startedSince(before, timeoutMs))) {
        throw new ProviderSessionError(
          "compact_failed",
          "Codex didn't start compacting the thread",
        );
      }
    } catch (error) {
      if (!this.mapper.currentTurnId) {
        this.turnPending = false;
        this.compacting = false;
        this.park();
        this.scheduleIdleEvict();
      }
      throw error;
    }
  }

  async steer(input: UserInput): Promise<void> {
    const turnId = this.mapper.currentTurnId;
    const rpc = this.rpc;
    if (!turnId || !rpc) throw new ProviderSessionError("no_turn", "No turn is running");
    this.clearIdleTimer();
    const clientUserMessageId = this.mapper.clientMessageId(input);
    try {
      await rpc.request("turn/steer", {
        threadId: this.threadId(),
        input: toCodexInput(input),
        expectedTurnId: turnId,
        ...(clientUserMessageId ? { clientUserMessageId } : {}),
      });
    } catch (error) {
      if (isThreadNotFound(error) && this.mapper.currentTurnId === turnId) {
        this.openedOn = undefined;
        this.parked = rpc.isClosed ? undefined : { rpc, archived: Promise.resolve(false) };
        this.broker.cancelAll();
        this.mapper.endAll({
          type: "failed",
          code: "thread_not_found",
          kind: "fatal",
          message: error instanceof Error ? error.message : "Codex thread not found",
        });
      }
      throw error;
    }
  }

  /**
   * Stop the running turn and every sub-agent: Stop means the whole session, so the agents it
   * spawned stop too, also once the session's own turn has ended. Running sub-agent turns are
   * interrupted; agents with no turn yet (a pending spawn) are cancelled, and a turn one of
   * them starts before the session's next turn is interrupted when it starts. Each turn that
   * app-server doesn't end in time (or never answers `turn/interrupt` for) is closed as
   * interrupted anyway; a deadline only closes that same turn, never later work.
   */
  async interrupt(): Promise<void> {
    const rpc = this.rpc;
    if (!rpc) return;
    const turnId = this.mapper.currentTurnId;
    const children = this.mapper.stopSubagents();
    if (!turnId && children.length === 0) return;
    this.broker.cancelAll();
    const stops = children.map((c) => this.stopSubagentTurn(c.codexThreadId, c.turnId));
    if (turnId) {
      if (this.mapper.isRetrying) {
        this.mapper.endTurn({ type: "interrupted" }, turnId);
      } else {
        stops.push(
          interruptWithDeadline(
            () => rpc.request("turn/interrupt", { threadId: this.threadId(), turnId }),
            this.interruptTimeoutMs(),
            () => {
              if (this.mapper.currentTurnId === turnId)
                this.mapper.endTurn({ type: "interrupted" }, turnId);
            },
          ),
        );
      }
    }
    await Promise.all(stops);
  }

  /** Interrupt one sub-agent turn, closing it at the deadline if it is still that turn. */
  private stopSubagentTurn(codexThreadId: string, turnId: string): Promise<void> {
    const rpc = this.rpc;
    if (!rpc) return Promise.resolve();
    return interruptWithDeadline(
      () => rpc.request("turn/interrupt", { threadId: codexThreadId, turnId }),
      this.interruptTimeoutMs(),
      () => this.mapper.endSubagentTurn(codexThreadId, turnId, { type: "interrupted" }),
    );
  }

  private interruptTimeoutMs(): number {
    return this.config.interruptTimeoutMs ?? 10_000;
  }

  async respond(requestId: string, response: RuntimeResponse): Promise<void> {
    this.broker.respond(requestId, response);
    if (this.canIdleEvict()) this.scheduleIdleEvict();
  }

  async close(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    this.clearIdleTimer();
    this.bootAbort?.abort();
    this.bootAbort = undefined;
    this.compacting = false;
    this.turnPending = false;
    this.filePaths.clear();
    this.pendingNotices = [];
    this.broker.cancelAll();
    this.mapper.endAll({ type: "interrupted" });
    this.events.close();
    const rpc = this.rpc;
    const parked = this.parked;
    const threadId = this.mapper.codexThreadId;
    this.rpc = undefined;
    this.openedOn = undefined;
    this.parked = undefined;
    this.evictingRpc = undefined;
    if (parked) await parked.archived;
    else if (rpc && !rpc.isClosed && threadId) {
      await archiveThread(rpc, threadId, this.config.archiveTimeoutMs);
    }
    await rpc?.close();
  }

  // ---------------------------------------------------------------- internals

  /** Session options with the current autonomy (a restarted app-server resumes with it). */
  private currentOptions(): SessionOptions {
    return { ...this.opts, autonomy: this.autonomy };
  }

  /** `turn/start` overrides that carry the current autonomy (§11.2). */
  private policyOverride(): Pick<TurnStartParams, "approvalPolicy" | "sandboxPolicy"> {
    const opts = this.currentOptions();
    return {
      approvalPolicy: codexPolicy(opts.autonomy, opts.readOnly).approvalPolicy,
      sandboxPolicy: codexSandboxPolicy(opts),
    };
  }

  private threadId(): string {
    const id = this.mapper.codexThreadId;
    if (!id) throw new ProviderSessionError("not_started", "Codex thread is not started");
    return id;
  }

  private ensureServer(): Promise<CodexRpc> {
    if (this.rpc && !this.rpc.isClosed) return Promise.resolve(this.rpc);
    this.starting ??= this.boot().finally(() => {
      this.starting = undefined;
    });
    return this.starting;
  }

  private liveWorkerRpc(): CodexRpc | undefined {
    if (this.closed || !this.rpc || this.rpc.isClosed || !scopedWorkerIsAlive(this.opts.afScope)) {
      return undefined;
    }
    return this.rpc;
  }

  /**
   * A root turn ended: archive the thread so the Codex apps don't list it, unless the session is
   * closing (close archives it), app-server is gone, or the agent spawned sub-agents.
   */
  private park(): void {
    const rpc = this.rpc;
    const threadId = this.mapper.codexThreadId;
    if (this.closed || this.parked || !rpc || rpc.isClosed || !threadId) return;
    if (this.mapper.hasSubagents()) return;
    this.parked = { rpc, archived: archiveThread(rpc, threadId, this.config.archiveTimeoutMs) };
  }

  /**
   * Before a turn: wait for an archive still in flight, then open the thread again on `rpc`
   * (unarchive + resume). Also when the archive failed or ran out of time: one that answers late
   * still unloads the thread, and unarchiving a thread that isn't archived changes nothing. A
   * restarted app-server already reopened it in `boot`.
   */
  private async unpark(rpc: CodexRpc): Promise<void> {
    const parked = this.parked;
    if (!parked) return;
    this.parked = undefined;
    await parked.archived;
    if (parked.rpc !== rpc || rpc.isClosed) return;
    await this.openThread(rpc);
  }

  private async boot(): Promise<CodexRpc> {
    let started: CodexRpc | undefined;
    const bootAbort = new AbortController();
    this.bootAbort = bootAbort;
    const { rpc } = await startAppServer(
      this.config.executable,
      {
        onNotification: (n) => this.onNotification(n),
        onRequest: (req) =>
          handleServerRequest(req, {
            broker: this.broker,
            risk: {
              cwd: this.opts.cwd,
              extraRoots: this.opts.additionalDirectories,
              ...(this.opts.ownBranch ? { ownBranch: this.opts.ownBranch } : {}),
              ...(this.opts.codedenHome ? { codedenHome: this.opts.codedenHome } : {}),
              ...(this.opts.artifactsDir ? { artifactsDir: this.opts.artifactsDir } : {}),
              env: buildProviderEnv(this.opts.env),
            },
            autonomy: () => (this.opts.readOnly ? "read_only" : this.autonomy),
            ctx: (threadId, turnId) => this.mapper.requestCtx(threadId, turnId),
            filePaths: (itemId) => this.filePaths.get(itemId),
          }),
        onExit: (code, stderr) => this.onExit(code, stderr, started),
      },
      {
        env: this.opts.env,
        cwd: this.opts.cwd,
        signal: bootAbort.signal,
        scope: this.opts.afScope,
        session: this.opts.sessionId,
        onWorkerStarted: this.config.onWorkerStarted,
      },
    );
    if (this.bootAbort === bootAbort) this.bootAbort = undefined;
    if (this.closed) {
      await rpc.close();
      throw new ProviderSessionError("closed", "Session is closed");
    }
    started = rpc;
    this.rpc = rpc;
    await this.parked?.archived;
    if (this.closed) {
      this.rpc = undefined;
      await rpc.close();
      throw new ProviderSessionError("closed", "Session is closed");
    }
    await this.openThread(rpc, { report: true });
    if (this.config.onModels) {
      rpc.request<{ data: Model[] }>("model/list", {}).then(
        (r) => this.config.onModels?.(r.data),
        () => {},
      );
    }
    return rpc;
  }

  /**
   * Resume the session's thread on `rpc` (unarchived first), or start one. `session.updated`
   * reports the thread: always with `report`, else only when it is a different thread.
   */
  private async openThread(rpc: CodexRpc, { report = false } = {}): Promise<void> {
    const opts = this.currentOptions();
    const { approvalPolicy, sandbox } = codexPolicy(opts.autonomy, opts.readOnly);
    const resumeId = this.mapper.codexThreadId;
    const res = await openCodexThread(
      rpc,
      resumeId,
      {
        cwd: this.opts.cwd,
        approvalPolicy,
        sandbox,
        config: codexConfigOverrides(opts),
        // "Default" is left out so Codex uses the model from the user's config.
        ...(explicitModel(this.opts.model) ? { model: explicitModel(this.opts.model) } : {}),
        ...(this.opts.systemPrompt ? { developerInstructions: this.opts.systemPrompt } : {}),
      },
      (message) => this.noticeOutsideTurn(message),
    );
    this.openedOn = rpc;
    this.mapper.codexThreadId = res.thread.id;
    this.threadModel = res.model || undefined;
    if (report || res.thread.id !== resumeId) {
      this.events.push({ type: "session.updated", resumeToken: res.thread.id, model: res.model });
    }
  }

  /**
   * The `turn/start` model override: undefined keeps the thread's model. Switching back to
   * "Default" mid-session needs a real id, so it is resolved from Codex's model list.
   */
  private async turnModel(rpc: CodexRpc): Promise<string | undefined> {
    const change = this.nextTurn.model;
    if (change === undefined) return undefined;
    const explicit = explicitModel(change);
    if (explicit) return explicit;
    try {
      const list = await rpc.request<{ data: Model[] }>("model/list", {});
      return list.data.find((m) => m.isDefault)?.model;
    } catch {
      return undefined;
    }
  }

  private noticeOutsideTurn(message: string, code = "resume_failed"): void {
    this.pendingNotices.push({ code, message });
  }

  private pendingNotices: Array<{ code: string; message: string }> = [];

  private emitWarningNotice(turnId: string, code: string, message: string): void {
    this.events.push({
      type: "item.completed",
      threadId: this.mapper.rootThreadId,
      turnId,
      item: {
        id: `${code === "resume_failed" ? "resume" : code}-${turnId}`,
        kind: "notice",
        status: "completed",
        level: "warning",
        code,
        message,
      },
    });
  }

  private checkEffectiveSandboxPolicy(effectiveType: string | undefined): void {
    if (!effectiveType) return;
    if (effectiveType !== "readOnly") {
      this.sandboxMismatchWarned = false;
      this.pendingNotices = this.pendingNotices.filter((n) => n.code !== "sandbox_mismatch");
      return;
    }
    if (!this.turnPending && !this.mapper.currentTurnId) return;
    const expected = codexSandboxPolicy(this.currentOptions());
    if (expected.type !== "workspaceWrite" || this.sandboxMismatchWarned) return;
    this.sandboxMismatchWarned = true;
    const message = `Codex enforced a read-only sandbox even though session permissions are set to ${this.autonomy}. Check your Codex config or managed policy.`;
    const activeTurnId = this.mapper.currentTurnId;
    if (activeTurnId) {
      this.emitWarningNotice(activeTurnId, "sandbox_mismatch", message);
    } else {
      this.noticeOutsideTurn(message, "sandbox_mismatch");
    }
  }

  private clearIdleTimer(): void {
    if (!this.idleTimer) return;
    clearTimeout(this.idleTimer);
    this.idleTimer = undefined;
  }

  private canIdleEvict(): boolean {
    return (
      !this.closed &&
      !this.opts.afScope &&
      Boolean(this.rpc && !this.rpc.isClosed) &&
      Boolean(this.mapper.codexThreadId) &&
      !this.turnPending &&
      !this.mapper.currentTurnId &&
      !this.compacting &&
      this.broker.size === 0 &&
      !this.mapper.hasSubagents()
    );
  }

  private scheduleIdleEvict(): void {
    this.clearIdleTimer();
    if (!this.canIdleEvict()) return;
    const delay = this.config.idleEvictTimeoutMs ?? DEFAULT_CODEX_IDLE_EVICT_MS;
    if (!Number.isFinite(delay) || delay <= 0) return;
    this.idleTimer = setTimeout(() => {
      this.idleTimer = undefined;
      void this.evictIdleWorker();
    }, delay);
    this.idleTimer.unref();
  }

  private async evictIdleWorker(): Promise<void> {
    if (!this.canIdleEvict()) return;
    const rpc = this.rpc;
    if (!rpc) return;
    if (this.parked) await this.parked.archived;
    if (!this.canIdleEvict() || this.rpc !== rpc) return;
    this.evictingRpc = rpc;
    this.rpc = undefined;
    this.openedOn = undefined;
    this.parked = undefined;
    await rpc.close();
  }

  private onNotification(n: ServerNotification): void {
    if (n.method === "item/started" && n.params.item.type === "fileChange") {
      this.filePaths.set(
        n.params.item.id,
        n.params.item.changes.map((c) => c.path),
      );
    }
    if (n.method === "item/completed" && n.params.item.type === "fileChange") {
      this.filePaths.delete(n.params.item.id);
    }
    if (
      n.method === "thread/settings/updated" &&
      (!n.params.threadId ||
        !this.mapper.codexThreadId ||
        n.params.threadId === this.mapper.codexThreadId)
    ) {
      this.checkEffectiveSandboxPolicy(n.params.threadSettings?.sandboxPolicy?.type);
    }
    if (
      n.method === "turn/started" &&
      this.pendingNotices.length > 0 &&
      (!n.params.threadId ||
        !this.mapper.codexThreadId ||
        n.params.threadId === this.mapper.codexThreadId)
    ) {
      this.mapper.beginTurn(n.params.turn.id);
      const notices = this.pendingNotices.splice(0);
      for (const notice of notices) {
        this.emitWarningNotice(n.params.turn.id, notice.code, notice.message);
      }
    }
    this.mapper.handle(n);
    if (n.method === "turn/started" && n.params.threadId === this.mapper.codexThreadId) {
      this.rootTurns.note();
    }
  }

  private onExit(code: number | null, stderr: string, exited?: CodexRpc): void {
    if (exited && this.rpc === exited) {
      this.rpc = undefined;
    }
    if (exited && this.evictingRpc === exited) {
      this.evictingRpc = undefined;
      return;
    }
    if (this.closed) return;
    this.clearIdleTimer();
    this.compacting = false;
    this.filePaths.clear();
    this.broker.cancelAll();
    const scopeStatus = this.opts.afScope ? readScopeStatus(this.opts.afScope.statusFile) : null;
    if (scopeStatus?.scope === "refused") {
      this.mapper.endAll({
        type: "failed",
        code: "scope_refused",
        kind: "fatal",
        message: `Scope execution refused: ${scopeStatus.code ?? "scope_refused"}`,
      });
      this.turnPending = false;
      this.pendingNotices = [];
      void this.close();
      return;
    }
    const boundedStderr = stderr.slice(-2000);
    const error = {
      code: "provider_exited",
      kind: "transient" as const,
      message: `codex app-server exited (code ${code ?? "unknown"})`,
      ...(boundedStderr ? { detail: boundedStderr } : {}),
    };
    this.mapper.endAll({ type: "failed", ...error });
    this.turnPending = false;
    if (this.opts.afScope) {
      this.openedOn = undefined;
      this.pendingNotices = [];
      this.processExit = { exitCode: code, error };
      void this.close();
      return;
    }
    this.archiveAfterExit(exited);
  }

  /**
   * The app-server that had the thread open died (mid-turn, or holding a thread kept loaded for
   * its sub-agents): archive the thread through a short-lived one, so the crash doesn't leave it
   * listed. Not for an app-server that never opened it (a resume refused because another process
   * still writes to the thread). The next start waits for this archive (`boot`).
   */
  private archiveAfterExit(exited: CodexRpc | undefined): void {
    if (this.opts.afScope) return;
    const threadId = this.mapper.codexThreadId;
    if (!exited || exited !== this.openedOn || !threadId) return;
    this.openedOn = undefined;
    const before = this.parked;
    const archived = (async () =>
      (await before?.archived) ||
      archiveThreadOnce(this.config.executable, threadId, {
        ...(this.opts.env ? { env: this.opts.env } : {}),
        cwd: this.opts.cwd,
      }))();
    this.parked = { rpc: exited, archived };
  }
}
