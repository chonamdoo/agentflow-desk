import { describe, expect, it } from "vitest";
import {
  DRAIN_LIMIT_MAX_MIN,
  drainText,
  FactoryLoop,
  KillSwitchRequest,
  KillSwitchResponse,
} from "../src";
import { ts } from "./fixtures";

describe("factory API contracts (§10.1)", () => {
  it("round-trips the kill switch's modes and a loop's drain (#286)", () => {
    // Clients from before the modes send only `on`: that stops now, as it always did.
    expect(KillSwitchRequest.parse({ on: true })).toEqual({ on: true, mode: "now" });
    const drain = KillSwitchRequest.parse({ on: true, mode: "drain", drainLimitMin: 60 });
    expect(KillSwitchRequest.parse(JSON.parse(JSON.stringify(drain)))).toEqual(drain);
    expect(KillSwitchRequest.parse({ on: true, mode: "drain", drainLimitMin: null })).toEqual({
      on: true,
      mode: "drain",
      drainLimitMin: null,
    });
    expect(KillSwitchRequest.safeParse({ on: true, mode: "later" }).success).toBe(false);
    expect(KillSwitchRequest.safeParse({ on: true, mode: "drain", drainLimitMin: 0 }).success).toBe(
      false,
    );
    expect(
      KillSwitchRequest.safeParse({
        on: true,
        mode: "drain",
        drainLimitMin: DRAIN_LIMIT_MAX_MIN + 1,
      }).success,
    ).toBe(false);
    // Responses from before drains read as not draining.
    expect(KillSwitchResponse.parse({ on: true, stoppedSessions: ["s1"] })).toEqual({
      on: true,
      stoppedSessions: ["s1"],
      draining: false,
      inFlight: 0,
    });
    const res = KillSwitchResponse.parse({
      on: false,
      stoppedSessions: [],
      draining: true,
      inFlight: 2,
    });
    expect(KillSwitchResponse.parse(JSON.parse(JSON.stringify(res)))).toEqual(res);
    // A loop saved before drains has none; a draining one keeps its snapshot across a restart.
    const base = {
      projectId: "p1",
      state: "idle",
      pausedReason: null,
      consecutiveFailures: 0,
      day: "2026-11-14",
      mergesToday: 0,
      lastDigestDay: null,
      enabledAt: ts,
      lastTickAt: null,
      updatedAt: ts,
    };
    expect(FactoryLoop.parse(base).drain).toBeNull();
    const draining = FactoryLoop.parse({
      ...base,
      state: "draining",
      drain: { startedAt: ts, itemIds: ["i1", "i2"] },
    });
    expect(draining.drain).toEqual({ startedAt: ts, itemIds: ["i1", "i2"], deadline: null });
    expect(FactoryLoop.parse(JSON.parse(JSON.stringify(draining)))).toEqual(draining);
    expect(drainText(1)).toBe("Draining: 1 item in flight");
    expect(drainText(2)).toBe("Draining: 2 items in flight");
  });
});
