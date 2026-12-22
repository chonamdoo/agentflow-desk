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
  it("sends limits under the server's names and nothing the server would refuse", async () => {
    const send = vi.fn().mockResolvedValue(Response.json(saved));
    vi.stubGlobal("fetch", send);
    await api.setMode("p1", {
      mode: "manual",
      limits: {
        dailyBudget: { usd: 10, tokens: 125 },
        itemBudget: { usd: 2 },
        maxConcurrentSessions: 1,
        pauseAfterConsecutiveFailures: 4,
        protectedPaths: ["private/**"],
        autoMerge: false,
        allowDeploys: false,
        mergePolicy: "fast",
      },
    });
    expect(JSON.parse(send.mock.calls[0]?.[1].body)).toEqual({
      mode: "manual",
      limits: {
        dailyBudgetUsd: 10,
        itemBudgetUsd: 2,
        maxConcurrentBuilds: 1,
        consecutiveFailureLimit: 4,
        protectedPaths: ["private/**"],
      },
    });
  });

  it("accepts a switch before limits have been set", async () => {
    await expect(save(Response.json(saved))).resolves.toMatchObject({
      projectId: "p1",
      mode: "manual",
      experimental: false,
      limits: { autoMerge: false, dailyBudget: {} },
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
    };
    await expect(save(Response.json({ ...saved, factoryLimits }))).resolves.toMatchObject({
      limits: {
        dailyBudget: { usd: 20 },
        itemBudget: { usd: 3 },
        maxConcurrentSessions: 1,
        pauseAfterConsecutiveFailures: 2,
        protectedPaths: ["private/**"],
        autoMerge: true,
      },
    });
  });

  it("preserves the normalized response and nested limits", async () => {
    const response = {
      projectId: "p1",
      mode: "manual",
      limits: { dailyBudget: { tokens: 125 }, allowDeploys: true },
      experimental: false,
    };
    await expect(save(Response.json(response))).resolves.toMatchObject(response);
    await expect(save(Response.json({ ...response, projectId: "p2" }))).rejects.toThrow();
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
