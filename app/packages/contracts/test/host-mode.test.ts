import { describe, expect, it } from "vitest";
import { defaultSettings, Snapshot } from "../src";

const TS = "2026-11-26T12:00:00.000Z";

describe("host mode contracts", () => {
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
});
