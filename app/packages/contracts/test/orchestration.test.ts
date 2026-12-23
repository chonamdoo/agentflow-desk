import { describe, expect, it } from "vitest";
import {
  ArchiveSessionRequest,
  ArchiveSessionResponse,
  ConflictRecord,
  EventEnvelope,
  HomeWorkCardRef,
  InboxItemKind,
  MessageDeliveryStatus,
  Notice,
  NoticeBatchData,
  Overview,
  PROVIDER_SWITCH_CODE,
  ProjectStatus,
  ProposedSwarmBatches,
  ProviderCapabilities,
  ProviderSwitchData,
  RoleMessageRequest,
  RoleMessageResponse,
  RunnerCommand,
  SendMessageResponse,
  Session,
  SessionOptions,
  SessionSnapshot,
  Settings,
  Snapshot,
  StartFreshRoleRequest,
  StartFreshRoleResponse,
  StartWorkResult,
  Turn,
  TurnKind,
  TurnStartedEvent,
  UpdateSessionRequest,
  WireTurnKind,
  WireTurnStatus,
  type WorkSummary,
  WorktreeCleanupOutcome,
} from "../src";
import { sampleSession, ts } from "./fixtures";

const work: WorkSummary = {
  kind: "session",
  id: "s1",
  sessionId: "s1",
  projectId: "p1",
  startedBy: { kind: "automation", id: "a1" },
  purpose: "Security audit",
  workKey: "automation:security-audit",
  scope: { projectId: "p1" },
  progress: null,
  status: "running",
  startedAt: ts,
};

const notice: Notice = {
  id: "n1",
  type: "conflict",
  projectId: "p1",
  target: "pm",
  sessionId: "s1",
  title: "Conflict: Security audit",
  createdAt: ts,
  deliveredAt: null,
  data: {
    conflictId: "c1",
    workKey: "automation:security-audit",
    purpose: "Security audit",
    requestedBy: { kind: "user" },
    existing: [work],
  },
};

