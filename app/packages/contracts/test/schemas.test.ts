import { describe, expect, it } from "vitest";
import {
  AfStateSchema,
  AGENT_EVENT_TYPES,
  AgentEvent,
  AgentSkillListResponse,
  ArchivedSessionsPage,
  Automation,
  agentEventToNewEvent,
  CancelLimitResumeRequest,
  ChangeLimitResumeRequest,
  ClaudeSdkStatus,
  ClientToServerMessage,
  CloneProjectRequest,
  CloneProjectResponse,
  CODEDEN_VERSION,
  compareProjects,
  defaultSettings,
  ErrorInfo,
  EventEnvelope,
  HealthResponse,
  InboxItem,
  InboxItemKind,
  InboxSettlement,
  InstallSource,
  Item,
  inboxAttempts,
  isAgentEnvelope,
  isKnownInboxItemKind,
  LIMIT_NOTIFICATION_REASONS,
  LIMIT_RESUME_REASONS,
  LimitResumeMutationResponse,
  Project,
  ProjectSkillApproval,
  ProviderStatus,
  Role,
  RuntimeResponse,
  ServerToClientMessage,
  Session,
  SessionOptions,
  Settings,
  SetupCheck,
  Snapshot,
  SOURCE_VERSION,
  sortProjects,
  TranscriptSearchQuery,
  TranscriptSearchRole,
  Turn,
} from "../src";
import {
  sampleAgentEvents,
  sampleAutomation,
  sampleInboxItem,
  sampleProject,
  sampleSession,
  ts,
} from "./fixtures";

/** Parse, serialize to JSON and parse again; the result must be stable. */
function roundTrip<T>(schema: { parse: (v: unknown) => T }, value: unknown): T {
  const first = schema.parse(value);
  const second = schema.parse(JSON.parse(JSON.stringify(first)));
  expect(second).toEqual(first);
  return second;
}

it("round-trips standalone project cloning without a project ID", () => {
  const request = { url: "owner/repo" };
  const response = { path: "/work/repo" };
  expect(roundTrip(CloneProjectRequest, request)).toEqual(request);
  expect(roundTrip(CloneProjectResponse, response)).toEqual(response);
});

describe("InstallSource", () => {
  it("knows the desktop install source", () => {
    expect(InstallSource.parse("desktop")).toBe("desktop");
  });
});

