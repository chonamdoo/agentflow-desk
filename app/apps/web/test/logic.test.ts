import { defaultSettings, type EventEnvelope } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { MockWorld } from "@/lib/api/mock/world";
import { applyDomainEvent } from "@/lib/snapshot-reducer";
import { shouldReadAloud } from "@/lib/voice/speech-text";

describe("applyDomainEvent", () => {
  it("upserts sessions and inbox items and ignores stale events", () => {
    const snap = new MockWorld().snapshot;
    const session = { ...snap.sessions[0], title: "Renamed" } as (typeof snap.sessions)[number];
    const env = {
      seq: snap.seq + 1,
      ts: new Date().toISOString(),
      sessionId: null,
      type: "session.updated",
      payload: { session },
    } as EventEnvelope;
    const next = applyDomainEvent(snap, env);
    expect(next.sessions[0]?.title).toBe("Renamed");
    expect(next.seq).toBe(snap.seq + 1);
    expect(applyDomainEvent(next, env)).toBe(next);
  });
});

describe("read aloud", () => {
  it("respects enabled, focus and quiet hours", () => {
    const s = defaultSettings();
    const noon = new Date(2026, 10, 7, 12, 0);
    expect(shouldReadAloud(s, { now: noon, focused: false })).toBe(false);
    s.voice.readAloud.enabled = true;
    expect(shouldReadAloud(s, { now: noon, focused: true })).toBe(true);
    s.voice.readAloud.onlyWhenUnfocused = true;
    expect(shouldReadAloud(s, { now: noon, focused: true })).toBe(false);
    s.voice.readAloud.quietHours = { start: "11:00", end: "13:00" };
    expect(shouldReadAloud(s, { now: noon, focused: false })).toBe(false);
  });
});