describe("orchestration contracts (§8)", () => {
  it("round-trips typed notices, batches and their events", () => {
    expect(Notice.parse(notice)).toEqual(notice);
    expect(NoticeBatchData.parse({ notices: [notice] })).toEqual({ notices: [notice] });
    const event = { seq: 1, sessionId: null, ts, type: "notice.created", payload: { notice } };
    expect(EventEnvelope.parse(event)).toEqual(event);
    const delivered = {
      seq: 2,
      sessionId: null,
      ts,
      type: "notice.delivered",
      payload: { noticeIds: ["n1"], at: ts },
    };
    expect(EventEnvelope.parse(delivered)).toEqual(delivered);
    const returned = { ...delivered, seq: 3, type: "notice.returned" };
    expect(EventEnvelope.parse(returned)).toEqual(returned);
    expect(Notice.parse({ ...notice, wake: false })).toEqual({ ...notice, wake: false });
    expect(() => Notice.parse({ ...notice, type: "session.failed" })).toThrow();
  });

  it("round-trips a scheduled wake-up (§8.2)", () => {
    const reminder: Notice = {
      id: "reminder:1",
      type: "reminder",
      projectId: "p1",
      target: "pm",
      sessionId: null,
      title: "Wake-up you scheduled",
      createdAt: ts,
      deliveredAt: null,
      wake: true,
      notBefore: "2026-11-10T12:00:00.000Z",
      data: { note: "Check whether the audit finished", requestedBy: "pm-1" },
    };
    expect(Notice.parse(reminder)).toEqual(reminder);
    expect(() => Notice.parse({ ...reminder, notBefore: "tomorrow" })).toThrow();
  });

  it("round-trips the GitHub notices (§8.2, §9)", () => {
    const base = { projectId: "p1", target: "pm", createdAt: ts, deliveredAt: null } as const;
    const pr = { number: 7, url: "https://github.com/o/r/pull/7", state: "open" } as const;
    const list: Notice[] = [
      {
        ...base,
        id: "n2",
        type: "pr.checks_passed",
        sessionId: "s1",
        title: "Checks passed",
        data: { sessionId: "s1", pr },
      },
      {
        ...base,
        id: "n3",
        type: "pr.merged",
        sessionId: null,
        title: "Merged",
        data: { sessionId: null, pr: { ...pr, state: "merged" }, linkedIssues: [3] },
      },
      {
        ...base,
        id: "n4",
        type: "review.submitted",
        sessionId: "s1",
        title: "Review",
        data: { sessionId: "s1", pr, reviewer: "ana", state: "changes_requested", body: "Fix" },
      },
      {
        ...base,
        id: "n5",
        type: "issue.opened",
        sessionId: null,
        title: "Issue #3",
        data: {
          issue: { number: 3, url: "https://github.com/o/r/issues/3", title: "Bug" },
          author: null,
          labels: ["bug"],
        },
      },
      {
        ...base,
        id: "n6",
        type: "review.submitted",
        sessionId: null,
        title: "Review",
        data: {
          sessionId: null,
          pr,
          reviewer: "stranger",
          state: "changes_requested",
          body: "",
          untrusted: true,
        },
      },
    ];
    for (const n of list) expect(Notice.parse(n)).toEqual(n);
    expect(() => Notice.parse({ ...list[3], type: "pr.merged" })).toThrow();
  });

  it("round-trips an orchestrator message held back by the loop guard (§8.2)", () => {
    const held: Notice = {
      id: "orchestrator.message:1",
      type: "orchestrator.message",
      projectId: "p1",
      target: "pm",
      sessionId: "orch1",
      title: "Message from the orchestrator",
      createdAt: ts,
      deliveredAt: null,
      data: { fromSessionId: "orch1", text: "Please take issue #4 next" },
    };
    expect(Notice.parse(JSON.parse(JSON.stringify(held)))).toEqual(held);
    const anonymous = { ...held, data: { fromSessionId: null, text: "Status?" } };
    expect(Notice.parse(anonymous)).toEqual(anonymous);
    expect(NoticeBatchData.parse({ notices: [held] })).toEqual({ notices: [held] });
    expect(() => Notice.parse({ ...held, data: { text: "missing sender" } })).toThrow();
  });

  it("round-trips conflict records and the conflict inbox kind", () => {
    const record: ConflictRecord = {
      id: "conflict:1",
      projectId: "p1",
      request: {
        purpose: "Audit",
        workKey: "automation:security-audit",
        startedBy: { kind: "user" },
      },
      existing: [work],
      start: { projectId: "p1", role: "agent" },
      status: "open",
      resolution: null,
      outcome: null,
      createdAt: ts,
      resolvedAt: null,
    };
    expect(ConflictRecord.parse(record)).toEqual(record);
    const limited = { ...record, supportedResolutions: ["skip", "force"] };
    expect(ConflictRecord.parse(limited)).toEqual(limited);
    expect(ConflictRecord.safeParse({ ...record, supportedResolutions: ["other"] }).success).toBe(
      false,
    );
    const blocked = { status: "conflict", existing: [work], supportedResolutions: ["skip"] };
    expect(StartWorkResult.parse(blocked)).toEqual(blocked);
    const longFreeformKey = `TASK-${"A".repeat(220)}`;
    for (const freeformKey of ["TASK-1", longFreeformKey]) {
      const freeformWork = { ...work, workKey: freeformKey };
      const freeformRecord = {
        ...record,
        request: { ...record.request, workKey: freeformKey },
        existing: [freeformWork],
      };
      expect(ConflictRecord.parse(freeformRecord)).toEqual(freeformRecord);
      expect(
        StartWorkResult.parse({
          status: "conflict",
          existing: [freeformWork],
          conflictId: "conflict:freeform",
        }),
      ).toMatchObject({ conflictId: "conflict:freeform" });
    }
    expect(
      ConflictRecord.safeParse({
        ...record,
        request: { ...record.request, workKey: "   " },
      }).success,
    ).toBe(false);
    expect(InboxItemKind.parse("conflict")).toBe("conflict");
    expect(
      StartWorkResult.parse({ status: "conflict", existing: [work], conflictId: "conflict:1" }),
    ).toMatchObject({ conflictId: "conflict:1" });
  });

  it("round-trips a project status with its autonomy mode", () => {
    const status: ProjectStatus = {
      project: { id: "p1", name: "Shop", kind: "github", mode: "assisted" },
      running: [work],
      queued: [],
      scheduled: [],
      inbox: { open: 0, items: [] },
      recent: [],
      factory: null,
    };
    expect(ProjectStatus.parse(status)).toEqual(status);
    const { mode: _mode, ...noMode } = status.project;
    expect(ProjectStatus.safeParse({ ...status, project: noMode }).success).toBe(false);
    // A status from before the factory line has none; a draining factory round-trips (#286).
    const { factory: _factory, ...old } = status;
    expect(ProjectStatus.parse(old).factory).toBeNull();
    const draining: ProjectStatus = {
      ...status,
      project: { ...status.project, mode: "dark_factory" },
      factory: { loopState: "draining", drainInFlight: 2 },
    };
    expect(ProjectStatus.parse(JSON.parse(JSON.stringify(draining)))).toEqual(draining);
    expect(
      ProjectStatus.safeParse({
        ...draining,
        factory: { loopState: "draining", drainInFlight: -1 },
      }).success,
    ).toBe(false);
  });

  it("defaults role sessions in the snapshot and validates the HTTP shapes", () => {
    const overview: Overview = { generatedAt: ts, projects: [], sharedWork: [], pmMessages: [] };
    expect(Overview.parse(overview)).toEqual(overview);
    expect(Snapshot.shape.roleSessions.parse(undefined)).toBeUndefined();
    expect(RoleMessageRequest.parse({ input: { text: "hi" } })).toEqual({
      input: { text: "hi", attachments: [] },
      whenBusy: "queue",
    });
    expect(UpdateSessionRequest.parse({ model: null })).toEqual({ model: null });
    expect(() => UpdateSessionRequest.parse({})).toThrow();
  });

  it("round-trips Start fresh for a role session (§8.1)", () => {
    const req = { sessionId: "pm-old" };
    expect(StartFreshRoleRequest.parse(JSON.parse(JSON.stringify(req)))).toEqual(req);
    expect(() => StartFreshRoleRequest.parse({})).toThrow();
    const res = {
      session: { ...sampleSession, id: "pm-new", role: "pm" as const },
      archivedSessionId: "pm-old",
    };
    expect(StartFreshRoleResponse.parse(JSON.parse(JSON.stringify(res)))).toEqual(res);
    const liveRustShape = StartFreshRoleResponse.parse({
      session: { ...sampleSession, id: "pm-new-2", role: "pm" as const },
      seq: 42,
    });
    expect(liveRustShape.session.id).toBe("pm-new-2");
    expect(liveRustShape.archivedSessionId).toBeUndefined();
    const nullableShape = StartFreshRoleResponse.parse({
      session: { ...sampleSession, id: "pm-new-3", role: "pm" as const },
      archivedSessionId: null,
    });
    expect(nullableShape.archivedSessionId).toBeNull();
  });

  it("carries readOnly and session.configure for role sessions", () => {
    const opts = SessionOptions.parse({
      sessionId: "pm1",
      role: "pm",
      cwd: "/r",
      autonomy: "auto",
      readOnly: true,
    });
    expect(opts.readOnly).toBe(true);
    expect(
      RunnerCommand.parse({
        name: "session.configure",
        sessionId: "s1",
        model: "m",
        effort: "high",
      }),
    ).toEqual({ name: "session.configure", sessionId: "s1", model: "m", effort: "high" });
  });
});

