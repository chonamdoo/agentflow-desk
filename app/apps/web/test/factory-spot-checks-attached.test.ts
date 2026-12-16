import { describe, expect, it } from "vitest";
import { httpFactoryApi } from "@/lib/api/factory-api";
import type { Fetcher } from "@/lib/api/http";

const projectId = "p-attached";

function rustItem(id: string, stage: string, spotCheck: unknown) {
  return {
    id,
    stage,
    workKey: `issue:${id}`,
    updatedAt: "2026-12-16T09:00:00Z",
    item: {
      title: `Item ${id}`,
      issue: {
        number: Number(id.slice(1)),
        url: `https://github.com/acme/demo/issues/${id.slice(1)}`,
      },
      spotCheck,
    },
  };
}

function attached(items: unknown[], tuning: unknown = { spotCheckPercent: 50 }) {
  return {
    projectId,
    loop: {
      projectId,
      state: "idle",
      loop: {
        mode: "software_factory",
        worker: { attached: true, reason: "" },
        pausedReason: null,
        spendToday: 0,
        consecutiveFailures: 0,
        tuning,
        lastPassAt: "2026-12-16T09:00:00Z",
      },
      updatedAt: "2026-12-16T09:00:00Z",
    },
    items,
    held: [],
    digests: [],
    lessons: [],
    worker: { attached: true, reason: "" },
  };
}

function fetcherFor(body: unknown): Fetcher {
  return {
    get: async <T>(path: string, parse?: (v: unknown) => T) => {
      const value = path === "/snapshot" ? { projects: [] } : body;
      return (parse ? parse(value) : value) as T;
    },
    call: async <T>(_m: string, _p: string, _b?: unknown, parse?: (v: unknown) => T) =>
      (parse ? parse(body) : body) as T,
    post: async <T>(_p: string, _b?: unknown, parse?: (v: unknown) => T) =>
      (parse ? parse(body) : body) as T,
    raw: async () => new Response(null),
  };
}

describe("spot-checks on an attached real-server factory", () => {
  it("shows the server's spot-check summary, counted over every item, after a refresh", async () => {
    const pendingRow = rustItem("i101", "merged", {
      reason: "untrusted_author",
      state: "pending",
      sampledAt: "2026-12-16T08:00:00Z",
      checkedAt: null,
      note: null,
      issue: null,
    });
    pendingRow.item = {
      ...pendingRow.item,
      pr: { number: 7, url: "https://github.com/acme/demo/pull/7" },
    } as typeof pendingRow.item;
    const problemRow = rustItem("i102", "merged", {
      reason: "sampled",
      state: "problem",
      sampledAt: "2026-12-16T07:00:00Z",
      checkedAt: "2026-12-16T08:30:00Z",
      note: "retry fails",
      issue: null,
    });
    const body = {
      ...attached([]),
      spotCheckSummary: {
        outstanding: 4,
        checked30d: 9,
        problems30d: 3,
        pending: [pendingRow, rustItem("i104", "merged", { state: "problem", note: "legacy" })],
        recent: [problemRow],
      },
    };

    const status = await httpFactoryApi(fetcherFor(body)).status(projectId);

    expect(status.spotChecks.percent).toBe(50);
    expect(status.spotChecks.outstanding).toBe(4);
    expect(status.spotChecks.checked30d).toBe(9);
    expect(status.spotChecks.problems30d).toBe(3);
    expect(status.spotChecks.pending.map((entry) => entry.itemId)).toEqual(["i101"]);
    expect(status.spotChecks.pending[0]?.check.reason).toBe("untrusted_author");
    expect(status.spotChecks.pending[0]?.title).toBe("Item i101");
    expect(status.spotChecks.pending[0]?.pr).toMatchObject({ number: 7, state: "merged" });
    expect(status.spotChecks.recent.map((entry) => [entry.itemId, entry.check.note])).toEqual([
      ["i102", "retry fails"],
    ]);
  });

  it("uses the dark-factory default share when the snapshot reports a dark factory", async () => {
    const body = attached([], {});
    const fetcher = fetcherFor(body);
    const status = await httpFactoryApi({
      ...fetcher,
      get: async <T>(path: string, parse?: (v: unknown) => T) => {
        const value =
          path === "/snapshot"
            ? { projects: [{ id: projectId, autonomyMode: "dark_factory" }] }
            : body;
        return (parse ? parse(value) : value) as T;
      },
    }).status(projectId);
    expect(status.mode).toBe("dark_factory");
    expect(status.spotChecks.percent).toBe(10);
  });

  it("keeps spot-checks off with no samples when the server sends no summary", async () => {
    const status = await httpFactoryApi(fetcherFor(attached([], {}))).status(projectId);
    expect(status.spotChecks).toMatchObject({
      percent: 0,
      outstanding: 0,
      checked30d: 0,
      problems30d: 0,
      pending: [],
      recent: [],
    });
  });
});
