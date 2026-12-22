import {
  AF_CANCELLATION_STAGE_LABEL,
  AF_DIAGNOSIS_VERDICT_LABEL,
  AF_INBOX_READ_ONLY_CODE,
  AfAttachRetryRequest,
  type AfAttachRetryResponse,
  type AfState,
  DEFAULT_UI_REFLECT_DEADLINE_MS,
  DeviceDiscoveryRequestSchema,
  DeviceDiscoveryResponseSchema,
  DevicePermissionRequestSchema,
  DevicePermissionResponseSchema,
  DeviceQueryRequestSchema,
  FeatureStatusResponseSchema,
  type MessageSender,
  Settings,
  type SettingsPatch,
  utf8ByteLength,
} from "@codeden/contracts";
import { providerAvailability } from "@/components/composer/model-picker/logic";
import type { CodeDenClient } from "../client";
import { mockDecisionMetricsApi } from "../decision-metrics-api";
import { mockDiagnosticsApi } from "../diagnostics-api";
import { ApiRequestError } from "../http";
import { mockIncidentsApi } from "../incidents-api";
import { createMockProviderAccountsApi } from "../provider-accounts-api";
import { mockQaApi } from "../qa-api";
import { mockStudiosApi } from "../studios-api";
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
      return { status: "compacting" as const };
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
        `You are taking over a coding task from another AgentFlow session, "${source.title ?? source.purpose}". You don't have its conversation: this brief is what it did.`,
        `## The task\n\n${source.purpose}`,
        "## Where it got to\n\nThe server writes this from the session's transcript.",
        req.note
          ? `## What to do next (from the user)\n\n${req.note}`
          : "## What to do next\n\nContinue the work where it left off.",
      ].join("\n\n");
      runTurn(id, brief, "codeden");
      return delay({ sessionId: id }, 400);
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
        `You are an independent reviewer. Review the changes another AgentFlow session made, "${source.title ?? source.purpose}". This session is read-only.`,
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
      running: (sessionId) => running.has(sessionId),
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
        worktreeRemovedAt: before.worktreePath ? now : null,
      });
      const session = world.snapshot.sessions.find((s) => s.id === sessionId) ?? before;
      return {
        session,
        worktree: { status: before.worktreePath ? "removed" : "none", message: null },
      };
    },
    async unarchiveSession(sessionId) {
      world.updateSession(sessionId, { archivedAt: null });
      const session = world.snapshot.sessions.find((s) => s.id === sessionId);
      if (!session) throw new Error("Session not found");
      return session;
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
    async discoverDeviceQueries(input) {
      const parsed = DeviceDiscoveryRequestSchema.parse(input);
      return DeviceDiscoveryResponseSchema.parse({
        schema: 1,
        deviceId: parsed.deviceId,
        online: false,
        supportedKinds: [],
        allowedKinds: [],
        availableKinds: [],
        presenceExpiresInMs: 0,
      });
    },
    async setDeviceQueryPermission(input) {
      const parsed = DevicePermissionRequestSchema.parse(input);
      return DevicePermissionResponseSchema.parse({
        allowed: parsed.allow,
        deviceId: parsed.deviceId,
        queryKind: parsed.queryKind,
        permissionVersion: 1,
      });
    },
    async askDevice(input) {
      DeviceQueryRequestSchema.parse(input);
      throw new ApiRequestError(503, "source_unavailable", "Selected device is offline");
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
    async getAfState(): Promise<AfState> {
      return (
        world.snapshot.af ?? {
          state_root: null,
          host_state_root: null,
          state_root_mismatch: false,
          state_root_warning: null,
          hold: null,
          projects: [],
          cards: [],
          runs: [],
        }
      );
    },
    async getAfDiagnostics() {
      return {
        enabled: true,
        defaultUiDeadlineMs: DEFAULT_UI_REFLECT_DEADLINE_MS,
        traces: [],
        drafts: [],
        summary: { deskDrafts: 0, coreDrafts: 0 as const },
      };
    },
    async compareAfDiagnostics(input) {
      return {
        enabled: true,
        targetKey: `${input.projectId}:mock`,
        triggerSource: input.triggerSource ?? "terminal",
        stage: "unknown" as const,
        stageLabel: AF_CANCELLATION_STAGE_LABEL.unknown,
        verdict: "insufficient_evidence" as const,
        verdictLabel: AF_DIAGNOSIS_VERDICT_LABEL.insufficient_evidence,
        reasonCode: "mock_mode",
        coreCardState: null,
        uiCardState: input.uiCardState,
        timings: {
          buttonToAfResponseMs: null,
          afResponseToBoardSnapshotMs: null,
          watchNotifiedAtObserved: false,
          watchToBoardSnapshotMs: null,
          boardSnapshotToUiRenderMs: null,
          elapsedSinceBoardSnapshotMs: null,
          observationSource: null,
        },
        uiDeadlineMs: input.uiDeadlineMs ?? DEFAULT_UI_REFLECT_DEADLINE_MS,
        deskDraftsCreated: 0,
        coreDraftsCreated: 0 as const,
        draft: null,
        coreEvidence: {
          found: false,
          coreCardState: null,
          desired: null,
          intentPending: null,
          cleanupPendingCount: null,
          requestState: null,
        },
      };
    },
    async reportAfRender() {},
    async toggleAfDiagnostics(enabled) {
      return { enabled };
    },
    incidents: mockIncidentsApi(),
    qa: mockQaApi(),
    studios: mockStudiosApi(),
    decisionMetrics: mockDecisionMetricsApi(),
    diagnostics: mockDiagnosticsApi(),
    ...workbenchApi(world),
    ...mockFeatureApis(world),
    ...mockAfCompositionsApi(world),
    ...mockOrchestration(world, {
      sendMessage: (id, input, mode) => client.sendMessage(id, input, mode),
      createSession,
    }),
    providerAccounts: createMockProviderAccountsApi(),
  };
  return client;
}
