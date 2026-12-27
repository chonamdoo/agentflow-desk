import { afterEach, describe, expect, it, vi } from "vitest";
import { httpFactoryApi } from "@/lib/api/factory-api";
import { createFetcher } from "@/lib/api/http";

const api = httpFactoryApi(createFetcher("http://localhost"));
const saved = {
  ok: true,
  projectId: "p1",
  mode: "manual",
  autonomyMode: "manual",
  factoryLimits: null,
};

function save(response: Response) {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(response));
  return api.setMode("p1", { mode: "manual" });
}

afterEach(() => vi.unstubAllGlobals());

describe("project mode acknowledgement", () => {
  it("sends only the limit and tuning keys the server accepts", async () => {
    const send = vi.fn().mockResolvedValue(Response.json(saved));
    vi.stubGlobal("fetch", send);
    await api.setMode("p1", {
      mode: "manual",
      limits: {
        dailyBudget: { usd: 10, tokens: 125 },
        itemBudget: { usd: 2 },
        budgetScope: "project",
        maxConcurrentSessions: 1,
        maxMergesPerDay: 3,
        mergePolicy: "strict",
        allowDeploys: true,
        autoMerge: false,
        pauseAfterConsecutiveFailures: 4,
        protectedPaths: ["private/**"],
        maxFixAttempts: 1,
        specApproval: true,
      },
      tuning: { learnFromReviews: false, spotCheckPercent: 5, requireCi: true, minBacklog: 0 },
    });
    expect(JSON.parse(send.mock.calls[0]?.[1].body)).toEqual({
      mode: "manual",
      limits: {
        dailyBudgetUsd: 10,
        itemBudgetUsd: 2,
        maxConcurrentBuilds: 1,
        consecutiveFailureLimit: 4,
        protectedPaths: ["private/**"],
        maxFixAttempts: 1,
        specApproval: true,
      },
      tuning: { learnFromReviews: false, spotCheckPercent: 5 },
    });
  });

  it("keeps saved budget, concurrency, approval and path limits on downgrade", async () => {
    const factoryLimits = {
      dailyBudgetUsd: 20,
      itemBudgetUsd: 3,
      maxConcurrentBuilds: 1,
      consecutiveFailureLimit: 2,
      protectedPaths: ["private/**"],
      autoMerge: true,
      specApproval: true,
    };
    await expect(save(Response.json({ ...saved, factoryLimits }))).resolves.toMatchObject({
      limits: {
        dailyBudget: { usd: 20 },
        itemBudget: { usd: 3 },
        maxConcurrentSessions: 1,
        pauseAfterConsecutiveFailures: 2,
        protectedPaths: ["private/**"],
        autoMerge: true,
        specApproval: true,
      },
    });
  });

  it("returns the limits no field shows as the server sent them", async () => {
    const unshown = { intakeBatchLimit: 0, ciGraceSeconds: 900, mainCiWatchSeconds: 3600 };
    const send = vi.fn(async (_url: string, _init?: RequestInit) =>
      Response.json({ ...saved, factoryLimits: unshown }),
    );
    vi.stubGlobal("fetch", send);
    const { limits } = await api.setMode("p1", { mode: "manual" });
    expect(limits).toMatchObject(unshown);
    await api.setMode("p1", { mode: "manual", limits });
    expect(JSON.parse(String(send.mock.calls[1]?.[1]?.body)).limits).toMatchObject(unshown);
  });

  it.each([
    { projectId: "p2" },
    { mode: "assisted", autonomyMode: "assisted" },
    { autonomyMode: "dark_factory" },
    { ok: false },
    { ok: undefined },
    { factoryLimits: undefined },
    { factoryLimits: { dailyBudgetUsd: "bad" } },
    { factoryLimits: { autoMerge: "false" } },
  ])("rejects an invalid acknowledgement %j", async (patch) => {
    await expect(save(Response.json({ ...saved, ...patch }))).rejects.toThrow();
  });

  it("does not treat an empty or refused write as saved", async () => {
    await expect(save(new Response(null, { status: 204 }))).rejects.toThrow();
    await expect(save(Response.json(saved, { status: 403 }))).rejects.toMatchObject({
      status: 403,
    });
  });
});

