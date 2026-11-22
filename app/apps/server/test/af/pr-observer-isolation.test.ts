import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AfPrObserver, resolvePrApiUrl } from "../../src/af/pr-observer";
import type { AfBoardAllSnapshot } from "../../src/af/projection-db";
import {
  createPrObserverFixture,
  deferredPrBody,
  PR_LOCAL_HOST,
  PR_PROJECT_ID,
  PR_PROJECT_PATH,
  type PrObserverFixture,
} from "./pr-observer-fixture";

describe("M2 C18 AfPrObserver isolation and validation", () => {
  let fx: PrObserverFixture;

  beforeEach(() => {
    fx = createPrObserverFixture();
  });

  afterEach(() => {
    fx.close();
  });

  it("disallowed host does not receive github token", async () => {
    fx.commitBoard("PR_OPEN", {
      merged: false,
      url: "http://attacker.example.com/repos/acme/widgets/pulls/42",
    });

    const githubToken = vi.fn(() => "test-gh-token");
    const observer = new AfPrObserver(
      {
        invoker: fx.fakeAf,
        db: fx.projDb,
        fetch: fx.fakeFetch,
        githubToken,
      },
      {
        now: () => fx.simulatedTime,
        pollIntervalMs: 60_000,
      },
    );

    await observer.tick();
    expect(fx.httpRequests).toHaveLength(0);
    const state = observer.getPollState(PR_PROJECT_ID, "run-1");
    expect(state?.consecutiveFailures).toBe(1);
    expect(state?.lastError).toContain("Disallowed or invalid PR URL");
    expect(githubToken).not.toHaveBeenCalled();
  });

  it("only uses loopback transport overrides anonymously", async () => {
    fx.commitBoard("PR_OPEN");
    const githubToken = vi.fn(() => "test-gh-token");
    const observer = new AfPrObserver(
      { invoker: fx.fakeAf, db: fx.projDb, fetch: fx.fakeFetch, githubToken },
      { githubBaseUrl: "http://127.0.0.1:4000" },
    );

    await observer.tick();
    expect(fx.httpRequests).toHaveLength(1);
    expect(fx.httpRequests[0]?.url).toBe("http://127.0.0.1:4000/repos/acme/widgets/pulls/42");
    expect(fx.httpRequests[0]?.headers.get("authorization")).toBeNull();
    expect(githubToken).not.toHaveBeenCalled();
  });

  it.each([{ run: 1 }, { url: {} }, { sha: null }, { merged: "false" }])(
    "rejects invalid projection PR row field %j",
    (invalidField) => {
      const snapshot = fx.boardSnapshot("PR_OPEN");
      const project = snapshot.projects[0];
      const pr = project?.board.prs?.[0];
      if (!pr) throw new Error("Missing PR fixture");
      Object.assign(pr, invalidField);

      expect(() => fx.projDb.applySnapshot(snapshot)).toThrow(/Invalid snapshot PR row/);
      expect(fx.projDb.getCards()).toEqual([]);
    },
  );

  it.each(["headers", "body"] as const)(
    "stop() cancels in-flight fetch %s and prevents af merge",
    async (phase) => {
      fx.commitBoard("PR_OPEN");
      const started = Promise.withResolvers<AbortSignal | null | undefined>();
      const response = Promise.withResolvers<Response>();
      const body = Promise.withResolvers<unknown>();
      fx.httpConfig = {
        handler: ({ signal }) => {
          if (phase === "headers") {
            started.resolve(signal);
            return response.promise;
          }
          return deferredPrBody(() => started.resolve(signal), body.promise);
        },
      };
      const observer = new AfPrObserver({ invoker: fx.fakeAf, db: fx.projDb, fetch: fx.fakeFetch });

      observer.start();
      const tick = observer.tick();
      const signal = await started.promise;
      expect(signal?.aborted).toBe(false);
      const drained = observer.stop();
      expect(signal?.aborted).toBe(true);
      await drained;
      expect((await tick).mergedCards).toEqual([]);

      const merged = { number: 42, state: "closed", merged: true };
      response.resolve(Response.json(merged));
      body.resolve(merged);
      expect((await observer.tick()).mergedCards).toEqual([]);
      expect(observer.getPollState(PR_PROJECT_ID, "run-1")?.consecutiveFailures).toBe(0);
      expect(fx.httpRequests).toHaveLength(1);
      expect(fx.invokerCalls).toHaveLength(0);
    },
  );

  for (const phase of ["headers", "body", "token", "rejected token"] as const) {
    it(`isolates 5 stalled or rejected ${phase} cards from a 6th healthy card sharing the same token`, async () => {
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
      const stalledRuns = ["run-1", "run-2", "run-3", "run-4", "run-5"];
      const snapshot: AfBoardAllSnapshot = {
        schema: "af-board/1",
        projects: [
          {
            id: PR_PROJECT_ID,
            path: PR_PROJECT_PATH,
            board: {
              schema: "af-board/1",
              cards: stalledRuns.map((run, index) => ({
                key: `c${index + 1}`,
                origin: `card:c${index + 1}`,
                title: `Card ${index + 1}`,
                provider: "claude",
                host: PR_LOCAL_HOST,
                request_id: `req-${index + 1}`,
                run,
                card_state: "PR_OPEN",
              })),
              runs: [],
              prs: stalledRuns.map((run, index) => ({
                run,
                sha: `sha-${index + 1}`,
                url: `https://github.com/acme/widgets/pull/${42 + index}`,
                merged: false,
              })),
            },
          },
          {
            id: "z-project",
            path: PR_PROJECT_PATH,
            board: {
              schema: "af-board/1",
              cards: [
                {
                  key: "c6",
                  origin: "card:c6",
                  title: "Healthy Card",
                  provider: "claude",
                  host: PR_LOCAL_HOST,
                  request_id: "req-6",
                  run: "run-6",
                  card_state: "PR_OPEN",
                },
              ],
              runs: [],
              prs: [
                {
                  run: "run-6",
                  sha: "sha-6",
                  url: "https://github.com/acme/other/pull/47",
                  merged: false,
                },
              ],
            },
          },
        ],
      };
      fx.projDb.applySnapshot(snapshot);

      const healthyDone = Promise.withResolvers<void>();
      const stalled = Promise.withResolvers<never>();
      const bodies = stalledRuns.map(() => Promise.withResolvers<unknown>());
      const bodyStarted = stalledRuns.map(() => Promise.withResolvers<void>());
      const headerStarted = stalledRuns.map(() => Promise.withResolvers<void>());
      let lookupCalls = 0;
      const lookup = vi.fn(() => {
        const index = lookupCalls++;
        if (phase === "headers" || phase === "body") return "test-shared-token";
        if (index < stalledRuns.length) {
          if (phase === "rejected token") throw new Error("GitHub credential unavailable");
          return stalled.promise;
        }
        return "test-shared-token";
      });
      fx.httpConfig = {
        handler: ({ url, headers }) => {
          if (url.endsWith("/47")) {
            expect(headers.get("authorization")).toBe("token test-shared-token");
            healthyDone.resolve();
            return Response.json({ number: 47, state: "open", merged: false });
          }
          const prNumber = Number(url.split("/").at(-1));
          const idx = prNumber - 42;
          if (phase === "headers") {
            expect(headers.get("authorization")).toBe("token test-shared-token");
            headerStarted[idx]?.resolve();
            return stalled.promise;
          }
          if (phase === "body") {
            expect(headers.get("authorization")).toBe("token test-shared-token");
            const body = bodies[idx];
            const started = bodyStarted[idx];
            if (!body || !started) throw new Error(`Missing body slot ${idx}`);
            return deferredPrBody(started.resolve, body.promise);
          }
          expect(headers.get("authorization")).toBeNull();
          return Response.json({ number: prNumber, state: "open", merged: false });
        },
      };

      const observer = new AfPrObserver(
        { invoker: fx.fakeAf, db: fx.projDb, fetch: fx.fakeFetch, githubToken: lookup },
        { now: () => fx.simulatedTime, requestTimeoutMs: 15_000 },
      );
      const tick = observer.tick();
      await healthyDone.promise;
      if (phase === "headers") {
        await Promise.all(headerStarted.map((slot) => slot.promise));
      }
      if (phase === "body") {
        await Promise.all(bodyStarted.map((slot) => slot.promise));
      }

      await vi.advanceTimersByTimeAsync(14_999);
      for (const run of stalledRuns) {
        expect(observer.getPollState(PR_PROJECT_ID, run)?.consecutiveFailures).toBe(0);
      }
      await vi.advanceTimersByTimeAsync(1);

      const tickResult = await tick;
      expect(tickResult.polledCards).toEqual([
        ...stalledRuns.map((run) => `${PR_PROJECT_ID}:${run}`),
        "z-project:run-6",
      ]);
      for (const [idx, body] of bodies.entries()) {
        body.resolve({ number: 42 + idx, state: "closed", merged: true });
      }
      expect(observer.getPollState("z-project", "run-6")?.consecutiveFailures).toBe(0);
      if (phase === "rejected token") {
        for (const run of stalledRuns) {
          expect(observer.getPollState(PR_PROJECT_ID, run)?.consecutiveFailures).toBe(0);
        }
        expect(fx.httpRequests).toHaveLength(6);
      } else {
        for (const [idx, run] of stalledRuns.entries()) {
          expect(observer.getPollState(PR_PROJECT_ID, run)?.lastError).toContain("timed out");
          expect(observer.getPollState(PR_PROJECT_ID, run)?.consecutiveFailures).toBe(1);
          expect(
            fx.httpRequests.find(({ url }) => url.endsWith(`/${42 + idx}`))?.signal?.aborted,
          ).toBe(phase === "token" ? undefined : true);
        }
      }
      expect(fx.invokerCalls).toHaveLength(0);
    });
  }

  it("parses valid and invalid PR URLs", () => {
    expect(resolvePrApiUrl("https://github.com/owner/repo/pull/123")).toBe(
      "https://api.github.com/repos/owner/repo/pulls/123",
    );
    expect(resolvePrApiUrl("https://api.github.com/repos/owner/repo/pulls/456")).toBe(
      "https://api.github.com/repos/owner/repo/pulls/456",
    );
    expect(resolvePrApiUrl("https://github.com/owner/repo/pull/123", "http://127.0.0.1:4000")).toBe(
      "http://127.0.0.1:4000/repos/owner/repo/pulls/123",
    );
    expect(
      resolvePrApiUrl("https://api.github.com/repos/owner/repo/pulls/123", "http://127.0.0.1:4000"),
    ).toBe("http://127.0.0.1:4000/repos/owner/repo/pulls/123");
    for (const url of [
      "http://github.com/owner/repo/pull/123",
      "https://github.com.evil.invalid/owner/repo/pull/123",
      "https://user@github.com/owner/repo/pull/123",
      "https://github.com:444/owner/repo/pull/123",
      "https://api.github.com/owner/repo/pull/123",
      "https://github.com/repos/owner/repo/pulls/123",
      "https://github.com/owner/repo/pull/123/files",
      "https://github.com/owner/repo/pull/123?next=evil.invalid",
      "https://github.com/owner/repo/pull/9007199254740992",
      "https://github.com/owner/../pull/123",
      "not-a-url",
    ]) {
      expect(resolvePrApiUrl(url)).toBeNull();
    }
    expect(
      resolvePrApiUrl("https://github.com/owner/repo/pull/123", "https://evil.invalid"),
    ).toBeNull();
  });
});
