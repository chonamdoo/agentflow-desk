import { join } from "node:path";
import {
  agentEventToNewEvent,
  type ProviderInfo,
  type RunnerCommandName,
  type RunnerCommandOf,
  type Session,
  StartSideChatResponse,
  type UserInput,
} from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { McpTokenStore } from "../src/mcp/tokens";
import { buildProjectStatus } from "../src/services/orchestration/digest";
import type { ProjectService } from "../src/services/projects/project-service";
import type { RunnerPort } from "../src/services/runner-port";
import { findConflicts } from "../src/services/sessions/conflicts";
import { SessionLauncher } from "../src/services/sessions/launcher";
import { Outbox } from "../src/services/sessions/outbox";
import { SessionService, type SessionServiceDeps } from "../src/services/sessions/session-service";
import { createGithubEnv, type GithubEnv } from "./support/github-env";
import { startHarness, TOKEN } from "./support/harness";

const capabilities = (fork: boolean, systemPrompt = true): ProviderInfo["capabilities"] => ({
  resume: true,
  steer: true,
  interrupt: true,
  approvals: true,
  userQuestions: true,
  subagents: true,
  rollback: false,
  fork,
  images: true,
  planMode: false,
  reasoningEffort: true,
  mcp: true,
  skills: true,
  readOnly: true,
  systemPrompt,
});

const PROVIDERS: ProviderInfo[] = [
  { id: "claude", displayName: "Claude Code", capabilities: capabilities(true, true), models: [] },
  { id: "agy", displayName: "Agy", capabilities: capabilities(false, true), models: [] },
  { id: "plain", displayName: "Plain", capabilities: capabilities(false, false), models: [] },
];

type Command = RunnerCommandOf<RunnerCommandName>;

let env: GithubEnv;
let calls: Command[];

beforeEach(() => {
  env = createGithubEnv();
  calls = [];
});

afterEach(() => env.close());

const runner = {
  isConnected: () => true,
  runnerId: () => "r1",
  providers: () => PROVIDERS,
  mcpProxyUrl: () => null,
  waitForConnection: async () => true,
  request: (async (command: Command) => {
    calls.push(command);
    switch (command.name) {
      case "provider.fork":
        return { resumeToken: `${command.resumeToken}:side-fork` };
      case "session.start":
        return { resumeToken: command.options.resumeToken ?? "side-new-token" };
      default:
        return {};
    }
  }) as RunnerPort["request"],
} as unknown as RunnerPort;

function buildServices() {
  const projects = {
    get: (id: string) => (id === env.githubProject.id ? env.githubProject : env.localProject),
  } as unknown as ProjectService;
  const launcher = new SessionLauncher({
    repo: env.repo,
    projects,
    runner,
    inbox: env.inbox,
    home: env.dir,
    worktreesDir: join(env.dir, "wt"),
    orchestratorDir: join(env.dir, "orchestrator"),
    tokens: { mint: () => "token", revokeSession: () => {} } as unknown as McpTokenStore,
  });
  const sessions = new SessionService({
    repo: env.repo,
    projects,
    runner,
    inbox: env.inbox,
    launcher,
    outbox: new Outbox(env.db.db, env.store),
    tokens: { revokeSession: () => {} },
    artifacts: {
      externalizeAttachments: (i: UserInput) => i,
      resolveAttachments: (i: UserInput) => i,
    },
  } as unknown as SessionServiceDeps);
  return { sessions };
}

function addParent(patch: Partial<Session> = {}): Session {
  return env.addSession({
    provider: "claude",
    model: "opus",
    effort: "high",
    autonomy: "supervised",
    title: "Refactor auth",
    purpose: "Refactor auth",
    workKey: "issue:12",
    resumeToken: "claude-parent",
    cwd: join(env.dir, "wt", "widgets", "parent"),
    worktreePath: join(env.dir, "wt", "widgets", "parent"),
    branch: "codeden/refactor-auth",
    baseBranch: "main",
    ...patch,
  });
}

const all = <N extends RunnerCommandName>(name: N) =>
  calls.filter((c): c is RunnerCommandOf<N> => c.name === name);

async function settle(sessions: SessionService): Promise<void> {
  await Promise.all(sessions.launching.values());
}