describe("agent events", () => {
  it("round-trips one of every event type", () => {
    for (const event of sampleAgentEvents) roundTrip(AgentEvent, event);
    const covered = new Set(sampleAgentEvents.map((e) => e.type));
    expect([...covered].sort()).toEqual([...AGENT_EVENT_TYPES].sort());
  });

  it("classifies failed turns, and still reads errors stored before the kind existed", () => {
    expect(ErrorInfo.parse({ message: "boom" })).toEqual({ message: "boom" });
    expect(ErrorInfo.safeParse({ message: "x", kind: "flaky" }).success).toBe(false);
    expect(ErrorInfo.safeParse({ message: "x", retryAt: "tomorrow" }).success).toBe(false);
    const kinds = ["transient", "usage_limit", "context_full", "auth", "setup", "fatal"] as const;
    for (const kind of kinds) roundTrip(ErrorInfo, { message: "x", kind });
    expect(ErrorInfo.parse({ message: "x", resetsAt: null })).toEqual({
      message: "x",
      resetsAt: null,
    });
    expect(ErrorInfo.parse({ message: "x", resetsAt: ts }).resetsAt).toBe(ts);
    expect(ErrorInfo.safeParse({ message: "x", resetsAt: "tomorrow" }).success).toBe(false);
    expect(Session.parse({ ...sampleSession, limitResume: null }).limitResume).toBeNull();
    const scheduled = {
      state: "scheduled",
      failedTurnId: "t1",
      resumeAt: ts,
      reason: null,
      revision: "rev-1",
    };
    expect(Session.parse({ ...sampleSession, limitResume: scheduled }).limitResume).toEqual(
      scheduled,
    );
    expect(LIMIT_RESUME_REASONS).toContain("notify_only");
    expect(LIMIT_RESUME_REASONS).toContain("cancelled");
    for (const reason of [...LIMIT_RESUME_REASONS, "future_reason"]) {
      const notScheduled = { state: "not_scheduled", failedTurnId: "t1", resumeAt: null, reason };
      expect(Session.parse({ ...sampleSession, limitResume: notScheduled }).limitResume).toEqual(
        notScheduled,
      );
    }
    const notifyScheduled = {
      state: "scheduled",
      failedTurnId: "t1",
      notifyAt: ts,
      notifiedAt: null,
      reason: null,
      revision: "nrev-1",
    };
    expect(
      Session.parse({ ...sampleSession, limitNotification: notifyScheduled }).limitNotification,
    ).toEqual(notifyScheduled);
    const notified = {
      state: "notified",
      failedTurnId: "t1",
      notifyAt: null,
      notifiedAt: ts,
      reason: null,
    };
    expect(
      Session.parse({ ...sampleSession, limitNotification: notified }).limitNotification,
    ).toEqual(notified);
    for (const reason of [...LIMIT_NOTIFICATION_REASONS, "future_reason"]) {
      const notScheduled = {
        state: "not_scheduled",
        failedTurnId: "t1",
        notifyAt: null,
        notifiedAt: null,
        reason,
      };
      expect(
        Session.parse({ ...sampleSession, limitNotification: notScheduled }).limitNotification,
      ).toEqual(notScheduled);
    }
    expect(
      Session.safeParse({
        ...sampleSession,
        limitNotification: { state: "scheduled", failedTurnId: "t1", notifyAt: null, reason: null },
      }).success,
    ).toBe(false);
    expect(CancelLimitResumeRequest.parse({ failedTurnId: "t1" })).toEqual({ failedTurnId: "t1" });
    expect(
      ChangeLimitResumeRequest.parse({
        failedTurnId: "t1",
        mode: "notify",
        expectedRevision: "rev-1",
      }),
    ).toEqual({ failedTurnId: "t1", mode: "notify", expectedRevision: "rev-1" });
    expect(
      ChangeLimitResumeRequest.safeParse({
        failedTurnId: "t1",
        mode: "manual",
        expectedRevision: "rev-1",
      }).success,
    ).toBe(false);
    expect(
      LimitResumeMutationResponse.parse({
        ok: true,
        sessionId: "s1",
        failedTurnId: "t1",
        limitResume: {
          state: "not_scheduled",
          failedTurnId: "t1",
          resumeAt: null,
          reason: "cancelled",
        },
        limitNotification: null,
      }).ok,
    ).toBe(true);
    expect(
      Session.safeParse({
        ...sampleSession,
        limitResume: { state: "scheduled", failedTurnId: "t1", resumeAt: null, reason: null },
      }).success,
    ).toBe(false);
    expect(
      Session.safeParse({
        ...sampleSession,
        limitResume: { state: "unknown", failedTurnId: "t1", resumeAt: null, reason: null },
      }).success,
    ).toBe(false);
  });

  it("narrows tool calls by toolKind", () => {
    const item = Item.parse({
      id: "i1",
      kind: "tool_call",
      toolKind: "command",
      status: "in_progress",
      toolName: "Bash",
      command: "ls",
    });
    expect(item.kind === "tool_call" && item.toolKind === "command" && item.command).toBe("ls");
  });

  it("round-trips the images a tool call generated, by path only", () => {
    const item = roundTrip(Item, {
      id: "ig_1",
      kind: "tool_call",
      toolKind: "other",
      status: "completed",
      toolName: "image_generation",
      generatedImages: [{ path: "/home/u/.codex/generated_images/t/ig_1.png", caption: "A fox" }],
    });
    expect(item.kind === "tool_call" && item.generatedImages).toEqual([
      { path: "/home/u/.codex/generated_images/t/ig_1.png", caption: "A fox" },
    ]);
    expect(Item.safeParse({ ...item, generatedImages: [{ path: "", caption: "x" }] }).success).toBe(
      false,
    );
  });

  it("rejects a tool call missing its kind-specific fields", () => {
    const bad = { id: "i", kind: "tool_call", toolKind: "command", status: "completed" };
    expect(Item.safeParse({ ...bad, toolName: "Bash" }).success).toBe(false);
  });

  it("applies defaults to approvals, questions and inputs", () => {
    const approval = Item.parse({
      id: "a",
      kind: "approval_request",
      status: "in_progress",
      requestId: "r",
      action: "command",
      title: "Run rm -rf build",
    });
    expect(approval.kind === "approval_request" && approval.options).toEqual([
      "allow_once",
      "allow_session",
      "deny",
    ]);
    const msg = Item.parse({
      id: "m",
      kind: "user_message",
      status: "completed",
      input: { text: "hi" },
    });
    expect(msg.kind === "user_message" && msg.input.attachments).toEqual([]);
  });

  it("records who answered a question", () => {
    const answered = {
      id: "q",
      kind: "user_question",
      status: "completed",
      requestId: "r",
      questions: [{ id: "q1", question: "Zod or Valibot?" }],
      answers: { q1: ["Zod"] },
      decidedBy: "pm",
    };
    expect(roundTrip(Item, answered)).toMatchObject({ decidedBy: "pm", answers: { q1: ["Zod"] } });
    expect(Item.safeParse({ ...answered, decidedBy: "policy" }).success).toBe(false);
  });

  it("carries MCP elicitations: a server's form and a web link to open", () => {
    const form = {
      id: "q",
      kind: "user_question",
      status: "in_progress",
      requestId: "r",
      questions: [{ id: "environment", question: "Deploy where?" }],
      mcpServer: "deploy",
    };
    expect(roundTrip(Item, form)).toMatchObject({ mcpServer: "deploy" });
    const link = {
      id: "a",
      kind: "approval_request",
      status: "in_progress",
      requestId: "r",
      action: "network",
      title: "Open a link from github",
      url: "https://github.com/login/device",
      options: ["allow_once", "deny"],
    };
    expect(roundTrip(Item, link)).toMatchObject({ url: "https://github.com/login/device" });
    // Only web links: a card never links to a script or a local file.
    expect(Item.safeParse({ ...link, url: "javascript:alert(1)" }).success).toBe(false);
    expect(Item.safeParse({ ...link, url: "file:///etc/passwd" }).success).toBe(false);
  });

  it("limits followups to four suggestions", () => {
    const suggestions = Array.from({ length: 5 }, (_, i) => ({ prompt: `p${i}` }));
    const result = Item.safeParse({
      id: "f",
      kind: "followups",
      status: "completed",
      source: "utility",
      suggestions,
    });
    expect(result.success).toBe(false);
  });
});

