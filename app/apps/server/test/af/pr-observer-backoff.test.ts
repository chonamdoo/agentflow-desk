import { renameSync } from "node:fs";
import type { InboxItem } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AfPrObserver, getPrUnreachableInboxItems } from "../../src/af/pr-observer";
import type { AfBoardAllSnapshot } from "../../src/af/projection-db";
import {
  createPrObserverFixture,
  PR_LOCAL_HOST,
  PR_PROJECT_ID,
  PR_PROJECT_PATH,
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

  it("keeps local read failures out of GitHub downtime and retries at the next eligible poll", async () => {
    fx.commitBoard("PR_OPEN");
    const raised = vi.fn();
    const observer = new AfPrObserver(
      { invoker: fx.fakeAf, db: fx.projDb, fetch: fx.fakeFetch, onInboxRaise: raised },
      { now: () => fx.simulatedTime },
    );
    const startedAt = fx.simulatedTime;
    const tickAt = (offset: number) => {
      fx.simulatedTime = startedAt + offset;
      return observer.tick();
    };
    const state = () => observer.getPollState(PR_PROJECT_ID, "run-1");
    const deny = () => {
      throw Object.assign(new Error("projection read denied"), { code: "EACCES" });
    };
    const read = vi.spyOn(fx.projDb, "getBoardMeta").mockImplementation(deny);

    for (const at of [0, 60_000, 600_001]) await tickAt(at);
    expect(fx.httpRequests).toHaveLength(0);
    expect(raised).not.toHaveBeenCalled();
    expect(state()).toMatchObject({ consecutiveFailures: 0 });
    expect(state()?.firstFailureAt).toBeUndefined();
    expect(state()?.githubBackoffUntil).toBeUndefined();
    expect(state()?.lastPolledAt).toBeUndefined();

    read.mockRestore();
    fx.httpConfig = { status: 503 };
    await tickAt(600_002);
    const outage = {
      consecutiveFailures: 1,
      firstFailureAt: startedAt + 600_002,
      lastFailureAt: startedAt + 600_002,
      lastPolledAt: startedAt + 600_002,
      lastError: expect.stringContaining("503"),
      githubBackoffUntil: startedAt + 660_002,
    };
    expect(state()).toMatchObject(outage);
    const failedRead = vi.spyOn(fx.projDb, "getBoardMeta").mockImplementation(deny);
    await tickAt(660_001);
    expect(failedRead).not.toHaveBeenCalled();
    await tickAt(660_002);
    await tickAt(1_200_002);
    expect(raised).not.toHaveBeenCalled();
    await tickAt(1_200_003);
    expect(raised).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ body: expect.stringContaining("503"), attempts: 1 }),
    );
    expect(fx.httpRequests).toHaveLength(1);
    expect(state()).toMatchObject(outage);

    failedRead.mockRestore();
    fx.httpConfig = { handler: fx.mergedPrResponse };
    vi.spyOn(fx.projDb, "getCard").mockImplementationOnce(deny);
    await tickAt(1_200_004);
    expect(fx.httpRequests).toHaveLength(2);
    expect(fx.invokerCalls).toHaveLength(0);
    expect(state()).toMatchObject({ consecutiveFailures: 0, lastPolledAt: fx.simulatedTime });
    expect(state()?.firstFailureAt).toBeUndefined();
    expect(state()?.githubBackoffUntil).toBeUndefined();
    expect(getPrUnreachableInboxItems(observer, fx.projDb)).toEqual([]);

    await tickAt(1_260_003);
    expect(fx.httpRequests).toHaveLength(2);
    await tickAt(1_260_004);
    expect(fx.httpRequests).toHaveLength(3);
    expect(fx.httpRequests[2]?.headers.get("if-none-match")).toBe('"merged-etag"');
    expect(fx.invokerCalls.map(({ argv }) => argv)).toEqual([
      ["merge", "--run", "run-1", "--observed"],
    ]);
  });

  it.each([false, true])(
    "preserves a timed outage through file-backed reconstruction (timer read fails: %s)",
    async (timerReadFails) => {
      vi.useFakeTimers({
        toFake: ["Date", "setTimeout", "clearTimeout", "setInterval", "clearInterval"],
      });
      const firstFailureAt = fx.simulatedTime;
      vi.setSystemTime(firstFailureAt);
      fx.commitBoard("PR_OPEN");
      fx.httpConfig = { status: 503 };
      const raised = vi.fn();
      const changed = vi.fn();
      const observer = new AfPrObserver({
        invoker: fx.fakeAf,
        db: fx.projDb,
        fetch: fx.fakeFetch,
        onInboxRaise: raised,
        onInboxChange: changed,
      });
      const readItems = () => getPrUnreachableInboxItems(observer, fx.projDb);
      const readState = () => observer.getPollState(PR_PROJECT_ID, "run-1");
      const backoff = {
        firstFailureAt,
        consecutiveFailures: 4,
        githubBackoffUntil: firstFailureAt + 900_000,
      };
      observer.start();
      try {
        await observer.tick();
        await vi.advanceTimersByTimeAsync(600_000);
        expect(fx.httpRequests).toHaveLength(4);
        expect(readState()).toMatchObject(backoff);
        expect(raised).not.toHaveBeenCalled();

        const { rebuildCount } = fx.projDb.getStats();
        if (timerReadFails) {
          vi.spyOn(fx.projDb, "getCard").mockImplementationOnce(() => {
            throw Object.assign(new Error("projection read denied"), { code: "EACCES" });
          });
        }
        renameSync(fx.projDbPath, `${fx.projDbPath}.before-rebuild`);
        await vi.advanceTimersByTimeAsync(1);
        if (timerReadFails) {
          expect(fx.projDb.getStats().rebuildCount).toBe(rebuildCount);
          expect(raised).not.toHaveBeenCalled();
          expect(changed).not.toHaveBeenCalled();
          await observer.tick();
        }
        expect(fx.projDb.getStats().rebuildCount).toBe(rebuildCount + 1);
        expect(fx.projDb.getCards()).toEqual([]);
        expect(raised).toHaveBeenCalledExactlyOnceWith(
          expect.objectContaining({
            id: `af:${PR_PROJECT_ID}:c1:run-1:pr_unreachable`,
            title: "PR unreachable: PR Feature Card",
            requestId: "req-1",
            createdAt: new Date(firstFailureAt).toISOString(),
          }),
        );
        expect(changed).toHaveBeenCalledTimes(1);
        expect(readItems()).toEqual([raised.mock.calls[0]?.[0]]);
        await vi.advanceTimersByTimeAsync(59_999);
        expect(readState()).toMatchObject(backoff);
        expect(readItems()).toHaveLength(1);

        const incomplete = fx.boardSnapshot("MERGED", { merged: true });
        incomplete.projects.push(...incomplete.projects);
        expect(() => fx.projDb.applySnapshot(incomplete)).toThrow(/duplicate project id/);
        expect(fx.projDb.getCard(PR_PROJECT_ID, "c1")?.card_state).toBe("MERGED");
        expect(readState()).toMatchObject(backoff);
        expect(readItems()).toHaveLength(1);

        const samePr = fx.boardSnapshot("PR_OPEN");
        const [project] = samePr.projects;
        if (!project) throw new Error("Missing PR project fixture");
        const duplicateProject = { ...project, id: "duplicate-project" };
        samePr.projects.push(duplicateProject, duplicateProject);
        expect(() => fx.projDb.applySnapshot(samePr)).toThrow(/duplicate project id/);
        await vi.advanceTimersByTimeAsync(239_999);
        expect(readState()).toMatchObject(backoff);
        expect(fx.httpRequests).toHaveLength(4);
        await vi.advanceTimersByTimeAsync(1);
        expect(fx.httpRequests).toHaveLength(5);
        fx.commitBoard("PR_OPEN");
        expect(readState()).toMatchObject({ firstFailureAt, consecutiveFailures: 5 });
        expect(raised).toHaveBeenCalledTimes(1);
        expect(readItems()).toHaveLength(1);

        changed.mockClear();
        fx.projDb.applySnapshot({ schema: "af-board/1", projects: [] });
        expect(readState()).toBeUndefined();
        expect(readItems()).toEqual([]);
        expect(changed).toHaveBeenCalledTimes(1);
      } finally {
        await observer.stop();
      }
    },
  );

  it("rate limit is wait not failure", async () => {
    const snapshot: AfBoardAllSnapshot = {
      schema: "af-board/1",
      projects: [
        {
          id: PR_PROJECT_ID,
          path: PR_PROJECT_PATH,
          board: {
            schema: "af-board/1",
            cards: [
              {
                key: "c1",
                origin: "card:c1",
                title: "Card 1",
                provider: "claude",
                host: PR_LOCAL_HOST,
                request_id: "req-1",
                run: "run-1",
                card_state: "PR_OPEN",
              },
              {
                key: "c2",
                origin: "card:c2",
                title: "Card 2",
                provider: "claude",
                host: PR_LOCAL_HOST,
                request_id: "req-2",
                run: "run-2",
                card_state: "PR_OPEN",
              },
            ],
            runs: [],
            prs: [
              {
                run: "run-1",
                sha: "sha-1",
                url: "https://github.com/acme/widgets/pull/42",
                merged: false,
              },
              {
                run: "run-2",
                sha: "sha-2",
                url: "https://github.com/acme/widgets/pull/43",
                merged: false,
              },
            ],
          },
        },
      ],
    };
    fx.projDb.applySnapshot(snapshot);

    fx.httpConfig = {
      status: 429,
      headers: {
        "retry-after": "120",
      },
      body: { message: "Too many requests" },
    };

    const raisedInboxItems: InboxItem[] = [];
    const observer = new AfPrObserver(
      {
        invoker: fx.fakeAf,
        db: fx.projDb,
        fetch: fx.fakeFetch,
        onInboxRaise: (item) => raisedInboxItems.push(item),
      },
      {
        now: () => fx.simulatedTime,
        pollIntervalMs: 60_000,
        unreachableThresholdMs: 600_000,
      },
    );

    const firstTick = await observer.tick();
    expect(firstTick.polledCards).toEqual([`${PR_PROJECT_ID}:run-1`, `${PR_PROJECT_ID}:run-2`]);
    expect(firstTick.backedOffCards).toEqual([]);

    const state1 = observer.getPollState(PR_PROJECT_ID, "run-1");
    const state2 = observer.getPollState(PR_PROJECT_ID, "run-2");
    expect(state1?.consecutiveFailures).toBe(0);
    expect(state1?.firstFailureAt).toBeUndefined();
    expect(fx.invokerCalls).toHaveLength(0);
    expect(state1?.rateLimitedUntil).toBe(fx.simulatedTime + 120_000);
    expect(state2?.rateLimitedUntil).toBe(fx.simulatedTime + 120_000);
    expect(raisedInboxItems).toHaveLength(0);

    snapshot.projects[0]?.board.cards.push({
      key: "c3",
      origin: "card:c3",
      title: "Card 3",
      provider: "claude",
      host: PR_LOCAL_HOST,
      request_id: "req-3",
      run: "run-3",
      card_state: "PR_OPEN",
    });
    snapshot.projects[0]?.board.prs?.push({
      run: "run-3",
      sha: "sha-3",
      url: "https://github.com/acme/widgets/pull/44",
      merged: false,
    });
    fx.projDb.applySnapshot(snapshot);

    fx.simulatedTime += 60_000;
    const secondTick = await observer.tick();
    expect(secondTick.polledCards).toEqual([]);
    expect(secondTick.backedOffCards).toEqual([
      `${PR_PROJECT_ID}:run-1`,
      `${PR_PROJECT_ID}:run-2`,
      `${PR_PROJECT_ID}:run-3`,
    ]);
    expect(fx.httpRequests).toHaveLength(2);

    fx.simulatedTime += 59_999;
    await observer.tick();
    expect(fx.httpRequests).toHaveLength(2);
    fx.simulatedTime += 1;
    fx.httpConfig = {
      handler: ({ url }) =>
        Response.json({ number: Number(url.split("/").at(-1)), state: "open", merged: false }),
    };

    const thirdTick = await observer.tick();
    expect(thirdTick.polledCards).toEqual([
      `${PR_PROJECT_ID}:run-1`,
      `${PR_PROJECT_ID}:run-2`,
      `${PR_PROJECT_ID}:run-3`,
    ]);
    expect(fx.httpRequests).toHaveLength(5);
    expect(fx.invokerCalls).toHaveLength(0);
    expect(state1?.consecutiveFailures).toBe(0);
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
