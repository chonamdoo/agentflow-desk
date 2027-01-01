import { describe, expect, it } from "vitest";
import {
  HomeWorkCardRef,
  MessageDeliveryStatus,
  ProposedSwarmBatches,
  RoleMessageResponse,
  SendMessageResponse,
  SessionSnapshot,
  Turn,
  TurnKind,
  TurnStartedEvent,
  UpdateSessionRequest,
  WireTurnKind,
  WireTurnStatus,
} from "../src";
import { sampleSession } from "./fixtures";

describe("session archive and worktree cleanup (§9)", () => {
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
      "pm_wake",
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

it("accepts pinnedAt on Session and pinned-only updates on UpdateSessionRequest", () => {
  expect(UpdateSessionRequest.parse({ pinned: true })).toEqual({ pinned: true });
  expect(UpdateSessionRequest.parse({ pinned: false })).toEqual({ pinned: false });
  expect(() => UpdateSessionRequest.parse({ pinned: "yes" })).toThrow();
  expect(() => UpdateSessionRequest.parse({})).toThrow();

  const pinnedTs = "2026-12-28T09:00:00.000Z";
  const parsedPinned = SessionSnapshot.shape.session.parse({
    ...sampleSession,
    pinnedAt: pinnedTs,
  });
  expect(parsedPinned.pinnedAt).toBe(pinnedTs);
  expect(SessionSnapshot.shape.session.parse({ ...sampleSession, pinnedAt: null }).pinnedAt).toBe(
    null,
  );
  expect(SessionSnapshot.shape.session.parse(sampleSession).pinnedAt).toBeUndefined();
});