describe("persisted events", () => {
  it("wraps agent events as agent.<type> envelopes", () => {
    for (const event of sampleAgentEvents) {
      const envelope = roundTrip(EventEnvelope, {
        ...agentEventToNewEvent("s1", event),
        seq: 1,
        ts,
      });
      expect(envelope.type).toBe(`agent.${event.type}`);
      expect(isAgentEnvelope(envelope)).toBe(true);
    }
  });

  it("round-trips domain events", () => {
    const events = [
      { type: "project.created", sessionId: null, payload: { project: sampleProject } },
      {
        type: "project.updated",
        sessionId: null,
        payload: { project: { ...sampleProject, pinned: true, sortOrder: 3 } },
      },
      {
        type: "project.rekeyed",
        sessionId: null,
        payload: { fromId: "legacy-id", toId: "af-a", path: "/repos/a", sortOrder: 0 },
      },
      {
        type: "project.rekeyed",
        sessionId: null,
        payload: { fromId: "legacy-id", toId: "af-a" },
      },
      { type: "projects.reordered", sessionId: null, payload: { projectIds: ["p2", "p1"] } },
      { type: "session.created", sessionId: "s1", payload: { session: sampleSession } },
      {
        type: "session.updated",
        sessionId: "s1",
        payload: { session: sampleSession, originalProjectId: "pre-rekey-project" },
      },
      { type: "inbox.created", sessionId: "s1", payload: { item: sampleInboxItem } },
      { type: "automation.saved", sessionId: null, payload: { automation: sampleAutomation } },
      {
        type: "automation.updated",
        sessionId: null,
        payload: { automationId: sampleAutomation.id, projectId: null },
      },
      {
        type: "schedule.updated",
        sessionId: null,
        payload: {
          action: "automation_schedule_updated",
          automationId: sampleAutomation.id,
          projectId: "p1",
          paused: null,
          botId: null,
          routineId: null,
          runId: null,
          estop: null,
        },
      },
      {
        type: "schedule.updated",
        sessionId: null,
        payload: {
          action: "routine_updated",
          botId: "bot-1",
          routineId: "rt-1",
          runId: null,
          paused: false,
          estop: null,
        },
      },
      { type: "settings.updated", sessionId: null, payload: { settings: defaultSettings() } },
      {
        type: "runner.connected",
        sessionId: null,
        payload: { runnerId: "r", version: "0.0.0", protocolVersion: 1 },
      },
    ];
    events.forEach((e, i) => {
      const envelope = roundTrip(EventEnvelope, { ...e, seq: i + 1, ts });
      expect(isAgentEnvelope(envelope)).toBe(false);
    });
  });

  it("parses project events written before pinning and ordering existed", () => {
    // A `project.created` payload from an older log: no `pinned`, no `sortOrder`.
    const { pinned: _pinned, sortOrder: _sortOrder, ...old } = sampleProject;
    const envelope = roundTrip(EventEnvelope, {
      type: "project.created",
      sessionId: null,
      payload: { project: old },
      seq: 1,
      ts,
    });
    expect(envelope.type === "project.created" && envelope.payload.project).toMatchObject({
      pinned: false,
      sortOrder: 0,
    });
  });

  it("rejects a reorder without ids", () => {
    const result = EventEnvelope.safeParse({
      type: "projects.reordered",
      sessionId: null,
      payload: {},
      seq: 1,
      ts,
    });
    expect(result.success).toBe(false);
  });

  it("requires a session id on agent events", () => {
    const result = EventEnvelope.safeParse({
      ...agentEventToNewEvent("s1", sampleAgentEvents[0] as AgentEvent),
      sessionId: null,
      seq: 1,
      ts,
    });
    expect(result.success).toBe(false);
  });
});

