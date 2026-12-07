import { describe, expect, it } from "vitest";
import {
  defaultSettings,
  EventEnvelope,
  HealthResponse,
  HostMode,
  HostModeChangedPayload,
  HostResumeResponse,
  HostStatusResponse,
  Snapshot,
} from "../src";

const TS = "2026-11-26T12:00:00.000Z";

const roundTrip = <T>(schema: { parse: (v: unknown) => T }, value: T) =>
  expect(schema.parse(JSON.parse(JSON.stringify(value)))).toEqual(value);

describe("host mode contracts", () => {
  it("accepts all four HostMode values and rejects invalid values", () => {
    expect(HostMode.options).toEqual(["normal", "boot-hold", "quarantine", "adopting"]);
    for (const mode of ["normal", "boot-hold", "quarantine", "adopting"]) {
      expect(HostMode.parse(mode)).toBe(mode);
    }
    expect(HostMode.safeParse("paused").success).toBe(false);
    expect(HostMode.safeParse("readonly").success).toBe(false);
  });

  it("round-trips HostStatusResponse, HostResumeResponse, and HostModeChangedPayload", () => {
    roundTrip(HostStatusResponse, {
      mode: "boot-hold",
      headlessHost: true,
      canResume: true,
      instanceId: "inst-abc123",
    });
    roundTrip(HostStatusResponse, {
      mode: "normal",
      headlessHost: false,
      canResume: false,
      instanceId: "inst-def456",
    });
    roundTrip(HostStatusResponse, {
      mode: "quarantine",
      headlessHost: true,
      canResume: false,
      instanceId: "inst-q789",
      reason: "ledger_hash_mismatch",
    });
    expect(
      HostStatusResponse.safeParse({
        mode: "boot-hold",
        headlessHost: true,
        canResume: true,
        instanceId: "",
      }).success,
    ).toBe(false);

    roundTrip(HostResumeResponse, { ok: true, mode: "normal", restarting: true });
    roundTrip(HostModeChangedPayload, { mode: "normal", instanceId: "inst-abc123" });
  });

  it("extends HealthResponse additively with instanceId and optional hostMode", () => {
    roundTrip(HealthResponse, {
      ok: true,
      name: "agentflow",
      version: "0.7.10",
      uptimeSec: 12.5,
      instanceId: "inst-999",
      hostMode: "boot-hold",
    });
    roundTrip(HealthResponse, {
      ok: true,
      name: "agentflow",
      version: "0.7.10",
      uptimeSec: 12.5,
      instanceId: "inst-999",
    });
    expect(
      HealthResponse.safeParse({
        ok: true,
        name: "codeden",
        version: "0.7.10",
        uptimeSec: 0,
      }).success,
    ).toBe(true);
    expect(
      HealthResponse.safeParse({
        ok: true,
        name: "agentflow",
        version: "0.7.10",
        uptimeSec: 1,
        instanceId: "",
      }).success,
    ).toBe(false);
    expect(
      HealthResponse.safeParse({
        ok: true,
        name: "agentflow",
        version: "0.7.10",
        uptimeSec: 1,
        hostMode: "invalid",
      }).success,
    ).toBe(false);
  });

  it("extends Snapshot additively with optional hostMode while preserving af projection fields", () => {
    const snapshot = Snapshot.parse({
      seq: 10,
      serverVersion: "0.7.10",
      generatedAt: TS,
      settings: defaultSettings(),
      projects: [],
      sessions: [],
      inbox: [],
      automations: [],
      runner: {
        state: "connected",
        runnerId: "runner-1",
        version: "0.7.10",
        providers: [],
        lastError: null,
      },
      hostMode: "boot-hold",
      af: {
        projects: [
          {
            id: "proj-1",
            path: "/data/repos/app",
            cards: [
              {
                key: "card:c-1",
                run: "run-1",
                request_id: "req-1",
                card_state: "RUNNING",
              },
            ],
            runs: [],
            requests: [
              {
                request_id: "req-1",
                state: "queued",
              },
            ],
            prs: [
              {
                run: "run-1",
                sha: "4f9bf4e51234567890abcdef1234567890abcdef",
                url: "https://github.com/org/repo/pull/1",
                merged: false,
              },
            ],
          },
        ],
        cards: [
          {
            key: "card:c-1",
            run: "run-1",
            request_id: "req-1",
            card_state: "RUNNING",
          },
        ],
        runs: [],
      },
    });

    expect(snapshot.hostMode).toBe("boot-hold");
    expect(snapshot.af?.cards[0]).toMatchObject({
      key: "card:c-1",
      run: "run-1",
      request_id: "req-1",
      card_state: "RUNNING",
    });
    expect(snapshot.af?.projects[0]?.requests?.[0]).toMatchObject({
      request_id: "req-1",
      state: "queued",
    });
    expect(snapshot.af?.projects[0]?.prs?.[0]).toMatchObject({
      run: "run-1",
      sha: "4f9bf4e51234567890abcdef1234567890abcdef",
    });
  });

  it("parses host.mode_changed through EventEnvelope", () => {
    const parsed = EventEnvelope.parse({
      seq: 11,
      sessionId: null,
      ts: TS,
      type: "host.mode_changed",
      payload: { mode: "normal", instanceId: "inst-abc123" },
    });
    expect(parsed.type).toBe("host.mode_changed");
    if (parsed.type === "host.mode_changed") {
      expect(parsed.payload).toEqual({ mode: "normal", instanceId: "inst-abc123" });
    }
  });
});
