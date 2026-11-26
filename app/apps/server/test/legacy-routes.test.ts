import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type {
  InboxDismissFilter,
  InboxItem,
  ProviderInfo,
  RunnerCommand,
  Session,
} from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it, vi } from "vitest";
import WebSocket from "ws";
import {
  type AfLegacyGuardBacking,
  type AfLegacyRouteGuard,
  type AfRunDesired,
  createAfLegacyRouteGuard,
  DEFAULT_AF_LEGACY_GUARD,
  isPureSlashCommand,
} from "../src/af/legacy-guard";
import { createLiveAfLegacyGuard } from "../src/af/live-legacy-guard";
import { ProjectionDb } from "../src/af/projection-db";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { ensureHome } from "../src/paths";
import { TerminalBridge } from "../src/realtime/terminals";
import { inboxRoutes } from "../src/routes/inbox";
import { projectRoutes } from "../src/routes/projects";
import { sessionRoutes } from "../src/routes/sessions";
import { errorResponse } from "../src/routes/validate";
import { workbenchRoutes } from "../src/routes/workbench";
import { type RunningServer, startServer } from "../src/server";
import { createServices } from "../src/services/container";
import type { Exec } from "../src/services/exec";
import {
  type RunnerPort,
  type RunnerRouter,
  runnerHasLiveAfWorker,
} from "../src/services/runner-port";
import { MemorySecretStore } from "../src/services/secrets";
import { SettingsStore } from "../src/settings-store";

const TOKEN = "c".repeat(64);

const tempDirs: string[] = [];
const activeServers: RunningServer[] = [];

function createTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-legacy-routes-"));
  tempDirs.push(dir);
  return dir;
}

const noopExec: Exec = async () => ({
  code: 1,
  stdout: "",
  stderr: "",
  notFound: true,
  timedOut: false,
  path: null,
});

