import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { AfPrObserver } from "../../src/af/pr-observer";
import type { AfCall, AfResult } from "../../src/af/routes-table";
import {
  createPrObserverFixture,
  PR_PROJECT_ID,
  type PrObserverFixture,
} from "./pr-observer-fixture";

describe("M2 C18 AfPrObserver ETag and 304 handling", () => {
  let fx: PrObserverFixture;

  beforeEach(() => {
    fx = createPrObserverFixture();
  });

  afterEach(() => {
    fx.close();
  });

  it("uses ETag to receive 304 Not Modified without merging", async () => {
    fx.commitBoard("PR_OPEN", { merged: false, url: "https://github.com/acme/widgets/pull/42" });

    fx.httpConfig = {
      status: 200,
      headers: { etag: '"etag-round-1"' },
      body: { number: 42, state: "open", merged: false },
    };

    const observer = new AfPrObserver(
      {
        invoker: fx.fakeAf,
        db: fx.projDb,
        fetch: fx.fakeFetch,
      },
      {
        now: () => fx.simulatedTime,
        pollIntervalMs: 60_000,
      },
    );

    await observer.tick();
    expect(fx.httpRequests).toHaveLength(1);
    expect(fx.httpRequests[0]?.headers.get("if-none-match")).toBeNull();

    fx.simulatedTime += 60_000;
    fx.httpConfig = {
      status: 304,
      headers: { etag: '"etag-round-1"' },
    };

    await observer.tick();
    expect(fx.httpRequests).toHaveLength(2);
    expect(fx.httpRequests[1]?.headers.get("if-none-match")).toBe('"etag-round-1"');
    expect(fx.invokerCalls).toHaveLength(0);
  });

  it.each([
    { code: 3, timedOut: false },
    { code: 1, timedOut: false },
    { code: 0, timedOut: true },
  ])(
    "af merge failure ($code, timeout=$timedOut) retries on a 304 for the verified merged ETag",
    async (failure) => {
      fx.commitBoard("PR_OPEN");
      const failingAf = async (call: AfCall): Promise<AfResult> => {
        const result = await fx.fakeAf(call);
        return fx.invokerCalls.length === 1 ? { ...result, ...failure } : result;
      };
      const observer = new AfPrObserver(
        { invoker: failingAf, db: fx.projDb, fetch: fx.fakeFetch },
        { now: () => fx.simulatedTime },
      );

      fx.httpConfig = { headers: { etag: '"open"' } };
      await observer.tick();

      fx.simulatedTime += 60_000;
      fx.httpConfig = { handler: fx.mergedPrResponse };
      expect((await observer.tick()).mergedCards).toEqual([]);
      expect(fx.invokerCalls).toHaveLength(1);
      expect(observer.getPollState(PR_PROJECT_ID, "run-1")).toMatchObject({
        observedMergePending: true,
        etag: '"merged-etag"',
        mergedEtag: '"merged-etag"',
        consecutiveFailures: 0,
        afBackoffUntil: fx.simulatedTime + 60_000,
      });
      expect(observer.getPollState(PR_PROJECT_ID, "run-1")?.firstFailureAt).toBeUndefined();

      fx.simulatedTime += 59_999;
      await observer.tick();
      expect(fx.httpRequests).toHaveLength(2);
      expect(fx.invokerCalls).toHaveLength(1);
      fx.simulatedTime += 1;

      expect((await observer.tick()).mergedCards).toEqual([`${PR_PROJECT_ID}:run-1`]);
      expect(fx.invokerCalls).toHaveLength(2);
      expect(fx.httpRequests[1]?.headers.get("if-none-match")).toBe('"open"');
      expect(fx.httpRequests[2]?.headers.get("if-none-match")).toBe('"merged-etag"');
      expect(observer.getPollState(PR_PROJECT_ID, "run-1")).toMatchObject({
        etag: '"merged-etag"',
        consecutiveFailures: 0,
        observedMergePending: false,
      });
      expect(observer.getPollState(PR_PROJECT_ID, "run-1")?.firstFailureAt).toBeUndefined();
    },
  );

  it("does not confirm a merge on an open ETag or a 304 after a headerless merged response", async () => {
    fx.commitBoard("PR_OPEN");
    const failingAf = async (call: AfCall): Promise<AfResult> => ({
      ...(await fx.fakeAf(call)),
      code: 3,
    });
    const observer = new AfPrObserver(
      { invoker: failingAf, db: fx.projDb, fetch: fx.fakeFetch },
      { now: () => fx.simulatedTime },
    );

    fx.httpConfig = { headers: { etag: '"open"' } };
    await observer.tick();
    fx.httpConfig = {
      handler: ({ headers }) => {
        expect(headers.get("if-none-match")).toBe('"open"');
        return new Response(null, { status: 304, headers: { etag: '"open"' } });
      },
    };
    fx.simulatedTime += 60_000;
    expect((await observer.tick()).mergedCards).toEqual([]);
    expect(fx.invokerCalls).toHaveLength(0);
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")?.consecutiveFailures).toBe(0);

    fx.httpConfig = { body: { number: 42, state: "closed", merged: true } };
    fx.simulatedTime += 60_000;
    await observer.tick();
    expect(fx.invokerCalls).toHaveLength(1);
    fx.httpConfig = { status: 304 };
    fx.simulatedTime += 60_000;
    expect((await observer.tick()).mergedCards).toEqual([]);
    expect(fx.httpRequests[3]?.headers.get("if-none-match")).toBeNull();
    expect(fx.invokerCalls).toHaveLength(1);
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")).toMatchObject({
      observedMergePending: true,
      mergedEtag: null,
      consecutiveFailures: 1,
      lastError: expect.stringContaining("304"),
    });

    fx.httpConfig = { handler: fx.mergedPrResponse };
    fx.simulatedTime += 60_000;
    await observer.tick();
    expect(fx.httpRequests[4]?.headers.get("if-none-match")).toBeNull();
    expect(fx.invokerCalls).toHaveLength(2);
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")?.consecutiveFailures).toBe(0);
  });

  it("does not retry af merge --observed when a 304 response carries a mismatched ETag", async () => {
    fx.commitBoard("PR_OPEN");
    const failingAf = async (call: AfCall): Promise<AfResult> => ({
      ...(await fx.fakeAf(call)),
      code: 3,
    });
    const observer = new AfPrObserver(
      { invoker: failingAf, db: fx.projDb, fetch: fx.fakeFetch },
      { now: () => fx.simulatedTime },
    );

    fx.httpConfig = {
      status: 200,
      headers: { etag: '"merged"' },
      body: { number: 42, state: "closed", merged: true },
    };
    await observer.tick();
    expect(fx.invokerCalls).toHaveLength(1);

    fx.httpConfig = {
      handler: ({ headers }) => {
        expect(headers.get("if-none-match")).toBe('"merged"');
        return new Response(null, { status: 304, headers: { etag: '"open"' } });
      },
    };
    fx.simulatedTime += 60_000;
    expect((await observer.tick()).mergedCards).toEqual([]);
    expect(fx.invokerCalls).toHaveLength(1);
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")).toMatchObject({
      observedMergePending: true,
      mergedEtag: '"merged"',
      consecutiveFailures: 1,
      lastError: expect.stringContaining("304"),
    });
  });

  it("does not retry af merge --observed when a 304 response omits the ETag header", async () => {
    fx.commitBoard("PR_OPEN");
    const failingAf = async (call: AfCall): Promise<AfResult> => ({
      ...(await fx.fakeAf(call)),
      code: 3,
    });
    const observer = new AfPrObserver(
      { invoker: failingAf, db: fx.projDb, fetch: fx.fakeFetch },
      { now: () => fx.simulatedTime },
    );

    fx.httpConfig = {
      status: 200,
      headers: { etag: '"merged"' },
      body: { number: 42, state: "closed", merged: true },
    };
    await observer.tick();
    expect(fx.invokerCalls).toHaveLength(1);

    fx.httpConfig = {
      handler: ({ headers }) => {
        expect(headers.get("if-none-match")).toBe('"merged"');
        return new Response(null, { status: 304 });
      },
    };
    fx.simulatedTime += 60_000;
    expect((await observer.tick()).mergedCards).toEqual([]);
    expect(fx.invokerCalls).toHaveLength(1);
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")).toMatchObject({
      observedMergePending: true,
      mergedEtag: '"merged"',
      consecutiveFailures: 1,
      lastError: expect.stringContaining("304"),
    });
  });

  it("invalid PR JSON response does not reset failures or advance etag", async () => {
    fx.commitBoard("PR_OPEN", { merged: false, url: "https://github.com/acme/widgets/pull/42" });

    fx.httpConfig = {
      status: 500,
      body: { message: "Initial server error" },
    };

    const observer = new AfPrObserver(
      {
        invoker: fx.fakeAf,
        db: fx.projDb,
        fetch: fx.fakeFetch,
      },
      {
        now: () => fx.simulatedTime,
        pollIntervalMs: 60_000,
      },
    );

    await observer.tick();
    let state = observer.getPollState(PR_PROJECT_ID, "run-1");
    expect(state?.consecutiveFailures).toBe(1);
    const firstFailureAt = fx.simulatedTime;

    fx.simulatedTime += 60_000;
    fx.httpConfig = {
      status: 200,
      headers: { etag: '"etag-bad-body"' },
      body: { unexpected_field: true },
    };

    await observer.tick();
    state = observer.getPollState(PR_PROJECT_ID, "run-1");
    expect(state?.consecutiveFailures).toBe(2);
    expect(state?.firstFailureAt).toBe(firstFailureAt);
    expect(state?.etag).toBeUndefined();

    fx.simulatedTime += 119_999;
    fx.httpConfig = { ...fx.httpConfig, body: '{"brokenJson"' };
    await observer.tick();
    expect(fx.httpRequests).toHaveLength(2);

    fx.simulatedTime += 1;
    await observer.tick();
    expect(fx.httpRequests).toHaveLength(3);
    expect(state?.consecutiveFailures).toBe(3);
    expect(state?.firstFailureAt).toBe(firstFailureAt);
    expect(state?.githubBackoffUntil).toBe(fx.simulatedTime + 240_000);
    expect(state?.etag).toBeUndefined();
    expect(fx.invokerCalls).toHaveLength(0);
  });
});