describe("entities", () => {
  it("round-trips projects, sessions, inbox items and automations", () => {
    roundTrip(Project, sampleProject);
    roundTrip(Project, { ...sampleProject, kind: "local", github: undefined });
    roundTrip(Session, sampleSession);
    roundTrip(Session, { ...sampleSession, forkedFrom: { sessionId: "s0", checkpoint: 2 } });
    roundTrip(Session, { ...sampleSession, forkedFrom: { sessionId: "s0", checkpoint: null } });
    // The provider refused to open it because its CLI is too old (#269).
    const refused = {
      code: "open_failed",
      message: "Gemini CLI 0.36.0 is too old",
      kind: "setup" as const,
    };
    expect(roundTrip(Session, { ...sampleSession, startError: refused }).startError).toEqual(
      refused,
    );
    roundTrip(Session, { ...sampleSession, startError: null });
    roundTrip(Session, {
      ...sampleSession,
      forkedFrom: { sessionId: "s0", checkpoint: 1, turnId: "turn-1" },
    });
    roundTrip(Session, {
      ...sampleSession,
      forkedFrom: { sessionId: "s0", checkpoint: 1, turnId: "turn-2", turnNumber: 2 },
    });
    roundTrip(Session, {
      ...sampleSession,
      forkedFrom: { sessionId: "s0", checkpoint: 3, kind: "fork" },
    });
    expect(
      roundTrip(Session, {
        ...sampleSession,
        forkedFrom: { sessionId: "s0", checkpoint: null, kind: "handoff" },
      }).forkedFrom?.kind,
    ).toBe("handoff");
    // A read-only review of the source's changes (#356).
    expect(
      roundTrip(Session, {
        ...sampleSession,
        autonomy: "read_only",
        forkedFrom: { sessionId: "s0", checkpoint: 2, kind: "review" },
      }).forkedFrom?.kind,
    ).toBe("review");
    expect(
      Session.safeParse({
        ...sampleSession,
        forkedFrom: { sessionId: "s0", checkpoint: 2, kind: "audit" },
      }).success,
    ).toBe(false);
    // A handoff of the factory's work records who started it (#248).
    expect(
      roundTrip(Session, {
        ...sampleSession,
        forkedFrom: {
          sessionId: "s0",
          checkpoint: 1,
          kind: "handoff",
          startedBy: { kind: "pm", id: "factory" },
        },
      }).forkedFrom?.startedBy,
    ).toEqual({ kind: "pm", id: "factory" });
    expect(
      Session.safeParse({
        ...sampleSession,
        forkedFrom: { sessionId: "s0", checkpoint: 1, startedBy: { kind: "factory" } },
      }).success,
    ).toBe(false);
    expect(
      Session.safeParse({
        ...sampleSession,
        forkedFrom: { sessionId: "s0", checkpoint: 1, kind: "copy" },
      }).success,
    ).toBe(false);
    expect(
      Session.safeParse({
        ...sampleSession,
        forkedFrom: { sessionId: "s0", checkpoint: 1, turnId: "t", turnNumber: 0 },
      }).success,
    ).toBe(false);
    expect(
      Session.safeParse({ ...sampleSession, forkedFrom: { sessionId: "s0", checkpoint: -1 } })
        .success,
    ).toBe(false);
    const turn = {
      id: "u1",
      threadId: "t1",
      sessionId: "s1",
      status: "completed",
      startedAt: ts,
      completedAt: ts,
      error: null,
    };
    roundTrip(Turn, turn);
    roundTrip(Turn, { ...turn, forkPoint: "msg-uuid-1" });
    roundTrip(Turn, { ...turn, forkPoint: null });
    roundTrip(InboxItem, sampleInboxItem);
    roundTrip(InboxItem, {
      ...sampleInboxItem,
      kind: "cleanup_failed",
      priority: "normal",
      title: "Couldn't remove the worktree",
      body: "A file in the worktree is in use",
      itemId: null,
      requestId: null,
    });
    roundTrip(InboxItem, { ...sampleInboxItem, kind: "message", notify: "factory" });
    // Setup commands changed since a person last saw them (#390).
    roundTrip(InboxItem, {
      ...sampleInboxItem,
      id: "inbox:setup-change:p1:0123456789abcdef",
      kind: "setup_change",
      title: "Setup commands changed in #42: run them?",
      body: "```sh\npnpm install\n```",
      itemId: null,
      requestId: null,
      pr: { number: 42, url: "https://github.com/acme/app/pull/42", state: "merged" },
    });
    roundTrip(Automation, sampleAutomation);
  });

  it("reads inbox items stored without a notify category as needs_you", () => {
    const { notify: _, ...stored } = sampleInboxItem;
    expect(InboxItem.parse(stored).notify).toBe("needs_you");
    expect(InboxItem.parse({ ...sampleInboxItem, notify: "noise" }).notify).toBe("needs_you");
    expect(InboxItem.safeParse({ ...sampleInboxItem, notify: 5 }).success).toBe(false);
  });

  it("counts a failed run's attempts, reading items stored without them as 1 (#275)", () => {
    const { attempts: _, ...stored } = sampleInboxItem;
    expect(inboxAttempts(InboxItem.parse(stored))).toBe(1);
    const settled = roundTrip(InboxItem, {
      ...sampleInboxItem,
      kind: "run_failed",
      status: "resolved",
      attempts: 3,
      resolvedAt: sampleInboxItem.createdAt,
      resolution: { by: "codeden", note: "PR #12 merged" },
    });
    expect(InboxSettlement.parse(settled.resolution)).toEqual({
      by: "codeden",
      note: "PR #12 merged",
    });
    expect(InboxItem.safeParse({ ...sampleInboxItem, attempts: 0 }).success).toBe(false);
  });

  it("orders projects pinned first, then by sortOrder, then by name", () => {
    const p = (id: string, name: string, pinned: boolean, sortOrder: number) => ({
      id,
      name,
      pinned,
      sortOrder,
    });
    const list = [
      p("a", "Zeta", false, 0),
      p("b", "Alpha", false, 2),
      p("c", "Beta", true, 5),
      p("d", "Gamma", true, 1),
      p("e", "Delta", false, 0),
      p("f", "Delta", false, 0),
    ];
    expect(sortProjects(list).map((x) => x.id)).toEqual(["d", "c", "e", "f", "a", "b"]);
    expect(list.map((x) => x.id)).toEqual(["a", "b", "c", "d", "e", "f"]);
    const same = p("x", "X", false, 0);
    expect(compareProjects(same, { ...same })).toBe(0);
  });

  it("rejects a negative or fractional sortOrder", () => {
    expect(Project.safeParse({ ...sampleProject, sortOrder: -1 }).success).toBe(false);
    expect(Project.safeParse({ ...sampleProject, sortOrder: 1.5 }).success).toBe(false);
  });

  it("requires github coordinates on github projects", () => {
    const { github: _github, ...rest } = sampleProject as Extract<
      typeof sampleProject,
      { kind: "github" }
    >;
    expect(Project.safeParse(rest).success).toBe(false);
  });

  it("fills automation guard defaults and keeps automations off", () => {
    const { guards: _guards, enabled: _enabled, ...rest } = sampleAutomation;
    const parsed = Automation.parse(rest);
    expect(parsed.enabled).toBe(false);
    expect(parsed.guards).toEqual({
      overlapPolicy: "skip-if-running",
      maxConcurrent: 1,
      maxPerDay: null,
      quietHours: null,
      catchUpMissed: false,
    });
  });
});

