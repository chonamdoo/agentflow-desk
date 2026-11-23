import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AfPrObserver, getPrUnreachableInboxItems } from "../../src/af/pr-observer";
import {
  createPrObserverFixture,
  PR_PROJECT_ID,
  type PrObserverFixture,
} from "./pr-observer-fixture";

describe("M2 C18 AfPrObserver rate-limit backoff", () => {
  let fx: PrObserverFixture;

  beforeEach(() => {
    fx = createPrObserverFixture();
  });

  afterEach(() => {
    fx.close();
  });

  it.each([
    { remaining: "0", waitMs: 300_000 },
    { remaining: "1", waitMs: 600_000 },
  ])(
    "excludes rate-limit waits from outage duration (remaining=$remaining)",
    async ({ remaining, waitMs }) => {
      fx.commitBoard("PR_OPEN");
      const observer = new AfPrObserver(
        { invoker: fx.fakeAf, db: fx.projDb, fetch: fx.fakeFetch },
        { now: () => fx.simulatedTime, secondaryLimitWaitMs: 600_000 },
      );
      const firstFailure = fx.simulatedTime;
      fx.httpConfig = { status: 500 };
      await observer.tick();

      fx.simulatedTime += 60_000;
      const retryAt = fx.simulatedTime + waitMs;
      fx.httpConfig = {
        status: 403,
        headers: {
          "x-ratelimit-remaining": remaining,
          "x-ratelimit-reset": String((fx.simulatedTime + 300_000) / 1_000),
        },
        body: { message: "You have exceeded a secondary rate limit" },
      };
      await observer.tick();
      expect(observer.getPollState(PR_PROJECT_ID, "run-1")).toMatchObject({
        consecutiveFailures: 1,
        firstFailureAt: firstFailure,
        rateLimitedUntil: retryAt,
      });

      fx.simulatedTime = retryAt - 1;
      await observer.tick();
      expect(fx.httpRequests).toHaveLength(2);
      fx.simulatedTime = retryAt;
      fx.httpConfig = { status: 500 };
      await observer.tick();
      expect(fx.httpRequests).toHaveLength(3);

      fx.simulatedTime = firstFailure + 600_000 + waitMs;
      expect(getPrUnreachableInboxItems(observer, fx.projDb)).toEqual([]);
      fx.simulatedTime += 1;
      expect(getPrUnreachableInboxItems(observer, fx.projDb)).toHaveLength(1);
    },
  );

  it("keeps a rate limit scoped to the GitHub credential that encountered it", async () => {
    const original = fx.boardSnapshot("PR_OPEN");
    const other = fx.boardSnapshot("PR_OPEN", {
      merged: false,
      url: "https://github.com/acme/other/pull/43",
    });
    const otherProject = other.projects[0];
    if (!otherProject) throw new Error("Missing second project fixture");
    otherProject.id = "z-project";
    original.projects.push(otherProject);
    fx.projDb.applySnapshot(original);

    const githubToken = vi
      .fn()
      .mockReturnValueOnce("test-limited-token")
      .mockReturnValueOnce("test-independent-token");
    fx.httpConfig = {
      handler: ({ url }) =>
        url.endsWith("/42")
          ? new Response(null, { status: 429, headers: { "retry-after": "120" } })
          : Response.json(
              { number: 43, state: "open", merged: false },
              { headers: { etag: '"open"' } },
            ),
    };

    const observer = new AfPrObserver(
      { invoker: fx.fakeAf, db: fx.projDb, fetch: fx.fakeFetch, githubToken },
      { now: () => fx.simulatedTime },
    );
    expect((await observer.tick()).polledCards).toEqual([
      `${PR_PROJECT_ID}:run-1`,
      "z-project:run-1",
    ]);
    expect(fx.httpRequests.map(({ headers }) => headers.get("authorization"))).toEqual([
      "token test-limited-token",
      "token test-independent-token",
    ]);
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")?.rateLimitedUntil).toBe(
      fx.simulatedTime + 120_000,
    );
    expect(observer.getPollState("z-project", "run-1")?.rateLimitedUntil).toBeUndefined();
    expect(observer.getPollState("z-project", "run-1")?.etag).toBe('"open"');
  });
});