describe("autonomy changes on a running session (§11.2)", () => {
  it("round-trips autonomy in PATCH /api/sessions/:id", () => {
    const patch = { autonomy: "full" as const };
    expect(UpdateSessionRequest.parse(patch)).toEqual(patch);
    expect(UpdateSessionRequest.parse(JSON.parse(JSON.stringify(patch)))).toEqual(patch);
    expect(UpdateSessionRequest.parse({ autonomy: "supervised", model: "m" })).toEqual({
      autonomy: "supervised",
      model: "m",
    });
    expect(() => UpdateSessionRequest.parse({ autonomy: "yolo" })).toThrow();
    expect(() => UpdateSessionRequest.parse({ autonomy: null })).toThrow();
  });

  it("round-trips autonomy in the runner's session.configure", () => {
    const command = { name: "session.configure" as const, sessionId: "s1", autonomy: "full" };
    expect(RunnerCommand.parse(command)).toEqual(command);
    expect(RunnerCommand.parse(JSON.parse(JSON.stringify(command)))).toEqual(command);
    expect(() => RunnerCommand.parse({ ...command, autonomy: "never" })).toThrow();
  });

  it("reports whether a provider applies autonomy changes to a running turn", () => {
    const caps = {
      resume: true,
      steer: true,
      interrupt: true,
      approvals: true,
      userQuestions: true,
      subagents: true,
      rollback: false,
      fork: false,
      images: true,
      planMode: true,
      reasoningEffort: true,
      mcp: true,
      skills: true,
    };
    expect(ProviderCapabilities.parse({ ...caps, liveAutonomy: true })).toEqual({
      ...caps,
      liveAutonomy: true,
    });
    // Older runners leave it out: the UI then treats changes as applying from the next turn.
    expect(ProviderCapabilities.parse(caps).liveAutonomy).toBeUndefined();
  });
});