describe("settings", () => {
  it("parses an empty object into complete defaults", () => {
    const s = Settings.parse({});
    expect(s.autonomy.default).toBe("supervised");
    expect(s.voice.readAloud.enabled).toBe(false);
    expect(s.imageGeneration.engine).toBe("auto");
    expect(s.imageGeneration.quality).toBe("low");
    expect(Settings.parse({ imageGeneration: { quality: "auto" } }).imageGeneration.quality).toBe(
      "auto",
    );
    expect(s.utilityModel.jobs.followups).toBe(true);
    expect(s.providers.agent.provider).toBe("auto");
    roundTrip(Settings, s);
  });

  it("keeps provided values and fills siblings", () => {
    const s = Settings.parse({ voice: { readAloud: { enabled: true } } });
    expect(s.voice.readAloud.enabled).toBe(true);
    expect(s.voice.readAloud.engine).toBe("browser");
    expect(s.voice.dictation.engine).toBe("browser");
  });

  it("loads settings files that still carry removed settings", () => {
    const parsed = Settings.parse({
      factory: { enabled: true, lessonsAutoInject: true },
      af: { attach: { maxFastExits: 7 } },
    });
    expect(parsed.factory).toEqual({ enabled: true, killSwitch: false });
    expect(parsed.af.attach.maxFastExits).toBe(7);
  });
});

describe("provider contracts", () => {
  it("round-trips session options, statuses and responses", () => {
    const opts = roundTrip(SessionOptions, {
      sessionId: "s1",
      role: "agent",
      cwd: "/tmp/x",
      autonomy: "auto",
      mcpServers: [{ transport: "http", name: "codeden", url: "http://127.0.0.1:1234/mcp" }],
    });
    expect(opts.planMode).toBe(false);
    expect(opts.forkFrom).toBeUndefined();
    const fork = roundTrip(SessionOptions, { ...opts, forkFrom: "claude-session-1" });
    expect(fork.forkFrom).toBe("claude-session-1");
    expect(SessionOptions.safeParse({ ...opts, forkFrom: "" }).success).toBe(false);
    roundTrip(ProviderStatus, {
      providerId: "claude",
      installed: true,
      version: "2.1.0",
      executablePath: "/usr/bin/claude",
      loggedIn: false,
      authMethod: null,
      account: null,
      loginExpiresAt: null,
      supported: true,
      issues: [
        {
          code: "not_logged_in",
          message: "Not logged in",
          fix: { kind: "login", command: "claude auth login" },
        },
      ],
      checkedAt: ts,
    });
    const broken = roundTrip(ProviderStatus, {
      providerId: "claude",
      installed: false,
      version: null,
      executablePath: null,
      loggedIn: null,
      authMethod: null,
      account: null,
      loginExpiresAt: null,
      supported: false,
      issues: [{ code: "broken_install", message: "Claude Code is installed but broken" }],
      broken: [
        {
          path: "C:\npmclaude.cmd",
          reason: "points at a missing package",
          target: "C:\npm\node_modules@anthropic-aiclaude-codecli.js",
        },
      ],
      checkedAt: ts,
    });
    expect(broken.broken?.[0]?.reason).toBe("points at a missing package");
    // A CLI too old to run names the oldest version that does (#269).
    const tooOld = roundTrip(ProviderStatus, {
      providerId: "gemini",
      installed: true,
      version: "0.36.0",
      executablePath: "/usr/bin/gemini",
      loggedIn: null,
      authMethod: null,
      account: null,
      loginExpiresAt: null,
      supported: false,
      issues: [
        {
          code: "version_unsupported",
          message: "Gemini CLI 0.36.0 is too old (needs 0.68.0+). Update it.",
          fix: { kind: "upgrade", command: "npm install -g @google/gemini-cli@latest" },
          minVersion: "0.68.0",
        },
      ],
      checkedAt: ts,
    });
    expect(tooOld.issues[0]?.minVersion).toBe("0.68.0");
    roundTrip(RuntimeResponse, { kind: "approval", decision: "deny", message: "no" });
    roundTrip(RuntimeResponse, {
      kind: "approval",
      decision: "deny",
      message: "Nobody is watching",
      decidedBy: "policy",
    });
    expect(
      RuntimeResponse.safeParse({ kind: "approval", decision: "deny", decidedBy: "bot" }).success,
    ).toBe(false);
    roundTrip(RuntimeResponse, { kind: "answer", answers: { q1: ["SQLite"] } });
  });
});