describe("a work item as the server sends it", () => {
  const sent = {
    id: "item-1",
    projectId: "p1",
    stage: "building",
    workKey: "issue:acme/app#12",
    rev: 3,
    item: {
      id: "item-1",
      title: "feat: import the tasks",
      issue: {
        repo: "acme/app",
        number: 12,
        title: "feat: import the tasks",
        author: "owner",
        labels: [],
        created_at: 1797986504,
      },
      work_type: "feature",
      trust: "trusted",
      last_request_id: null,
      protected_touched: false,
      retry_count: 0,
      specApproval: {
        state: "approved",
        requestedAt: "2026-12-23T00:41:45Z",
        decidedAt: "2026-12-23T00:42:10.482913+00:00",
        by: "owner",
        rounds: 0,
      },
      data: { stage: "building", request_id: "req-1", run: null },
    },
    createdAt: "2026-12-23T00:41:45.262695+00:00",
    updatedAt: "2026-12-23T00:42:10.482913+00:00",
  };

  it("keeps the follow-ups the server sends", async () => {
    const issue = { number: 42, url: "https://github.com/acme/app/issues/42" };
    const followUps = [{ title: "Add a test", severity: "low", issue }];
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(Response.json({ ...sent, item: { ...sent.item, followUps } })),
    );
    await expect(api.fileFollowUp("p1", "item-1", 0)).resolves.toMatchObject({
      followUps: [{ title: "Add a test", issue }],
    });
  });

  it("keeps everything of an item saved whole by an earlier server", async () => {
    const at = "2026-11-14T08:00:00.000Z";
    const whole = {
      id: "item-1",
      projectId: "p1",
      workKey: "issue:170",
      title: "Add CSV export",
      summary: "Export the tasks",
      source: "issue",
      area: null,
      acceptanceCriteria: ["Downloads a CSV"],
      score: null,
      stage: "merged",
      issue: null,
      pr: { number: 7, url: "https://github.com/acme/app/pull/7", state: "merged" },
      builderSessionId: "s-1",
      builderProvider: "claude",
      reviewerSessionId: null,
      reviewerProvider: null,
      reviewerNote: null,
      review: null,
      checks: [{ name: "ci", state: "pass", detail: null, at }],
      attempts: 2,
      reason: null,
      note: null,
      mergeSha: "abc",
      revertOf: null,
      triageRequestedAt: null,
      createdAt: at,
      updatedAt: at,
      mergedAt: at,
      finishedAt: at,
    };
    vi.stubGlobal(
      "fetch",
      vi
        .fn()
        .mockResolvedValue(
          Response.json({ id: "item-1", projectId: "p1", stage: "merged", item: whole }),
        ),
    );
    await expect(api.item("p1", "item-1")).resolves.toMatchObject({ item: whole });

    const decided = {
      state: "approved",
      requestedAt: at,
      decidedAt: at,
      by: "desktop_owner:local-human",
      feedback: null,
      rounds: 0,
      sentAt: null,
    };
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        Response.json({
          id: "item-1",
          projectId: "p1",
          stage: "queued",
          item: { ...whole, stage: "queued", specApproval: decided },
        }),
      ),
    );
    await expect(api.item("p1", "item-1")).resolves.toMatchObject({
      item: { ...whole, stage: "backlog", specApproval: { ...decided, by: "user" } },
    });
  });
});

describe("top-level drain mapping on attached project state", () => {
  it("preserves server drain status and draining state from GET /api/projects/:id/factory", async () => {
    const drain = {
      since: "2026-12-28T01:00:00.000Z",
      inFlight: 2,
      total: 3,
      deadline: "2026-12-28T02:00:00.000Z",
    };
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        Response.json({
          projectId: "p1",
          state: "draining",
          drain,
          loop: {
            projectId: "p1",
            loop: {
              mode: "software_factory",
              spendToday: 0,
              pausedReason: null,
            },
            updatedAt: "2026-12-28T01:05:00.000Z",
          },
          items: [],
          worker: { attached: true },
        }),
      ),
    );
    await expect(api.status("p1")).resolves.toMatchObject({
      projectId: "p1",
      loopState: "draining",
      drain,
    });
  });
});
