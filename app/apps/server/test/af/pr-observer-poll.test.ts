import { existsSync, openSync, rmSync, symlinkSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AfPrObserver } from "../../src/af/pr-observer";
import { projectionSnapshot } from "../../src/af/projection-snapshot";
import type { AfResult } from "../../src/af/routes-table";
import { startInProcessServer } from "../support/in-process-server";
import {
  createPrObserverFixture,
  PR_PROJECT_ID,
  PR_PROJECT_PATH,
  PR_SERVER_TOKEN,
  type PrObserverFixture,
} from "./pr-observer-fixture";

vi.mock("node:fs", { spy: true });

describe("M2 C18 AfPrObserver polling and merge route", () => {
  let fx: PrObserverFixture;

  beforeEach(() => {
    fx = createPrObserverFixture();
  });

  afterEach(() => {
    fx.close();
  });

  it("merge button sends expected sha", async () => {
    fx.commitBoard("READY_TO_MERGE", {
      merged: false,
      sha: "commit-sha-456",
      url: "https://github.com/acme/widgets/pull/42",
    });

    const srv = await startInProcessServer({
      port: 0,
      dataDir: fx.tempDir,
      token: PR_SERVER_TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      github: { sync: false },
      invoker: fx.startupInvoker({
        board: () => projectionSnapshot(fx.projDb, () => {}),
        once: true,
      }),
      projectionDb: fx.projDb,
    });

    try {
      const post = (op: string, body: unknown, authenticated = true) =>
        srv.request(`/api/af/${op}`, {
          method: "POST",
          headers: {
            ...(authenticated ? { authorization: `Bearer ${PR_SERVER_TOKEN}` } : {}),
            "content-type": "application/json",
          },
          body: JSON.stringify(body),
        });

      const target = { project: PR_PROJECT_ID, run: "run-1" };
      const valid = { ...target, expect: "commit-sha-456" };
      expect((await post("merge", valid, false)).status).toBe(401);
      expect((await post("unknown-op", { project: PR_PROJECT_ID })).status).toBe(404);
      expect((await post("start", { project: PR_PROJECT_ID })).status).toBe(400);
      expect(fx.invokerCalls).toHaveLength(0);

      for (const payload of [
        target,
        { ...target, sha: "abc123" },
        { ...target, expect: "commit-sha-456", sha: "abc123" },
        { ...target, expect: "--malicious-flag" },
        { ...target, sha: "--malicious-flag" },
        { ...target, project: "--all", expect: "commit-sha-456" },
        { ...target, run: "--observed", expect: "commit-sha-456" },
        { ...target, expect: "commit-sha-456", observed: true },
      ]) {
        const res = await post("merge", payload);
        expect(res.status).toBe(400);
        expect(await res.json()).toMatchObject({ error: { code: "bad_request" } });
        expect(fx.invokerCalls).toHaveLength(0);
      }

      const res = await post("merge", valid);
      expect(res.status).toBe(200);
      expect(await res.json()).toEqual({ code: 0, stdout: "", stderr: "", timedOut: false });
      expect(fx.invokerCalls).toEqual([
        {
          argv: ["merge", "--run", "run-1", "--expect", "commit-sha-456"],
          cwd: PR_PROJECT_PATH,
          kind: "write",
          human: true,
          timeoutMs: 60_000,
        },
      ]);
    } finally {
      await srv.close();
    }
  });

  it("observe calls af merge observed", async () => {
    fx.commitBoard("PR_OPEN", { merged: false, url: "https://github.com/acme/widgets/pull/42" });

    fx.httpConfig = {
      status: 200,
      headers: { etag: '"etag-init-123"' },
      body: { number: 42, state: "closed", merged: true },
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

    const firstTick = await observer.tick();
    expect(firstTick.polledCards).toEqual([`${PR_PROJECT_ID}:run-1`]);
    expect(firstTick.mergedCards).toEqual([`${PR_PROJECT_ID}:run-1`]);
    expect(fx.httpRequests.map((request) => request.url)).toEqual([
      "https://api.github.com/repos/acme/widgets/pulls/42",
    ]);
    expect(fx.httpRequests[0]?.headers.get("if-none-match")).toBeNull();
    expect(fx.httpRequests[0]?.redirect).toBe("error");

    expect(fx.invokerCalls).toHaveLength(1);
    expect(fx.invokerCalls[0]).toEqual({
      argv: ["merge", "--run", "run-1", "--observed"],
      cwd: PR_PROJECT_PATH,
      kind: "write",
      human: false,
      timeoutMs: 60_000,
      signal: expect.any(AbortSignal),
    });

    const state = observer.getPollState(PR_PROJECT_ID, "run-1");
    expect(state?.etag).toBe('"etag-init-123"');

    fx.simulatedTime += 60_000;
    fx.httpConfig = {
      status: 304,
      headers: { etag: '"etag-init-123"' },
    };

    const secondTick = await observer.tick();
    expect(secondTick.polledCards).toEqual([`${PR_PROJECT_ID}:run-1`]);
    expect(secondTick.mergedCards).toEqual([]);
    expect(fx.invokerCalls).toHaveLength(1);

    expect(fx.httpRequests).toHaveLength(2);
    expect(fx.httpRequests[1]?.headers.get("if-none-match")).toBe('"etag-init-123"');
  });

  it.each(["removed", "unreadable", "sqlite-open-error"])(
    "observer has no state: rebuilds when the projection is %s",
    async (mode) => {
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
      fx.projDb.applySnapshot(fx.boardSnapshot("MERGED", { merged: true }));
      let allowBoard = true;
      const boardInvoker = fx.startupInvoker({
        board: () => (allowBoard ? fx.boardSnapshot("PR_OPEN") : null),
        recordStatus: true,
      });

      const previous = await fx.startObservedServer(undefined, boardInvoker);
      await previous.close();
      expect(existsSync(previous.paths.db)).toBe(true);
      expect(existsSync(fx.projDbPath)).toBe(true);
      fx.projDb.close();
      rmSync(previous.paths.db);
      expect(existsSync(previous.paths.db)).toBe(false);
      const open = vi.mocked(openSync);
      let permissionDenied = false;
      if (mode === "unreadable") {
        const actual = await vi.importActual<typeof import("node:fs")>("node:fs");
        open.mockImplementation((path, flags, mode) => {
          if (path === fx.projDbPath && flags === "r" && !permissionDenied) {
            permissionDenied = true;
            throw Object.assign(new Error("permission denied"), { code: "EACCES" });
          }
          return actual.openSync(path, flags, mode);
        });
      } else if (mode === "sqlite-open-error") {
        symlinkSync(join(fx.tempDir, "missing"), `${fx.projDbPath}-shm`);
      } else {
        rmSync(fx.projDbPath);
        expect(existsSync(fx.projDbPath)).toBe(false);
      }

      fx.httpConfig = {
        status: 200,
        headers: { etag: '"etag-state-test"' },
        body: { number: 42, state: "closed", merged: true },
      };

      allowBoard = false;
      fx.invokerCalls.length = 0;
      const fresh = await fx.startObservedServer(undefined, boardInvoker).finally(() => {
        if (mode === "unreadable") open.mockRestore();
      });
      try {
        expect(existsSync(fresh.paths.db)).toBe(true);
        expect(permissionDenied).toBe(mode === "unreadable");
        const projection = fresh.services.projectionDb;
        expect(projection.getStats().rebuiltOnOpen).toBe(mode !== "removed");
        expect(projection.getCards()).toEqual([]);
        expect(fx.httpRequests).toHaveLength(0);
        allowBoard = true;
        fx.invokerCalls.length = 0;
        await vi.advanceTimersByTimeAsync(60_000);
        expect(fx.invokerCalls.map((call) => call.argv)).toContainEqual([
          "status",
          "--all",
          "--board",
        ]);
        expect(fx.invokerCalls.map((call) => call.argv)).toContainEqual([
          "merge",
          "--run",
          "run-1",
          "--observed",
        ]);
        expect(fx.invokerCalls.find((call) => call.argv[0] === "merge")).toMatchObject({
          cwd: PR_PROJECT_PATH,
          kind: "write",
          human: false,
        });
        expect(fresh.services.projectionDb.getCard(PR_PROJECT_ID, "c1")?.card_state).toBe(
          "PR_OPEN",
        );
        expect(fx.httpRequests.map((request) => request.headers.get("authorization"))).toEqual([
          null,
        ]);
      } finally {
        await fresh.close();
      }
    },
  );

  it("uses the existing GitHub auth lookup for private PRs at server startup", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    fx.httpConfig = {
      handler: ({ headers }) =>
        headers.get("authorization") === "token test-private-token"
          ? Response.json({ number: 42, state: "closed", merged: true })
          : new Response(null, { status: 404 }),
    };

    const server = await fx.startObservedServer(
      "test-private-token",
      fx.startupInvoker({
        board: () => fx.boardSnapshot("PR_OPEN"),
        recordStatus: true,
      }),
    );

    try {
      await vi.advanceTimersByTimeAsync(59_999);
      expect(fx.httpRequests).toHaveLength(0);
      await vi.advanceTimersByTimeAsync(1);
      expect(fx.httpRequests.map((request) => request.headers.get("authorization"))).toEqual([
        "token test-private-token",
      ]);
      expect(fx.invokerCalls.map((call) => call.argv)).toContainEqual([
        "status",
        "--all",
        "--board",
      ]);
      expect(fx.invokerCalls.filter((call) => call.argv[0] === "merge").map((c) => c.argv)).toEqual(
        [["merge", "--run", "run-1", "--observed"]],
      );
    } finally {
      await server.close();
    }
  });

  it("polls on consecutive 60 second ticks even when board refresh timing varies", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    fx.commitBoard("PR_OPEN");
    const observer = new AfPrObserver(
      { invoker: fx.fakeAf, db: fx.projDb, fetch: fx.fakeFetch },
      { now: () => fx.simulatedTime },
    );

    observer.start();
    try {
      await vi.advanceTimersByTimeAsync(60_000);
      expect(fx.httpRequests).toHaveLength(1);
      fx.simulatedTime += 59_999;
      await vi.advanceTimersByTimeAsync(60_000);
      expect(fx.httpRequests).toHaveLength(2);
    } finally {
      await observer.stop();
    }
  });

  it("retries with refreshed GitHub credentials after a 401", async () => {
    vi.useFakeTimers({ toFake: ["Date", "setInterval", "clearInterval"] });
    vi.setSystemTime(fx.simulatedTime);
    let token = "test-expired-token";
    fx.httpConfig = {
      handler: ({ headers }) =>
        headers.get("authorization") === "token test-renewed-token"
          ? Response.json({ number: 42, state: "closed", merged: true })
          : new Response(null, { status: 401 }),
    };
    const server = await fx.startObservedServer(
      () => token,
      fx.startupInvoker({
        board: () => fx.boardSnapshot("PR_OPEN"),
        recordStatus: true,
      }),
    );

    try {
      await vi.advanceTimersByTimeAsync(60_000);
      expect(fx.invokerCalls.some((call) => call.argv[0] === "status")).toBe(true);
      expect(fx.invokerCalls.filter((call) => call.argv[0] === "merge")).toEqual([]);
      token = "test-renewed-token";
      await vi.advanceTimersByTimeAsync(60_000);
      expect(fx.httpRequests.map((request) => request.headers.get("authorization"))).toEqual([
        "token test-expired-token",
        "token test-renewed-token",
      ]);
      expect(fx.invokerCalls.filter((call) => call.argv[0] === "merge").map((c) => c.argv)).toEqual(
        [["merge", "--run", "run-1", "--observed"]],
      );
    } finally {
      await server.close();
    }
  });

  it("continues polling GitHub while an observed merge is in flight at the next poll", async () => {
    fx.commitBoard("PR_OPEN");
    fx.httpConfig = { handler: fx.mergedPrResponse };
    const invoked = Promise.withResolvers<void>();
    const afResult = Promise.withResolvers<AfResult>();
    const invoker = vi.fn(() => {
      invoked.resolve();
      return afResult.promise;
    });
    const observer = new AfPrObserver(
      { invoker, db: fx.projDb, fetch: fx.fakeFetch },
      { now: () => fx.simulatedTime },
    );
    const firstTick = observer.tick();
    await invoked.promise;

    try {
      fx.simulatedTime += 60_000;
      await observer.tick();
      expect(fx.httpRequests).toHaveLength(2);
      expect(invoker).toHaveBeenCalledTimes(1);

      fx.httpConfig = { status: 503 };
      fx.simulatedTime += 60_000;
      await observer.tick();
      expect(fx.httpRequests).toHaveLength(3);
      expect(observer.getPollState(PR_PROJECT_ID, "run-1")?.firstFailureAt).toBe(fx.simulatedTime);
      expect(invoker).toHaveBeenCalledTimes(1);
    } finally {
      afResult.resolve({ code: 0, stdout: "", stderr: "", timedOut: true });
      await firstTick;
    }
  });

  it("cleans up tracked states when card leaves PR_OPEN", async () => {
    fx.commitBoard("PR_OPEN");
    const observer = new AfPrObserver({ invoker: fx.fakeAf, db: fx.projDb, fetch: fx.fakeFetch });

    await observer.tick();
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")).toBeDefined();

    fx.commitBoard("MERGED", { merged: true });
    await observer.tick();
    expect(observer.getPollState(PR_PROJECT_ID, "run-1")).toBeUndefined();
    expect(fx.httpRequests).toHaveLength(1);
    expect(fx.invokerCalls).toHaveLength(0);
  });
});