describe("ui websocket", () => {
  const afInboxVersion = { serverId: "server-1", revision: 2 };

  it("round-trips client and server messages", () => {
    roundTrip(ClientToServerMessage, { type: "subscribe", fromSeq: 0 });
    roundTrip(ServerToClientMessage, {
      type: "events",
      events: [{ seq: 1, sessionId: null, type: "future.event", payload: { x: 1 }, ts }],
    });
    roundTrip(ServerToClientMessage, { type: "resync", reason: "gap", seq: 10 });
    roundTrip(ServerToClientMessage, { type: "inbox", items: [sampleInboxItem] });
    roundTrip(ServerToClientMessage, { type: "inbox", items: [], afInboxVersion });
  });

  it.each([true, false, null])("round-trips a snapshot with kit difference %s", (differs) => {
    const card = { key: "card:refused", card_state: "CANCELLED", refused: "dirty_leader" };
    roundTrip(Snapshot, {
      seq: 3,
      serverVersion: CODEDEN_VERSION,
      generatedAt: ts,
      settings: defaultSettings(),
      projects: [sampleProject],
      sessions: [sampleSession],
      archivedSessionCounts: { [sampleProject.id]: 4 },
      inbox: [sampleInboxItem],
      afInboxVersion,
      automations: [sampleAutomation],
      af: {
        projects: [
          {
            id: sampleProject.id,
            path: sampleProject.path,
            kit: { version: null, digest: null, capabilities: [], differs_from_machine: differs },
            cards: [card],
            runs: [],
          },
        ],
        cards: [card],
        runs: [],
      },
      runner: {
        state: "connected",
        runnerId: "r",
        version: "0.0.0",
        providers: [],
        lastError: null,
      },
    });
  });
});

describe("af attach contracts", () => {
  const attach = {
    running: true,
    host_id: "host-1",
    reason: null,
    active_runs: ["run-1"],
    blocked: [
      {
        project: "p1",
        card: "card-a",
        run: "run-2",
        code: "stalled",
        until: null,
        count: 5,
        inbox_id: "af:p1:card-a:attach_stalled",
      },
      {
        project: "p1",
        card: "card-b",
        run: null,
        code: "backed_off",
        until: "2026-12-06T10:00:00Z",
        count: 3,
        inbox_id: "af:p1:card-b:attach_failed",
      },
      {
        project: "p1",
        card: "card-c",
        run: "run-3",
        code: "future_code",
        until: null,
        count: null,
        inbox_id: null,
      },
    ],
  };

  it("keeps attach on the af state and on Snapshot.af", () => {
    const parsed = roundTrip(AfStateSchema, { cards: [], runs: [], attach });
    expect(parsed.attach).toEqual(attach);
    const stopped = {
      running: false,
      host_id: null,
      reason: "not_started",
      active_runs: [],
      blocked: [],
    };
    expect(AfStateSchema.parse({ attach: stopped }).attach).toEqual(stopped);
    expect(AfStateSchema.parse({}).attach).toBeUndefined();

    const snapshot = roundTrip(Snapshot, {
      seq: 1,
      serverVersion: CODEDEN_VERSION,
      generatedAt: ts,
      settings: defaultSettings(),
      projects: [],
      sessions: [],
      inbox: [],
      automations: [],
      af: { attach },
      runner: {
        state: "connected",
        runnerId: "r",
        version: "0.0.0",
        providers: [],
        lastError: null,
      },
    });
    expect(snapshot.af?.attach).toEqual(attach);
  });

  it("rejects attach shapes that break the snake_case contract", () => {
    const camel = { running: true, hostId: "h", reason: null, activeRuns: [], blocked: [] };
    expect(AfStateSchema.safeParse({ attach: camel }).success).toBe(false);
    const first = { ...attach.blocked[0], inbox_id: "af:p1:card-a:attach_stalled" };
    const { inbox_id: _drop, ...noInboxId } = first;
    expect(AfStateSchema.safeParse({ attach: { ...attach, blocked: [noInboxId] } }).success).toBe(
      false,
    );
    expect(
      AfStateSchema.safeParse({ attach: { ...attach, blocked: [{ ...first, until: "soon" }] } })
        .success,
    ).toBe(false);
    expect(
      AfStateSchema.safeParse({ attach: { ...attach, blocked: [{ ...first, count: -1 }] } })
        .success,
    ).toBe(false);
  });

  it("accepts attach_stalled and reads an item of an unknown kind without naming it known", () => {
    expect(InboxItemKind.parse("attach_stalled")).toBe("attach_stalled");
    expect(InboxItemKind.safeParse("attach_paused").success).toBe(false);
    const stalled = {
      ...sampleInboxItem,
      id: "af:p1:card-a:attach_stalled",
      kind: "attach_stalled",
      priority: "high",
      notify: "needs_you",
    };
    roundTrip(InboxItem, stalled);
    roundTrip(ServerToClientMessage, {
      type: "inbox",
      items: [stalled],
      afInboxVersion: { serverId: "server-1", revision: 3 },
    });
    const paused = InboxItem.parse({ ...stalled, kind: "attach_paused" });
    expect(paused.kind).toBe("attach_paused");
    expect(isKnownInboxItemKind(paused.kind)).toBe(false);
    expect(InboxItem.safeParse({ ...stalled, kind: 5 }).success).toBe(false);
  });
});

