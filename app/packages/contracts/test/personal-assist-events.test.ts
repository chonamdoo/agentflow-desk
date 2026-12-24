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
});
