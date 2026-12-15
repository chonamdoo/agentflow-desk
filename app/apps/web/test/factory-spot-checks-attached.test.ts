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
  it("lists pending samples and recorded problems from the items' spotCheck after a refresh", async () => {
    const recentAt = new Date(Date.now() - 60_000).toISOString();
    const body = attached([
      rustItem("i101", "merged", {
        reason: "untrusted_author",
        state: "pending",
        sampledAt: "2026-12-16T08:00:00Z",
        checkedAt: null,
        note: null,
        issue: null,
      }),
      rustItem("i102", "merged", {
        reason: "sampled",
        state: "problem",
        sampledAt: "2026-12-16T07:00:00Z",
        checkedAt: recentAt,
        note: "retry fails",
        issue: null,
      }),
      rustItem("i103", "reverted", {
        reason: "sampled",
        state: "pending",
        sampledAt: "2026-12-16T06:00:00Z",
        checkedAt: null,
        note: null,
        issue: null,
      }),
      rustItem("i104", "merged", { state: "problem", note: "legacy without a sample" }),
      rustItem("i105", "merged", null),
    ]);

    const status = await httpFactoryApi(fetcherFor(body)).status(projectId);

    expect(status.spotChecks.percent).toBe(50);
    expect(status.spotChecks.outstanding).toBe(1);
    expect(status.spotChecks.pending.map((entry) => entry.itemId)).toEqual(["i101"]);
    expect(status.spotChecks.pending[0]?.check.reason).toBe("untrusted_author");
    expect(status.spotChecks.pending[0]?.title).toBe("Item i101");
    expect(status.spotChecks.checked30d).toBe(1);
    expect(status.spotChecks.problems30d).toBe(1);
    expect(status.spotChecks.recent.map((entry) => [entry.itemId, entry.check.note])).toEqual([
      ["i102", "retry fails"],
    ]);
  });

  it("keeps spot-checks off with no samples when the share is unset outside a dark factory", async () => {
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