describe("version", () => {
  it("matches the semantic source version", () => {
    expect(SOURCE_VERSION).toMatch(/^\d+\.\d+\.\d+$/);
    expect(CODEDEN_VERSION).toBe(SOURCE_VERSION);
  });
});

describe("setup checks", () => {
  const check = {
    id: "claude",
    label: "Claude Code",
    state: "missing",
    installed: false,
    version: null,
    executablePath: null,
    loggedIn: null,
    authMethod: null,
    account: null,
    loginExpiresAt: null,
    message: "Claude Code is installed but broken",
    fix: { kind: "install", command: "npm install -g @anthropic-ai/claude-code" },
    durationMs: 12,
  } as const;

  it("round-trips broken copies and the underlying error", () => {
    const parsed = roundTrip(SetupCheck, {
      ...check,
      detail: "exit code 1: boom",
      broken: [{ path: "/usr/local/bin/claude", reason: "points at a missing file", target: "x" }],
    });
    expect(parsed.broken).toHaveLength(1);
    expect(parsed.detail).toBe("exit code 1: boom");
  });

  it("accepts checks from servers without the new fields", () => {
    const parsed = roundTrip(SetupCheck, check);
    expect(parsed.broken).toBeUndefined();
    expect(parsed.detail).toBeUndefined();
  });
});

describe("claude sdk status", () => {
  it("round-trips every state", () => {
    for (const state of ["ready", "missing", "installing", "failed"] as const) {
      const status: ClaudeSdkStatus = {
        state,
        version: "0.3.318",
        source: "deps",
        location: "/home/u/.codeden/deps",
        progress: state === "installing" ? "Downloading from npm" : null,
        error: state === "failed" ? "npm exited with code 1" : null,
      };
      expect(ClaudeSdkStatus.parse(JSON.parse(JSON.stringify(status)))).toEqual(status);
    }
  });

  it("rejects an unknown source", () => {
    expect(
      ClaudeSdkStatus.safeParse({
        state: "ready",
        version: "1",
        source: "global",
        location: null,
        progress: null,
        error: null,
      }).success,
    ).toBe(false);
  });
});

describe("health response", () => {
  it("accepts agentflow and legacy codeden names and rejects unknown names", () => {
    for (const name of ["agentflow", "codeden"] as const) {
      expect(
        HealthResponse.safeParse({ ok: true, name, version: "0.7.10", uptimeSec: 12 }).success,
      ).toBe(true);
    }
    expect(
      HealthResponse.safeParse({ ok: true, name: "other", version: "0.7.10", uptimeSec: 12 })
        .success,
    ).toBe(false);
  });
});

describe("§40 unified session role policy", () => {
  it("accepts the four canonical wire roles and preserves worker in sessions and archived pages", () => {
    for (const role of ["orchestrator", "pm", "agent", "worker"] as const) {
      expect(Role.parse(role)).toBe(role);
      const parsed = roundTrip(Session, { ...sampleSession, role });
      expect(parsed.role).toBe(role);
    }
    const archivedWorker = Session.parse({
      ...sampleSession,
      id: "worker-archived-1",
      role: "worker",
      status: "archived",
      archivedAt: ts,
    });
    const archivedPage = roundTrip(ArchivedSessionsPage, {
      sessions: [archivedWorker],
      nextCursor: null,
    });
    expect(archivedPage.sessions[0]?.role).toBe("worker");
    const env = roundTrip(EventEnvelope, {
      seq: 12,
      ts,
      sessionId: archivedWorker.id,
      type: "session.updated",
      payload: { session: archivedWorker },
    });
    expect(env.type === "session.updated" && env.payload.session.role).toBe("worker");
  });

  it("rejects unknown and legacy session roles on wire schemas", () => {
    for (const invalid of [
      "unknown",
      "legacy-custom",
      "coder",
      "explorer",
      "researcher",
      "readonly",
      "read-only",
      "worker2",
      "",
    ]) {
      expect(Role.safeParse(invalid).success, invalid).toBe(false);
      expect(Session.safeParse({ ...sampleSession, role: invalid }).success, invalid).toBe(false);
    }
  });

  it("keeps §34.1 transcript search role filter restricted to orchestrator, pm, and agent", () => {
    for (const allowed of ["orchestrator", "pm", "agent"] as const) {
      expect(TranscriptSearchRole.parse(allowed)).toBe(allowed);
      expect(TranscriptSearchQuery.parse({ q: "needle", role: allowed }).role).toBe(allowed);
    }
    for (const disallowed of ["worker", "unknown", "explorer", "coder", "readonly"]) {
      expect(TranscriptSearchRole.safeParse(disallowed).success, disallowed).toBe(false);
      expect(
        TranscriptSearchQuery.safeParse({ q: "needle", role: disallowed }).success,
        disallowed,
      ).toBe(false);
    }
  });
});

