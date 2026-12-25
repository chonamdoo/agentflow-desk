import type { Project } from "@codeden/contracts";
import { describe, expect, it, vi } from "vitest";
import { httpFactoryApi } from "@/lib/api/factory-api";
import type { Fetcher } from "@/lib/api/http";
import { projects } from "@/lib/api/mock/fixtures/world";

vi.mock("@/components/factory-view/floor/floor-scene", () => ({
  FloorScene: () => <div data-testid="floor-scene" />,
}));

const storefront = projects.find((p) => p.id === "p-storefront") as Project;

function attachedState(startThrottle: unknown) {
  return {
    projectId: storefront.id,
    loop: {
      projectId: storefront.id,
      state: "idle",
      loop: {
        mode: "software_factory",
        worker: { attached: true, reason: "" },
        pausedReason: null,
        spendToday: 0,
        consecutiveFailures: 0,
        lastPassAt: "2026-12-11T09:00:00Z",
        startThrottle,
      },
      updatedAt: "2026-12-11T09:00:00Z",
    },
    items: [],
    worker: { attached: true, reason: "" },
    startThrottle,
  };
}

function fetcherFor(body: unknown): Fetcher {
  return {
    get: async <T,>(path: string, parse?: (v: unknown) => T) => {
      const payload = path === "/snapshot" ? { projects: [] } : body;
      return (parse ? parse(payload) : payload) as T;
    },
    call: async <T,>(_m: string, _p: string, _b?: unknown, parse?: (v: unknown) => T) =>
      (parse ? parse(body) : body) as T,
    post: async <T,>(_p: string, _b?: unknown, parse?: (v: unknown) => T) =>
      (parse ? parse(body) : body) as T,
    raw: async () => new Response(null),
  };
}

describe("factory startThrottle (CONTRACTS §7.7)", () => {
  it("reads startThrottle from the real-server factory response and rejects malformed values", async () => {
    const throttle = { reason: "cost_unknown", detail: "usd_missing" };
    const status = await httpFactoryApi(fetcherFor(attachedState(throttle))).status(storefront.id);
    expect(status.startThrottle).toEqual(throttle);

    const cleared = await httpFactoryApi(fetcherFor(attachedState(null))).status(storefront.id);
    expect(cleared.startThrottle).toBeNull();

    await expect(
      httpFactoryApi(fetcherFor(attachedState({ reason: "gh_unavailable", detail: null }))).status(
        storefront.id,
      ),
    ).rejects.toThrow();

    const detached = {
      ...attachedState(throttle),
      worker: { attached: false, reason: "detached" },
    };
    await expect(httpFactoryApi(fetcherFor(detached)).status(storefront.id)).rejects.toMatchObject({
      startThrottle: throttle,
      reason: "detached",
    });
  });
});
