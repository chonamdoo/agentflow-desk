import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AfPrObserver } from "../../src/af/pr-observer";
import type { AfCall, AfResult } from "../../src/af/routes-table";
import { afRoutes } from "../../src/routes/af";
import {
  createPrObserverFixture,
  PR_PROJECT_ID,
  PR_PROJECT_PATH,
  type PrObserverFixture,
} from "./pr-observer-fixture";

describe("AfPrObserver merge refusal and manual merge invalidation", () => {
  let fx: PrObserverFixture;

  beforeEach(() => {
    fx = createPrObserverFixture();
  });

  afterEach(() => {
    fx.close();
  });

  it("clears ETag and notifies UI immediately when af merge --observed exits with code 2", async () => {
    fx.commitBoard("PR_OPEN");
    const inboxChanges: number[] = [];
    const boardRefreshes: number[] = [];

    const refusingAf = async (call: AfCall): Promise<AfResult> => {
      const base = await fx.fakeAf(call);
      boardRefreshes.length = 0;
      return {
        ...base,
        code: 2,
        stderr: JSON.stringify({ error: "sha_mismatch" }),
        timedOut: false,
      };
    };

    const observer = new AfPrObserver(
      {
        invoker: refusingAf,
        db: fx.projDb,
        fetch: fx.fakeFetch,
        onInboxChange: () => inboxChanges.push(fx.simulatedTime),
        refreshBoard: async () => {
          boardRefreshes.push(fx.simulatedTime);
        },
      },
      { now: () => fx.simulatedTime, pollIntervalMs: 60_000 },
    );

    fx.httpConfig = { handler: fx.mergedPrResponse };
    await observer.tick();

    expect(fx.invokerCalls).toHaveLength(1);
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")).toMatchObject({
      etag: undefined,
      mergedEtag: null,
      observedMergePending: false,
      afConsecutiveFailures: 0,
      afBackoffUntil: undefined,
    });
    expect(inboxChanges).toHaveLength(1);
    expect(boardRefreshes).toHaveLength(1);

    fx.simulatedTime += 60_000;
    fx.httpConfig = {
      status: 200,
      headers: { etag: '"fresh-etag"' },
      body: { number: 42, state: "open", merged: false },
    };
    await observer.tick();
    expect(fx.httpRequests[1]?.headers.get("if-none-match")).toBeNull();
  });

  it("invalidates cached PR ETag and emits inbox change on failed manual merge route", async () => {
    fx.commitBoard("PR_OPEN");
    const inboxChanges = vi.fn();
    const observer = new AfPrObserver(
      {
        invoker: fx.fakeAf,
        db: fx.projDb,
        fetch: fx.fakeFetch,
        onInboxChange: inboxChanges,
      },
      { now: () => fx.simulatedTime, pollIntervalMs: 60_000 },
    );

    fx.httpConfig = {
      status: 200,
      headers: { etag: '"cached-open-etag"' },
      body: { number: 42, state: "open", merged: false },
    };
    await observer.tick();
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")?.etag).toBe('"cached-open-etag"');

    const app = afRoutes({
      af: async () => ({
        code: 2,
        stdout: "",
        stderr: "merge_conflict",
        timedOut: false,
      }),
      projection: {
        isReady: () => true,
        getProjects: async () => [{ id: PR_PROJECT_ID, path: PR_PROJECT_PATH }],
        getRun: async () => null,
      },
      homeDir: PR_PROJECT_PATH,
      onAfterOp: (op, opCtx) => {
        if (
          op === "merge" &&
          opCtx &&
          (opCtx.code !== 0 || opCtx.timedOut) &&
          typeof opCtx.input.project === "string" &&
          typeof opCtx.input.run === "string"
        ) {
          observer.invalidatePr(opCtx.input.project, opCtx.input.run);
        }
      },
    });

    const res = await app.request("/af/merge", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ project: PR_PROJECT_ID, run: "run-1", expect: "head-sha-abc" }),
    });
    expect(res.status).toBe(200);
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")?.etag).toBeUndefined();
    expect(inboxChanges).toHaveBeenCalledTimes(1);

    fx.simulatedTime += 60_000;
    await observer.tick();
    expect(fx.httpRequests[1]?.headers.get("if-none-match")).toBeNull();
  });
});
