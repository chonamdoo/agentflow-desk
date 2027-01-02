import {
  AF_INBOX_READ_ONLY_CODE,
  AfAttachRetryRequest,
  type AfAttachRetryResponse,
  CancelLimitResumeRequest,
  ChangeLimitResumeRequest,
  CONTEXT_HANDOFF_NOTICE_CODE,
  FeatureStatusResponseSchema,
  type LimitNotification,
  type LimitResume,
  LimitResumeMutationResponse,
  type MessageSender,
  Settings,
  type SettingsPatch,
  utf8ByteLength,
} from "@codeden/contracts";
import { providerAvailability } from "@/components/composer/model-picker/logic";
import { mockBotBackupsApi } from "../bot-backups-api";
import type { CodeDenClient } from "../client";
import { mockDecisionMetricsApi } from "../decision-metrics-api";
import { mockDiagnosticsApi } from "../diagnostics-api";
import { ApiRequestError } from "../http";
import { mockIncidentsApi } from "../incidents-api";
import { mockMobileAccessApi } from "../mobile-access-api";
import { mockPrFeedbackFixApi } from "../pr-feedback-fix-api";
import { createMockProviderAccountsApi } from "../provider-accounts-api";
import { mockQaApi } from "../qa-api";
import { mockRemoteWorkApi } from "../remote-work-api";
import { mockSecretRequestsApi } from "../secret-requests-api";
import { mockSelfImprovementApi } from "../self-improvement-api";
import { mockStudiosApi } from "../studios-api";
import { mockTurnTimingApi } from "../turn-timing-api";
import { mockWorktreeConflictsApi } from "../worktree-conflicts-api";
import { mockAfCompositionsApi } from "./af-compositions";
import { startAmbient } from "./ambient";
import { mockArchivedPage } from "./archived";
import { mockAutomationsApi } from "./automations";
import { scriptedCompaction } from "./compact";
import { mockExportSession } from "./export-session";
import { mockFactoryApi } from "./factory";
import { startFactoryDemo } from "./factory-demo";
import { mockFeatureApis } from "./feature-apis";
import { makeSession } from "./fixtures/helpers";
import { setupChecks } from "./fixtures/ops";
import { mockInboxBulkApi } from "./inbox-bulk";
import { type Script, scriptedTurn, uid } from "./live";
import { mockOrchestration } from "./orchestration";
import { mockProjectApi, mockProjectAtPath } from "./projects";
import { MockQueue } from "./queue";
import { respond } from "./responses";
import { mockSearch } from "./search";
import { workbenchApi } from "./workbench-api";
import { MockWorld } from "./world";

const mockForkPreviews = new Map<
  string,
  { sessionId: string; turnId?: string; expiresAt: number }
>();

const delay = <T>(value: T, ms = 120): Promise<T> =>
  new Promise((resolve) => setTimeout(() => resolve(structuredClone(value)), ms));

function deepMerge<T>(base: T, patch: unknown): T {
  if (typeof patch !== "object" || patch === null || Array.isArray(patch)) return patch as T;
  const out: Record<string, unknown> = { ...(base as Record<string, unknown>) };
  for (const [k, v] of Object.entries(patch)) {
    // Like the server: null over an object or a missing key removes it (record overrides).
    const current = out[k];
    if (
      v === null &&
      (current === undefined ||
        (typeof current === "object" && current !== null && !Array.isArray(current)))
    ) {
      delete out[k];
    } else out[k] = deepMerge(current, v);
  }
  return out as T;
}

export interface MockClientOptions {
  /** Start background activity (streaming sessions). Off in tests. */
  ambient?: boolean;
}