describe("AgentSkillListResponse legacy projectTrust compatibility", () => {
  const validSha = `sha256:${"a".repeat(64)}`;
  const validScope = "b".repeat(64);
  const makeApproval = (slug: string, extra: Record<string, unknown> = {}) => ({
    slug,
    source: ".agent-flow/skills" as const,
    sha256: validSha,
    scope: validScope,
    ...extra,
  });
  const makeCandidate = (slug: string, extra: Record<string, unknown> = {}) => ({
    approval: makeApproval(slug),
    description: `${slug} description`,
    approved: true,
    ...extra,
  });
  const unsupportedLegacySlugs = ["My_Skill", "-bad", "BadName", "tool_x"] as const;

  it("drops unsupported legacy slugs from unversioned responses", () => {
    const validApproval = makeApproval("guide");
    const validCandidate = makeCandidate("guide");
    const parsed = AgentSkillListResponse.safeParse({
      skills: [],
      projectTrust: {
        candidates: [validCandidate, ...unsupportedLegacySlugs.map((slug) => makeCandidate(slug))],
        saved: [validApproval, ...unsupportedLegacySlugs.map((slug) => makeApproval(slug))],
        limit: 24,
      },
    });
    expect(parsed.success).toBe(true);
    if (!parsed.success) return;
    expect(parsed.data.projectTrust).toEqual({
      candidates: [validCandidate],
      saved: [validApproval],
      limit: 24,
    });
    expect(parsed.data.projectTrust?.version).toBeUndefined();
    expect(parsed.data.projectTrust?.issues).toBeUndefined();
  });

  it("keeps ProjectSkillApproval strict and rejects malformed legacy entries", () => {
    expect(ProjectSkillApproval.safeParse(makeApproval("guide")).success).toBe(true);
    for (const slug of unsupportedLegacySlugs) {
      expect(ProjectSkillApproval.safeParse(makeApproval(slug)).success, slug).toBe(false);
    }
    const invalidResponses = [
      {
        candidates: [],
        saved: [makeApproval("guide"), makeApproval("My_Skill", { sha256: "bad" })],
        limit: 24,
      },
      {
        candidates: [],
        saved: [makeApproval("guide"), makeApproval("My_Skill", { source: ".other/skills" })],
        limit: 24,
      },
      {
        candidates: [],
        saved: [makeApproval("guide"), makeApproval("My_Skill", { scope: "bad" })],
        limit: 24,
      },
      {
        candidates: [],
        saved: [makeApproval("guide"), makeApproval("My_Skill", { extra: true })],
        limit: 24,
      },
      {
        candidates: [],
        saved: [makeApproval("guide"), makeApproval("../escape")],
        limit: 24,
      },
      {
        candidates: [],
        saved: [makeApproval("guide"), { ...makeApproval("My_Skill"), slug: 123 }],
        limit: 24,
      },
      {
        candidates: [makeCandidate("guide"), makeCandidate("My_Skill", { description: 123 })],
        saved: [],
        limit: 24,
      },
      {
        candidates: [makeCandidate("guide"), makeCandidate("My_Skill", { approved: "yes" })],
        saved: [],
        limit: 24,
      },
      {
        candidates: [makeCandidate("My_Skill")],
        saved: [],
        limit: 0,
      },
    ];
    for (const projectTrust of invalidResponses) {
      expect(AgentSkillListResponse.safeParse({ skills: [], projectTrust }).success).toBe(false);
    }
  });

  it("rejects unsupported slugs when version or issues exist", () => {
    for (const meta of [{ version: 1 }, { issues: [{ code: "unavailable" as const }] }]) {
      expect(
        AgentSkillListResponse.safeParse({
          skills: [],
          projectTrust: {
            candidates: [makeCandidate("guide"), makeCandidate("My_Skill")],
            saved: [makeApproval("guide")],
            limit: 24,
            ...meta,
          },
        }).success,
      ).toBe(false);
      expect(
        AgentSkillListResponse.safeParse({
          skills: [],
          projectTrust: {
            candidates: [makeCandidate("guide")],
            saved: [makeApproval("guide"), makeApproval("My_Skill")],
            limit: 24,
            ...meta,
          },
        }).success,
      ).toBe(false);
    }
    for (const version of [-1, 0.5, Number.MAX_SAFE_INTEGER + 1, "1", null]) {
      expect(
        AgentSkillListResponse.safeParse({
          skills: [],
          projectTrust: {
            candidates: [],
            saved: [],
            limit: 24,
            version,
          },
        }).success,
      ).toBe(false);
    }
  });
});