afterEach(async () => {
  await new Promise((r) => setImmediate(r));
  while (activeServers.length > 0) {
    const srv = activeServers.pop();
    if (srv) await srv.close();
  }
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

interface TestAfRunRecord {
  run: string;
  origin?: string;
  projectId?: string;
  desired: AfRunDesired;
  hasLiveWorker?: boolean;
  worktree: string;
}

interface TestState {
  runs: Map<string, TestAfRunRecord>;
  sessionToRun: Map<string, string>;
  afProjects: Set<string>;
  afProjectPaths: Set<string>;
  afInbox: Map<string, { hint?: string; projectId?: string; sessionId?: string; kind?: string }>;
  abortedRuns: string[];
  closedRuns: string[];
}

function createTestBacking(): {
  state: TestState;
  backing: AfLegacyGuardBacking;
  guard: AfLegacyRouteGuard;
} {
  const state: TestState = {
    runs: new Map(),
    sessionToRun: new Map(),
    afProjects: new Set(),
    afProjectPaths: new Set(),
    afInbox: new Map(),
    abortedRuns: [],
    closedRuns: [],
  };

  const backing: AfLegacyGuardBacking = {
    sessionRun: (session) => state.sessionToRun.get(session.id) ?? null,
    runStatus: (runId) => {
      const rec = state.runs.get(runId);
      if (!rec) return null;
      return {
        run: rec.run,
        projectId: rec.projectId ?? null,
        desired: rec.desired,
        hasLiveWorker: rec.hasLiveWorker,
        worktree: rec.worktree,
      };
    },
    registeredWorktrees: () => [...state.runs.values()].map((r) => r.worktree),
    isAfProject: (projectId, projectPath) =>
      state.afProjects.has(projectId) ||
      (Boolean(projectPath) && state.afProjectPaths.has(projectPath as string)),
    inboxOrigin: (id) => {
      const entry = state.afInbox.get(id);
      return entry ? { afOrigin: true, hint: entry.hint } : { afOrigin: false };
    },
    afInboxIdsForFilter: (filter: InboxDismissFilter) => {
      const out: string[] = [];
      for (const [id, entry] of state.afInbox.entries()) {
        if (filter.projectId && entry.projectId !== filter.projectId) continue;
        if (filter.sessionId && entry.sessionId !== filter.sessionId) continue;
        if (filter.kinds && entry.kind && !filter.kinds.includes(entry.kind as never)) continue;
        out.push(id);
      }
      return out;
    },
    abortRun: async (runId) => {
      state.abortedRuns.push(runId);
      const rec = state.runs.get(runId);
      if (rec) rec.desired = "aborted";
      return true;
    },
    closeRun: async (runId) => {
      state.closedRuns.push(runId);
    },
  };

  return { state, backing, guard: createAfLegacyRouteGuard(backing) };
}

async function startTestServer(
  dataDir: string,
  afLegacyGuard?: AfLegacyRouteGuard,
): Promise<RunningServer> {
  const srv = await startServer({
    port: 0,
    dataDir,
    token: TOKEN,
    runner: false,
    secrets: "memory",
    checkSetupOnStart: false,
    exec: noopExec,
    github: { sync: false },
    afLegacyGuard,
  });
  activeServers.push(srv);
  return srv;
}

async function api(
  srv: RunningServer,
  method: string,
  path: string,
  body?: unknown,
): Promise<{ status: number; body: Record<string, unknown> }> {
  const res = await fetch(`${srv.url}/api${path}`, {
    method,
    headers: {
      authorization: `Bearer ${TOKEN}`,
      ...(body !== undefined ? { "content-type": "application/json" } : {}),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  return {
    status: res.status,
    body: text ? (JSON.parse(text) as Record<string, unknown>) : {},
  };
}

function makeSessionRecord(overrides: Partial<Session> & { id: string; cwd: string }): Session {
  const now = new Date().toISOString();
  return {
    projectId: null,
    role: "agent",
    parentSessionId: null,
    startedBy: { kind: "user" },
    purpose: "test session",
    workKey: `work:${overrides.id}`,
    scope: { projectId: overrides.projectId ?? null },
    progress: null,
    title: "Test",
    provider: "claude",
    model: null,
    effort: null,
    autonomy: "supervised",
    planMode: false,
    checks: null,
    status: "idle",
    worktreePath: null,
    branch: "feat/test",
    baseBranch: "main",
    issue: null,
    pr: null,
    resumeToken: "resume-1",
    runnerId: null,
    automationRunId: null,
    rootThreadId: "thread-1",
    createdAt: now,
    updatedAt: now,
    endedAt: null,
    ...overrides,
  };
}

function seedInboxItem(srv: RunningServer, id: string, extra: Partial<InboxItem> = {}): InboxItem {
  const now = new Date().toISOString();
  const item: InboxItem = {
    id,
    kind: "message",
    status: "open",
    priority: "normal",
    notify: "factory",
    title: id,
    body: null,
    projectId: null,
    sessionId: null,
    threadId: null,
    itemId: null,
    requestId: null,
    issue: null,
    pr: null,
    automationRunId: null,
    createdAt: now,
    updatedAt: now,
    resolvedAt: null,
    resolution: null,
    ...extra,
  };
  return srv.services.inbox.put(item);
}

function createFakeRunnerPort(calls: RunnerCommand[]): RunnerPort {
  const claude: ProviderInfo = {
    id: "claude",
    displayName: "Claude",
    capabilities: {
      resume: true,
      steer: true,
      interrupt: true,
      approvals: true,
      userQuestions: true,
      subagents: true,
      rollback: true,
      fork: true,
      images: true,
      planMode: true,
      reasoningEffort: false,
      mcp: true,
      skills: true,
      readOnly: true,
      compact: true,
      vendorHistory: false,
      mcpStatus: false,
    },
    models: [],
  };
  return {
    isConnected: () => true,
    runnerId: () => "fake-runner",
    providers: () => [claude],
    mcpProxyUrl: () => null,
    waitForConnection: async () => true,
    request: (async (command: RunnerCommand) => {
      calls.push(command);
      if (command.name === "pty.open") return { pid: 4242 };
      if (command.name === "checkpoint.list") return { checkpoints: [{ index: 0 }] };
      if (command.name === "provider.fork") return { resumeToken: "forked-token" };
      if (command.name === "workspace.remove") return { discardedChanges: false };
      return {};
    }) as RunnerPort["request"],
  };
}

describe("M1 C7 legacy CodeDen route guards", () => {
  it("enumerates all mutating routes in sessions.ts and inbox.ts with zero uncovered routes", async () => {
    const dir = createTempDir();
    const srv = await startTestServer(dir);
    const sessionsRouter = sessionRoutes(srv.services, TOKEN, DEFAULT_AF_LEGACY_GUARD);
    const workbenchRouter = workbenchRoutes(srv.services, DEFAULT_AF_LEGACY_GUARD);
    const inboxRouter = inboxRoutes(srv.services, DEFAULT_AF_LEGACY_GUARD);
    const projectsRouter = projectRoutes(srv.services, DEFAULT_AF_LEGACY_GUARD);

    const registeredSessions = [...sessionsRouter.routes, ...workbenchRouter.routes]
      .filter((r) => r.method !== "GET" && r.method !== "HEAD")
      .map((r) => `${r.method} /api/sessions${r.path === "/" ? "" : r.path}`);
    const registeredInbox = inboxRouter.routes
      .filter((r) => r.method !== "GET" && r.method !== "HEAD")
      .map((r) => `${r.method} /api/inbox${r.path === "/" ? "" : r.path}`);
    const registeredProjectDelete = projectsRouter.routes
      .filter((r) => r.method === "DELETE")
      .map((r) => `${r.method} /api/projects${r.path}`);

    const expectedSection5MutatingRoutes = [
      "POST /api/sessions",
      "PATCH /api/sessions/:id",
      "POST /api/sessions/:id/messages",
      "POST /api/sessions/:id/steer",
      "POST /api/sessions/:id/interrupt",
      "POST /api/sessions/:id/compact",
      "POST /api/sessions/:id/respond",
      "POST /api/sessions/:id/stop",
      "POST /api/sessions/:id/fork",
      "POST /api/sessions/:id/side-chat",
      "POST /api/sessions/:id/handoff",
      "POST /api/sessions/:id/review",
      "POST /api/sessions/:id/promote",
      "POST /api/sessions/:id/archive",
      "POST /api/sessions/:id/unarchive",
      "PATCH /api/sessions/:id/queue/:messageId",
      "DELETE /api/sessions/:id/queue/:messageId",
      "POST /api/sessions/:id/queue/:messageId/send-now",
      "POST /api/sessions/:id/diff",
      "POST /api/sessions/:id/restore",
      "POST /api/sessions/:id/git/commit",
      "POST /api/sessions/:id/git/push",
      "POST /api/inbox/dismiss",
      "POST /api/inbox/restore",
      "POST /api/inbox/:id/resolve",
      "POST /api/inbox/:id/retry",
      "DELETE /api/projects/:id",
    ];

    const actual = [
      ...new Set([...registeredSessions, ...registeredInbox, ...registeredProjectDelete]),
    ].sort();
    expect(actual).toEqual([...expectedSection5MutatingRoutes].sort());

    const rowPolicies: Array<{
      route: string;
      method: string;
      path: (ids: { afLive: string; afPaused: string; afDone: string; nonAf: string }) => string;
      body?: unknown;
      afExpectedStatus: number;
      nonAfExpectedStatus: number;
    }> = [
      {
        route: "POST /api/sessions",
        method: "POST",
        path: () => "/sessions",
        body: { projectId: "missing" },
        afExpectedStatus: 409,
        nonAfExpectedStatus: 404,
      },
      {
        route: "PATCH /api/sessions/:id",
        method: "PATCH",
        path: ({ afPaused }) => `/sessions/${afPaused}`,
        body: { title: "Table Patch" },
        afExpectedStatus: 200,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/messages",
        method: "POST",
        path: ({ afPaused }) => `/sessions/${afPaused}/messages`,
        body: { input: { text: "hi", attachments: [] } },
        afExpectedStatus: 409,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/steer",
        method: "POST",
        path: ({ afPaused }) => `/sessions/${afPaused}/steer`,
        body: { input: { text: "steer", attachments: [] } },
        afExpectedStatus: 409,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/interrupt",
        method: "POST",
        path: ({ afPaused }) => `/sessions/${afPaused}/interrupt`,
        afExpectedStatus: 200,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/compact",
        method: "POST",
        path: ({ afPaused }) => `/sessions/${afPaused}/compact`,
        afExpectedStatus: 409,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/respond",
        method: "POST",
        path: ({ afPaused }) => `/sessions/${afPaused}/respond`,
        body: { requestId: "r1", response: { kind: "approval", decision: "allow_once" } },
        afExpectedStatus: 200,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/stop",
        method: "POST",
        path: ({ afLive }) => `/sessions/${afLive}/stop`,
        afExpectedStatus: 200,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/fork",
        method: "POST",
        path: ({ afLive }) => `/sessions/${afLive}/fork`,
        body: {},
        afExpectedStatus: 409,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/side-chat",
        method: "POST",
        path: ({ afLive }) => `/sessions/${afLive}/side-chat`,
        body: { question: "Quick question" },
        afExpectedStatus: 200,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/handoff",
        method: "POST",
        path: ({ afLive }) => `/sessions/${afLive}/handoff`,
        body: { provider: "claude" },
        afExpectedStatus: 409,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/review",
        method: "POST",
        path: ({ afLive }) => `/sessions/${afLive}/review`,
        body: { provider: "claude" },
        afExpectedStatus: 409,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/promote",
        method: "POST",
        path: ({ afLive }) => `/sessions/${afLive}/promote`,
        body: { target: "note" },
        afExpectedStatus: 409,
        nonAfExpectedStatus: 400,
      },
      {
        route: "POST /api/sessions/:id/archive",
        method: "POST",
        path: ({ afPaused }) => `/sessions/${afPaused}/archive`,
        body: {},
        afExpectedStatus: 409,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/unarchive",
        method: "POST",
        path: ({ afDone }) => `/sessions/${afDone}/unarchive`,
        afExpectedStatus: 200,
        nonAfExpectedStatus: 200,
      },
      {
        route: "PATCH /api/sessions/:id/queue/:messageId",
        method: "PATCH",
        path: ({ afLive }) => `/sessions/${afLive}/queue/q-row`,
        body: { text: "updated" },
        afExpectedStatus: 200,
        nonAfExpectedStatus: 200,
      },
      {
        route: "DELETE /api/sessions/:id/queue/:messageId",
        method: "DELETE",
        path: ({ afLive }) => `/sessions/${afLive}/queue/q-row`,
        afExpectedStatus: 200,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/queue/:messageId/send-now",
        method: "POST",
        path: ({ afPaused }) => `/sessions/${afPaused}/queue/q-row/send-now`,
        afExpectedStatus: 409,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/diff",
        method: "POST",
        path: ({ afLive }) => `/sessions/${afLive}/diff`,
        body: { kind: "session" },
        afExpectedStatus: 200,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/restore",
        method: "POST",
        path: ({ afLive }) => `/sessions/${afLive}/restore`,
        body: { paths: ["a.ts"], index: 1 },
        afExpectedStatus: 409,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/git/commit",
        method: "POST",
        path: ({ afLive }) => `/sessions/${afLive}/git/commit`,
        body: { message: "c" },
        afExpectedStatus: 409,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/sessions/:id/git/push",
        method: "POST",
        path: ({ afLive }) => `/sessions/${afLive}/git/push`,
        body: {},
        afExpectedStatus: 409,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/inbox/dismiss",
        method: "POST",
        path: () => "/inbox/dismiss",
        body: { ids: ["af:row:1", "cd:row:1"] },
        afExpectedStatus: 200,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/inbox/restore",
        method: "POST",
        path: () => "/inbox/restore",
        body: { ids: ["af:row:1", "cd:row:1"] },
        afExpectedStatus: 200,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/inbox/:id/resolve",
        method: "POST",
        path: () => "/inbox/af:row:1/resolve",
        body: { status: "resolved" },
        afExpectedStatus: 409,
        nonAfExpectedStatus: 200,
      },
      {
        route: "POST /api/inbox/:id/retry",
        method: "POST",
        path: () => "/inbox/af:row:1/retry",
        afExpectedStatus: 409,
        nonAfExpectedStatus: 200,
      },
      {
        route: "DELETE /api/projects/:id",
        method: "DELETE",
        path: () => "/projects/proj-af",
        afExpectedStatus: 409,
        nonAfExpectedStatus: 200,
      },
    ];
    expect(rowPolicies.map((p) => p.route).sort()).toEqual(actual);

    const tableDir = createTempDir();
    const tableWt = join(tableDir, "wt", "int-row");
    mkdirSync(tableWt, { recursive: true });
    const { state: tblState, guard: tblGuard } = createTestBacking();
    tblState.runs.set("run-row-live", {
      run: "run-row-live",
      desired: "live",
      hasLiveWorker: true,
      worktree: tableWt,
    });
    tblState.runs.set("run-row-paused", {
      run: "run-row-paused",
      desired: "paused",
      hasLiveWorker: false,
      worktree: join(tableDir, "wt", "int-row-p"),
    });
    tblState.runs.set("run-row-done", {
      run: "run-row-done",
      desired: "done",
      hasLiveWorker: false,
      worktree: join(tableDir, "wt", "int-row-d"),
    });
    tblState.afProjects.add("proj-af");
    tblState.afInbox.set("af:row:1", { hint: "POST /api/af/act" });

    const tblSrv = await startTestServer(tableDir, tblGuard);
    const repoPath = join(tableDir, "repo");
    mkdirSync(repoPath, { recursive: true });
    const pNonAfRes = await api(tblSrv, "POST", "/projects", {
      source: { type: "local", path: repoPath },
    });
    const projNonAfId = (pNonAfRes.body.project as { id: string }).id;
    for (const [id, status] of [
      ["row-af-live", "running"],
      ["row-af-paused", "running"],
      ["row-af-done", "idle"],
      ["row-non-af", "running"],
    ] as const) {
      tblSrv.services.sessionRepo.create(makeSessionRecord({ id, cwd: repoPath, status }), {
        workspaceMode: "worktree",
        workspaceFallback: null,
        forced: null,
        queuedBehind: [],
      });
    }
    tblState.sessionToRun.set("row-af-live", "run-row-live");
    tblState.sessionToRun.set("row-af-paused", "run-row-paused");
    tblState.sessionToRun.set("row-af-done", "run-row-done");
    seedInboxItem(tblSrv, "cd:row:1");
    seedInboxItem(tblSrv, "cd:row:failed", {
      kind: "run_failed",
      notify: "failure",
      sessionId: "row-non-af",
    });

    const spies = [
      vi.spyOn(tblSrv.services.sessions, "send").mockResolvedValue({ status: "sent" }),
      vi.spyOn(tblSrv.services.sessions, "steer").mockResolvedValue(undefined),
      vi.spyOn(tblSrv.services.sessions, "interrupt").mockResolvedValue(undefined),
      vi.spyOn(tblSrv.services.sessions, "compact").mockResolvedValue({ status: "compacting" }),
      vi.spyOn(tblSrv.services.sessions, "respond").mockResolvedValue(undefined),
      vi.spyOn(tblSrv.services.sessions, "fork").mockResolvedValue({ sessionId: "f" }),
      vi.spyOn(tblSrv.services.sessions, "sideChat").mockResolvedValue({ sessionId: "sc" }),
      vi.spyOn(tblSrv.services.sessions, "handoff").mockResolvedValue({ sessionId: "h" }),
      vi.spyOn(tblSrv.services.sessions, "review").mockResolvedValue({ sessionId: "r" }),
      vi.spyOn(tblSrv.services.factory, "providerRunnableNow").mockResolvedValue({
        runnable: true,
        reason: null,
        until: null,
        detail: null,
        fix: null,
        message: null,
      }),
      vi.spyOn(tblSrv.services.worktreeCleanup, "archive").mockResolvedValue({
        session: tblSrv.services.sessionRepo.get("row-non-af"),
        worktree: { status: "none", message: null },
      }),
      vi.spyOn(tblSrv.services.queue, "edit").mockReturnValue({
        id: "q-row",
        sessionId: "row-af-live",
        input: { text: "updated", attachments: [] },
        from: "user",
        createdAt: new Date().toISOString(),
      }),
      vi.spyOn(tblSrv.services.queue, "delete").mockReturnValue(undefined),
      vi.spyOn(tblSrv.services.queue, "sendNow").mockResolvedValue({ status: "steered" }),
      vi.spyOn(tblSrv.services.workbench, "diff").mockResolvedValue({} as never),
      vi.spyOn(tblSrv.services.workbench, "restore").mockResolvedValue({} as never),
      vi.spyOn(tblSrv.services.workbench, "commit").mockResolvedValue({ commit: null }),
      vi.spyOn(tblSrv.services.workbench, "push").mockResolvedValue({
        remote: "origin",
        branch: "main",
      }),
    ];

    const tableRouter = new Hono()
      .onError((err, c) => errorResponse(err, c))
      .route("/sessions", sessionRoutes(tblSrv.services, TOKEN, tblGuard))
      .route("/sessions", workbenchRoutes(tblSrv.services, tblGuard))
      .route("/inbox", inboxRoutes(tblSrv.services, tblGuard))
      .route("/projects", projectRoutes(tblSrv.services, tblGuard));

    try {
      for (const policy of rowPolicies) {
        const afPath =
          policy.route === "POST /api/sessions"
            ? "/sessions"
            : policy.path({
                afLive: "row-af-live",
                afPaused: "row-af-paused",
                afDone: "row-af-done",
                nonAf: "row-non-af",
              });
        const afBody =
          policy.route === "POST /api/sessions"
            ? { projectId: projNonAfId, workspace: { mode: "existing", path: tableWt } }
            : policy.body;
        const afRes = await tableRouter.request(afPath, {
          method: policy.method,
          headers: afBody !== undefined ? { "content-type": "application/json" } : undefined,
          body: afBody !== undefined ? JSON.stringify(afBody) : undefined,
        });
        expect(afRes.status, `${policy.route} af`).toBe(policy.afExpectedStatus);

        const nonAfPath =
          policy.route === "DELETE /api/projects/:id"
            ? `/projects/${projNonAfId}`
            : policy.route === "POST /api/inbox/:id/resolve"
              ? "/inbox/cd:row:1/resolve"
              : policy.route === "POST /api/inbox/:id/retry"
                ? "/inbox/cd:row:failed/retry"
                : policy.path({
                    afLive: "row-non-af",
                    afPaused: "row-non-af",
                    afDone: "row-non-af",
                    nonAf: "row-non-af",
                  });
        const nonAfRes = await tableRouter.request(nonAfPath, {
          method: policy.method,
          headers: policy.body !== undefined ? { "content-type": "application/json" } : undefined,
          body: policy.body !== undefined ? JSON.stringify(policy.body) : undefined,
        });
        expect(nonAfRes.status, `${policy.route} non-af`).toBe(policy.nonAfExpectedStatus);
      }
    } finally {
      for (const s of spies) s.mockRestore();
    }
  });

  it("blocks POST /api/sessions targeting inside af run worktrees with 409 while preserving outside cwds", async () => {
    const dir = createTempDir();
    const repoDir = join(dir, "repo");
    const wtDir = join(dir, "worktrees", "int-run-1");
    const nestedDir = join(wtDir, "packages", "sub");
    const siblingDir = join(dir, "worktrees", "int-run-10");
    const symlinkTarget = join(dir, "wt-alias");
    mkdirSync(repoDir, { recursive: true });
    mkdirSync(nestedDir, { recursive: true });
    mkdirSync(siblingDir, { recursive: true });
    symlinkSync(wtDir, symlinkTarget);

    const { state, guard } = createTestBacking();
    state.runs.set("run-1", {
      run: "run-1",
      projectId: "p-af",
      desired: "live",
      hasLiveWorker: true,
      worktree: wtDir,
    });

    const srv = await startTestServer(dir, guard);
    const createdProj = await api(srv, "POST", "/projects", {
      source: { type: "local", path: repoDir },
    });
    expect(createdProj.status).toBe(201);
    const projectId = (createdProj.body.project as { id: string }).id;

    const exactBlocked = await api(srv, "POST", "/sessions", {
      projectId,
      workspace: { mode: "existing", path: wtDir },
    });
    expect(exactBlocked.status).toBe(409);

    const nestedBlocked = await api(srv, "POST", "/sessions", {
      projectId,
      workspace: { mode: "existing", path: nestedDir },
    });
    expect(nestedBlocked.status).toBe(409);

    const symlinkBlocked = await api(srv, "POST", "/sessions", {
      projectId,
      workspace: { mode: "existing", path: join(symlinkTarget, "packages") },
    });
    expect(symlinkBlocked.status).toBe(409);

    const projInWtRes = await api(srv, "POST", "/projects", {
      source: { type: "local", path: wtDir },
    });
    expect(projInWtRes.status).toBe(201);
    const projInWtId = (projInWtRes.body.project as { id: string }).id;
    const projectPathBlocked = await api(srv, "POST", "/sessions", { projectId: projInWtId });
    expect(projectPathBlocked.status).toBe(409);

    const siblingAllowed = await api(srv, "POST", "/sessions", {
      projectId,
      workspace: { mode: "existing", path: siblingDir },
    });
    expect(siblingAllowed.status).toBe(200);

    const normalAllowed = await api(srv, "POST", "/sessions", {
      projectId,
      workspace: { mode: "repo_root" },
    });
    expect(normalAllowed.status).toBe(200);
  });

  it("enforces every M1.md section 5 session route rule for both af and non-af sessions", async () => {
    const dir = createTempDir();
    const repoDir = join(dir, "repo");
    const afWtDir = join(dir, "wt", "int-run-live");
    const nonAfWtDir = join(dir, "wt", "codeden-s1");
    mkdirSync(repoDir, { recursive: true });
    mkdirSync(afWtDir, { recursive: true });
    mkdirSync(nonAfWtDir, { recursive: true });

    const { state, guard } = createTestBacking();
    state.runs.set("run-live", {
      run: "run-live",
      origin: "card:1",
      desired: "live",
      hasLiveWorker: true,
      worktree: afWtDir,
    });
    state.runs.set("run-paused", {
      run: "run-paused",
      origin: "card:2",
      desired: "paused",
      hasLiveWorker: false,
      worktree: join(dir, "wt", "int-run-paused"),
    });
    state.runs.set("run-done", {
      run: "run-done",
      origin: "card:3",
      desired: "done",
      hasLiveWorker: false,
      worktree: join(dir, "wt", "int-run-done"),
    });
    state.runs.set("run-aborted", {
      run: "run-aborted",
      origin: "card:4",
      desired: "aborted",
      hasLiveWorker: false,
      worktree: join(dir, "wt", "int-run-aborted"),
    });

    const srv = await startTestServer(dir, guard);
    const projRes = await api(srv, "POST", "/projects", {
      source: { type: "local", path: repoDir },
    });
    const projectId = (projRes.body.project as { id: string }).id;

    const afLive = makeSessionRecord({
      id: "sess-af-live",
      projectId,
      cwd: repoDir,
      worktreePath: afWtDir,
      status: "running",
    });
    const afPaused = makeSessionRecord({
      id: "sess-af-paused",
      projectId,
      cwd: repoDir,
      worktreePath: join(dir, "wt", "int-run-paused"),
      status: "running",
    });
    const afDone = makeSessionRecord({
      id: "sess-af-done",
      projectId,
      cwd: repoDir,
      worktreePath: join(dir, "wt", "int-run-done"),
      status: "idle",
    });
    const afAborted = makeSessionRecord({
      id: "sess-af-aborted",
      projectId,
      cwd: repoDir,
      worktreePath: join(dir, "wt", "int-run-aborted"),
      status: "stopped",
    });
    const nonAf = makeSessionRecord({
      id: "sess-non-af",
      projectId,
      cwd: repoDir,
      worktreePath: nonAfWtDir,
      status: "idle",
    });

    for (const s of [afLive, afPaused, afDone, afAborted, nonAf]) {
      srv.services.sessionRepo.create(s, {
        workspaceMode: "worktree",
        workspaceFallback: null,
        forced: null,
        queuedBehind: [],
      });
    }
    state.sessionToRun.set("sess-af-live", "run-live");
    state.sessionToRun.set("sess-af-paused", "run-paused");
    state.sessionToRun.set("sess-af-done", "run-done");
    state.sessionToRun.set("sess-af-aborted", "run-aborted");

    const runnerCalls: RunnerCommand[] = [];
    const fakeRunner = createFakeRunnerPort(runnerCalls);
    const routeApp = new Hono()
      .onError((err, c) => errorResponse(err, c))
      .route(
        "/",
        sessionRoutes(
          {
            ...srv.services,
            runner: fakeRunner,
            runners: {
              home: () => fakeRunner,
              forSession: () => fakeRunner,
              forRunnerId: () => fakeRunner,
            } as unknown as RunnerRouter,
          },
          TOKEN,
          guard,
        ),
      );

    const callSessionRoute = async (method: string, path: string, body?: unknown) => {
      const res = await routeApp.request(path, {
        method,
        headers: body !== undefined ? { "content-type": "application/json" } : undefined,
        body: body !== undefined ? JSON.stringify(body) : undefined,
      });
      const json = (await res.json().catch(() => ({}))) as Record<string, unknown>;
      return { status: res.status, body: json };
    };

    const patchAf = await callSessionRoute("PATCH", "/sess-af-paused", { title: "Updated Title" });
    expect(patchAf.status).toBe(200);
    expect(patchAf.body.title).toBe("Updated Title");

    const patchNonAf = await callSessionRoute("PATCH", "/sess-non-af", { title: "Normal Title" });
    expect(patchNonAf.status).toBe(200);

    const msgPaused = await callSessionRoute("POST", "/sess-af-paused/messages", {
      input: { text: "hello", attachments: [] },
    });
    expect(msgPaused.status).toBe(409);

    const msgLive = await callSessionRoute("POST", "/sess-af-live/messages", {
      input: { text: "hello", attachments: [] },
    });
    expect(msgLive.status).toBe(200);
    expect(msgLive.body).toEqual({ status: "queued" });

    const steerPaused = await callSessionRoute("POST", "/sess-af-paused/steer", {
      input: { text: "steer text", attachments: [] },
    });
    expect(steerPaused.status).toBe(409);

    const msgId = srv.services.queue.list("sess-af-live")[0]?.id ?? "missing-msg";

    const sendSpy = vi.spyOn(srv.services.sessions, "send").mockResolvedValue({ status: "sent" });
    const steerSpy = vi.spyOn(srv.services.sessions, "steer").mockResolvedValue(undefined);
    const interruptSpy = vi.spyOn(srv.services.sessions, "interrupt").mockResolvedValue(undefined);
    const compactSpy = vi
      .spyOn(srv.services.sessions, "compact")
      .mockResolvedValue({ status: "compacting" });
    const respondSpy = vi.spyOn(srv.services.sessions, "respond").mockResolvedValue(undefined);
    const stopSpy = vi.spyOn(srv.services.sessions, "stop");
    const forkSpy = vi.spyOn(srv.services.sessions, "fork").mockResolvedValue({ sessionId: "f1" });
    const handoffSpy = vi
      .spyOn(srv.services.sessions, "handoff")
      .mockResolvedValue({ sessionId: "h1" });
    const reviewSpy = vi
      .spyOn(srv.services.sessions, "review")
      .mockResolvedValue({ sessionId: "r1" });
    const cleanupSpy = vi.spyOn(srv.services.worktreeCleanup, "archive");
    const queueSendNowSpy = vi
      .spyOn(srv.services.queue, "sendNow")
      .mockResolvedValue({ status: "steered" });

    expect(
      (
        await callSessionRoute("POST", "/sess-af-live/steer", {
          input: { text: "steer live", attachments: [] },
        })
      ).status,
    ).toBe(200);
    expect(steerSpy).toHaveBeenCalledWith("sess-af-live", { text: "steer live", attachments: [] });

    expect((await callSessionRoute("POST", "/sess-af-paused/interrupt")).status).toBe(200);
    expect(interruptSpy).toHaveBeenCalledWith("sess-af-paused");

    expect(
      (
        await callSessionRoute("POST", "/sess-af-paused/respond", {
          requestId: "req-1",
          response: { kind: "approval", decision: "allow_once" },
        })
      ).status,
    ).toBe(200);
    expect(respondSpy).toHaveBeenCalledTimes(1);

    expect((await callSessionRoute("POST", "/sess-af-paused/compact")).status).toBe(409);
    expect(compactSpy).not.toHaveBeenCalled();

    expect((await callSessionRoute("POST", "/sess-af-live/compact")).status).toBe(200);
    expect(compactSpy).toHaveBeenCalledWith("sess-af-live");

    const patchQueue = await callSessionRoute("PATCH", `/sess-af-live/queue/${msgId}`, {
      text: "edited",
    });
    expect(patchQueue.status).toBe(200);
    const sendNowPaused = await callSessionRoute("POST", "/sess-af-paused/queue/msg-1/send-now");
    expect(sendNowPaused.status).toBe(409);
    expect(queueSendNowSpy).not.toHaveBeenCalled();

    const sendNowLive = await callSessionRoute("POST", `/sess-af-live/queue/${msgId}/send-now`);
    expect(sendNowLive.status).toBe(200);
    expect(queueSendNowSpy).toHaveBeenCalledWith("sess-af-live", msgId);

    const deleteQueue = await callSessionRoute("DELETE", `/sess-af-live/queue/${msgId}`);
    expect(deleteQueue.status).toBe(200);

    for (const op of ["fork", "handoff", "review"] as const) {
      const payload = op === "fork" ? {} : { provider: "claude" };
      const blocked = await callSessionRoute("POST", `/sess-af-live/${op}`, payload);
      expect(blocked.status).toBe(409);
    }
    expect(forkSpy).not.toHaveBeenCalled();
    expect(handoffSpy).not.toHaveBeenCalled();
    expect(reviewSpy).not.toHaveBeenCalled();

    expect((await callSessionRoute("POST", "/sess-non-af/fork", {})).status).toBe(200);
    expect(
      (await callSessionRoute("POST", "/sess-non-af/handoff", { provider: "claude" })).status,
    ).toBe(200);
    expect(
      (await callSessionRoute("POST", "/sess-non-af/review", { provider: "claude" })).status,
    ).toBe(200);
    expect(forkSpy).toHaveBeenCalledTimes(1);
    expect(handoffSpy).toHaveBeenCalledTimes(1);
    expect(reviewSpy).toHaveBeenCalledTimes(1);

    expect((await callSessionRoute("POST", "/sess-af-live/archive", {})).status).toBe(409);
    expect((await callSessionRoute("POST", "/sess-af-paused/archive", {})).status).toBe(409);
    expect(state.closedRuns).toEqual([]);

    for (const nonLiveDesired of ["paused", "held", "aborted", "done"] as const) {
      state.runs.set(`run-${nonLiveDesired}`, {
        run: `run-${nonLiveDesired}`,
        origin: `card:${nonLiveDesired}`,
        desired: nonLiveDesired,
        hasLiveWorker: false,
        worktree: join(dir, "wt", `int-run-${nonLiveDesired}`),
      });
      const sessId = `sess-af-${nonLiveDesired}`;
      if (!srv.services.sessionRepo.find(sessId)) {
        srv.services.sessionRepo.create(
          makeSessionRecord({
            id: sessId,
            projectId,
            cwd: repoDir,
            worktreePath: join(dir, "wt", `int-run-${nonLiveDesired}`),
            status: "running",
          }),
          {
            workspaceMode: "worktree",
            workspaceFallback: null,
            forced: null,
            queuedBehind: [],
          },
        );
        state.sessionToRun.set(sessId, `run-${nonLiveDesired}`);
      }
      expect(
        (
          await callSessionRoute("POST", `/${sessId}/messages`, {
            input: { text: "hello", attachments: [] },
          })
        ).status,
      ).toBe(409);
      expect(
        (
          await callSessionRoute("POST", `/${sessId}/steer`, {
            input: { text: "steer text", attachments: [] },
          })
        ).status,
      ).toBe(409);
      expect((await callSessionRoute("POST", `/${sessId}/compact`)).status).toBe(409);
      expect((await callSessionRoute("POST", `/${sessId}/queue/msg-1/send-now`)).status).toBe(409);
    }

    const archivedDone = await callSessionRoute("POST", "/sess-af-done/archive", { force: true });
    expect(archivedDone.status).toBe(200);
    expect(state.closedRuns).toEqual(["run-done"]);
    expect((archivedDone.body.session as { archivedAt: string | null }).archivedAt).toBeTruthy();
    expect(
      (archivedDone.body.session as { worktreeRemovedAt: string | null }).worktreeRemovedAt,
    ).toBeNull();
    expect(archivedDone.body.worktree).toEqual({ status: "none", message: null });
    expect(cleanupSpy).not.toHaveBeenCalled();

    const archivedAborted = await callSessionRoute("POST", "/sess-af-aborted/archive", {});
    expect(archivedAborted.status).toBe(200);
    expect(state.closedRuns).toEqual(["run-done", "run-aborted"]);
    expect(cleanupSpy).not.toHaveBeenCalled();

    const unarchived = await callSessionRoute("POST", "/sess-af-done/unarchive");
    expect(unarchived.status).toBe(200);
    expect((unarchived.body as { archivedAt: string | null }).archivedAt).toBeNull();

    cleanupSpy.mockResolvedValue({
      session: {
        ...nonAf,
        archivedAt: new Date().toISOString(),
        worktreeRemovedAt: new Date().toISOString(),
      },
      worktree: { status: "removed", message: null },
    });
    const archivedNonAf = await callSessionRoute("POST", "/sess-non-af/archive", {});
    expect(archivedNonAf.status).toBe(200);
    expect(cleanupSpy).toHaveBeenCalledWith("sess-non-af", { force: false });

    const stoppedAf = await callSessionRoute("POST", "/sess-af-live/stop");
    expect(stoppedAf.status).toBe(200);
    expect(state.abortedRuns).toEqual(["run-live"]);
    expect(stopSpy).not.toHaveBeenCalled();

    sendSpy.mockRestore();
    steerSpy.mockRestore();
    interruptSpy.mockRestore();
    compactSpy.mockRestore();
    respondSpy.mockRestore();
    forkSpy.mockRestore();
    handoffSpy.mockRestore();
    reviewSpy.mockRestore();
    cleanupSpy.mockRestore();
    queueSendNowSpy.mockRestore();

    const stoppedNonAf = await callSessionRoute("POST", "/sess-non-af/stop");
    expect(stoppedNonAf.status).toBe(200);
    expect(stopSpy).toHaveBeenCalledWith("sess-non-af");
    stopSpy.mockRestore();
  });

  it("enforces G5: stale session stop calls abort --run and does not cancel a newer run on the same card", async () => {
    const dir = createTempDir();
    const repoDir = join(dir, "repo");
    mkdirSync(repoDir, { recursive: true });

    const { state, guard } = createTestBacking();
    state.runs.set("run-old", {
      run: "run-old",
      origin: "card:alpha",
      desired: "aborted",
      hasLiveWorker: false,
      worktree: join(dir, "wt", "int-run-old"),
    });
    state.runs.set("run-new", {
      run: "run-new",
      origin: "card:alpha",
      desired: "live",
      hasLiveWorker: true,
      worktree: join(dir, "wt", "int-run-new"),
    });

    const srv = await startTestServer(dir, guard);
    const oldSession = makeSessionRecord({ id: "sess-old", cwd: repoDir, status: "stopped" });
    const newSession = makeSessionRecord({ id: "sess-new", cwd: repoDir, status: "running" });
    srv.services.sessionRepo.create(oldSession, {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });
    srv.services.sessionRepo.create(newSession, {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });
    state.sessionToRun.set("sess-old", "run-old");
    state.sessionToRun.set("sess-new", "run-new");

    const res = await api(srv, "POST", "/sessions/sess-old/stop");
    expect(res.status).toBe(200);
    expect(state.abortedRuns).toEqual(["run-old"]);
    expect(state.runs.get("run-new")?.desired).toBe("live");
  });

  it("blocks queue send-now and auto-delivery (flushOutbox) when af run is non-live or lacks a live worker", async () => {
    const dir = createTempDir();
    const repoDir = join(dir, "repo");
    mkdirSync(repoDir, { recursive: true });

    const { state, guard } = createTestBacking();
    state.runs.set("run-paused", {
      run: "run-paused",
      desired: "paused",
      hasLiveWorker: false,
      worktree: join(dir, "wt", "int-run-paused"),
    });
    state.runs.set("run-no-worker", {
      run: "run-no-worker",
      desired: "live",
      hasLiveWorker: false,
      worktree: join(dir, "wt", "int-run-no-worker"),
    });
    state.runs.set("run-with-worker", {
      run: "run-with-worker",
      desired: "live",
      hasLiveWorker: true,
      worktree: join(dir, "wt", "int-run-with-worker"),
    });

    const srv = await startTestServer(dir, guard);
    const pausedSess = makeSessionRecord({ id: "q-paused", cwd: repoDir, status: "running" });
    const noWorkerSess = makeSessionRecord({ id: "q-no-worker", cwd: repoDir, status: "idle" });
    const withWorkerSess = makeSessionRecord({
      id: "q-with-worker",
      cwd: repoDir,
      status: "running",
    });
    for (const s of [pausedSess, noWorkerSess, withWorkerSess]) {
      srv.services.sessionRepo.create(s, {
        workspaceMode: "worktree",
        workspaceFallback: null,
        forced: null,
        queuedBehind: [],
      });
    }
    state.sessionToRun.set("q-paused", "run-paused");
    state.sessionToRun.set("q-no-worker", "run-no-worker");
    state.sessionToRun.set("q-with-worker", "run-with-worker");

    await srv.services.sessions.send("q-with-worker", {
      input: { text: "queued-1", attachments: [] },
      whenBusy: "queue",
    });
    const queuedId = srv.services.queue.list("q-with-worker")[0]?.id ?? "";

    const pausedRun = state.runs.get("run-paused");
    if (pausedRun) pausedRun.desired = "live";
    const pausedOutboxMsg = await srv.services.sessions.send("q-paused", {
      input: { text: "stay-queued", attachments: [] },
      whenBusy: "queue",
    });
    if (pausedRun) pausedRun.desired = "paused";
    expect(pausedOutboxMsg).toEqual({ status: "queued" });
    srv.services.sessionRepo.update("q-paused", (s) => ({ ...s, status: "idle" }));
    await srv.services.sessions.flushOutbox("q-paused");
    expect(srv.services.queue.list("q-paused").map((m) => m.input.text)).toEqual(["stay-queued"]);

    const resNoWorker = await api(srv, "POST", "/sessions/q-no-worker/queue/m1/send-now");
    expect(resNoWorker.status).toBe(409);

    const staleRunning = makeSessionRecord({
      id: "q-stale-running",
      cwd: repoDir,
      status: "running",
    });
    srv.services.sessionRepo.create(staleRunning, {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });
    state.sessionToRun.set("q-stale-running", "run-no-worker");
    const resStaleRunning = await api(srv, "POST", "/sessions/q-stale-running/queue/m1/send-now");
    expect(resStaleRunning.status).toBe(409);

    state.runs.set("run-undef-worker", {
      run: "run-undef-worker",
      desired: "live",
      worktree: join(dir, "wt", "int-run-undef-worker"),
    });
    const undefWorkerRunning = makeSessionRecord({
      id: "q-undef-worker",
      cwd: repoDir,
      status: "running",
    });
    srv.services.sessionRepo.create(undefWorkerRunning, {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });
    state.sessionToRun.set("q-undef-worker", "run-undef-worker");
    const resUndefWorker = await api(srv, "POST", "/sessions/q-undef-worker/queue/m1/send-now");
    expect(resUndefWorker.status).toBe(409);
    expect(await guard.canAutoDeliverQueue(undefWorkerRunning)).toBe(false);

    expect(await guard.canAutoDeliverQueue(withWorkerSess)).toBe(true);
    expect(
      await guard.canAutoDeliverQueue(makeSessionRecord({ id: "non-af-q", cwd: repoDir })),
    ).toBe(true);
    expect(await guard.canAutoDeliverQueue(noWorkerSess)).toBe(false);
    expect(await guard.canAutoDeliverQueue(pausedSess)).toBe(false);

    const resPaused = await api(srv, "POST", "/sessions/q-paused/queue/m1/send-now");
    expect(resPaused.status).toBe(409);

    state.runs.set("run-idle-no-worker", {
      run: "run-idle-no-worker",
      desired: "live",
      hasLiveWorker: false,
      worktree: join(dir, "wt", "int-run-idle-nw"),
    });
    const idleNoWorker = makeSessionRecord({
      id: "q-idle-no-worker",
      cwd: repoDir,
      status: "starting",
    });
    srv.services.sessionRepo.create(idleNoWorker, {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });
    state.sessionToRun.set("q-idle-no-worker", "run-idle-no-worker");
    await srv.services.sessions.send("q-idle-no-worker", {
      input: { text: "must-not-auto-deliver", attachments: [] },
      whenBusy: "queue",
    });
    srv.services.sessionRepo.update("q-idle-no-worker", (s) => ({ ...s, status: "idle" }));
    await srv.services.sessions.flushOutbox("q-idle-no-worker");
    expect(srv.services.queue.list("q-idle-no-worker").map((m) => m.input.text)).toEqual([
      "must-not-auto-deliver",
    ]);

    expect(queuedId).toBeTruthy();
  });

  it("keeps queued input when a WORKING run has no worker or loses its worker after preflight", async () => {
    const dir = createTempDir();
    const paths = ensureHome(dir);
    const database = openDatabase(":memory:");
    const projection = new ProjectionDb(":memory:");
    const calls: RunnerCommand[] = [];
    let liveWorker = false;
    const runner = createFakeRunnerPort(calls);
    const baseRequest = runner.request.bind(runner);
    runner.request = (async (command: RunnerCommand) => {
      if (command.name === "runner.status") {
        return { sessions: [{ sessionId: "queued-worker", state: "idle", liveWorker }] };
      }
      if (
        (command.name === "session.send" || command.name === "session.steer") &&
        command.requireLiveWorker
      ) {
        calls.push(command);
        throw Object.assign(new Error("worker exited"), { code: "af_no_live_worker" });
      }
      return baseRequest(command);
    }) as RunnerPort["request"];

    try {
      const run = {
        run: "run-in-progress",
        worktree: join(dir, "wt", "run-in-progress"),
        desired: "live" as const,
        intent_pending: false,
        origin: null,
        request_id: null,
        attempt: null,
        waiting_on: "none",
        scope: {
          frozen: false,
          leaves: [{ leaf: "verify-1", members: 1, supervisor_alive: true }],
        },
        cleanup: { pending: [], recovery: [] },
        lock: { held: false },
        card_state: "WORKING",
      };
      projection.replaceProject({ id: "project", path: dir, board: { cards: [], runs: [run] } });
      const guard = createLiveAfLegacyGuard(
        projection,
        async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }),
        dir,
        (session) => runnerHasLiveAfWorker(runner, session.id),
      );
      const services = createServices({
        db: database.db,
        store: new EventStore(database.db),
        settings: new SettingsStore(paths.settings),
        paths,
        secrets: new MemorySecretStore(),
        runner,
        exec: noopExec,
        afLegacyGuard: guard,
      });
      const sessionId = "queued-worker";
      services.sessionRepo.create(
        makeSessionRecord({
          id: sessionId,
          cwd: dir,
          status: "running",
          af_run: run.run,
        }),
        { workspaceMode: "repo_root", workspaceFallback: null, forced: null, queuedBehind: [] },
      );
      const input = { text: "queued work", attachments: [] };
      await expect(
        services.sessions.send(sessionId, { input, whenBusy: "queue" }),
      ).resolves.toEqual({ status: "queued" });
      const [queued] = services.queue.list(sessionId);
      if (!queued) throw new Error("missing queued message");
      const routes = new Hono()
        .onError((error, c) => errorResponse(error, c))
        .route("/", sessionRoutes(services, TOKEN));
      const requestSendNow = () =>
        routes.request(`/${sessionId}/queue/${queued.id}/send-now`, { method: "POST" });
      const drain = async () => {
        services.sessionRepo.update(sessionId, (session) => ({ ...session, status: "idle" }));
        await services.sessions.flushOutbox(sessionId);
        expect(services.queue.list(sessionId).map((message) => message.id)).toEqual([queued.id]);
      };

      const verifyOnly = await requestSendNow();
      expect(verifyOnly.status).toBe(409);
      expect(await verifyOnly.json()).toMatchObject({ error: { code: "af_no_live_worker" } });
      await drain();
      expect(calls).toEqual([]);

      liveWorker = true;
      services.sessionRepo.update(sessionId, (session) => ({ ...session, status: "running" }));
      const race = await requestSendNow();
      expect(race.status).toBe(409);
      expect(await race.json()).toMatchObject({ error: { code: "af_no_live_worker" } });
      await drain();
      expect(calls).toEqual([
        { name: "session.steer", sessionId, input, requireLiveWorker: true },
        { name: "session.send", sessionId, input, requireLiveWorker: true },
      ]);
      services.sessions.releaseOutboxes();
    } finally {
      projection.close();
      database.close();
    }
  });

  it("enforces t3code #40316 for af sessions only: queues pure slash commands on steer/messages/send-now during active turn, steers paths, and leaves non-af sessions untouched", async () => {
    expect(isPureSlashCommand("/compact")).toBe(true);
    expect(isPureSlashCommand("  /context  ")).toBe(true);
    expect(isPureSlashCommand("/compact focus on tests")).toBe(true);
    expect(isPureSlashCommand("/frontend:fix-issue arg")).toBe(true);
    expect(isPureSlashCommand("/home/a.ts")).toBe(false);
    expect(isPureSlashCommand("/home/me/x.ts check this")).toBe(false);
    expect(isPureSlashCommand("/file.ts")).toBe(false);
    expect(isPureSlashCommand("hello /compact")).toBe(false);
    expect(isPureSlashCommand("$skill")).toBe(false);
    expect(isPureSlashCommand("/")).toBe(false);
    expect(isPureSlashCommand("/tmp")).toBe(false);
    expect(isPureSlashCommand("/private")).toBe(false);
    expect(isPureSlashCommand("/Volumes")).toBe(false);
    expect(isPureSlashCommand("/Library")).toBe(false);
    expect(isPureSlashCommand("/root")).toBe(false);
    expect(isPureSlashCommand("/Users")).toBe(false);
    expect(isPureSlashCommand("/etc check this")).toBe(false);
    expect(isPureSlashCommand("/compact\nfoo")).toBe(false);
    expect(isPureSlashCommand("/compact\rfoo")).toBe(false);
    expect(isPureSlashCommand("/compact\r\nfoo")).toBe(false);
    expect(isPureSlashCommand("/compact\n")).toBe(true);
    expect(isPureSlashCommand("/compact\r\n")).toBe(true);

    const dir = createTempDir();
    const repoDir = join(dir, "repo");
    mkdirSync(repoDir, { recursive: true });

    const { state, guard } = createTestBacking();
    state.runs.set("run-live", {
      run: "run-live",
      desired: "live",
      hasLiveWorker: true,
      worktree: join(dir, "wt", "int-run-live"),
    });
    state.runs.set("run-paused", {
      run: "run-paused",
      desired: "paused",
      hasLiveWorker: false,
      worktree: join(dir, "wt", "int-run-paused"),
    });

    const srv = await startTestServer(dir, guard);
    const activeAf = makeSessionRecord({ id: "slash-af", cwd: repoDir, status: "running" });
    const pausedAf = makeSessionRecord({ id: "slash-af-paused", cwd: repoDir, status: "running" });
    const activeNonAf = makeSessionRecord({ id: "slash-non-af", cwd: repoDir, status: "running" });
    for (const s of [activeAf, pausedAf, activeNonAf]) {
      srv.services.sessionRepo.create(s, {
        workspaceMode: "worktree",
        workspaceFallback: null,
        forced: null,
        queuedBehind: [],
      });
    }
    state.sessionToRun.set("slash-af", "run-live");
    state.sessionToRun.set("slash-af-paused", "run-paused");

    const steerSpy = vi.spyOn(srv.services.sessions, "steer").mockResolvedValue(undefined);

    const steerSlash = await api(srv, "POST", "/sessions/slash-af/steer", {
      input: { text: "/compact", attachments: [] },
    });
    expect(steerSlash.status).toBe(200);
    expect(steerSlash.body).toEqual({ ok: true, status: "queued" });
    expect(steerSpy).not.toHaveBeenCalled();
    expect(srv.services.queue.list("slash-af").map((m) => m.input.text)).toEqual(["/compact"]);

    const msgSteerAfSlash = await api(srv, "POST", "/sessions/slash-af/messages", {
      input: { text: "/context", attachments: [] },
      whenBusy: "steer",
    });
    expect(msgSteerAfSlash.status).toBe(200);
    expect(msgSteerAfSlash.body).toEqual({ status: "queued" });
    expect(steerSpy).not.toHaveBeenCalled();
    expect(srv.services.queue.list("slash-af").map((m) => m.input.text)).toEqual([
      "/compact",
      "/context",
    ]);

    const queuedSlashId = srv.services.queue.list("slash-af")[0]?.id ?? "";
    const sendNowSlash = await api(
      srv,
      "POST",
      `/sessions/slash-af/queue/${queuedSlashId}/send-now`,
    );
    expect(sendNowSlash.status).toBe(409);
    expect(steerSpy).not.toHaveBeenCalled();
    expect(srv.services.queue.list("slash-af").map((m) => m.input.text)).toEqual([
      "/compact",
      "/context",
    ]);

    const msgSteerSlash = await api(srv, "POST", "/sessions/slash-non-af/messages", {
      input: { text: "/context", attachments: [] },
      whenBusy: "steer",
    });
    expect(msgSteerSlash.status).toBe(200);
    expect(msgSteerSlash.body).toEqual({ status: "steered" });
    expect(steerSpy).toHaveBeenCalledWith("slash-non-af", { text: "/context", attachments: [] });
    expect(srv.services.queue.list("slash-non-af")).toEqual([]);
    steerSpy.mockClear();

    const steerNonAfSlash = await api(srv, "POST", "/sessions/slash-non-af/steer", {
      input: { text: "/compact", attachments: [] },
    });
    expect(steerNonAfSlash.status).toBe(200);
    expect(steerNonAfSlash.body).toEqual({ ok: true });
    expect(steerSpy).toHaveBeenCalledWith("slash-non-af", { text: "/compact", attachments: [] });
    expect(srv.services.queue.list("slash-non-af")).toEqual([]);
    steerSpy.mockClear();

    await srv.services.sessions.send("slash-non-af", {
      input: { text: "/context", attachments: [] },
      whenBusy: "queue",
    });
    const nonAfQueuedSlashId = srv.services.queue.list("slash-non-af")[0]?.id ?? "";
    const nonAfSendNowSpy = vi
      .spyOn(srv.services.queue, "sendNow")
      .mockResolvedValue({ status: "steered" });
    const sendNowNonAfSlash = await api(
      srv,
      "POST",
      `/sessions/slash-non-af/queue/${nonAfQueuedSlashId}/send-now`,
    );
    expect(sendNowNonAfSlash.status).toBe(200);
    expect(nonAfSendNowSpy).toHaveBeenCalledWith("slash-non-af", nonAfQueuedSlashId);
    nonAfSendNowSpy.mockRestore();
    expect(steerSpy).not.toHaveBeenCalled();

    await srv.services.sessions.send("slash-af", {
      input: { text: "/home/a.ts", attachments: [] },
      whenBusy: "queue",
    });
    const queuedPathId =
      srv.services.queue.list("slash-af").find((m) => m.input.text === "/home/a.ts")?.id ?? "";
    const sendNowSpy = vi
      .spyOn(srv.services.queue, "sendNow")
      .mockResolvedValue({ status: "steered" });
    const sendNowPath = await api(srv, "POST", `/sessions/slash-af/queue/${queuedPathId}/send-now`);
    expect(sendNowPath.status).toBe(200);
    expect(sendNowSpy).toHaveBeenCalledWith("slash-af", queuedPathId);
    sendNowSpy.mockRestore();

    const steerPath = await api(srv, "POST", "/sessions/slash-af/steer", {
      input: { text: "/home/a.ts", attachments: [] },
    });
    expect(steerPath.status).toBe(200);
    expect(steerPath.body).toEqual({ ok: true });
    expect(steerSpy).toHaveBeenCalledWith("slash-af", { text: "/home/a.ts", attachments: [] });

    const msgSteerPath = await api(srv, "POST", "/sessions/slash-non-af/messages", {
      input: { text: "/home/a.ts check this", attachments: [] },
      whenBusy: "steer",
    });
    expect(msgSteerPath.status).toBe(200);
    expect(msgSteerPath.body).toEqual({ status: "steered" });
    expect(steerSpy).toHaveBeenCalledWith("slash-non-af", {
      text: "/home/a.ts check this",
      attachments: [],
    });

    const pausedSlash = await api(srv, "POST", "/sessions/slash-af-paused/steer", {
      input: { text: "/compact", attachments: [] },
    });
    expect(pausedSlash.status).toBe(409);

    steerSpy.mockRestore();
  });

  it("enforces M1.md section 5 inbox routes: 409 on af resolve/retry and skips af IDs on dismiss/restore", async () => {
    const dir = createTempDir();
    const { state, guard } = createTestBacking();
    state.afInbox.set("af:run-1:approval", {
      hint: "POST /api/af/act",
      projectId: "p1",
      sessionId: "s1",
      kind: "approval",
    });
    state.afInbox.set("af:run-2:failed", {
      hint: "POST /api/af/abort",
      projectId: "p1",
      sessionId: "s2",
      kind: "run_failed",
    });

    const srv = await startTestServer(dir, guard);
    seedInboxItem(srv, "cd-open-1", { projectId: "p1" });
    seedInboxItem(srv, "cd-open-2", { projectId: "p1" });
    const failSession = makeSessionRecord({ id: "s-codeden", cwd: dir, status: "failed" });
    srv.services.sessionRepo.create(failSession, {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });
    seedInboxItem(srv, "cd-failed", {
      kind: "run_failed",
      notify: "failure",
      sessionId: "s-codeden",
    });

    const resolveAf = await api(srv, "POST", "/inbox/af:run-1:approval/resolve", {
      status: "resolved",
    });
    expect(resolveAf.status).toBe(409);
    expect(JSON.stringify(resolveAf.body)).toContain("/api/af/act");

    const retryAf = await api(srv, "POST", "/inbox/af:run-2:failed/retry");
    expect(retryAf.status).toBe(409);
    expect(JSON.stringify(retryAf.body)).toContain("/api/af/");

    const retryNonAf = await api(srv, "POST", "/inbox/cd-failed/retry");
    expect(retryNonAf.status).toBe(409);
    expect(retryNonAf.body).toMatchObject({ error: { code: "provider_unavailable" } });

    const resolveNonAf = await api(srv, "POST", "/inbox/cd-open-1/resolve", {
      status: "dismissed",
    });
    expect(resolveNonAf.status).toBe(200);
    expect(resolveNonAf.body.status).toBe("dismissed");

    seedInboxItem(srv, "cd-open-3", { projectId: "p2" });
    const dismissPureNonAf = await api(srv, "POST", "/inbox/dismiss", { ids: ["cd-open-3"] });
    expect(dismissPureNonAf.status).toBe(200);
    expect(dismissPureNonAf.body).toEqual({ dismissed: 1, ids: ["cd-open-3"], kept: 0 });
    const restorePureNonAf = await api(srv, "POST", "/inbox/restore", { ids: ["cd-open-3"] });
    expect(restorePureNonAf.status).toBe(200);
    expect(restorePureNonAf.body).toEqual({ restored: 1, ids: ["cd-open-3"] });

    const dismissMixed = await api(srv, "POST", "/inbox/dismiss", {
      ids: ["af:run-1:approval", "cd-open-2", "af:run-2:failed"],
    });
    expect(dismissMixed.status).toBe(200);
    expect(dismissMixed.body).toEqual({
      dismissed: 1,
      ids: ["cd-open-2"],
      kept: 0,
      skippedAfIds: ["af:run-1:approval", "af:run-2:failed"],
    });

    const dismissFilter = await api(srv, "POST", "/inbox/dismiss", {
      filter: { projectId: "p1" },
    });
    expect(dismissFilter.status).toBe(200);
    expect(dismissFilter.body.skippedAfIds).toEqual(["af:run-1:approval", "af:run-2:failed"]);

    const restoreMixed = await api(srv, "POST", "/inbox/restore", {
      ids: ["af:run-1:approval", "cd-open-2"],
    });
    expect(restoreMixed.status).toBe(200);
    expect(restoreMixed.body).toEqual({
      restored: 1,
      ids: ["cd-open-2"],
      skippedAfIds: ["af:run-1:approval"],
    });

    const dismissAfOnly = await api(srv, "POST", "/inbox/dismiss", {
      ids: ["af:run-1:approval"],
    });
    expect(dismissAfOnly.status).toBe(200);
    expect(dismissAfOnly.body).toEqual({
      dismissed: 0,
      ids: [],
      kept: 0,
      skippedAfIds: ["af:run-1:approval"],
    });
  });

  it("blocks DELETE /api/projects/:id with 409 pointing to POST /api/af/project-remove for af-managed projects (#587)", async () => {
    const dir = createTempDir();
    const afRepo = join(dir, "af-repo");
    const afRealForSym = join(dir, "af-real-for-sym");
    const symAfRepo = join(dir, "af-repo-link");
    const nonAfRepo = join(dir, "non-af-repo");
    mkdirSync(afRepo, { recursive: true });
    mkdirSync(afRealForSym, { recursive: true });
    symlinkSync(afRealForSym, symAfRepo);
    mkdirSync(nonAfRepo, { recursive: true });

    const { state, guard } = createTestBacking();
    const srv = await startTestServer(dir, guard);

    const afProjRes = await api(srv, "POST", "/projects", {
      source: { type: "local", path: afRepo },
    });
    const afProjId = (afProjRes.body.project as { id: string }).id;
    state.afProjects.add(afProjId);

    const symProjRes = await api(srv, "POST", "/projects", {
      source: { type: "local", path: symAfRepo },
    });
    const symProjId = (symProjRes.body.project as { id: string }).id;
    state.afProjectPaths.add(realpathSync.native(afRealForSym));

    const nonAfProjRes = await api(srv, "POST", "/projects", {
      source: { type: "local", path: nonAfRepo },
    });
    const nonAfProjId = (nonAfProjRes.body.project as { id: string }).id;

    const delAf = await api(srv, "DELETE", `/projects/${afProjId}`);
    expect(delAf.status).toBe(409);
    expect(JSON.stringify(delAf.body)).toContain("POST /api/af/project-remove");
    expect(srv.services.projects.get(afProjId).archivedAt).toBeNull();

    const delSymAf = await api(srv, "DELETE", `/projects/${symProjId}`);
    expect(delSymAf.status).toBe(409);
    expect(JSON.stringify(delSymAf.body)).toContain("POST /api/af/project-remove");
    expect(() => guard.assertProjectDeleteAllowed("unlisted-id", `${symAfRepo}/`)).toThrow();
    expect(srv.services.projects.get(symProjId).archivedAt).toBeNull();

    const delNonAf = await api(srv, "DELETE", `/projects/${nonAfProjId}`);
    expect(delNonAf.status).toBe(200);
    expect(delNonAf.body).toEqual({ ok: true });
    expect(srv.services.projects.get(nonAfProjId).archivedAt).toBeTruthy();
  });

  it("blocks server PTY / terminal open with 409 when cwd is under a registered af run worktree", async () => {
    const dir = createTempDir();
    const repoDir = join(dir, "repo");
    const afWtDir = join(dir, "wt", "int-pty-1");
    const nonAfDir = join(dir, "wt", "codeden-pty-1");
    mkdirSync(repoDir, { recursive: true });
    mkdirSync(afWtDir, { recursive: true });
    mkdirSync(nonAfDir, { recursive: true });

    const { state, guard } = createTestBacking();
    state.runs.set("run-pty-1", {
      run: "run-pty-1",
      desired: "live",
      hasLiveWorker: true,
      worktree: afWtDir,
    });

    const srv = await startTestServer(dir, guard);
    const afSess = makeSessionRecord({
      id: "pty-af-sess",
      cwd: repoDir,
      worktreePath: afWtDir,
    });
    srv.services.sessionRepo.create(afSess, {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });

    const wsRes = await fetch(`${srv.url}/ws/pty?sessionId=pty-af-sess`, {
      headers: { authorization: `Bearer ${TOKEN}` },
    });
    expect(wsRes.status).toBe(409);

    const explicitCwdRes = await fetch(
      `${srv.url}/ws/pty?cwd=${encodeURIComponent(join(afWtDir, "nested"))}`,
      { headers: { authorization: `Bearer ${TOKEN}` } },
    );
    expect(explicitCwdRes.status).toBe(409);

    const nonAfUpgradeStatus = await new Promise<number>((resolveStatus) => {
      const ws = new WebSocket(`${srv.url.replace("http", "ws")}/ws/pty`, {
        headers: { authorization: `Bearer ${TOKEN}` },
      });
      ws.on("unexpected-response", (_req, res) => resolveStatus(res.statusCode ?? 0));
      ws.on("open", () => {
        ws.close();
        resolveStatus(101);
      });
      ws.on("error", () => {});
    });
    expect(nonAfUpgradeStatus).toBe(101);
    expect(existsSync(afWtDir)).toBe(true);

    const calls: RunnerCommand[] = [];
    const runner = createFakeRunnerPort(calls);
    const bridge = new TerminalBridge({
      runner,
      runners: {
        home: () => runner,
        forSession: () => runner,
        forRunnerId: () => runner,
      },
      cwdFor: (id) => (id === "af" ? afWtDir : nonAfDir),
      legacyGuard: guard,
    });

    const afSent: string[] = [];
    const afWs = { send: (d: string) => afSent.push(d), close: () => {} } as unknown as WebSocket;
    bridge
      .handlers({ sessionId: "af", cols: 80, rows: 24 })
      .onOpen?.(new Event("open"), afWs as never);
    await new Promise((r) => setTimeout(r, 0));
    expect(calls).toEqual([]);
    expect(afSent.some((msg) => msg.includes("af run worktree"))).toBe(true);

    const nonAfSent: string[] = [];
    const nonAfWs = {
      send: (d: string) => nonAfSent.push(d),
      close: () => {},
    } as unknown as WebSocket;
    bridge
      .handlers({ sessionId: "non-af", cols: 80, rows: 24 })
      .onOpen?.(new Event("open"), nonAfWs as never);
    await new Promise((r) => setTimeout(r, 0));
    expect(calls).toHaveLength(1);
    expect(calls[0]?.name).toBe("pty.open");
  });

  it("disable check: default pass-through guard does not block af paths whereas active guard blocks", async () => {
    const dir = createTempDir();
    const wtDir = join(dir, "wt", "int-disable");
    mkdirSync(wtDir, { recursive: true });

    const { state, guard } = createTestBacking();
    state.runs.set("run-d", {
      run: "run-d",
      desired: "paused",
      hasLiveWorker: false,
      worktree: wtDir,
    });

    expect(() => DEFAULT_AF_LEGACY_GUARD.assertTerminalOpenAllowed(wtDir)).not.toThrow();
    expect(() => guard.assertTerminalOpenAllowed(wtDir)).toThrow();
  });

  it("preserves archived and aged af run worktrees in WorktreeCleanup sweep(), cleanProject(), and tryRemove()", async () => {
    const dir = createTempDir();
    const repoDir = join(dir, "repo");
    const afWtArchived = join(dir, "wt", "int-run-arch");
    const afWtAged = join(dir, "wt", "int-run-aged");
    const nonAfWt = join(dir, "wt", "codeden-aged");
    const nonAfProjWt = join(dir, "wt", "codeden-proj");
    mkdirSync(repoDir, { recursive: true });
    mkdirSync(afWtArchived, { recursive: true });
    mkdirSync(afWtAged, { recursive: true });
    mkdirSync(nonAfWt, { recursive: true });
    mkdirSync(nonAfProjWt, { recursive: true });

    const { state, guard } = createTestBacking();
    state.runs.set("run-arch", {
      run: "run-arch",
      desired: "done",
      hasLiveWorker: false,
      worktree: afWtArchived,
    });
    state.runs.set("run-aged", {
      run: "run-aged",
      desired: "paused",
      hasLiveWorker: false,
      worktree: afWtAged,
    });

    const srv = await startTestServer(dir, guard);
    const projRes = await api(srv, "POST", "/projects", {
      source: { type: "local", path: repoDir },
    });
    const projectId = (projRes.body.project as { id: string }).id;
    const oldDate = new Date(Date.now() - 60 * 24 * 60 * 60 * 1000).toISOString();
    srv.services.settings.update({ worktrees: { cleanup: true, afterDays: 30 } });

    const afArchived = makeSessionRecord({
      id: "wt-af-archived",
      projectId,
      cwd: repoDir,
      worktreePath: afWtArchived,
      status: "idle",
      archivedAt: null,
      updatedAt: oldDate,
    });
    const afPathOnly = makeSessionRecord({
      id: "wt-af-path-only",
      projectId,
      cwd: repoDir,
      worktreePath: afWtAged,
      status: "idle",
      updatedAt: oldDate,
    });
    const nonAfAged = makeSessionRecord({
      id: "wt-non-af-aged",
      projectId,
      cwd: repoDir,
      worktreePath: nonAfWt,
      status: "idle",
      updatedAt: oldDate,
    });
    for (const sess of [afArchived, afPathOnly, nonAfAged]) {
      srv.services.sessionRepo.create(sess, {
        workspaceMode: "worktree",
        workspaceFallback: null,
        forced: null,
        queuedBehind: [],
      });
    }
    state.sessionToRun.set("wt-af-archived", "run-arch");

    const archiveRes = await api(srv, "POST", "/sessions/wt-af-archived/archive", {});
    expect(archiveRes.status).toBe(200);
    expect(srv.services.sessionRepo.get("wt-af-archived").archivedAt).toBeTruthy();
    expect(srv.services.sessionRepo.get("wt-af-archived").worktreeRemovedAt).toBeNull();

    const calls: RunnerCommand[] = [];
    const services = createServices({
      db: srv.services.db,
      store: srv.services.store,
      settings: srv.services.settings,
      paths: srv.services.paths,
      secrets: srv.services.secrets,
      runner: createFakeRunnerPort(calls),
      exec: noopExec,
      afLegacyGuard: guard,
      worktreeCleanup: { now: () => new Date() },
    });

    const removedInSweep = await services.worktreeCleanup.sweep();
    expect(removedInSweep).toEqual(["wt-non-af-aged"]);
    expect(srv.services.sessionRepo.get("wt-af-archived").worktreeRemovedAt).toBeNull();
    expect(srv.services.sessionRepo.get("wt-af-path-only").worktreeRemovedAt).toBeNull();

    const directTryRemove = await services.worktreeCleanup.removeWorktree("wt-af-archived", {
      force: true,
    });
    expect(directTryRemove).toEqual({ status: "none", message: null });

    srv.services.sessionRepo.create(
      makeSessionRecord({
        id: "wt-non-af-proj",
        projectId,
        cwd: repoDir,
        worktreePath: nonAfProjWt,
        status: "idle",
        updatedAt: oldDate,
      }),
      {
        workspaceMode: "worktree",
        workspaceFallback: null,
        forced: null,
        queuedBehind: [],
      },
    );
    const cleanedProj = await services.worktreeCleanup.cleanProject(projectId);
    expect(cleanedProj.removed).toEqual(["wt-non-af-proj"]);
    expect(srv.services.sessionRepo.get("wt-af-archived").worktreeRemovedAt).toBeNull();
    expect(srv.services.sessionRepo.get("wt-af-path-only").worktreeRemovedAt).toBeNull();

    const removedPaths = calls
      .filter(
        (c): c is Extract<RunnerCommand, { name: "workspace.remove" }> =>
          c.name === "workspace.remove",
      )
      .map((c) => c.path);
    expect(removedPaths).not.toContain(afWtArchived);
    expect(removedPaths).not.toContain(afWtAged);
    expect(removedPaths).toContain(nonAfWt);
    expect(removedPaths).toContain(nonAfProjWt);
  });

  it("enforces af guards on POST /api/sessions conflict join and POST /api/conflicts/:id/resolve", async () => {
    const dir = createTempDir();
    const repoDir = join(dir, "repo");
    const afWt = join(dir, "wt", "int-conflict-wt");
    mkdirSync(repoDir, { recursive: true });
    mkdirSync(afWt, { recursive: true });

    const { state, guard } = createTestBacking();
    state.runs.set("run-conflict-paused", {
      run: "run-conflict-paused",
      desired: "paused",
      hasLiveWorker: false,
      worktree: afWt,
    });

    const srv = await startTestServer(dir, guard);
    const projRes = await api(srv, "POST", "/projects", {
      source: { type: "local", path: repoDir },
    });
    const projectId = (projRes.body.project as { id: string }).id;

    const afPaused = makeSessionRecord({
      id: "sess-af-join-paused",
      projectId,
      cwd: repoDir,
      workKey: "work:join-paused",
      scope: { projectId },
      status: "running",
    });
    const nonAfTarget = makeSessionRecord({
      id: "sess-non-af-join",
      projectId,
      cwd: repoDir,
      workKey: "work:join-non-af",
      scope: { projectId },
      status: "running",
    });
    for (const sess of [afPaused, nonAfTarget]) {
      srv.services.sessionRepo.create(sess, {
        workspaceMode: "worktree",
        workspaceFallback: null,
        forced: null,
        queuedBehind: [],
      });
    }
    state.sessionToRun.set("sess-af-join-paused", "run-conflict-paused");

    const sendSpy = vi.spyOn(srv.services.sessions, "send").mockResolvedValue({ status: "sent" });
    try {
      const joinPausedRes = await api(srv, "POST", "/sessions", {
        projectId,
        workKey: "work:join-paused",
        workspace: { mode: "repo_root" },
        conflict: { resolution: "join", sessionId: "sess-af-join-paused" },
        input: { text: "bypass paused guard", attachments: [] },
      });
      expect(joinPausedRes.status).toBe(409);
      expect(joinPausedRes.body).toMatchObject({ error: { code: "af_run_not_live" } });
      expect(sendSpy).not.toHaveBeenCalled();

      const routeDir = createTempDir();
      const routeRepoDir = join(routeDir, "repo");
      mkdirSync(routeRepoDir, { recursive: true });
      const noGuardSrv = await startTestServer(routeDir);
      const routeProjRes = await api(noGuardSrv, "POST", "/projects", {
        source: { type: "local", path: routeRepoDir },
      });
      const routeProjId = (routeProjRes.body.project as { id: string }).id;
      noGuardSrv.services.sessionRepo.create(
        makeSessionRecord({
          id: "sess-af-join-paused",
          projectId: routeProjId,
          cwd: routeRepoDir,
          workKey: "work:join-paused",
          scope: { projectId: routeProjId },
          status: "running",
        }),
        {
          workspaceMode: "worktree",
          workspaceFallback: null,
          forced: null,
          queuedBehind: [],
        },
      );
      const explicitRouter = new Hono()
        .onError((err, c) => errorResponse(err, c))
        .route("/sessions", sessionRoutes(noGuardSrv.services, TOKEN, guard));
      const explicitJoinRes = await explicitRouter.request("/sessions", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          projectId: routeProjId,
          workKey: "work:join-paused",
          workspace: { mode: "repo_root" },
          conflict: { resolution: "join", sessionId: "sess-af-join-paused" },
          input: { text: "route guard check", attachments: [] },
        }),
      });
      expect(explicitJoinRes.status).toBe(409);

      const conflictRes = await api(srv, "POST", "/sessions", {
        projectId,
        workKey: "work:join-paused",
        workspace: { mode: "repo_root" },
      });
      expect(conflictRes.status).toBe(409);
      expect(conflictRes.body.status).toBe("conflict");
      const conflictId = conflictRes.body.conflictId as string;

      const resolveWorktreeRes = await api(srv, "POST", `/conflicts/${conflictId}/resolve`, {
        resolution: "force",
        reason: "bypass via conflict resolve",
        start: {
          projectId,
          workKey: "work:join-paused",
          workspace: { mode: "existing", path: afWt },
        },
      });
      expect(resolveWorktreeRes.status).toBe(409);
      expect(resolveWorktreeRes.body).toMatchObject({ error: { code: "af_worktree_forbidden" } });
      expect(srv.services.orchestration.conflicts.get(conflictId).status).toBe("open");

      const resolveJoinPausedRes = await api(srv, "POST", `/conflicts/${conflictId}/resolve`, {
        resolution: "join",
        sessionId: "sess-af-join-paused",
      });
      expect(resolveJoinPausedRes.status).toBe(409);
      expect(resolveJoinPausedRes.body).toMatchObject({ error: { code: "af_run_not_live" } });
      expect(srv.services.orchestration.conflicts.get(conflictId).status).toBe("open");
      expect(sendSpy).not.toHaveBeenCalled();

      const joinNonAfRes = await api(srv, "POST", "/sessions", {
        projectId,
        workKey: "work:join-non-af",
        workspace: { mode: "repo_root" },
        conflict: { resolution: "join", sessionId: "sess-non-af-join" },
        input: { text: "legit non-af join", attachments: [] },
      });
      expect(joinNonAfRes.status).toBe(200);
      expect(joinNonAfRes.body).toEqual({ status: "joined", sessionId: "sess-non-af-join" });
      expect(sendSpy).toHaveBeenCalledTimes(1);
    } finally {
      sendSpy.mockRestore();
    }
  });

  it("enforces af guards directly in SessionService send/steer/compact/stop, inbox retry, WorktreeCleanup.archive and workbench mutations", async () => {
    const dir = createTempDir();
    const repoDir = join(dir, "repo");
    mkdirSync(repoDir, { recursive: true });

    const { state, guard } = createTestBacking();
    state.runs.set("run-svc-paused", {
      run: "run-svc-paused",
      desired: "paused",
      hasLiveWorker: false,
      worktree: join(dir, "wt", "int-svc-paused"),
    });
    state.runs.set("run-svc-live", {
      run: "run-svc-live",
      desired: "live",
      hasLiveWorker: true,
      worktree: join(dir, "wt", "int-svc-live"),
    });

    const srv = await startTestServer(dir, guard);
    for (const [id, status] of [
      ["svc-af-paused", "idle"],
      ["svc-af-live", "running"],
      ["svc-non-af", "running"],
    ] as const) {
      srv.services.sessionRepo.create(makeSessionRecord({ id, cwd: repoDir, status }), {
        workspaceMode: "worktree",
        workspaceFallback: null,
        forced: null,
        queuedBehind: [],
      });
    }
    state.sessionToRun.set("svc-af-paused", "run-svc-paused");
    state.sessionToRun.set("svc-af-live", "run-svc-live");

    const input = { text: "direct service call", attachments: [] };
    await expect(
      srv.services.sessions.send("svc-af-paused", { input, whenBusy: "queue" }),
    ).rejects.toMatchObject({ status: 409, code: "af_run_not_live" });
    await expect(srv.services.sessions.steer("svc-af-paused", input)).rejects.toMatchObject({
      status: 409,
      code: "af_run_not_live",
    });
    await expect(srv.services.sessions.compact("svc-af-paused")).rejects.toMatchObject({
      status: 409,
      code: "af_run_not_live",
    });
    expect(srv.services.queue.list("svc-af-paused")).toEqual([]);

    await expect(
      srv.services.sessions.send("svc-non-af", { input, whenBusy: "queue" }),
    ).resolves.toEqual({ status: "queued" });

    const stoppedAf = await srv.services.sessions.stop("svc-af-live");
    expect(stoppedAf.status).toBe("running");
    expect(state.abortedRuns).toEqual(["run-svc-live"]);
    const stoppedNonAf = await srv.services.sessions.stop("svc-non-af");
    expect(stoppedNonAf.status).toBe("stopped");
    expect(state.abortedRuns).toEqual(["run-svc-live"]);

    seedInboxItem(srv, "cd-svc-failed", {
      kind: "run_failed",
      notify: "failure",
      sessionId: "svc-af-paused",
    });
    const runnableSpy = vi.spyOn(srv.services.factory, "providerRunnableNow").mockResolvedValue({
      runnable: true,
      reason: null,
      until: null,
      detail: null,
      fix: null,
      message: null,
    });
    try {
      const retryRes = await api(srv, "POST", "/inbox/cd-svc-failed/retry");
      expect(retryRes.status).toBe(409);
      expect(retryRes.body).toMatchObject({ error: { code: "retry_failed" } });
      expect(srv.services.queue.list("svc-af-paused")).toEqual([]);
    } finally {
      runnableSpy.mockRestore();
    }

    await expect(srv.services.worktreeCleanup.archive("svc-af-paused")).rejects.toMatchObject({
      status: 409,
      code: "af_session_unsupported",
    });
    expect(srv.services.sessionRepo.get("svc-af-paused").archivedAt).toBeNull();

    const restoreRes = await api(srv, "POST", "/sessions/svc-af-live/restore", { index: 1 });
    expect(restoreRes.status).toBe(409);
    const commitRes = await api(srv, "POST", "/sessions/svc-af-live/git/commit", {
      message: "must not commit",
    });
    expect(commitRes.status).toBe(409);
    const pushRes = await api(srv, "POST", "/sessions/svc-af-live/git/push", {});
    expect(pushRes.status).toBe(409);
  });
});
