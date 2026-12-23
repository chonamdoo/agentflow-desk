import { describe, expect, it } from "vitest";
import {
  AfPresetSummarySchema,
  BOT_EVENT_PAYLOADS,
  BOT_EVENT_TYPES,
  BotChatMessageDto,
  BotChatMessageEnvelope,
  BotChatMessageEvent,
  BotChatMessagePayload,
  BotChatMessagesPageDto,
  BotEventMessage,
  BotRealtimeEvent,
  botMessagePhaseSchema,
  EventEnvelope,
  isBotEnvelope,
  isFinalBotMessagePhase,
  parseBotMessagePhase,
  RawEventEnvelope,
  ServerToClientMessage,
  Timestamp,
  UiServerMessage,
} from "../src/index";

const VALID_SHA256 = "a".repeat(64);
const VALID_SEAL_SHA256 = "b".repeat(64);
const NOW_ISO = "2026-11-25T12:00:00.000Z";

const VALID_PAYLOADS = {
  "bot.updated": {
    botId: "bot-research-1",
    slug: "research-bot",
    displayName: "Research Bot",
    state: "active" as const,
    policyEpoch: 2,
    action: "updated" as const,
  },
  "bot.status_changed": {
    botId: "bot-research-1",
    runId: "run-1",
    previousState: "RUNNING",
    state: "WAITING_APPROVAL",
    computerState: "bot_control" as const,
    reason: "Policy gate requires approval",
  },
  "bot.approval_created": {
    approvalId: "appr-1",
    botId: "bot-research-1",
    runId: "run-1",
    actionId: "act-1",
    actionClass: "send" as const,
    reversible: false,
    tainted: true,
    policyEpoch: 2,
    expiresAt: NOW_ISO,
  },
  "bot.approval_resolved": {
    approvalId: "appr-1",
    botId: "bot-research-1",
    runId: "run-1",
    status: "approved" as const,
    channel: "mobile" as const,
    resolvedBy: "owner",
    policyEpoch: 2,
  },
  "bot.estop_changed": {
    active: true,
    estopEpoch: 3,
    channel: "mobile" as const,
    reason: "Manual emergency stop",
  },
  "bot.deliverable_sealed": {
    deliverableId: "deliv-1",
    botId: "bot-research-1",
    runId: "run-1",
    stepId: "step-1",
    type: "research_report" as const,
    artifactSha256: VALID_SHA256,
    sealedSha256: VALID_SEAL_SHA256,
    sealedAt: NOW_ISO,
  },
  "bot.workflow_updated": {
    workflowId: "wf-1",
    botId: "bot-research-1",
    runId: "run-1",
    state: "running",
    stepId: "step-2",
    updatedAt: NOW_ISO,
  },
  "bot.page_updated": {
    pageId: "page-1",
    botId: "bot-research-1",
    title: "Weekly Digest",
    visibility: "private" as const,
    action: "published" as const,
    bundleSha256: VALID_SHA256,
    updatedAt: NOW_ISO,
  },
  "bot.memory.changed": {
    botId: "bot-research-1",
    noteId: "note-1",
    action: "append",
    rev: 1,
    memoryGeneration: 1,
  },
  "bot.memory.forgotten": {
    botId: "bot-research-1",
    noteId: "note-1",
    rev: 2,
    forgottenAt: 1764057600000,
    memoryGeneration: 2,
  },
  "bot.memory.expired": {
    botId: "bot-research-1",
    expiredNoteIds: ["note-2", "note-3"],
    memoryGeneration: 3,
  },
  "bot.genui_block": {
    blockId: "blk-1",
    botId: "bot-research-1",
    runId: "run-1",
    status: "open" as const,
    content: { kind: "form", title: "Shop info", fields: [] },
    updatedAt: NOW_ISO,
  },
  "bot.chat.delta": {
    botId: "bot-research-1",
    conversationId: "conv_bot-research-1",
    messageId: "msg-1",
    seq: 1,
    delta: "Hello",
    runId: null,
  },
  "bot.chat.done": {
    botId: "bot-research-1",
    conversationId: "conv_bot-research-1",
    messageId: "msg-1",
    seq: 2,
    role: "assistant" as const,
    content: "Hello world",
    statusCode: "completed",
    reasonCode: null,
    linkedRunId: null,
    linkedApprovalId: null,
    linkedProjectId: null,
  },
  "bot.browser.step": {
    botId: "bot-research-1",
    runId: "run-1",
    stepId: "step-1",
    kind: "open" as const,
    url: "https://example.com/docs",
    origin: "https://example.com",
    status: "succeeded" as const,
    at: NOW_ISO,
  },
  "bot.browser.screenshot": {
    botId: "bot-research-1",
    runId: "run-1",
    artifactId: "art-1",
    url: "https://example.com/docs",
    origin: "https://example.com",
    width: 1280,
    height: 800,
    redacted: false,
    capturedAt: NOW_ISO,
  },
  "bot.browser.wall": {
    botId: "bot-research-1",
    runId: "run-1",
    wallKind: "captcha" as const,
    url: "https://example.com/challenge",
    origin: "https://example.com",
    siteEtld1: "example.com",
    signal: "frame:https://challenges.cloudflare.com",
    artifactId: null,
    message: "보안 확인이 필요해 브라우저 작업을 멈췄습니다.",
    at: NOW_ISO,
  },
} as const;