describe("session archive and worktree cleanup (§9)", () => {
  it("round-trips the archive shapes and the cleanup fields on a session", () => {
    expect(ArchiveSessionRequest.parse({})).toEqual({ force: false });
    const archived = {
      ...sampleSession,
      archivedAt: "2026-11-08T10:00:00.000Z",
      worktreeRemovedAt: "2026-11-08T10:00:01.000Z",
    };
    const response = ArchiveSessionResponse.parse({
      session: archived,
      worktree: { status: "kept_changes", message: "Uncommitted changes" },
    });
    expect(ArchiveSessionResponse.parse(JSON.parse(JSON.stringify(response)))).toEqual(response);
    expect(response.session.worktreeRemovedAt).toBe(archived.worktreeRemovedAt);
    // Sessions written before cleanup existed have neither field.
    expect(Session.parse(sampleSession).archivedAt).toBeUndefined();
    expect(() => WorktreeCleanupOutcome.parse({ status: "gone", message: null })).toThrow();
  });

  it("defaults usage limit switching to off and reads legacy settings and notices", () => {
    expect(Settings.parse({}).providers.autoSwitchOnLimit).toBe(false);
    const legacy = Settings.parse({ providers: { autoSwitchOnLimit: true } });
    expect(legacy.providers.autoSwitchOnLimit).toBe(true);
    const off = Settings.parse({ providers: { autoSwitchOnLimit: false } });
    expect(Settings.parse(JSON.parse(JSON.stringify(off))).providers.autoSwitchOnLimit).toBe(false);
    // A settings file from before the switch existed keeps its role defaults.
    const older = Settings.parse({ providers: { pm: { provider: "codex" } } });
    expect(older.providers).toMatchObject({ pm: { provider: "codex" }, autoSwitchOnLimit: false });
    const moved = { reason: "usage_limit", from: "claude", to: "codex", retryAt: ts };
    expect(ProviderSwitchData.parse(JSON.parse(JSON.stringify(moved)))).toEqual(moved);
    const stuck = { reason: "no_fallback", from: "claude", to: null, retryAt: null };
    expect(ProviderSwitchData.parse(stuck)).toEqual(stuck);
    expect(PROVIDER_SWITCH_CODE).toBe("provider_switch");
    expect(() => ProviderSwitchData.parse({ ...moved, reason: "other" })).toThrow();
  });

  it("accepts Rust archived session status and null unpushed in ArchiveSessionResponse and Snapshot", () => {
    const rustArchivedSession = {
      ...sampleSession,
      status: "archived",
      archivedAt: "2026-12-04T12:10:20.309998+00:00",
    };
    const archiveRes = ArchiveSessionResponse.parse({
      session: rustArchivedSession,
      worktree: { status: "none", message: null, unpushed: null },
      seq: 5,
    });
    expect(archiveRes.session.status).toBe("stopped");
    expect(archiveRes.session.archivedAt).toBe("2026-12-04T12:10:20.309998+00:00");
    expect(archiveRes.worktree.unpushed).toBeNull();

    const snap = Snapshot.parse({
      seq: 5,
      serverVersion: "0.7.13",
      generatedAt: ts,
      settings: Settings.parse({}),
      projects: [],
      sessions: [rustArchivedSession],
      inbox: [],
      automations: [],
      runner: {
        state: "connected",
        runnerId: "home",
        version: "0.7.13",
        providers: [],
        lastError: null,
      },
    });
    expect(snap.sessions[0]?.status).toBe("stopped");
    expect(snap.sessions[0]?.archivedAt).toBe("2026-12-04T12:10:20.309998+00:00");
  });

  it("defaults worktree cleanup on, after a week", () => {
    const s = Settings.parse({});
    expect(s.worktrees).toEqual({ cleanup: true, afterDays: 7 });
    expect(() => Settings.parse({ worktrees: { afterDays: 0 } })).toThrow();
  });

  it("normalizes live server status 'running' to 'sent' for RoleMessageResponse and SendMessageResponse (G-02)", () => {
    expect(MessageDeliveryStatus.parse("running")).toBe("sent");
    expect(MessageDeliveryStatus.parse("sent")).toBe("sent");
    expect(MessageDeliveryStatus.parse("queued")).toBe("queued");
    expect(MessageDeliveryStatus.parse("steered")).toBe("steered");
    expect(() => MessageDeliveryStatus.parse("failed")).toThrow();
    expect(() => MessageDeliveryStatus.parse("")).toThrow();

    expect(
      RoleMessageResponse.parse({
        sessionId: "orch-1",
        status: "running",
        workCard: {
          requestId: "req-1",
          projectId: "proj-1",
          projectName: "Demo",
          sessionId: "sess-1",
          status: "running",
          title: "First home send",
        },
      }),
    ).toEqual({
      sessionId: "orch-1",
      status: "sent",
      workCard: {
        requestId: "req-1",
        projectId: "proj-1",
        projectName: "Demo",
        sessionId: "sess-1",
        status: "sent",
        title: "First home send",
      },
    });

    expect(
      HomeWorkCardRef.parse({
        requestId: "req-2",
        projectId: "proj-1",
        projectName: "Demo",
        sessionId: "sess-2",
        status: "queued",
        title: "Queued card",
      }).status,
    ).toBe("queued");

    expect(SendMessageResponse.parse({ status: "running" })).toEqual({ status: "sent" });
    expect(SendMessageResponse.parse({ status: "steered" })).toEqual({ status: "steered" });
    expect(() => RoleMessageResponse.parse({ sessionId: "orch-1", status: "bogus" })).toThrow();
  });

  it("normalizes live server turn kinds ('messages', 'steer', 'resume_recovery') and queued/starting turn statuses", () => {
    expect(TurnKind.options).toEqual(["work", "compact"]);
    for (const alias of [
      "work",
      "messages",
      "message",
      "send",
      "steer",
      "respond",
      "interrupt",
      "stop",
      "resume_recovery",
      "normal",
    ]) {
      expect(WireTurnKind.parse(alias)).toBe("work");
    }
    expect(WireTurnKind.parse("compact")).toBe("compact");
    expect(WireTurnKind.parse("bogus")).toBe("unknown");
    expect(() => WireTurnKind.parse(3)).toThrow();

    expect(WireTurnStatus.parse("queued")).toBe("running");
    expect(WireTurnStatus.parse("starting")).toBe("running");
    expect(WireTurnStatus.parse("running")).toBe("running");
    expect(() => WireTurnStatus.parse("bogus")).toThrow();

    expect(
      TurnStartedEvent.parse({
        type: "turn.started",
        sessionId: "s-1",
        threadId: "th-1",
        turnId: "t-1",
        kind: "messages",
      }).kind,
    ).toBe("work");

    const parsedTurn = Turn.parse({
      id: "t-1",
      threadId: "th-1",
      sessionId: "s-1",
      status: "queued",
      startedAt: "2026-12-07T12:00:00.000Z",
      completedAt: null,
      error: null,
      kind: "messages",
    });
    expect(parsedTurn.kind).toBe("work");
    expect(parsedTurn.status).toBe("running");

    const snap = SessionSnapshot.parse({
      session: {
        ...sampleSession,
        id: "orch-1",
        projectId: null,
        role: "orchestrator",
        status: "running",
        rootThreadId: "orch-1",
      },
      threads: [
        {
          id: "orch-1",
          sessionId: "orch-1",
          parentThreadId: null,
          parentItemId: null,
          title: null,
          agentType: null,
          createdAt: "2026-12-07T12:00:00.000Z",
        },
      ],
      turns: [
        {
          id: "t-1",
          threadId: "orch-1",
          sessionId: "orch-1",
          status: "running",
          startedAt: "2026-12-07T12:00:00.000Z",
          completedAt: null,
          error: null,
          kind: "messages",
        },
      ],
      items: [
        {
          sessionId: "orch-1",
          threadId: "orch-1",
          turnId: "t-1",
          position: 1,
          item: {
            id: "i-1",
            kind: "user_message",
            status: "completed",
            input: { text: "First home message", attachments: [] },
          },
          createdAt: "2026-12-07T12:00:00.000Z",
          updatedAt: "2026-12-07T12:00:00.000Z",
        },
      ],
      approvals: [],
      seq: 1,
      earlierTurns: 0,
      hasMoreTurns: false,
    });
    expect(snap.turns[0]?.kind).toBe("work");
  });
});

it("preserves approved task text and reads older proposals missing the task", () => {
  const slice = {
    ref: "a",
    ownedPaths: ["a.ts"],
    provider: "codex",
    model: "default",
    effort: null,
    acceptanceCommand: "pnpm test",
  };
  const proposal = {
    batchId: "plan-1",
    planSha: "sha",
    state: "proposed",
    baseOid: "base",
    slices: [slice, { ...slice, ref: "b", task: "\uFEFFUpdate reports" }],
  };
  expect(ProposedSwarmBatches.parse({ batches: [proposal] }).batches).toEqual([proposal]);
});
