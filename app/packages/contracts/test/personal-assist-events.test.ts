import { describe, expect, it } from "vitest";
import {
  PersonalAssistNoticeEnvelope,
  RawEventEnvelope,
  ServerToClientMessage,
  UiServerMessage,
} from "../src";

describe("personal assist ephemeral WS events", () => {
  it.each(["personal_assist.capability_changed", "personal_assist.access_revoked"] as const)(
    "accepts verbatim body-free %s frame with seq 0 and numeric Unix ms ts",
    (type) => {
      const event = {
        seq: 0,
        type,
        payload: {},
        sessionId: null,
        ts: 1766000000000,
      };
      const frame = { type: "events", events: [event] };

      expect(UiServerMessage.safeParse(frame).success).toBe(true);
      expect(ServerToClientMessage.safeParse(frame).success).toBe(true);
      expect(RawEventEnvelope.safeParse(event).success).toBe(true);
      expect(PersonalAssistNoticeEnvelope.safeParse(event).success).toBe(true);
    },
  );

  it("also accepts positive seq and ISO timestamps for personal assist notices", () => {
    const event = {
      seq: 12,
      type: "personal_assist.capability_changed",
      payload: {},
      sessionId: null,
      ts: "2026-12-20T01:00:00.000Z",
    };
    expect(PersonalAssistNoticeEnvelope.safeParse(event).success).toBe(true);
    expect(UiServerMessage.safeParse({ type: "events", events: [event] }).success).toBe(true);
  });

  it("still rejects persisted events carrying seq 0", () => {
    const persisted = {
      seq: 0,
      type: "session.updated",
      payload: {},
      sessionId: null,
      ts: "2026-12-20T01:00:00.000Z",
    };
    expect(RawEventEnvelope.safeParse(persisted).success).toBe(false);
    expect(PersonalAssistNoticeEnvelope.safeParse(persisted).success).toBe(false);
  });
});