describe("Bot Platform realtime WS event contracts", () => {
  it("validates all 17 bot event types across payloads, BotRealtimeEvent, EventEnvelope, and WS messages", () => {
    expect(BOT_EVENT_TYPES).toEqual([
      "bot.updated",
      "bot.status_changed",
      "bot.approval_created",
      "bot.approval_resolved",
      "bot.estop_changed",
      "bot.deliverable_sealed",
      "bot.workflow_updated",
      "bot.page_updated",
      "bot.memory.changed",
      "bot.memory.forgotten",
      "bot.memory.expired",
      "bot.genui_block",
      "bot.chat.delta",
      "bot.chat.done",
      "bot.browser.step",
      "bot.browser.screenshot",
      "bot.browser.wall",
    ]);

    for (const type of BOT_EVENT_TYPES) {
      const payload = VALID_PAYLOADS[type];
      const parsedPayload = BOT_EVENT_PAYLOADS[type].parse(payload);
      expect(parsedPayload).toEqual(payload);

      const realtimeEvent = BotRealtimeEvent.parse({
        type,
        payload,
        ts: NOW_ISO,
      });
      expect(realtimeEvent.type).toBe(type);

      const envelope = EventEnvelope.parse({
        seq: 1,
        sessionId: null,
        type,
        payload,
        ts: NOW_ISO,
      });
      expect(isBotEnvelope(envelope)).toBe(true);

      const wsMsg = BotEventMessage.parse({
        type: "bot_event",
        event: realtimeEvent,
      });
      expect(ServerToClientMessage.parse(wsMsg)).toEqual(wsMsg);
      expect(UiServerMessage.parse(wsMsg)).toEqual(wsMsg);
    }
  });

  it("accepts proposals without a generation and approvals with server provenance", () => {
    const note = { botId: "bot-research-1", noteId: "note-1", rev: 1 };
    const schema = BOT_EVENT_PAYLOADS["bot.memory.changed"];
    expect(schema.safeParse({ ...note, action: "propose", status: "pending" }).success).toBe(true);
    expect(
      schema.safeParse({
        ...note,
        action: "approve",
        provenance: "verified",
        rev: 2,
        memoryGeneration: 1,
      }).success,
    ).toBe(true);
    expect(schema.safeParse({ ...note, action: "update" }).success).toBe(false);
  });

  it("rejects unknown fields on every bot event payload to prevent secret leakage", () => {
    for (const type of BOT_EVENT_TYPES) {
      const withSecret = {
        ...VALID_PAYLOADS[type],
        secretToken: "sk-live-do-not-leak",
      };
      expect(BOT_EVENT_PAYLOADS[type].safeParse(withSecret).success).toBe(false);
      expect(
        BotRealtimeEvent.safeParse({
          type,
          payload: withSecret,
          ts: NOW_ISO,
        }).success,
      ).toBe(false);
    }
  });

  it("rejects malformed hashes, invalid action classes, and non-positive policy epochs", () => {
    expect(
      BOT_EVENT_PAYLOADS["bot.deliverable_sealed"].safeParse({
        ...VALID_PAYLOADS["bot.deliverable_sealed"],
        sealedSha256: "not-a-sha256",
      }).success,
    ).toBe(false);

    expect(
      BOT_EVENT_PAYLOADS["bot.approval_created"].safeParse({
        ...VALID_PAYLOADS["bot.approval_created"],
        actionClass: "unknown_class",
      }).success,
    ).toBe(false);

    expect(
      BOT_EVENT_PAYLOADS["bot.approval_created"].safeParse({
        ...VALID_PAYLOADS["bot.approval_created"],
        policyEpoch: 0,
      }).success,
    ).toBe(false);

    expect(
      BOT_EVENT_PAYLOADS["bot.page_updated"].safeParse({
        ...VALID_PAYLOADS["bot.page_updated"],
        bundleSha256: "1234",
      }).success,
    ).toBe(false);
  });

  it("accepts only scoped providers claude and codex in AfPresetSummarySchema", () => {
    expect(AfPresetSummarySchema.parse({ name: "fast", provider: "claude" }).provider).toBe(
      "claude",
    );
    expect(AfPresetSummarySchema.parse({ name: "deep", provider: "codex" }).provider).toBe("codex");
    expect(AfPresetSummarySchema.safeParse({ name: "agy-default", provider: "agy" }).success).toBe(
      false,
    );
    expect(
      AfPresetSummarySchema.safeParse({ name: "bad", provider: "unknown-provider" }).success,
    ).toBe(false);
  });

  it("accepts RFC3339 timestamps with UTC Z and numeric timezone offsets across WS envelopes", () => {
    const validTimestamps = [
      "2026-12-03T01:40:10Z",
      "2026-12-03T01:40:10.123Z",
      "2026-12-03T01:40:10+00:00",
      "2026-12-03T01:40:10.123456+00:00",
      "2026-12-03T10:40:10+09:00",
      "2026-12-02T17:40:10-08:00",
    ];
    for (const ts of validTimestamps) {
      expect(Timestamp.parse(ts)).toBe(ts);
      const rawEnvelope = RawEventEnvelope.parse({
        seq: 42,
        sessionId: null,
        type: "bot.chat.message",
        payload: {
          botId: "bot-research-1",
          conversationId: "conv-1",
          messageId: "msg-1",
          phase: "done",
          isFinal: true,
          contentRevision: 2,
          toolEvents: [],
        },
        ts,
      });
      expect(rawEnvelope.ts).toBe(ts);
      const wsFrame = UiServerMessage.parse({
        type: "events",
        events: [rawEnvelope],
      });
      expect(wsFrame.type).toBe("events");
    }

    expect(Timestamp.safeParse("2026-12-03T01:40:10").success).toBe(false);
    expect(Timestamp.safeParse("not-a-timestamp").success).toBe(false);
  });

  it("validates botMessagePhaseSchema, BotChatMessageEnvelope, and tolerant unknown/missing phase handling", () => {
    const knownPhases = ["pending", "pass1", "pass2", "done", "failed"] as const;
    for (const phase of knownPhases) {
      expect(botMessagePhaseSchema.parse(phase)).toBe(phase);
      expect(parseBotMessagePhase(phase)).toBe(phase);
      expect(isFinalBotMessagePhase(phase)).toBe(phase === "done" || phase === "failed");
    }

    expect(botMessagePhaseSchema.safeParse("pass3").success).toBe(false);
    expect(botMessagePhaseSchema.safeParse("").success).toBe(false);
    expect(parseBotMessagePhase("pass3")).toBe("unknown");
    expect(parseBotMessagePhase(undefined)).toBe("unknown");
    expect(parseBotMessagePhase(null)).toBe("unknown");
    expect(isFinalBotMessagePhase("unknown")).toBe(false);

    const minimalInsert = BotChatMessagePayload.parse({
      botId: "bot-research-1",
      conversationId: "conv-1",
      messageId: "msg-user-1",
    });
    expect(minimalInsert.phase).toBeUndefined();
    expect(minimalInsert.isFinal).toBeUndefined();
    expect(isFinalBotMessagePhase(parseBotMessagePhase(minimalInsert.phase))).toBe(false);

    const fullUpdate = BotChatMessageEnvelope.parse({
      seq: 77,
      sessionId: null,
      type: "bot.chat.message",
      payload: {
        botId: "bot-research-1",
        conversationId: "conv-1",
        messageId: "msg-asst-1",
        phase: "pass2",
        isFinal: false,
        contentRevision: 3,
        toolEvents: [{ tool: "web_search", status: "allowed", detail: "extra" }],
      },
      ts: "2026-12-03T10:40:10+09:00",
    });
    expect(fullUpdate.payload.phase).toBe("pass2");
    expect(fullUpdate.payload.isFinal).toBe(false);
    expect(fullUpdate.payload.contentRevision).toBe(3);

    const unknownPhaseEvent = BotChatMessageEvent.parse({
      type: "bot.chat.message",
      payload: {
        botId: "bot-research-1",
        conversationId: "conv-1",
        messageId: "msg-asst-2",
        phase: "future_phase_v2",
        isFinal: false,
        contentRevision: 4,
      },
      ts: "2026-12-03T01:40:10+00:00",
    });
    expect(unknownPhaseEvent.payload.phase).toBe("unknown");
    expect(isFinalBotMessagePhase(parseBotMessagePhase(unknownPhaseEvent.payload.phase))).toBe(
      false,
    );

    const nullPhasePayload = BotChatMessagePayload.parse({
      botId: "bot-research-1",
      conversationId: "conv-1",
      messageId: "msg-asst-null-phase",
      phase: null,
    });
    expect(nullPhasePayload.phase).toBe("unknown");
    expect(isFinalBotMessagePhase(parseBotMessagePhase(nullPhasePayload.phase))).toBe(false);

    const numericPhaseDto = BotChatMessageDto.parse({
      messageId: "msg-asst-num-phase",
      conversationId: "conv-1",
      botId: "bot-research-1",
      seq: 3,
      role: "assistant",
      content: "non-string phase row",
      phase: 99,
      createdAt: 1_700_000_002_000,
    });
    expect(numericPhaseDto.phase).toBe("unknown");
    expect(isFinalBotMessagePhase(parseBotMessagePhase(numericPhaseDto.phase))).toBe(false);

    const page = BotChatMessagesPageDto.parse({
      ok: true,
      botId: "bot-research-1",
      conversationId: "conv-1",
      hasMore: true,
      nextBeforeSeq: "100",
      messages: [
        BotChatMessageDto.parse({
          messageId: "msg-1",
          conversationId: "conv-1",
          botId: "bot-research-1",
          seq: 1,
          pageSeq: "100",
          role: "assistant",
          content: "done body",
          contentRevision: 2,
          phase: "done",
          isFinal: true,
          createdAt: 1_700_000_000_000,
        }),
        BotChatMessageDto.parse({
          messageId: "msg-2",
          conversationId: "",
          botId: "bot-research-1",
          seq: 2,
          role: "assistant",
          content: "legacy row without phase",
          createdAt: 1_700_000_001_000,
        }),
      ],
    });
    expect(page.messages).toHaveLength(2);
    expect(page.messages[0]?.phase).toBe("done");
    expect(page.messages[1]?.phase).toBeUndefined();
  });

  it("normalizes server-emitted bot event aliases in EventEnvelope while still rejecting unknown fields", () => {
    const created = EventEnvelope.parse({
      seq: 101,
      sessionId: null,
      type: "bot.created",
      payload: { botId: "bot-new", slug: "new-bot" },
      ts: NOW_ISO,
    });
    expect(created.type).toBe("bot.updated");
    if (created.type === "bot.updated") {
      expect(created.payload.botId).toBe("bot-new");
      expect(created.payload.slug).toBe("new-bot");
      expect(created.payload.action).toBe("created");
    }
    expect(isBotEnvelope(created)).toBe(true);

    const estop = EventEnvelope.parse({
      seq: 102,
      sessionId: null,
      type: "bots.estop.updated",
      payload: { estop: true, active: true, estopEpoch: 4 },
      ts: NOW_ISO,
    });
    expect(estop.type).toBe("bot.estop_changed");
    if (estop.type === "bot.estop_changed") {
      expect(estop.payload.active).toBe(true);
      expect(estop.payload.estopEpoch).toBe(4);
    }

    const estopFlagOnly = EventEnvelope.parse({
      seq: 103,
      sessionId: null,
      type: "bots.estop.updated",
      payload: { estop: false, estopEpoch: 5 },
      ts: NOW_ISO,
    });
    expect(estopFlagOnly.type).toBe("bot.estop_changed");
    if (estopFlagOnly.type === "bot.estop_changed") {
      expect(estopFlagOnly.payload.active).toBe(false);
    }

    const approved = EventEnvelope.parse({
      seq: 104,
      sessionId: null,
      type: "bot.approval.approved",
      payload: {
        approvalId: "appr-9",
        botId: "bot-new",
        runId: "run-9",
        actionId: "act-9",
        approvedBy: "owner",
      },
      ts: NOW_ISO,
    });
    expect(approved.type).toBe("bot.approval_resolved");
    if (approved.type === "bot.approval_resolved") {
      expect(approved.payload).toEqual({
        approvalId: "appr-9",
        botId: "bot-new",
        runId: "run-9",
        status: "approved",
        resolvedBy: "owner",
      });
    }

    const denied = EventEnvelope.parse({
      seq: 105,
      sessionId: null,
      type: "bot.approval.denied",
      payload: { approvalId: "appr-10", botId: "bot-new", runId: "run-10" },
      ts: NOW_ISO,
    });
    expect(denied.type).toBe("bot.approval_resolved");
    if (denied.type === "bot.approval_resolved") {
      expect(denied.payload.status).toBe("denied");
    }

    const consumed = EventEnvelope.parse({
      seq: 106,
      sessionId: null,
      type: "bot.approval.consumed",
      payload: {
        approvalId: "appr-11",
        botId: "bot-new",
        runId: "run-11",
        actionId: "act-11",
        callId: "call-11",
      },
      ts: NOW_ISO,
    });
    expect(consumed.type).toBe("bot.approval_resolved");
    if (consumed.type === "bot.approval_resolved") {
      expect(consumed.payload.status).toBe("consumed");
    }

    expect(
      EventEnvelope.safeParse({
        seq: 107,
        sessionId: null,
        type: "bot.approval.approved",
        payload: {
          approvalId: "appr-leak",
          botId: "bot-new",
          runId: "run-12",
          secretToken: "sk-must-reject",
        },
        ts: NOW_ISO,
      }).success,
    ).toBe(false);
  });

  it.each([
    ["an approval request", {}],
    ["a tool request", { actionClass: "write_external" }],
    ["an answered card", { actor: "owner" }],
  ])("reads bot.approval.created from server-rs for %s", (_name, extra) => {
    const base = { approvalId: "appr-1", botId: "bot-1", runId: "run-1", actionId: "act-1" };
    const read = (payload: object) =>
      EventEnvelope.safeParse({
        seq: 108,
        sessionId: null,
        type: "bot.approval.created",
        payload,
        ts: NOW_ISO,
      });
    const { actor: _actor, ...kept } = { actor: undefined, ...extra };
    const { actionId: _actionId, ...shown } = base;
    for (const actionId of [base.actionId, "a".repeat(300)]) {
      const event = read({ ...base, ...extra, actionId }).data;
      expect(event?.type).toBe("bot.approval_created");
      expect(event?.payload).toEqual({ ...shown, ...kept });
    }
    expect(read({ ...base, ...extra, secretToken: "sk-must-reject" }).success).toBe(false);
  });

  it.each([
    ["with a reason", "too risky"],
    ["without a reason", null],
  ])("reads bot.approval.denied from server-rs %s", (_name, reason) => {
    const shown = { approvalId: "appr-1", botId: "bot-1", runId: "run-1" };
    const read = (extra: object) =>
      EventEnvelope.safeParse({
        seq: 109,
        sessionId: null,
        type: "bot.approval.denied",
        payload: { ...shown, actionId: "a".repeat(300), actor: "owner", reason, ...extra },
        ts: NOW_ISO,
      });
    const event = read({}).data;
    expect(event?.type).toBe("bot.approval_resolved");
    expect(event?.payload).toEqual({ ...shown, status: "denied", resolvedBy: "owner" });
    expect(read({ secretToken: "sk-must-reject" }).success).toBe(false);
  });

  it("normalizes server-rs agent.* event envelopes when payload.type or turnId is omitted", () => {
    const started = EventEnvelope.parse({
      seq: 201,
      sessionId: "sess-1",
      type: "agent.turn.started",
      payload: {
        sessionId: "sess-1",
        threadId: "th-1",
        turn: { id: "turn-1", sessionId: "sess-1", threadId: "th-1", status: "running" },
      },
      ts: NOW_ISO,
    });
    expect(started.type).toBe("agent.turn.started");
    if (started.type === "agent.turn.started") {
      expect(started.payload.type).toBe("turn.started");
      expect(started.payload.turnId).toBe("turn-1");
      expect(started.payload.threadId).toBe("th-1");
    }

    const itemCompleted = EventEnvelope.parse({
      seq: 202,
      sessionId: "sess-1",
      type: "agent.item.completed",
      payload: {
        sessionId: "sess-1",
        threadId: "th-1",
        turnId: "turn-1",
        item: {
          id: "item-1",
          kind: "assistant_message",
          status: "completed",
          text: "hello",
        },
      },
      ts: NOW_ISO,
    });
    expect(itemCompleted.type).toBe("agent.item.completed");
    if (itemCompleted.type === "agent.item.completed") {
      expect(itemCompleted.payload.type).toBe("item.completed");
      expect(itemCompleted.payload.item.id).toBe("item-1");
    }

    const completedFromTurnObj = EventEnvelope.parse({
      seq: 203,
      sessionId: "sess-1",
      type: "agent.turn.completed",
      payload: {
        sessionId: "sess-1",
        threadId: "th-1",
        turnId: null,
        turn: { id: "turn-2", threadId: "th-1", status: "interrupted" },
        interrupted: true,
      },
      ts: NOW_ISO,
    });
    expect(completedFromTurnObj.type).toBe("agent.turn.completed");
    if (completedFromTurnObj.type === "agent.turn.completed") {
      expect(completedFromTurnObj.payload.type).toBe("turn.completed");
      expect(completedFromTurnObj.payload.turnId).toBe("turn-2");
    }

    expect(
      EventEnvelope.safeParse({
        seq: 205,
        sessionId: "sess-1",
        type: "agent.turn.completed",
        payload: {
          sessionId: "sess-1",
          threadId: "th-1",
          turnId: null,
        },
        ts: NOW_ISO,
      }).success,
    ).toBe(false);

    expect(
      EventEnvelope.safeParse({
        seq: 206,
        sessionId: "sess-1",
        type: "agent.turn.started",
        payload: {
          sessionId: "sess-1",
          turn: { id: "turn-3" },
        },
        ts: NOW_ISO,
      }).success,
    ).toBe(false);

    const failed = EventEnvelope.parse({
      seq: 204,
      sessionId: "sess-1",
      type: "agent.turn.failed",
      payload: {
        sessionId: "sess-1",
        threadId: "th-1",
        turnId: "turn-1",
        error: { code: "cli_failed", message: "boom", recoverable: true },
      },
      ts: NOW_ISO,
    });
    expect(failed.type).toBe("agent.turn.failed");
    if (failed.type === "agent.turn.failed") {
      expect(failed.payload.type).toBe("turn.failed");
      expect(failed.payload.error.message).toBe("boom");
    }
  });
});
