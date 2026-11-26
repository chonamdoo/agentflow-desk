import { describe, expect, it } from "vitest";
import {
  AfPresetSummarySchema,
  BOT_EVENT_PAYLOADS,
  BOT_EVENT_TYPES,
  BotEventMessage,
  BotRealtimeEvent,
  EventEnvelope,
  isBotEnvelope,
  ServerToClientMessage,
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
  it("validates all 14 bot event types across payloads, BotRealtimeEvent, EventEnvelope, and WS messages", () => {
    expect(BOT_EVENT_TYPES).toEqual([
      "bot.updated",
      "bot.status_changed",
      "bot.approval_created",
      "bot.approval_resolved",
      "bot.estop_changed",
      "bot.deliverable_sealed",
      "bot.workflow_updated",
      "bot.page_updated",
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
});