/** Fully featured in-memory client with rich fixtures and scripted live events. */
export function createMockClient(opts: MockClientOptions = {}): CodeDenClient {
  const world = new MockWorld();
  const running = new Map<string, Script>();
  const queue = new MockQueue(world);
  if (opts.ambient) {
    startAmbient(world);
    startFactoryDemo(world);
  }

  const runTurn = (sessionId: string, text: string, from?: MessageSender) => {
    const script = scriptedTurn(world, sessionId, { text, ...(from ? { from } : {}) }, () => {
      running.delete(sessionId);
      const next = queue.shift(sessionId);
      if (next) runTurn(sessionId, next.input.text);
    });
    running.set(sessionId, script.start());
  };

  const createSession = (projectId: string, prompt: string, workKey: string, planMode = false) => {
    const id = uid("s");
    const project = world.snapshot.projects.find((p) => p.id === projectId);
    const session = makeSession({
      id,
      projectId,
      role: "agent",
      status: "starting",
      provider: "claude",
      model: "opus",
      purpose: prompt.split(/[.\n]/)[0]?.slice(0, 60) ?? "New session",
      workKey,
      planMode,
      branch: `codeden/${id.slice(2, 10)}`,
      baseBranch: "main",
      worktreePath: `~/.codeden/wt/${project?.slug ?? "project"}/${id.slice(2, 10)}`,
      createdAt: new Date().toISOString(),
    });
    world.emitDomain({ type: "session.created", sessionId: null, payload: { session } });
    runTurn(id, prompt);
    return id;
  };

  const client: CodeDenClient = {
    kind: "mock",
    getSnapshot: () => delay(world.snapshot, 150),
    // The mock's sessions are short: it always answers with the whole session.
    getSessionSnapshot: (id) => delay(world.sessionSnapshot(id), 120),
    searchTranscripts: (req) => delay(mockSearch(world, req), 150),
    subscribe: (fromSeq, onMessage) => world.subscribe(fromSeq, onMessage),
    onConnectionChange(listener) {
      listener("open");
      return () => {};
    },
    getSessionDetail: (id) =>
      delay(
        {
          session: world.sessionSnapshot(id).session,
          usage: null,
          followups: null,
          startMeta: null,
          queuedMessages: queue.count(id),
        },
        60,
      ),
    getSessions: (ids) =>
      delay(
        world.snapshot.sessions.filter((s) => ids.includes(s.id)),
        60,
      ),
    listArchivedSessions: (projectId, query) =>
      delay(mockArchivedPage(world.snapshot.sessions, projectId, query), 80),
    getToolOutput(sessionId, itemId) {
      const item = world.item(sessionId, itemId);
      if (item?.kind !== "tool_call") return Promise.reject(new Error("No such tool call"));
      const text = item.output?.text ?? "";
      const totalBytes = utf8ByteLength(text);
      const truncated = item.output?.truncated ?? false;
      const outputBytes = Math.max(totalBytes, item.output?.totalBytes ?? totalBytes);
      return delay({ itemId, text, totalBytes, truncated, outputBytes }, 80);
    },

    async sendMessage(sessionId, input, mode) {
      const active = running.get(sessionId);
      if (active && mode === "queue") {
        queue.push(sessionId, { text: input.text, attachments: input.attachments ?? [] });
        return;
      }
      if (active && mode === "steer") {
        const t = world.transcript(sessionId);
        const turnId = t.threads[t.rootThreadId ?? ""]?.turnIds.at(-1);
        if (turnId && t.rootThreadId)
          world.emitAgent(sessionId, {
            type: "item.completed",
            threadId: t.rootThreadId,
            turnId,
            item: {
              id: uid("u"),
              kind: "user_message",
              status: "completed",
              input: { text: input.text, attachments: input.attachments ?? [] },
            },
          });
        return;
      }
      runTurn(sessionId, input.text);
    },
    async interrupt(sessionId) {
      queue.clear(sessionId);
      running.get(sessionId)?.cancel();
      running.delete(sessionId);
      const t = world.transcript(sessionId);
      const thread = t.threads[t.rootThreadId ?? ""];
      const turnId = thread?.turnIds.at(-1);
      if (thread && turnId && t.turns[turnId]?.status === "running") {
        world.emitAgent(sessionId, {
          type: "turn.interrupted",
          threadId: thread.id,
          turnId,
          reason: "user",
        });
      }
      world.updateSession(sessionId, { status: "idle" });
    },
    async cancelLimitResume(sessionId, body) {
      const parsed = CancelLimitResumeRequest.parse(body);
      const session = world.session(sessionId);
      if (!session) {
        throw new ApiRequestError(404, "session_not_found", `No such session ${sessionId}`);
      }
      if (running.has(sessionId) || session.status === "running") {
        throw new ApiRequestError(
          409,
          "limit_resume_already_started",
          "Limit resume turn has already started.",
        );
      }
      const currentResume = session.limitResume ?? null;
      const currentNotification = session.limitNotification ?? null;
      const resumeMatches = currentResume?.failedTurnId === parsed.failedTurnId;
      const notificationMatches = currentNotification?.failedTurnId === parsed.failedTurnId;
      if (notificationMatches && currentNotification?.state === "notified") {
        throw new ApiRequestError(
          409,
          "limit_resume_already_notified",
          "Limit reset notification has already been sent.",
        );
      }
      const alreadyCancelled =
        (resumeMatches &&
          currentResume?.state === "not_scheduled" &&
          currentResume.reason === "cancelled") ||
        (notificationMatches &&
          currentNotification?.state === "not_scheduled" &&
          currentNotification.reason === "cancelled");
      if (alreadyCancelled) {
        return LimitResumeMutationResponse.parse({
          ok: true,
          sessionId,
          failedTurnId: parsed.failedTurnId,
          limitResume: currentResume,
          ...(currentNotification !== null ? { limitNotification: currentNotification } : {}),
        });
      }
      const resumePending = resumeMatches && currentResume?.state === "scheduled";
      const notificationPending = notificationMatches && currentNotification?.state === "scheduled";
      if (!resumePending && !notificationPending) {
        throw new ApiRequestError(
          409,
          "limit_resume_not_pending",
          "Limit resume reservation is no longer pending.",
        );
      }
      const nextResume: LimitResume = {
        state: "not_scheduled",
        failedTurnId: parsed.failedTurnId,
        resumeAt: null,
        reason: "cancelled",
      };
      const nextNotification: LimitNotification | null = notificationPending
        ? {
            state: "not_scheduled",
            failedTurnId: parsed.failedTurnId,
            notifyAt: null,
            notifiedAt: null,
            reason: "cancelled",
          }
        : currentNotification;
      world.updateSession(sessionId, {
        limitResume: nextResume,
        limitNotification: nextNotification,
      });
      return LimitResumeMutationResponse.parse({
        ok: true,
        sessionId,
        failedTurnId: parsed.failedTurnId,
        limitResume: nextResume,
        ...(nextNotification !== null ? { limitNotification: nextNotification } : {}),
      });
    },
    async changeLimitResume(sessionId, body) {
      const parsed = ChangeLimitResumeRequest.parse(body);
      const session = world.session(sessionId);
      if (!session) {
        throw new ApiRequestError(404, "session_not_found", `No such session ${sessionId}`);
      }
      if (running.has(sessionId) || session.status === "running") {
        throw new ApiRequestError(
          409,
          "limit_resume_already_started",
          "Limit resume turn has already started.",
        );
      }
      const currentResume = session.limitResume ?? null;
      const currentNotification = session.limitNotification ?? null;
      if (
        currentNotification?.failedTurnId === parsed.failedTurnId &&
        currentNotification.state === "notified"
      ) {
        throw new ApiRequestError(
          409,
          "limit_resume_already_notified",
          "Limit reset notification has already been sent.",
        );
      }
      const scheduledResume =
        currentResume?.failedTurnId === parsed.failedTurnId && currentResume.state === "scheduled"
          ? currentResume
          : null;
      const scheduledNotification =
        currentNotification?.failedTurnId === parsed.failedTurnId &&
        currentNotification.state === "scheduled"
          ? currentNotification
          : null;
      const currentRevision = scheduledResume?.revision ?? scheduledNotification?.revision;
      const scheduledAt = scheduledResume?.resumeAt ?? scheduledNotification?.notifyAt;
      if (!scheduledAt || !currentRevision || currentRevision !== parsed.expectedRevision) {
        throw new ApiRequestError(
          409,
          "limit_resume_not_pending",
          "Limit resume reservation is no longer pending.",
        );
      }
      const nextRevision = uid("lrev");
      const nextResume: LimitResume =
        parsed.mode === "auto_resume"
          ? {
              state: "scheduled",
              failedTurnId: parsed.failedTurnId,
              resumeAt: scheduledAt,
              reason: null,
              revision: nextRevision,
            }
          : {
              state: "not_scheduled",
              failedTurnId: parsed.failedTurnId,
              resumeAt: null,
              reason: "notify_only",
            };
      const nextNotification: LimitNotification | null =
        parsed.mode === "notify"
          ? {
              state: "scheduled",
              failedTurnId: parsed.failedTurnId,
              notifyAt: scheduledAt,
              notifiedAt: null,
              reason: null,
              revision: nextRevision,
            }
          : null;
      world.updateSession(sessionId, {
        limitResume: nextResume,
        limitNotification: nextNotification,
      });
      return LimitResumeMutationResponse.parse({
        ok: true,
        sessionId,
        failedTurnId: parsed.failedTurnId,
        limitResume: nextResume,
        ...(nextNotification !== null ? { limitNotification: nextNotification } : {}),
      });
    },
    async stopSubagent(sessionId, body) {
      const t = world.transcript(sessionId);
      const entry = t.items[body.itemId];
      if (entry?.item.kind !== "subagent") {
        throw new ApiRequestError(404, "subagent_not_found", "Subagent not found");
      }
      if (entry.item.status !== "in_progress") {
        throw new ApiRequestError(409, "subagent_stale", "Subagent is not running");
      }
      if (entry.item.controllable !== true || entry.item.controlId !== body.controlId) {
        throw new ApiRequestError(409, "subagent_not_controllable", "Subagent is observe-only");
      }
      const { controllable: _controllable, controlId: _controlId, ...rest } = entry.item;
      world.emitAgent(sessionId, {
        type: "item.updated",
        threadId: entry.threadId,
        turnId: entry.turnId,
        item: rest,
      });
      return { status: "requested" as const };
    },
    async compactSession(sessionId) {
      const session = world.snapshot.sessions.find((s) => s.id === sessionId);
      if (running.has(sessionId) || session?.status === "running") {
        throw new ApiRequestError(409, "turn_running", "A turn is running: compact once it ends.");
      }
      const script = scriptedCompaction(world, sessionId, () => {
        running.delete(sessionId);
        const next = queue.shift(sessionId);
        if (next) runTurn(sessionId, next.input.text);
      });
      running.set(sessionId, script.start());
      return { status: "idle" as const };
    },
    async respond(sessionId, requestId, response) {
      const script = respond(world, sessionId, requestId, response);
      if (script) running.set(sessionId, script.start());
    },
    async startSession(input) {
      const prompt = input.input?.text ?? "";
      const projectId = input.projectId ?? "";
      const workKey = input.workKey ?? `request:${uid("w")}`;
      const clash = world.snapshot.sessions.find(
        (s) =>
          s.projectId === projectId &&
          s.workKey === workKey &&
          ["running", "waiting", "starting", "queued"].includes(s.status),
      );
      // Like the server, a decision settles the conflict (wait and force start at once here).
      const decision = clash ? input.conflict : undefined;
      if (decision?.resolution === "skip") return { status: "skipped" };
      if (decision?.resolution === "join") {
        await client.sendMessage(decision.sessionId, { text: prompt }, "queue");
        return { status: "joined", sessionId: decision.sessionId };
      }
      if (clash && !decision) {
        return {
          status: "conflict",
          existing: [
            {
              kind: "session",
              id: clash.id,
              sessionId: clash.id,
              projectId: clash.projectId,
              startedBy: clash.startedBy,
              purpose: clash.purpose,
              workKey: clash.workKey,
              scope: clash.scope,
              progress: clash.progress,
              status: clash.status,
              startedAt: clash.createdAt,
            },
          ],
        };
      }
      return {
        status: "started",
        sessionId: createSession(projectId, prompt, workKey, input.planMode === true),
      };
    },
    starterIssues: {
      async list(projectId) {
        const project = world.snapshot.projects.find((p) => p.id === projectId);
        if (project?.kind !== "github") {
          return {
            status: "unlinked",
            repo: null,
            syncedAt: null,
            staleAfterSec: 900,
            items: [],
          };
        }
        return {
          status: "never_synced",
          repo: `${project.github.owner}/${project.github.repo}`,
          syncedAt: null,
          staleAfterSec: 900,
          items: [],
        };
      },
      async revalidate(projectId, issueNumber) {
        const project = world.snapshot.projects.find((p) => p.id === projectId);
        if (project?.kind !== "github") {
          return {
            valid: false,
            status: "unlinked",
            repo: null,
            number: issueNumber,
            syncedAt: null,
            staleAfterSec: 900,
            item: null,
          };
        }
        return {
          valid: false,
          status: "never_synced",
          repo: `${project.github.owner}/${project.github.repo}`,
          number: issueNumber,
          syncedAt: null,
          staleAfterSec: 900,
          item: null,
        };
      },
    },
    async stopSession(sessionId) {
      queue.clear(sessionId);
      running.get(sessionId)?.cancel();
      // Like the server: a session that already finished keeps its status.
      const status = world.snapshot.sessions.find((s) => s.id === sessionId)?.status;
      if (status === "completed" || status === "failed" || status === "stopped") return undefined;
      world.updateSession(sessionId, { status: "stopped", endedAt: new Date().toISOString() });
      return undefined;
    },
    async forkSession(sessionId, req) {
      const source = world.snapshot.sessions.find((s) => s.id === sessionId);
      if (!source) throw new Error("Session not found");
      if (running.has(sessionId)) throw new Error("Wait for the running turn to finish");
      const id = uid("s");
      const project = world.snapshot.projects.find((p) => p.id === source.projectId);
      // The named turn's number among the source's own turns, like the server records it.
      const t = world.transcript(sessionId);
      const turnNumber = req?.turnId
        ? (t.threads[t.rootThreadId ?? ""]?.turnIds.indexOf(req.turnId) ?? -1) + 1
        : 0;
      const session = makeSession({
        ...source,
        id,
        title: req?.title ?? `${source.title ?? source.purpose} (fork)`,
        status: "idle",
        startedBy: { kind: "user" },
        parentSessionId: null,
        pr: null,
        progress: null,
        result: null,
        archivedAt: null,
        worktreeRemovedAt: null,
        branch: `codeden/${id.slice(2, 10)}`,
        worktreePath: `~/.codeden/wt/${project?.slug ?? "project"}/${id.slice(2, 10)}`,
        forkedFrom: {
          sessionId,
          checkpoint: null,
          ...(req?.turnId ? { turnId: req.turnId } : {}),
          ...(turnNumber > 0 ? { turnNumber } : {}),
        },
        rootThreadId: `t-${id.slice(2)}`,
        createdAt: new Date().toISOString(),
        updatedAt: new Date().toISOString(),
        endedAt: null,
      });
      world.emitDomain({ type: "session.created", sessionId: null, payload: { session } });
      return delay({ sessionId: id }, 200);
    },
    async previewFork(sessionId, req, opts) {
      if (opts?.signal?.aborted) {
        throw new DOMException("Aborted", "AbortError");
      }
      const source = world.snapshot.sessions.find((s) => s.id === sessionId);
      if (!source) {
        throw new ApiRequestError(404, "session_not_found", "Session not found");
      }
      if (running.has(sessionId)) {
        throw new ApiRequestError(
          409,
          "turn_running",
          "Wait for the running or waiting turn to finish first",
        );
      }
      const now = Date.now();
      for (const [k, v] of mockForkPreviews) {
        if (v.expiresAt <= now) mockForkPreviews.delete(k);
      }
      const token = `fpv_${uid("fork")}`;
      const newSessionId = uid("s");
      const expiresAt = now + 120_000;
      const project = world.snapshot.projects.find((p) => p.id === source.projectId);
      const isTurnRestore = Boolean(req?.turnId);
      mockForkPreviews.set(token, {
        sessionId,
        ...(req?.turnId ? { turnId: req.turnId } : {}),
        expiresAt,
      });
      return delay(
        {
          previewToken: token,
          expiresAt: new Date(expiresAt).toISOString(),
          server: {
            environmentId: "env-mock",
            ingress: "local" as const,
          },
          source: {
            sessionId,
            worktreePath: source.worktreePath ?? `~/wt/${project?.slug ?? "project"}`,
            branch: source.branch ?? "main",
            headCommit: "a91c2f0a91c2f0a91c2f0a91c2f0a91c2f0a91c2",
            turnId: req?.turnId ?? null,
            checkpointIndex: isTurnRestore ? 1 : null,
            checkpointCommit: isTurnRestore ? "8d2f4a18d2f4a18d2f4a18d2f4a18d2f4a18d2f4" : null,
            busy: false,
            busyRule: "wait_for_lease" as const,
          },
          target: {
            sessionId: newSessionId,
            worktreePath: `~/wt/${project?.slug ?? "project"}/${newSessionId.slice(2, 10)}`,
            branch: `fork/${sessionId.slice(0, 8)}-${newSessionId.slice(2, 10)}`,
            baseBranch: source.baseBranch ?? "main",
            baseCommit: "a91c2f0a91c2f0a91c2f0a91c2f0a91c2f0a91c2",
            baseCommitKind: isTurnRestore
              ? ("checkpoint_restore_on_head" as const)
              : ("head" as const),
            destinationExists: false,
          },
          uncommitted: isTurnRestore
            ? {
                included: false,
                status: "excluded_checkpoint_restore" as const,
                modifiedCount: null,
                untrackedCount: null,
                deletedCount: null,
                totalCount: null,
                excludesGitignoredAndSubmodules: true,
                fingerprintSha256: null,
              }
            : {
                included: false,
                status: "none" as const,
                modifiedCount: 0,
                untrackedCount: 0,
                deletedCount: 0,
                totalCount: 0,
                excludesGitignoredAndSubmodules: true,
                fingerprintSha256: "mock",
              },
          upstream: {
            status: "no_upstream" as const,
            refName: null,
            commit: null,
            ahead: null,
            behind: null,
            differs: null,
            autoFetch: false,
          },
        },
        120,
      );
    },
    async confirmFork(sessionId, req) {
      const entry = mockForkPreviews.get(req.previewToken);
      if (!entry || entry.sessionId !== sessionId || entry.expiresAt <= Date.now()) {
        mockForkPreviews.delete(req.previewToken);
        throw new ApiRequestError(
          409,
          "stale_observation",
          "Fork preview token is missing, expired, already used, or does not match",
        );
      }
      if (req.turnId !== undefined && req.turnId !== entry.turnId) {
        mockForkPreviews.delete(req.previewToken);
        throw new ApiRequestError(
          409,
          "stale_observation",
          "turnId does not match the previewed fork request",
        );
      }
      mockForkPreviews.delete(req.previewToken);
      return entry.turnId
        ? client.forkSession(sessionId, { turnId: entry.turnId })
        : client.forkSession(sessionId);
    },
    exportSession: (sessionId) => delay(mockExportSession(world.sessionSnapshot(sessionId)), 150),
    async promoteSession(sessionId, req) {
      const source = world.snapshot.sessions.find((s) => s.id === sessionId);
      if (!source) throw new Error("Session not found");
      const title = req.title ?? source.title ?? source.purpose;
      const slug =
        title
          .toLowerCase()
          .replace(/[^a-z0-9]+/g, "-")
          .replace(/^-+|-+$/g, "") || "note";
      const markdown = `# ${title}\n\nMock promoted output for ${sessionId}.\n`;
      if (req.target === "note") {
        const fileName = req.filename ?? `${slug}.md`;
        return delay(
          {
            target: "note",
            path: `~/.codeden/everyday-workspace/notes/${fileName}`,
            fileName,
            markdown,
          },
          100,
        );
      }
      if (req.target === "prd") {
        const fileName = req.filename ?? `${slug}.md`;
        return delay(
          {
            target: "prd",
            path: `~/.codeden/everyday-workspace/prds/${fileName}`,
            fileName,
            markdown,
          },
          100,
        );
      }
      return delay(
        {
          target: "project",
          action: req.path ? "registered_project" : "draft_card",
          projectId: req.projectId ?? null,
          projectPath: req.path ?? null,
          title,
          prdMarkdown: markdown,
          prdPath: `~/.codeden/everyday-workspace/prds/${slug}.md`,
          afStartDraft: { projectId: req.projectId ?? null, title, brief: markdown },
        },
        100,
      );
    },
    async handoffSession(sessionId, req) {
      const source = world.snapshot.sessions.find((s) => s.id === sessionId);
      if (!source) throw new Error("Session not found");
      if (running.has(sessionId)) throw new Error("Wait for the running turn to finish");
      const target = world.snapshot.runner.providers.find((p) => p.id === req.provider);
      if (!target) throw new Error(`Provider ${req.provider} is not available`);
      const id = uid("s");
      const project = world.snapshot.projects.find((p) => p.id === source.projectId);
      const same = target.id === source.provider;
      const now = new Date().toISOString();
      const session = makeSession({
        ...source,
        id,
        provider: target.id,
        model: req.model ?? (same ? source.model : null),
        effort: req.effort ?? (same ? source.effort : null),
        title: req.title ?? `${source.title ?? source.purpose} (to ${target.displayName})`,
        status: "starting",
        startedBy: { kind: "user" },
        parentSessionId: null,
        pr: null,
        progress: null,
        result: null,
        resumeToken: null,
        archivedAt: null,
        worktreeRemovedAt: null,
        branch: `codeden/${id.slice(2, 10)}`,
        worktreePath: `~/.codeden/wt/${project?.slug ?? "project"}/${id.slice(2, 10)}`,
        forkedFrom: { sessionId, checkpoint: null, kind: "handoff" },
        rootThreadId: `t-${id.slice(2)}`,
        createdAt: now,
        updatedAt: now,
        endedAt: null,
      });
      world.emitDomain({ type: "session.created", sessionId: null, payload: { session } });
      const brief = [
        `You are taking over a coding task from another Nara session, "${source.title ?? source.purpose}". You don't have its conversation: this brief is what it did.`,
        `## The task\n\n${source.purpose}`,
        "## Where it got to\n\nThe server writes this from the session's transcript.",
        req.note
          ? `## What to do next (from the user)\n\n${req.note}`
          : "## What to do next\n\nContinue the work where it left off.",
      ].join("\n\n");
      runTurn(id, brief, "codeden");
      return delay({ sessionId: id }, 400);
    },
    async contextHandoffSession(sessionId, req) {
      const source = world.snapshot.sessions.find((s) => s.id === sessionId);
      if (!source) throw new Error("Session not found");
      if (running.has(sessionId)) {
        throw new ApiRequestError(409, "turn_running", "Wait for the running turn to finish");
      }
      const now = new Date().toISOString();
      const targetModel =
        req.model === undefined
          ? req.provider === source.provider
            ? source.model
            : null
          : req.model;
      const targetAccountId =
        req.accountId === undefined ? (source.accountId ?? null) : req.accountId;
      if (
        req.provider === source.provider &&
        (targetModel ?? null) === (source.model ?? null) &&
        (targetAccountId ?? null) === (source.accountId ?? null)
      ) {
        throw new ApiRequestError(400, "handoff_no_change", "Target matches the current session");
      }
      const prev = source.contextHandoff;
      const currentHop = {
        provider: source.provider,
        model: source.model ?? null,
        accountId: source.accountId ?? null,
        switchedAt: prev?.target.switchedAt ?? source.updatedAt,
      };
      const sources = prev ? [...prev.sources, prev.target] : [currentHop];
      const targetHop = {
        provider: req.provider,
        model: targetModel ?? null,
        accountId: targetAccountId ?? null,
        switchedAt: now,
      };
      const seqIndex = (prev?.seqIndex ?? 0) + 1;
      const contextHandoff = { seqIndex, sources, target: targetHop, updatedAt: now };
      const updated = {
        ...source,
        provider: req.provider,
        model: targetModel ?? null,
        accountId: targetAccountId ?? null,
        effort: req.effort ?? (req.provider === source.provider ? source.effort : null),
        contextHandoff,
        updatedAt: now,
      };
      world.updateSession(sessionId, updated);
      const item = {
        id: uid("chnd"),
        kind: "notice" as const,
        status: "completed" as const,
        level: "info" as const,
        code: CONTEXT_HANDOFF_NOTICE_CODE,
        message: `⇄ 컨텍스트 인계 ${sources.map((h) => `[${h.provider}]`).join(", ")} → [${targetHop.provider}]`,
        data: { seqIndex, sources, target: targetHop },
      };
      return delay({ session: updated, contextHandoff, item }, 120);
    },
    async reviewSession(sessionId, req) {
      const source = world.snapshot.sessions.find((s) => s.id === sessionId);
      if (!source) throw new Error("Session not found");
      if (running.has(sessionId)) throw new Error("Wait for the running turn to finish");
      const target = world.snapshot.runner.providers.find((p) => p.id === req.provider);
      if (!target) throw new Error(`Provider ${req.provider} is not available`);
      if (!target.capabilities.readOnly) {
        throw new Error(`${target.displayName} cannot run sessions with read-only permissions`);
      }
      const id = uid("s");
      const project = world.snapshot.projects.find((p) => p.id === source.projectId);
      const same = target.id === source.provider;
      const now = new Date().toISOString();
      const session = makeSession({
        ...source,
        id,
        provider: target.id,
        model: req.model ?? (same ? source.model : null),
        effort: req.effort ?? (same ? source.effort : null),
        autonomy: "read_only",
        planMode: false,
        title: req.title ?? `Review: ${source.title ?? source.purpose}`,
        workKey: `review:${source.id}`,
        status: "starting",
        startedBy: { kind: "user" },
        parentSessionId: null,
        pr: null,
        progress: null,
        result: null,
        resumeToken: null,
        archivedAt: null,
        worktreeRemovedAt: null,
        branch: `codeden/${id.slice(2, 10)}`,
        worktreePath: `~/.codeden/wt/${project?.slug ?? "project"}/${id.slice(2, 10)}`,
        forkedFrom: { sessionId, checkpoint: null, kind: "review" },
        rootThreadId: `t-${id.slice(2)}`,
        createdAt: now,
        updatedAt: now,
        endedAt: null,
      });
      world.emitDomain({ type: "session.created", sessionId: null, payload: { session } });
      const brief = [
        `You are an independent reviewer. Review the changes another Nara session made, "${source.title ?? source.purpose}". This session is read-only.`,
        `## The task\n\n${source.purpose}`,
        req.focus ? `## What to focus on (from the user)\n\n${req.focus}` : "",
        "## Your review\n\nThe verdict (**Approve** or **Request changes**), then the findings, most severe first.",
      ]
        .filter(Boolean)
        .join("\n\n");
      runTurn(id, brief, "codeden");
      return delay({ sessionId: id }, 400);
    },
    async startSideChat(sessionId, req) {
      const source = world.snapshot.sessions.find((s) => s.id === sessionId);
      if (!source) throw new Error("Session not found");
      if (source.forkedFrom?.kind === "side_chat") {
        throw new Error("Cannot start a side chat from another side chat");
      }
      const id = uid("s");
      const now = new Date().toISOString();
      const question = req?.question?.trim() || "";
      const session = makeSession({
        ...source,
        id,
        role: "agent",
        autonomy: "read_only",
        planMode: false,
        title: question ? question.slice(0, 80) : "Side chat",
        purpose: question || `Side chat: ${source.title ?? source.purpose}`,
        workKey: `side-chat:${source.id.slice(0, 8)}:${id.slice(0, 8)}`,
        status: question ? "starting" : "idle",
        startedBy: { kind: "user" },
        parentSessionId: source.id,
        pr: null,
        issue: null,
        progress: null,
        result: null,
        archivedAt: null,
        worktreeRemovedAt: null,
        branch: null,
        baseBranch: null,
        worktreePath: null,
        forkedFrom: {
          sessionId,
          checkpoint: null,
          kind: "side_chat",
          ...(req?.turnId ? { turnId: req.turnId } : {}),
        },
        rootThreadId: `t-${id.slice(2)}`,
        createdAt: now,
        updatedAt: now,
        endedAt: null,
      });
      world.emitDomain({ type: "session.created", sessionId: null, payload: { session } });
      if (question) runTurn(id, question, "user");
      return delay({ sessionId: id }, 120);
    },
    queue: queue.api({
      steer: (sessionId, input) => client.sendMessage(sessionId, input, "steer"),
    }),
    async archiveSession(sessionId) {
      running.get(sessionId)?.cancel();
      const now = new Date().toISOString();
      const before = world.snapshot.sessions.find((s) => s.id === sessionId);
      if (!before) throw new Error("Session not found");
      world.updateSession(sessionId, {
        status: before.status === "running" ? "stopped" : before.status,
        archivedAt: now,
        pinnedAt: null,
        worktreeRemovedAt: before.worktreePath ? now : null,
      });
      const session = world.snapshot.sessions.find((s) => s.id === sessionId) ?? before;
      return {
        session,
        worktree: { status: before.worktreePath ? "removed" : "none", message: null },
      };
    },
    async getSessionWorkTasks() {
      return null;
    },
    async unarchiveSession(sessionId) {
      world.updateSession(sessionId, { archivedAt: null });
      const session = world.snapshot.sessions.find((s) => s.id === sessionId);
      if (!session) throw new Error("Session not found");
      return session;
    },
    async deleteSession(sessionId) {
      running.get(sessionId)?.cancel();
      const deleted = world.deleteSession(sessionId);
      if (!deleted) throw new ApiRequestError(404, "session_not_found", "Session not found");
      return {
        ok: true,
        sessionId: deleted.id,
        purgeQueued: true,
        worktree: {
          removed: false,
          reason: deleted.worktreePath ? "kept_on_delete" : null,
          path: deleted.worktreePath ?? null,
        },
      };
    },
    async getSessionWorktreeRemoval(sessionId) {
      const session = world.snapshot.sessions.find((s) => s.id === sessionId);
      if (!session) {
        throw new ApiRequestError(404, "session_not_found", "Session not found");
      }
      if (!session.archivedAt) {
        throw new ApiRequestError(409, "session_not_archived", "Session is not archived");
      }
      if (session.worktreeRemovedAt) {
        throw new ApiRequestError(409, "worktree_removed", "Worktree already removed");
      }
      if (!session.worktreePath || !session.projectId) {
        throw new ApiRequestError(404, "worktree_missing", "Worktree directory is missing");
      }
      return {
        sessionId: session.id,
        projectId: session.projectId,
        worktreePath: session.worktreePath,
        origin: "external",
        expectedFingerprint: "a".repeat(64),
      };
    },
    async removeSessionWorktree(sessionId, request) {
      const session = world.snapshot.sessions.find((s) => s.id === sessionId);
      if (!session) {
        throw new ApiRequestError(404, "session_not_found", "Session not found");
      }
      if (!session.archivedAt) {
        throw new ApiRequestError(409, "session_not_archived", "Session is not archived");
      }
      if (session.worktreeRemovedAt) {
        throw new ApiRequestError(409, "worktree_removed", "Worktree already removed");
      }
      if (
        request.sessionId !== session.id ||
        request.projectId !== session.projectId ||
        request.worktreePath !== session.worktreePath ||
        !request.confirm
      ) {
        throw new ApiRequestError(409, "worktree_binding_mismatch", "Worktree binding mismatch");
      }
      const now = new Date().toISOString();
      world.updateSession(sessionId, { worktreeRemovedAt: now });
      const updated = world.snapshot.sessions.find((s) => s.id === sessionId) ?? session;
      return {
        session: updated,
        worktree: { status: "removed", reason: null, message: null },
      };
    },

    async resolveInbox(itemId, resolution) {
      if (itemId.startsWith("af:")) {
        throw new ApiRequestError(409, AF_INBOX_READ_ONLY_CODE, "af inbox items are read-only");
      }
      const item = world.snapshot.inbox.find((i) => i.id === itemId);
      if (!item) throw new Error("Inbox item not found");
      const now = new Date().toISOString();
      const next = {
        ...item,
        resolvedAt: now,
        updatedAt: now,
        status: resolution.status ?? ("resolved" as const),
        resolution: resolution.note ? { note: resolution.note } : null,
      };
      world.emitDomain({ type: "inbox.updated", sessionId: null, payload: { item: next } });
      return next;
    },
    async retryInbox(itemId) {
      if (itemId.startsWith("af:")) {
        throw new ApiRequestError(409, AF_INBOX_READ_ONLY_CODE, "af inbox items are read-only");
      }
      const item = world.snapshot.inbox.find((i) => i.id === itemId);
      if (!item) throw new Error("Inbox item not found");
      const session = world.snapshot.sessions.find((s) => s.id === item.sessionId);
      // Like the server: a provider that can't run refuses the retry with what fixes it.
      const availability = providerAvailability(session?.provider ?? "", setupChecks);
      if (!availability.ready) {
        throw new ApiRequestError(
          409,
          "provider_unavailable",
          `${availability.detail ?? availability.reason}${availability.command ? `: run \`${availability.command}\`` : ""}`,
        );
      }
      return client.resolveInbox(itemId, { status: "resolved", note: "retry" });
    },
    ...mockInboxBulkApi(world),
    ...mockProjectApi(world),
    automations: mockAutomationsApi(world),
    factory: mockFactoryApi(world),

    async updateSettings(patch: SettingsPatch) {
      const settings = Settings.parse(deepMerge(world.snapshot.settings, patch));
      world.emitDomain({ type: "settings.updated", sessionId: null, payload: { settings } });
      return settings;
    },
    async getFeatureStatus() {
      const directDownload = world.snapshot.settings.lsp?.directDownload;
      const lspEnabled = world.snapshot.settings.lsp?.enabled === true;
      const directRequested = directDownload === true;
      const directEffective = lspEnabled && directRequested;
      const directReason = directRequested ? (lspEnabled ? null : "lsp_off") : "disabled";
      const forceLive = world.snapshot.settings.providers.claudeForceLivePreflight;
      const forceRequested = forceLive === true;
      return FeatureStatusResponseSchema.parse({
        schema: 1,
        lspDirectDownload: {
          requested: directRequested,
          effective: directEffective,
          source: directDownload === undefined ? "default" : "settings",
          reason: directReason,
        },
        claudeForceLivePreflight: {
          requested: forceRequested,
          effective: forceRequested,
          source: forceLive === undefined ? "default" : "settings",
          reason: null,
        },
        claudeSubscriptionVerificationRequired: true,
      });
    },
    async retryAfAttach(input) {
      const parsed = AfAttachRetryRequest.parse(input);
      const failedId = `af:${parsed.project}:${parsed.card}:attach_failed`;
      const stalledId = `af:${parsed.project}:${parsed.card}:attach_stalled`;
      const cleared: AfAttachRetryResponse["cleared"] = [];
      for (const entry of world.snapshot.inbox) {
        if (entry.status !== "open") continue;
        if (entry.id === failedId) cleared.push("backoff");
        if (entry.id === stalledId) cleared.push("stalled");
      }
      if (cleared.length > 0) {
        world.snapshot = {
          ...world.snapshot,
          inbox: world.snapshot.inbox.filter(
            (entry) => entry.id !== failedId && entry.id !== stalledId,
          ),
        };
      }
      return { ok: true, cleared };
    },
    async afOp(op, body) {
      const result = { code: 0, stdout: "", stderr: "", timedOut: false };
      if (op === "start") {
        const payload = (body ?? {}) as { card?: string; request_id?: string };
        const requested =
          typeof payload.request_id === "string"
            ? payload.request_id
            : "00000000-0000-4000-8000-000000000001";
        const origin = `card:${typeof payload.card === "string" ? payload.card : "mock-card"}`;
        return {
          ...result,
          stdout: JSON.stringify({ requested, origin }),
          requested,
          origin,
        };
      }
      if (op === "project-remove") {
        const { id } = body as { id: string };
        world.snapshot = {
          ...world.snapshot,
          generatedAt: new Date().toISOString(),
          projects: world.snapshot.projects.filter((entry) => entry.id !== id),
          ...(world.snapshot.af
            ? {
                af: {
                  ...world.snapshot.af,
                  projects: world.snapshot.af.projects.filter((entry) => entry.id !== id),
                },
              }
            : {}),
        };
        return result;
      }
      if (op !== "project-add") return result;
      const { path } = body as { path: string };
      const existing =
        world.addedProjects.get(path) ??
        world.snapshot.projects.find((project) => project.path === path);
      const project = existing ?? mockProjectAtPath(world, path);
      const kit = { action: "current" as const, version: "0.2.0", capabilities: [] };
      const projection = world.snapshot.af ?? {
        projects: world.snapshot.projects
          .filter((entry) => entry.id !== project.id)
          .map((entry) => ({
            id: entry.id,
            path: entry.path,
            kit: null,
            cards: [],
            runs: [],
          })),
        cards: [],
        runs: [],
      };
      const registered =
        world.snapshot.af?.projects.some((entry) => entry.id === project.id) ?? false;
      if (!registered) {
        world.snapshot = {
          ...world.snapshot,
          generatedAt: new Date().toISOString(),
          projects: world.snapshot.projects.some((entry) => entry.id === project.id)
            ? world.snapshot.projects
            : [...world.snapshot.projects, project],
          af: {
            ...projection,
            projects: [
              ...projection.projects,
              {
                id: project.id,
                path,
                kit: { ...kit, differs_from_machine: false },
                cards: [],
                runs: [],
              },
            ],
          },
        };
      }
      return {
        ...result,
        registration: { project: { id: project.id, path }, added: !registered, kit },
      };
    },
    async getHealth() {
      return {
        ok: true as const,
        name: "agentflow" as const,
        version: world.snapshot.serverVersion,
        uptimeSec: 120,
        instanceId: "mock-instance",
        hostMode: world.snapshot.hostMode ?? "normal",
      };
    },
    async getHostStatus() {
      const mode = world.snapshot.hostMode ?? "normal";
      return {
        mode,
        headlessHost: mode !== "normal",
        canResume: mode === "boot-hold",
        instanceId: "mock-instance",
      };
    },
    async resumeHost() {
      world.snapshot = { ...world.snapshot, hostMode: "normal" };
      return {
        ok: true as const,
        mode: "normal" as const,
        restarting: true as const,
      };
    },
    incidents: mockIncidentsApi(),
    qa: mockQaApi(),
    studios: mockStudiosApi(),
    decisionMetrics: mockDecisionMetricsApi(),
    mobileAccess: mockMobileAccessApi(),
    remoteWork: mockRemoteWorkApi(),
    secretRequests: mockSecretRequestsApi(),
    prFeedbackFix: mockPrFeedbackFixApi(),
    turnTiming: mockTurnTimingApi(),
    worktreeConflicts: mockWorktreeConflictsApi(),
    diagnostics: mockDiagnosticsApi(() => world.snapshot.runner.providers.map((p) => p.id)),
    botBackups: mockBotBackupsApi(),
    selfImprovement: mockSelfImprovementApi(),
    ...workbenchApi(world),
    ...mockFeatureApis(world),
    ...mockAfCompositionsApi(world),
    ...mockOrchestration(world, {
      sendMessage: (id, input, mode, opts) => client.sendMessage(id, input, mode, opts),
      createSession,
    }),
    providerAccounts: createMockProviderAccountsApi(),
  };
  return client;
}