describe("side-chat sessions (/btw & /side)", () => {
  it("forks an idle agent session read-only in source.cwd with no worktree or checkpoints", async () => {
    const { sessions } = buildServices();
    const parent = addParent();

    const { sessionId } = await sessions.sideChat(parent.id, {
      question: "Why does login refresh twice?",
    });
    await settle(sessions);

    const side = env.repo.get(sessionId);
    expect(side).toMatchObject({
      projectId: parent.projectId,
      role: "agent",
      parentSessionId: parent.id,
      autonomy: "read_only",
      cwd: parent.cwd,
      worktreePath: null,
      branch: null,
      baseBranch: null,
      resumeToken: "claude-parent:side-fork",
      title: "Why does login refresh twice?",
      forkedFrom: { sessionId: parent.id, checkpoint: null, kind: "side_chat" },
    });
    expect(all("workspace.prepare")).toEqual([]);
    expect(all("checkpoint.list")).toEqual([]);
    expect(all("provider.fork")).toEqual([
      {
        name: "provider.fork",
        providerId: "claude",
        resumeToken: "claude-parent",
        cwd: parent.cwd,
      },
    ]);
    const start = all("session.start")[0];
    expect(start).toMatchObject({
      checkpoints: false,
      input: { text: "Why does login refresh twice?", attachments: [] },
      options: {
        autonomy: "read_only",
        readOnly: true,
        cwd: parent.cwd,
        resumeToken: "claude-parent:side-fork",
      },
    });
  });

  it("forks a busy parent up to the latest completed root turn with forkPoint", async () => {
    const { sessions } = buildServices();
    const parent = addParent({ status: "running", rootThreadId: "t-root" });
    env.store.append([
      agentEventToNewEvent(parent.id, { type: "thread.started", thread: { id: "t-root" } }),
      agentEventToNewEvent(parent.id, { type: "turn.started", threadId: "t-root", turnId: "u1" }),
      agentEventToNewEvent(parent.id, {
        type: "turn.completed",
        threadId: "t-root",
        turnId: "u1",
        forkPoint: "fp-1",
      }),
      agentEventToNewEvent(parent.id, { type: "turn.started", threadId: "t-root", turnId: "u2" }),
    ]);

    const { sessionId } = await sessions.sideChat(parent.id, { question: "What changed in u1?" });
    await settle(sessions);

    expect(all("provider.fork")).toEqual([
      {
        name: "provider.fork",
        providerId: "claude",
        resumeToken: "claude-parent",
        cwd: parent.cwd,
        upTo: "fp-1",
      },
    ]);
    expect(env.repo.get(sessionId).forkedFrom).toEqual({
      sessionId: parent.id,
      checkpoint: null,
      kind: "side_chat",
      turnId: "u1",
      turnNumber: 1,
    });
  });

  it("falls back to a transcript-seeded read-only side session for non-fork providers", async () => {
    const { sessions } = buildServices();
    const parent = addParent({
      provider: "agy",
      resumeToken: null,
      rootThreadId: "t-root",
      status: "idle",
    });
    env.store.append([
      agentEventToNewEvent(parent.id, { type: "thread.started", thread: { id: "t-root" } }),
      agentEventToNewEvent(parent.id, { type: "turn.started", threadId: "t-root", turnId: "u1" }),
      agentEventToNewEvent(parent.id, {
        type: "item.completed",
        threadId: "t-root",
        turnId: "u1",
        item: {
          id: "i1",
          kind: "user_message",
          status: "completed",
          input: { text: "Inspect auth middleware", attachments: [] },
        },
      }),
      agentEventToNewEvent(parent.id, {
        type: "item.completed",
        threadId: "t-root",
        turnId: "u1",
        item: {
          id: "i2",
          kind: "assistant_message",
          status: "completed",
          text: "The middleware validates cookies on every request.",
        },
      }),
      agentEventToNewEvent(parent.id, {
        type: "turn.completed",
        threadId: "t-root",
        turnId: "u1",
      }),
    ]);

    const { sessionId } = await sessions.sideChat(parent.id, {
      question: "Where is the cookie secret loaded?",
    });
    await settle(sessions);

    expect(all("provider.fork")).toEqual([]);
    const start = all("session.start")[0];
    expect(start?.options.systemPrompt).toContain("Recent context from parent session");
    expect(start?.options.systemPrompt).toContain("Inspect auth middleware");
    expect(start?.input?.text).toBe("Where is the cookie secret loaded?");
    expect(env.repo.get(sessionId).autonomy).toBe("read_only");
  });

  it("works on orchestrator, PM, everyday, and af sessions without worktrees or af ledger state", async () => {
    const { sessions } = buildServices();
    const orch = addParent({
      role: "orchestrator",
      projectId: null,
      scope: { projectId: null },
      cwd: join(env.dir, "orchestrator"),
      worktreePath: null,
      branch: null,
      baseBranch: null,
    });
    const pm = addParent({
      role: "pm",
      cwd: env.githubProject.path,
      worktreePath: null,
      branch: null,
      baseBranch: null,
    });
    const everyday = addParent({
      projectId: null,
      scope: { projectId: null },
      sessionMode: "general",
      cwd: join(env.dir, "everyday-workspace"),
      worktreePath: null,
      branch: null,
      baseBranch: null,
    });
    const afSession = addParent({
      af_run: "run-123",
      afScope: {
        run: "run-123",
        afPath: "/usr/local/bin/af",
        statusFile: join(env.dir, "scope-status.json"),
      },
      cwd: join(env.dir, "wt", "af-run-123"),
    });

    for (const parent of [orch, pm, everyday, afSession]) {
      const { sessionId } = await sessions.sideChat(parent.id, { question: "Quick check" });
      await settle(sessions);
      const side = env.repo.get(sessionId);
      expect(side.cwd).toBe(parent.cwd);
      expect(side.autonomy).toBe("read_only");
      expect(side.worktreePath).toBeNull();
      expect(side.af_run ?? null).toBeNull();
      expect(side.afScope ?? null).toBeNull();
      expect(side.forkedFrom?.kind).toBe("side_chat");
    }
    expect(all("workspace.prepare")).toEqual([]);
  });

  it("rejects nested side chats", async () => {
    const { sessions } = buildServices();
    const parent = addParent();
    const { sessionId } = await sessions.sideChat(parent.id, { question: "First side question" });
    await settle(sessions);

    await expect(
      sessions.sideChat(sessionId, { question: "Nested question" }),
    ).rejects.toMatchObject({ status: 400, code: "side_chat_nested" });
  });

  it("excludes side chats from activeWork, conflict detection, and project status digests", async () => {
    const { sessions } = buildServices();
    const parent = addParent({ status: "idle" });
    const { sessionId } = await sessions.sideChat(parent.id, { question: "Check logs" });

    expect(env.repo.activeWork(parent.projectId)).toEqual([]);
    const side = env.repo.get(sessionId);
    const fakeSummary = {
      kind: "session" as const,
      id: side.id,
      sessionId: side.id,
      projectId: side.projectId,
      startedBy: side.startedBy,
      purpose: side.purpose,
      workKey: side.workKey,
      scope: side.scope,
      progress: null,
      status: "running" as const,
      startedAt: side.createdAt,
    };
    expect(findConflicts({ workKey: side.workKey, scope: side.scope }, [fakeSummary])).toEqual([]);
    const status = buildProjectStatus({
      project: env.githubProject,
      work: [fakeSummary],
      scheduled: [],
      inbox: [],
      outcomes: [],
    });
    expect(status.running).toEqual([]);
    expect(status.queued).toEqual([]);
  });
});

describe("POST /api/sessions/:id/side-chat route", () => {
  it("starts a side chat over HTTP and rejects nested side chats with 400", async () => {
    const h = await startHarness();
    try {
      const parentId = await h.startFakeSession();
      const res = await fetch(`${h.server.url}/api/sessions/${parentId}/side-chat`, {
        method: "POST",
        headers: {
          authorization: `Bearer ${TOKEN}`,
          "content-type": "application/json",
        },
        body: JSON.stringify({ question: "Quick side question" }),
      });
      expect(res.status).toBe(200);
      const body = StartSideChatResponse.parse(await res.json());
      expect(body.sessionId).toBeTruthy();

      const nested = await fetch(`${h.server.url}/api/sessions/${body.sessionId}/side-chat`, {
        method: "POST",
        headers: {
          authorization: `Bearer ${TOKEN}`,
          "content-type": "application/json",
        },
        body: JSON.stringify({ question: "Nested" }),
      });
      expect(nested.status).toBe(400);
      expect(await nested.json()).toMatchObject({ error: { code: "side_chat_nested" } });
    } finally {
      await h.close();
    }
  }, 30_000);
});
