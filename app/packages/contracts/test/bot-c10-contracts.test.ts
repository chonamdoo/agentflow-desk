import { describe, expect, it } from "vitest";
import {
  BotChatProgressEnvelope,
  BotChatProgressEvent,
  RawEventEnvelope,
  UiServerMessage,
} from "../src";

describe("C10 bot chat progress, tone, and persona contracts", () => {
  it("accepts ephemeral bot.chat.progress with seq 0 while rejecting persisted events with seq 0", () => {
    const progressFrame = {
      type: "events",
      events: [
        {
          seq: 0,
          sessionId: null,
          type: "bot.chat.progress",
          payload: {
            botId: "bot-alpha",
            conversationId: "conv-1",
            messageId: "msg-1:pass1",
            phase: "waiting_workspace",
            label: "작업 폴더 대기 중…",
            heartbeat: false,
            hasOutput: false,
          },
          ts: "2026-12-13T10:00:00.000Z",
        },
      ],
    };

    const parsedServer = UiServerMessage.safeParse(progressFrame);
    expect(parsedServer.success).toBe(true);
    const parsedEnvelope = BotChatProgressEnvelope.safeParse(progressFrame.events[0]);
    expect(parsedEnvelope.success).toBe(true);
    if (parsedEnvelope.success) {
      expect(parsedEnvelope.data.seq).toBe(0);
      expect(parsedEnvelope.data.payload.invocationId).toBeNull();
      expect(parsedEnvelope.data.payload.parentInvocationId).toBeNull();
    }

    const parsedEvent = BotChatProgressEvent.safeParse({
      type: "bot.chat.progress",
      payload: {
        botId: "bot-alpha",
        messageId: "msg-1",
      },
      ts: "2026-12-13T10:00:00.000Z",
    });
    expect(parsedEvent.success).toBe(true);
    if (parsedEvent.success) {
      expect(parsedEvent.data.payload.conversationId).toBe("");
      expect(parsedEvent.data.payload.phase).toBe("working");
      expect(parsedEvent.data.payload.heartbeat).toBe(false);
    }

    const persistedZero = RawEventEnvelope.safeParse({
      seq: 0,
      sessionId: null,
      type: "bot.chat.message",
      payload: { botId: "bot-alpha", conversationId: "conv-1", messageId: "msg-1" },
      ts: "2026-12-13T10:00:00.000Z",
    });
    expect(persistedZero.success).toBe(false);
  });
});
