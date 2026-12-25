import { Project } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { httpFactoryApi } from "@/lib/api/factory-api";
import type { Fetcher } from "@/lib/api/http";
import { projects } from "@/lib/api/mock/fixtures/world";

const storefront = projects.find((p) => p.id === "p-storefront") as Project;

describe("Factory spendToday scalar alignment (G-23)", () => {
  it("reads the limits the server enforces, whichever client saved them", async () => {
    const limits = {
      dailyBudget: { usd: 5 },
      dailyBudgetUsd: 25,
      itemBudgetUsd: 4,
      maxConcurrentSessions: 1,
      maxConcurrentBuilds: 3,
      consecutiveFailureLimit: 6,
      maxOpenPrs: 1,
      maxReviewableLines: 300,
      maxReviewableFiles: 12,
    };
    const item = (id: string, stage: string) => ({ id, workKey: `issue:${id}`, stage, item: {} });
    const body = {
      projectId: storefront.id,
      loop: {
        state: "idle",
        loop: { mode: "software_factory", worker: { attached: true }, spendToday: 0, limits },
        updatedAt: "2026-12-07T09:00:00Z",
      },
      items: [item("1", "verifying"), item("2", "building"), item("3", "queued")],
      worker: { attached: true, reason: "" },
    };
    let saved: object = limits;
    const get = async <T,>(path: string, parse?: (v: unknown) => T) => {
      const raw = path.endsWith("/factory")
        ? body
        : { projects: [{ id: storefront.id, factoryLimits: saved }] };
      return parse ? parse(raw) : (raw as T);
    };
    const expected = {
      dailyBudget: { usd: 25 },
      itemBudget: { usd: 4 },
      maxConcurrentSessions: 3,
      pauseAfterConsecutiveFailures: 6,
      maxOpenPrs: 1,
      maxReviewableLines: 300,
      maxReviewableFiles: 12,
    };
    const status = await httpFactoryApi({ get } as unknown as Fetcher).status(storefront.id);
    expect(status.limits).toMatchObject(expected);
    expect(status.wip).toMatchObject({ openPrs: 1, limit: 1, holding: true });
    saved = { ...limits, maxOpenPrs: 5 };
    const raised = await httpFactoryApi({ get } as unknown as Fetcher).status(storefront.id);
    expect(raised.limits.maxOpenPrs).toBe(5);
    expect(raised.wip).toMatchObject({ openPrs: 1, limit: 5, holding: false });
    expect(Project.parse({ ...storefront, factoryLimits: limits }).factoryLimits).toMatchObject(
      expected,
    );
  });
});
