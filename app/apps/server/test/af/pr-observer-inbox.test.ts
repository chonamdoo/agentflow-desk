import type { InboxItem } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getMergedInboxCounts, getMergedInboxItem, listMergedInbox } from "../../src/af/inbox";
import { AfPrObserver, getPrUnreachableInboxItems } from "../../src/af/pr-observer";
import type { AfCall, AfResult } from "../../src/af/routes-table";
import {
  createPrObserverFixture,
  PR_PROJECT_ID,
  type PrObserverFixture,
} from "./pr-observer-fixture";

describe("M2 C18 AfPrObserver outage inbox and backoff separation", () => {
  let fx: PrObserverFixture;

  beforeEach(() => {
    fx = createPrObserverFixture();
  });

  afterEach(() => {
    fx.close();
  });

  it("recovers on the next poll when an outage timer cannot read its projection", async () => {
    vi.useFakeTimers({
      toFake: ["Date", "setTimeout", "clearTimeout", "setInterval", "clearInterval"],
    });
    vi.setSystemTime(fx.simulatedTime);
    fx.commitBoard("PR_OPEN");
    fx.httpConfig = { status: 503 };
    const log = vi.fn();
    const raised = vi.fn();
    const observer = new AfPrObserver(
      { invoker: fx.fakeAf, db: fx.projDb, fetch: fx.fakeFetch, log, onInboxRaise: raised },
      { unreachableThresholdMs: 1_000 },
    );
    observer.start();
    try {
      await observer.tick();
      expect(fx.httpRequests).toHaveLength(1);
      expect(observer.getPollState(PR_PROJECT_ID, "run-1")?.consecutiveFailures).toBe(1);
      const getCard = vi.spyOn(fx.projDb, "getCard").mockImplementationOnce(() => {
        throw Object.assign(new Error("projection read denied"), { code: "EACCES" });
      });
      await vi.advanceTimersByTimeAsync(1_001);
      expect(getCard).toHaveBeenCalledExactlyOnceWith(PR_PROJECT_ID, "c1");
      expect(log).toHaveBeenCalledWith(expect.stringContaining("projection read denied"));
      expect(raised).not.toHaveBeenCalled();

      await observer.tick();
      expect(raised).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ id: `af:${PR_PROJECT_ID}:c1:run-1:pr_unreachable` }),
      );
      fx.httpConfig = { status: 200, body: { number: 42, state: "open", merged: false } };
      await vi.advanceTimersByTimeAsync(58_999);
      expect(fx.httpRequests).toHaveLength(2);
      expect(getPrUnreachableInboxItems(observer, fx.projDb)).toEqual([]);
      expect(raised).toHaveBeenCalledTimes(1);
    } finally {
      await observer.stop();
    }
  });

  it("exponential backoff step by step and independent 10m threshold", async () => {
    fx.commitBoard("PR_OPEN", { merged: false, url: "https://github.com/acme/widgets/pull/42" });

    const raisedInboxItems: InboxItem[] = [];
    fx.httpConfig = {
      status: 500,
      statusText: "Internal Server Error",
      body: { message: "Server down" },
    };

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

    await observer.tick();
    expect(fx.httpRequests).toHaveLength(1);
    let state = observer.getPollState(PR_PROJECT_ID, "run-1");
    expect(state?.consecutiveFailures).toBe(1);
    expect(state?.firstFailureAt).toBe(fx.simulatedTime);
    expect(state?.githubBackoffUntil).toBe(fx.simulatedTime + 60_000);
    expect(raisedInboxItems).toHaveLength(0);

    fx.simulatedTime += 59_999;
    await observer.tick();
    expect(fx.httpRequests).toHaveLength(1);

    fx.simulatedTime += 1;
    await observer.tick();
    expect(fx.httpRequests).toHaveLength(2);
    state = observer.getPollState(PR_PROJECT_ID, "run-1");
    expect(state?.consecutiveFailures).toBe(2);
    expect(state?.githubBackoffUntil).toBe(fx.simulatedTime + 120_000);
    expect(raisedInboxItems).toHaveLength(0);

    fx.simulatedTime += 119_999;
    await observer.tick();
    expect(fx.httpRequests).toHaveLength(2);

    fx.simulatedTime += 1;
    await observer.tick();
    expect(fx.httpRequests).toHaveLength(3);
    state = observer.getPollState(PR_PROJECT_ID, "run-1");
    expect(state?.consecutiveFailures).toBe(3);
    expect(state?.githubBackoffUntil).toBe(fx.simulatedTime + 240_000);
    expect(raisedInboxItems).toHaveLength(0);

    fx.simulatedTime += 239_999;
    await observer.tick();
    expect(fx.httpRequests).toHaveLength(3);

    fx.simulatedTime += 1;
    await observer.tick();
    expect(fx.httpRequests).toHaveLength(4);
    state = observer.getPollState(PR_PROJECT_ID, "run-1");
    expect(state?.consecutiveFailures).toBe(4);
    expect(state?.githubBackoffUntil).toBe(fx.simulatedTime + 480_000);
    expect(raisedInboxItems).toHaveLength(0);

    fx.simulatedTime += 180_000;
    expect(getPrUnreachableInboxItems(observer, fx.projDb)).toEqual([]);
    fx.simulatedTime += 1;
    expect(getPrUnreachableInboxItems(observer, fx.projDb)).toHaveLength(1);
    await observer.tick();
    expect(fx.httpRequests).toHaveLength(4);
    expect(raisedInboxItems).toHaveLength(1);
    expect(raisedInboxItems[0]?.id).toBe(`af:${PR_PROJECT_ID}:c1:run-1:pr_unreachable`);
    expect(raisedInboxItems[0]?.notify).toBe("failure");
    expect(raisedInboxItems[0]?.title).toContain("PR unreachable");

    const queryItems = getPrUnreachableInboxItems(observer, fx.projDb, fx.simulatedTime);
    expect(queryItems).toHaveLength(1);
    expect(queryItems[0]?.id).toBe(`af:${PR_PROJECT_ID}:c1:run-1:pr_unreachable`);

    const mockServices = {
      inbox: {
        list: () => [],
        counts: () => ({ open: 0, byProject: {}, byKind: {} }),
        find: () => undefined,
      },
      prObserver: observer,
      projectionDb: fx.projDb,
      paths: { home: fx.tempDir },
    } as unknown as Parameters<typeof listMergedInbox>[0];

    const mergedList = listMergedInbox(mockServices);
    expect(mergedList).toHaveLength(1);
    expect(mergedList[0]?.id).toBe(`af:${PR_PROJECT_ID}:c1:run-1:pr_unreachable`);

    const counts = getMergedInboxCounts(mockServices);
    expect(counts.open).toBe(1);
    expect(counts.byProject[PR_PROJECT_ID]).toBe(1);

    const singleItem = getMergedInboxItem(
      mockServices,
      `af:${PR_PROJECT_ID}:c1:run-1:pr_unreachable`,
    );
    expect(singleItem?.id).toBe(`af:${PR_PROJECT_ID}:c1:run-1:pr_unreachable`);

    fx.simulatedTime += 299_998;
    await observer.tick();
    expect(fx.httpRequests).toHaveLength(4);

    fx.simulatedTime += 1;
    fx.httpConfig = {
      status: 200,
      headers: { etag: '"etag-ok"' },
      body: { number: 42, state: "open", merged: false },
    };

    await observer.tick();
    expect(fx.httpRequests).toHaveLength(5);
    state = observer.getPollState(PR_PROJECT_ID, "run-1");
    expect(state?.consecutiveFailures).toBe(0);
    expect(state?.firstFailureAt).toBeUndefined();

    const recoveredItems = getPrUnreachableInboxItems(observer, fx.projDb, fx.simulatedTime);
    expect(recoveredItems).toHaveLength(0);
  });

  it("keeps PR unreachable clear across >10m of af merge --observed failures while retrying on 304", async () => {
    fx.commitBoard("PR_OPEN");
    const raisedInboxItems: InboxItem[] = [];
    const inboxChanges = vi.fn();
    const failures: AfResult[] = [
      { code: 3, stdout: "", stderr: "busy", timedOut: false },
      { code: 1, stdout: "", stderr: "failed", timedOut: false },
      { code: 0, stdout: "", stderr: "", timedOut: true },
      { code: 3, stdout: "", stderr: "busy", timedOut: false },
    ];
    const afWithRetries = async (call: AfCall): Promise<AfResult> => {
      const result = await fx.fakeAf(call);
      return failures[fx.invokerCalls.length - 1] ?? result;
    };
    const observer = new AfPrObserver(
      {
        invoker: afWithRetries,
        db: fx.projDb,
        fetch: fx.fakeFetch,
        onInboxRaise: (item) => raisedInboxItems.push(item),
        onInboxChange: inboxChanges,
      },
      { now: () => fx.simulatedTime, pollIntervalMs: 60_000, unreachableThresholdMs: 600_000 },
    );

    fx.httpConfig = { headers: { etag: '"open"' } };
    await observer.tick();

    fx.simulatedTime += 60_000;
    const firstMergeFailureAt = fx.simulatedTime;
    fx.httpConfig = { handler: fx.mergedPrResponse };
    expect((await observer.tick()).mergedCards).toEqual([]);
    expect(fx.invokerCalls).toHaveLength(1);

    for (const delayMs of [60_000, 120_000, 240_000]) {
      fx.simulatedTime += delayMs;
      expect((await observer.tick()).mergedCards).toEqual([]);
    }
    expect(fx.invokerCalls).toHaveLength(4);

    fx.simulatedTime += 420_000;
    expect(fx.simulatedTime - firstMergeFailureAt).toBeGreaterThan(600_000);
    await observer.tick();
    expect(fx.httpRequests.at(-1)?.headers.get("if-none-match")).toBe('"merged-etag"');
    expect(fx.invokerCalls).toHaveLength(4);
    expect(getPrUnreachableInboxItems(observer, fx.projDb)).toEqual([]);
    expect(raisedInboxItems).toHaveLength(0);
    expect(inboxChanges).not.toHaveBeenCalled();
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")).toMatchObject({
      observedMergePending: true,
      etag: '"merged-etag"',
      consecutiveFailures: 0,
    });
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")?.firstFailureAt).toBeUndefined();

    fx.simulatedTime += 60_000;
    expect((await observer.tick()).mergedCards).toEqual([`${PR_PROJECT_ID}:run-1`]);
    expect(fx.invokerCalls).toHaveLength(5);
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")).toMatchObject({
      observedMergePending: false,
      etag: '"merged-etag"',
      consecutiveFailures: 0,
    });
    expect(getPrUnreachableInboxItems(observer, fx.projDb)).toEqual([]);
  });

  it("starts the GitHub outage clock on schedule during a 16 minute af retry backoff", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(fx.simulatedTime);
    fx.commitBoard("PR_OPEN");
    const onInboxRaise = vi.fn();
    const failingAf = async (call: AfCall): Promise<AfResult> => ({
      ...(await fx.fakeAf(call)),
      code: 3,
    });
    const observer = new AfPrObserver({
      invoker: failingAf,
      db: fx.projDb,
      fetch: fx.fakeFetch,
      onInboxRaise,
    });

    fx.httpConfig = { handler: fx.mergedPrResponse };
    observer.start();
    try {
      await observer.tick();
      await vi.advanceTimersByTimeAsync(15 * 60_000);
      expect(fx.invokerCalls).toHaveLength(5);
      const readsBeforeOutage = fx.httpRequests.length;
      const lastAfFailureAt = Date.now();

      fx.httpConfig = { status: 503 };
      await vi.advanceTimersByTimeAsync(59_999);
      expect(fx.httpRequests).toHaveLength(readsBeforeOutage);
      await vi.advanceTimersByTimeAsync(1);
      const firstFailureAt = Date.now();
      expect(firstFailureAt).toBe(lastAfFailureAt + 60_000);
      expect(fx.httpRequests).toHaveLength(readsBeforeOutage + 1);
      expect(readsBeforeOutage).toBe(16);
      expect(observer.getPollState(PR_PROJECT_ID, "run-1")).toMatchObject({
        afBackoffUntil: lastAfFailureAt + 16 * 60_000,
        afConsecutiveFailures: 5,
        firstFailureAt,
        lastError: expect.stringContaining("503"),
      });

      await vi.advanceTimersByTimeAsync(600_000);
      expect(onInboxRaise).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1);
      expect(onInboxRaise).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ title: "PR unreachable: PR Feature Card" }),
      );
      expect(getPrUnreachableInboxItems(observer, fx.projDb)).toHaveLength(1);
      expect(fx.httpRequests).toHaveLength(readsBeforeOutage + 4);
      expect(fx.invokerCalls).toHaveLength(5);
    } finally {
      await observer.stop();
    }
  });

  it("clears PR unreachable immediately when GitHub recovers with a merged PR even if af merge fails", async () => {
    fx.commitBoard("PR_OPEN");
    const inboxChanges = vi.fn();
    let mergeCalls = 0;
    const failingThenPassingAf = async (call: AfCall): Promise<AfResult> => {
      const result = await fx.fakeAf(call);
      mergeCalls += 1;
      return mergeCalls === 1 ? { ...result, code: 3 } : result;
    };
    const observer = new AfPrObserver(
      {
        invoker: failingThenPassingAf,
        db: fx.projDb,
        fetch: fx.fakeFetch,
        onInboxChange: inboxChanges,
      },
      { now: () => fx.simulatedTime, pollIntervalMs: 60_000, unreachableThresholdMs: 600_000 },
    );

    fx.httpConfig = { status: 503 };
    for (const at of [0, 60_000, 180_000, 420_000]) {
      fx.simulatedTime = 1_700_000_000_000 + at;
      await observer.tick();
    }
    fx.simulatedTime = 1_700_000_600_001;
    await observer.tick();
    expect(getPrUnreachableInboxItems(observer, fx.projDb)).toHaveLength(1);
    expect(inboxChanges).toHaveBeenCalledTimes(1);

    fx.simulatedTime = 1_700_000_900_000;
    fx.httpConfig = { handler: fx.mergedPrResponse };
    expect((await observer.tick()).mergedCards).toEqual([]);
    expect(fx.invokerCalls).toHaveLength(1);
    expect(getPrUnreachableInboxItems(observer, fx.projDb)).toEqual([]);
    expect(inboxChanges).toHaveBeenCalledTimes(2);
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")).toMatchObject({
      observedMergePending: true,
      consecutiveFailures: 0,
    });
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")?.firstFailureAt).toBeUndefined();

    fx.simulatedTime += 60_000;
    expect((await observer.tick()).mergedCards).toEqual([`${PR_PROJECT_ID}:run-1`]);
    expect(fx.invokerCalls).toHaveLength(2);
    expect(fx.httpRequests.at(-1)?.headers.get("if-none-match")).toBe('"merged-etag"');
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")?.etag).toBe('"merged-etag"');
  });
});
