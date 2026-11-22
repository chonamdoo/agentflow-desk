import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { InboxItem } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getMergedInboxCounts, getMergedInboxItem, listMergedInbox } from "../../src/af/inbox";
import {
  AfPrObserver,
  getPrUnreachableInboxItems,
  resolvePrApiUrl,
} from "../../src/af/pr-observer";
import { type AfBoardAllSnapshot, ProjectionDb } from "../../src/af/projection-db";
import type { AfCall, AfResult } from "../../src/af/routes-table";
import type { Exec } from "../../src/services/exec";
import { startInProcessServer } from "../support/in-process-server";

interface FakeHttpRequest {
  url: string;
  method: string;
  headers: Headers;
  signal: AbortSignal | null | undefined;
  redirect: RequestInit["redirect"];
}

interface FakeGithubConfig {
  status?: number;
  statusText?: string;
  headers?: Record<string, string>;
  body?: unknown;
  handler?: (req: FakeHttpRequest) => Response | Promise<Response>;
}

function deferredPrBody(onRead: () => void, payload: Promise<unknown>): Response {
  const body = new ReadableStream<Uint8Array>(
    {
      async pull(controller) {
        onRead();
        const data = await payload;
        controller.enqueue(new TextEncoder().encode(JSON.stringify(data)));
        controller.close();
      },
    },
    { highWaterMark: 0 },
  );
  return new Response(body);
}

describe("M2 C18 AfPrObserver & merge route", () => {
  let tempDir: string;
  let projDbPath: string;
  let projDb: ProjectionDb;
  let invokerCalls: AfCall[];
  let httpRequests: FakeHttpRequest[];
  let httpConfig: FakeGithubConfig;
  let simulatedTime: number;

  const projectId = "proj-widget";
  const projectPath = "/tmp/af-repos/proj-widget";
  const localHost = "host-local-1";
  const serverToken = "s".repeat(64);

  function fakeFetch(
    input: Parameters<typeof fetch>[0],
    init?: Parameters<typeof fetch>[1],
  ): Promise<Response> {
    const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    const method = (init?.method ?? "GET").toUpperCase();
    const headers = new Headers(init?.headers);
    const req: FakeHttpRequest = {
      url,
      method,
      headers,
      signal: init?.signal,
      redirect: init?.redirect,
    };
    httpRequests.push(req);

    if (httpConfig.handler) {
      return Promise.resolve(httpConfig.handler(req));
    }

    const status = httpConfig.status ?? 200;
    const statusText = httpConfig.statusText ?? (status === 200 ? "OK" : "Error");
    const resHeaders = new Headers(httpConfig.headers);
    if (!resHeaders.has("content-type") && status !== 304) {
      resHeaders.set("content-type", "application/json");
    }

    if (status === 304) {
      return Promise.resolve(new Response(null, { status, statusText, headers: resHeaders }));
    }

    const bodyText =
      typeof httpConfig.body === "string"
        ? httpConfig.body
        : JSON.stringify(httpConfig.body ?? { merged: false, state: "open", number: 42 });
    return Promise.resolve(new Response(bodyText, { status, statusText, headers: resHeaders }));
  }

  function mergedPrResponse({ headers }: FakeHttpRequest): Response {
    const etag = '"merged-etag"';
    if (headers.get("if-none-match") === etag) {
      return new Response(null, { status: 304, headers: { etag } });
    }
    return Response.json({ number: 42, state: "closed", merged: true }, { headers: { etag } });
  }

  const fakeAf = async (call: AfCall): Promise<AfResult> => {
    invokerCalls.push(call);
    return { code: 0, stdout: "", stderr: "", timedOut: false };
  };

  function boardSnapshot(
    cardState: string,
    prState: { merged: boolean; sha?: string; url?: string } = { merged: false },
  ): AfBoardAllSnapshot {
    return {
      schema: "af-board/1",
      projects: [
        {
          id: projectId,
          path: projectPath,
          board: {
            schema: "af-board/1",
            cards: [
              {
                key: "c1",
                origin: "card:c1",
                title: "PR Feature Card",
                provider: "claude",
                host: localHost,
                request_id: "req-1",
                run: "run-1",
                card_state: cardState,
              },
            ],
            runs: [],
            prs: [
              {
                run: "run-1",
                sha: prState.sha ?? "head-sha-abc",
                url: prState.url ?? "https://github.com/acme/widgets/pull/42",
                merged: prState.merged,
              },
            ],
          },
        },
      ],
    };
  }

  function commitBoard(
    cardState: string,
    prState?: { merged: boolean; sha?: string; url?: string },
  ): void {
    projDb.applySnapshot(boardSnapshot(cardState, prState));
  }

  async function startObservedServer(
    token: string | undefined | (() => string),
    invoker: (call: AfCall) => Promise<AfResult>,
  ) {
    const exec: Exec = async (command, args) => {
      const value =
        command === "gh" && args.join(" ") === "auth token --hostname github.com"
          ? typeof token === "function"
            ? token()
            : token
          : undefined;
      return {
        code: value ? 0 : 1,
        stdout: value ?? "",
        stderr: "",
        notFound: false,
        timedOut: false,
        path: null,
      };
    };
    return startInProcessServer({
      port: 0,
      dataDir: tempDir,
      token: serverToken,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      github: { sync: false, fetch: fakeFetch },
      invoker,
      exec,
    });
  }

  beforeEach(() => {
    tempDir = mkdtempSync(join(tmpdir(), "af-c18-test-"));
    projDbPath = join(tempDir, "projection.db");
    projDb = new ProjectionDb(projDbPath);
    invokerCalls = [];
    httpRequests = [];
    httpConfig = {};
    simulatedTime = 1_700_000_000_000;
  });

  afterEach(() => {
    vi.useRealTimers();
    projDb.close();
    rmSync(tempDir, { recursive: true, force: true });
  });

  it("merge button sends expected sha", async () => {
    commitBoard("READY_TO_MERGE", {
      merged: false,
      sha: "commit-sha-456",
      url: "https://github.com/acme/widgets/pull/42",
    });

    const srv = await startInProcessServer({
      port: 0,
      dataDir: tempDir,
      token: serverToken,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      github: { sync: false },
      invoker: fakeAf,
      projectionDb: projDb,
    });

    try {
      const post = (op: string, body: unknown, authenticated = true) =>
        srv.request(`/api/af/${op}`, {
          method: "POST",
          headers: {
            ...(authenticated ? { authorization: `Bearer ${serverToken}` } : {}),
            "content-type": "application/json",
          },
          body: JSON.stringify(body),
        });

      const target = { project: projectId, run: "run-1" };
      const valid = { ...target, expect: "commit-sha-456" };
      expect((await post("merge", valid, false)).status).toBe(401);
      expect((await post("start", { project: projectId })).status).toBe(404);
      expect(invokerCalls).toHaveLength(0);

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
        expect(invokerCalls).toHaveLength(0);
      }

      const res = await post("merge", valid);
      expect(res.status).toBe(200);
      expect(await res.json()).toEqual({ code: 0, stdout: "", stderr: "", timedOut: false });
      expect(invokerCalls).toEqual([
        {
          argv: ["merge", "--run", "run-1", "--expect", "commit-sha-456"],
          cwd: projectPath,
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
    commitBoard("PR_OPEN", { merged: false, url: "https://github.com/acme/widgets/pull/42" });

    httpConfig = {
      status: 200,
      headers: { etag: '"etag-init-123"' },
      body: { number: 42, state: "closed", merged: true },
    };

    const observer = new AfPrObserver(
      {
        invoker: fakeAf,
        db: projDb,
        fetch: fakeFetch,
      },
      {
        now: () => simulatedTime,
        pollIntervalMs: 60_000,
      },
    );

    const firstTick = await observer.tick();
    expect(firstTick.polledCards).toEqual([`${projectId}:run-1`]);
    expect(firstTick.mergedCards).toEqual([`${projectId}:run-1`]);
    expect(httpRequests.map((request) => request.url)).toEqual([
      "https://api.github.com/repos/acme/widgets/pulls/42",
    ]);
    expect(httpRequests[0]?.headers.get("if-none-match")).toBeNull();
    expect(httpRequests[0]?.redirect).toBe("error");

    expect(invokerCalls).toHaveLength(1);
    expect(invokerCalls[0]).toEqual({
      argv: ["merge", "--run", "run-1", "--observed"],
      cwd: projectPath,
      kind: "write",
      human: false,
      timeoutMs: 60_000,
      signal: expect.any(AbortSignal),
    });

    const state = observer.getPollState(projectId, "run-1");
    expect(state?.etag).toBe('"etag-init-123"');

    simulatedTime += 60_000;
    httpConfig = {
      status: 304,
      headers: { etag: '"etag-init-123"' },
    };

    const secondTick = await observer.tick();
    expect(secondTick.polledCards).toEqual([`${projectId}:run-1`]);
    expect(secondTick.mergedCards).toEqual([]);
    expect(invokerCalls).toHaveLength(1);

    expect(httpRequests).toHaveLength(2);
    expect(httpRequests[1]?.headers.get("if-none-match")).toBe('"etag-init-123"');
  });

  it("uses ETag to receive 304 Not Modified without merging", async () => {
    commitBoard("PR_OPEN", { merged: false, url: "https://github.com/acme/widgets/pull/42" });

    httpConfig = {
      status: 200,
      headers: { etag: '"etag-round-1"' },
      body: { number: 42, state: "open", merged: false },
    };

    const observer = new AfPrObserver(
      {
        invoker: fakeAf,
        db: projDb,
        fetch: fakeFetch,
      },
      {
        now: () => simulatedTime,
        pollIntervalMs: 60_000,
      },
    );

    await observer.tick();
    expect(httpRequests).toHaveLength(1);
    expect(httpRequests[0]?.headers.get("if-none-match")).toBeNull();

    simulatedTime += 60_000;
    httpConfig = {
      status: 304,
      headers: { etag: '"etag-round-1"' },
    };

    await observer.tick();
    expect(httpRequests).toHaveLength(2);
    expect(httpRequests[1]?.headers.get("if-none-match")).toBe('"etag-round-1"');
    expect(invokerCalls).toHaveLength(0);
  });

  it("rate limit is wait not failure", async () => {
    const snapshot: AfBoardAllSnapshot = {
      schema: "af-board/1",
      projects: [
        {
          id: projectId,
          path: projectPath,
          board: {
            schema: "af-board/1",
            cards: [
              {
                key: "c1",
                origin: "card:c1",
                title: "Card 1",
                provider: "claude",
                host: localHost,
                request_id: "req-1",
                run: "run-1",
                card_state: "PR_OPEN",
              },
              {
                key: "c2",
                origin: "card:c2",
                title: "Card 2",
                provider: "claude",
                host: localHost,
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
    projDb.applySnapshot(snapshot);

    httpConfig = {
      status: 429,
      headers: {
        "retry-after": "120",
      },
      body: { message: "Too many requests" },
    };

    const raisedInboxItems: InboxItem[] = [];
    const observer = new AfPrObserver(
      {
        invoker: fakeAf,
        db: projDb,
        fetch: fakeFetch,
        onInboxRaise: (item) => raisedInboxItems.push(item),
      },
      {
        now: () => simulatedTime,
        pollIntervalMs: 60_000,
        unreachableThresholdMs: 600_000,
      },
    );

    const firstTick = await observer.tick();
    expect(firstTick.polledCards).toEqual([`${projectId}:run-1`, `${projectId}:run-2`]);
    expect(firstTick.backedOffCards).toEqual([]);

    const state1 = observer.getPollState(projectId, "run-1");
    const state2 = observer.getPollState(projectId, "run-2");
    expect(state1?.consecutiveFailures).toBe(0);
    expect(state1?.firstFailureAt).toBeUndefined();
    expect(invokerCalls).toHaveLength(0);
    expect(state1?.rateLimitedUntil).toBe(simulatedTime + 120_000);
    expect(state2?.rateLimitedUntil).toBe(simulatedTime + 120_000);
    expect(raisedInboxItems).toHaveLength(0);

    snapshot.projects[0]?.board.cards.push({
      key: "c3",
      origin: "card:c3",
      title: "Card 3",
      provider: "claude",
      host: localHost,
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
    projDb.applySnapshot(snapshot);

    simulatedTime += 60_000;
    const secondTick = await observer.tick();
    expect(secondTick.polledCards).toEqual([]);
    expect(secondTick.backedOffCards).toEqual([
      `${projectId}:run-1`,
      `${projectId}:run-2`,
      `${projectId}:run-3`,
    ]);
    expect(httpRequests).toHaveLength(2);

    simulatedTime += 59_999;
    await observer.tick();
    expect(httpRequests).toHaveLength(2);
    simulatedTime += 1;
    httpConfig.handler = ({ url }) =>
      Response.json({ number: Number(url.split("/").at(-1)), state: "open", merged: false });

    const thirdTick = await observer.tick();
    expect(thirdTick.polledCards).toEqual([
      `${projectId}:run-1`,
      `${projectId}:run-2`,
      `${projectId}:run-3`,
    ]);
    expect(httpRequests).toHaveLength(5);
    expect(invokerCalls).toHaveLength(0);
    expect(state1?.consecutiveFailures).toBe(0);
  });

  it("observer has no state", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    projDb.applySnapshot(boardSnapshot("MERGED", { merged: true }));
    const boardInvoker = async (call: AfCall): Promise<AfResult> => {
      const result = await fakeAf(call);
      return call.argv[0] === "status"
        ? { ...result, stdout: JSON.stringify(boardSnapshot("PR_OPEN")) }
        : result;
    };

    const previous = await startObservedServer(undefined, boardInvoker);
    await previous.close();
    expect(existsSync(previous.paths.db)).toBe(true);
    expect(existsSync(projDbPath)).toBe(true);
    projDb.close();
    rmSync(previous.paths.db);
    rmSync(projDbPath);
    expect(existsSync(previous.paths.db)).toBe(false);
    expect(existsSync(projDbPath)).toBe(false);

    httpConfig = {
      status: 200,
      headers: { etag: '"etag-state-test"' },
      body: { number: 42, state: "closed", merged: true },
    };

    const fresh = await startObservedServer(undefined, boardInvoker);
    try {
      expect(existsSync(fresh.paths.db)).toBe(true);
      expect(fresh.services.projectionDb.getCards()).toEqual([]);
      expect(httpRequests).toHaveLength(0);
      await vi.advanceTimersByTimeAsync(60_000);
      expect(invokerCalls.map((call) => call.argv)).toEqual([
        ["status", "--all", "--board"],
        ["merge", "--run", "run-1", "--observed"],
      ]);
      expect(invokerCalls[1]).toMatchObject({ cwd: projectPath, kind: "write", human: false });
      expect(fresh.services.projectionDb.getCard(projectId, "c1")?.card_state).toBe("PR_OPEN");
      expect(httpRequests.map((request) => request.headers.get("authorization"))).toEqual([null]);
    } finally {
      await fresh.close();
    }
  });

  it("uses the existing GitHub auth lookup for private PRs at server startup", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    httpConfig.handler = ({ headers }) =>
      headers.get("authorization") === "token test-private-token"
        ? Response.json({ number: 42, state: "closed", merged: true })
        : new Response(null, { status: 404 });

    const server = await startObservedServer("test-private-token", async (call) => {
      const result = await fakeAf(call);
      return call.argv[0] === "status"
        ? { ...result, stdout: JSON.stringify(boardSnapshot("PR_OPEN")) }
        : result;
    });

    try {
      await vi.advanceTimersByTimeAsync(59_999);
      expect(httpRequests).toHaveLength(0);
      await vi.advanceTimersByTimeAsync(1);
      expect(httpRequests.map((request) => request.headers.get("authorization"))).toEqual([
        "token test-private-token",
      ]);
      expect(invokerCalls.map((call) => call.argv)).toEqual([
        ["status", "--all", "--board"],
        ["merge", "--run", "run-1", "--observed"],
      ]);
    } finally {
      await server.close();
    }
  });

  it("polls on consecutive 60 second ticks even when board refresh timing varies", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    commitBoard("PR_OPEN");
    const observer = new AfPrObserver(
      { invoker: fakeAf, db: projDb, fetch: fakeFetch },
      { now: () => simulatedTime },
    );

    observer.start();
    try {
      await vi.advanceTimersByTimeAsync(60_000);
      expect(httpRequests).toHaveLength(1);
      simulatedTime += 59_999;
      await vi.advanceTimersByTimeAsync(60_000);
      expect(httpRequests).toHaveLength(2);
    } finally {
      await observer.stop();
    }
  });

  it("retries with refreshed GitHub credentials after a 401", async () => {
    vi.useFakeTimers({ toFake: ["Date", "setInterval", "clearInterval"] });
    vi.setSystemTime(simulatedTime);
    let token = "test-expired-token";
    httpConfig.handler = ({ headers }) =>
      headers.get("authorization") === "token test-renewed-token"
        ? Response.json({ number: 42, state: "closed", merged: true })
        : new Response(null, { status: 401 });
    const server = await startObservedServer(
      () => token,
      async (call) => {
        const result = await fakeAf(call);
        return call.argv[0] === "status"
          ? { ...result, stdout: JSON.stringify(boardSnapshot("PR_OPEN")) }
          : result;
      },
    );

    try {
      await vi.advanceTimersByTimeAsync(60_000);
      expect(invokerCalls.map((call) => call.argv[0])).toEqual(["status"]);
      token = "test-renewed-token";
      await vi.advanceTimersByTimeAsync(60_000);
      expect(httpRequests.map((request) => request.headers.get("authorization"))).toEqual([
        "token test-expired-token",
        "token test-renewed-token",
      ]);
      expect(invokerCalls.map((call) => call.argv[0])).toEqual(["status", "status", "merge"]);
    } finally {
      await server.close();
    }
  });

  it("exponential backoff step by step and independent 10m threshold", async () => {
    commitBoard("PR_OPEN", { merged: false, url: "https://github.com/acme/widgets/pull/42" });

    const raisedInboxItems: InboxItem[] = [];
    httpConfig = {
      status: 500,
      statusText: "Internal Server Error",
      body: { message: "Server down" },
    };

    const observer = new AfPrObserver(
      {
        invoker: fakeAf,
        db: projDb,
        fetch: fakeFetch,
        onInboxRaise: (item) => raisedInboxItems.push(item),
      },
      {
        now: () => simulatedTime,
        pollIntervalMs: 60_000,
        unreachableThresholdMs: 600_000,
      },
    );

    await observer.tick();
    expect(httpRequests).toHaveLength(1);
    let state = observer.getPollState(projectId, "run-1");
    expect(state?.consecutiveFailures).toBe(1);
    expect(state?.firstFailureAt).toBe(simulatedTime);
    expect(state?.githubBackoffUntil).toBe(simulatedTime + 60_000);
    expect(raisedInboxItems).toHaveLength(0);

    simulatedTime += 59_999;
    await observer.tick();
    expect(httpRequests).toHaveLength(1);

    simulatedTime += 1;
    await observer.tick();
    expect(httpRequests).toHaveLength(2);
    state = observer.getPollState(projectId, "run-1");
    expect(state?.consecutiveFailures).toBe(2);
    expect(state?.githubBackoffUntil).toBe(simulatedTime + 120_000);
    expect(raisedInboxItems).toHaveLength(0);

    simulatedTime += 119_999;
    await observer.tick();
    expect(httpRequests).toHaveLength(2);

    simulatedTime += 1;
    await observer.tick();
    expect(httpRequests).toHaveLength(3);
    state = observer.getPollState(projectId, "run-1");
    expect(state?.consecutiveFailures).toBe(3);
    expect(state?.githubBackoffUntil).toBe(simulatedTime + 240_000);
    expect(raisedInboxItems).toHaveLength(0);

    simulatedTime += 239_999;
    await observer.tick();
    expect(httpRequests).toHaveLength(3);

    simulatedTime += 1;
    await observer.tick();
    expect(httpRequests).toHaveLength(4);
    state = observer.getPollState(projectId, "run-1");
    expect(state?.consecutiveFailures).toBe(4);
    expect(state?.githubBackoffUntil).toBe(simulatedTime + 480_000);
    expect(raisedInboxItems).toHaveLength(0);

    simulatedTime += 180_000;
    expect(getPrUnreachableInboxItems(observer, projDb)).toEqual([]);
    simulatedTime += 1;
    expect(getPrUnreachableInboxItems(observer, projDb)).toHaveLength(1);
    await observer.tick();
    expect(httpRequests).toHaveLength(4);
    expect(raisedInboxItems).toHaveLength(1);
    expect(raisedInboxItems[0]?.id).toBe(`af:${projectId}:c1:run-1:pr_unreachable`);
    expect(raisedInboxItems[0]?.notify).toBe("failure");
    expect(raisedInboxItems[0]?.title).toContain("PR unreachable");

    const queryItems = getPrUnreachableInboxItems(observer, projDb, simulatedTime);
    expect(queryItems).toHaveLength(1);
    expect(queryItems[0]?.id).toBe(`af:${projectId}:c1:run-1:pr_unreachable`);

    const mockServices = {
      inbox: {
        list: () => [],
        counts: () => ({ open: 0, byProject: {}, byKind: {} }),
        find: () => undefined,
      },
      prObserver: observer,
      projectionDb: projDb,
      paths: { home: tempDir },
    } as unknown as Parameters<typeof listMergedInbox>[0];

    const mergedList = listMergedInbox(mockServices);
    expect(mergedList).toHaveLength(1);
    expect(mergedList[0]?.id).toBe(`af:${projectId}:c1:run-1:pr_unreachable`);

    const counts = getMergedInboxCounts(mockServices);
    expect(counts.open).toBe(1);
    expect(counts.byProject[projectId]).toBe(1);

    const singleItem = getMergedInboxItem(mockServices, `af:${projectId}:c1:run-1:pr_unreachable`);
    expect(singleItem?.id).toBe(`af:${projectId}:c1:run-1:pr_unreachable`);

    simulatedTime += 299_998;
    await observer.tick();
    expect(httpRequests).toHaveLength(4);

    simulatedTime += 1;
    httpConfig = {
      status: 200,
      headers: { etag: '"etag-ok"' },
      body: { number: 42, state: "open", merged: false },
    };

    await observer.tick();
    expect(httpRequests).toHaveLength(5);
    state = observer.getPollState(projectId, "run-1");
    expect(state?.consecutiveFailures).toBe(0);
    expect(state?.firstFailureAt).toBeUndefined();

    const recoveredItems = getPrUnreachableInboxItems(observer, projDb, simulatedTime);
    expect(recoveredItems).toHaveLength(0);
  });

  it.each([
    { code: 3, timedOut: false },
    { code: 1, timedOut: false },
    { code: 0, timedOut: true },
  ])(
    "af merge failure ($code, timeout=$timedOut) retries on a 304 for the verified merged ETag",
    async (failure) => {
      commitBoard("PR_OPEN");
      const failingAf = async (call: AfCall): Promise<AfResult> => {
        const result = await fakeAf(call);
        return invokerCalls.length === 1 ? { ...result, ...failure } : result;
      };
      const observer = new AfPrObserver(
        { invoker: failingAf, db: projDb, fetch: fakeFetch },
        { now: () => simulatedTime },
      );

      httpConfig.headers = { etag: '"open"' };
      await observer.tick();

      simulatedTime += 60_000;
      httpConfig = { handler: mergedPrResponse };
      expect((await observer.tick()).mergedCards).toEqual([]);
      expect(invokerCalls).toHaveLength(1);
      expect(observer.getPollState(projectId, "run-1")).toMatchObject({
        observedMergePending: true,
        etag: '"merged-etag"',
        mergedEtag: '"merged-etag"',
        consecutiveFailures: 0,
        afBackoffUntil: simulatedTime + 60_000,
      });
      expect(observer.getPollState(projectId, "run-1")?.firstFailureAt).toBeUndefined();

      simulatedTime += 59_999;
      await observer.tick();
      expect(httpRequests).toHaveLength(2);
      expect(invokerCalls).toHaveLength(1);
      simulatedTime += 1;

      expect((await observer.tick()).mergedCards).toEqual([`${projectId}:run-1`]);
      expect(invokerCalls).toHaveLength(2);
      expect(httpRequests[1]?.headers.get("if-none-match")).toBe('"open"');
      expect(httpRequests[2]?.headers.get("if-none-match")).toBe('"merged-etag"');
      expect(observer.getPollState(projectId, "run-1")).toMatchObject({
        etag: '"merged-etag"',
        consecutiveFailures: 0,
        observedMergePending: false,
      });
      expect(observer.getPollState(projectId, "run-1")?.firstFailureAt).toBeUndefined();
    },
  );

  it("does not confirm a merge on an open ETag or a 304 after a headerless merged response", async () => {
    commitBoard("PR_OPEN");
    const failingAf = async (call: AfCall): Promise<AfResult> => ({
      ...(await fakeAf(call)),
      code: 3,
    });
    const observer = new AfPrObserver(
      { invoker: failingAf, db: projDb, fetch: fakeFetch },
      { now: () => simulatedTime },
    );

    httpConfig = { headers: { etag: '"open"' } };
    await observer.tick();
    httpConfig = {
      handler: ({ headers }) => {
        expect(headers.get("if-none-match")).toBe('"open"');
        return new Response(null, { status: 304, headers: { etag: '"open"' } });
      },
    };
    simulatedTime += 60_000;
    expect((await observer.tick()).mergedCards).toEqual([]);
    expect(invokerCalls).toHaveLength(0);
    expect(observer.getPollState(projectId, "run-1")?.consecutiveFailures).toBe(0);

    httpConfig = { body: { number: 42, state: "closed", merged: true } };
    simulatedTime += 60_000;
    await observer.tick();
    expect(invokerCalls).toHaveLength(1);
    httpConfig = { status: 304 };
    simulatedTime += 60_000;
    expect((await observer.tick()).mergedCards).toEqual([]);
    expect(httpRequests[3]?.headers.get("if-none-match")).toBeNull();
    expect(invokerCalls).toHaveLength(1);
    expect(observer.getPollState(projectId, "run-1")).toMatchObject({
      observedMergePending: true,
      mergedEtag: null,
      consecutiveFailures: 1,
      lastError: expect.stringContaining("304"),
    });

    httpConfig = { handler: mergedPrResponse };
    simulatedTime += 60_000;
    await observer.tick();
    expect(httpRequests[4]?.headers.get("if-none-match")).toBeNull();
    expect(invokerCalls).toHaveLength(2);
    expect(observer.getPollState(projectId, "run-1")?.consecutiveFailures).toBe(0);
  });

  it("keeps PR unreachable clear across >10m of af merge --observed failures while retrying on 304", async () => {
    commitBoard("PR_OPEN");
    const raisedInboxItems: InboxItem[] = [];
    const inboxChanges = vi.fn();
    const failures: AfResult[] = [
      { code: 3, stdout: "", stderr: "busy", timedOut: false },
      { code: 1, stdout: "", stderr: "failed", timedOut: false },
      { code: 0, stdout: "", stderr: "", timedOut: true },
      { code: 3, stdout: "", stderr: "busy", timedOut: false },
    ];
    const afWithRetries = async (call: AfCall): Promise<AfResult> => {
      const result = await fakeAf(call);
      return failures[invokerCalls.length - 1] ?? result;
    };
    const observer = new AfPrObserver(
      {
        invoker: afWithRetries,
        db: projDb,
        fetch: fakeFetch,
        onInboxRaise: (item) => raisedInboxItems.push(item),
        onInboxChange: inboxChanges,
      },
      { now: () => simulatedTime, pollIntervalMs: 60_000, unreachableThresholdMs: 600_000 },
    );

    httpConfig.headers = { etag: '"open"' };
    await observer.tick();

    simulatedTime += 60_000;
    const firstMergeFailureAt = simulatedTime;
    httpConfig = { handler: mergedPrResponse };
    expect((await observer.tick()).mergedCards).toEqual([]);
    expect(invokerCalls).toHaveLength(1);

    for (const delayMs of [60_000, 120_000, 240_000]) {
      simulatedTime += delayMs;
      expect((await observer.tick()).mergedCards).toEqual([]);
    }
    expect(invokerCalls).toHaveLength(4);

    simulatedTime += 420_000;
    expect(simulatedTime - firstMergeFailureAt).toBeGreaterThan(600_000);
    await observer.tick();
    expect(httpRequests.at(-1)?.headers.get("if-none-match")).toBe('"merged-etag"');
    expect(invokerCalls).toHaveLength(4);
    expect(getPrUnreachableInboxItems(observer, projDb)).toEqual([]);
    expect(raisedInboxItems).toHaveLength(0);
    expect(inboxChanges).not.toHaveBeenCalled();
    expect(observer.getPollState(projectId, "run-1")).toMatchObject({
      observedMergePending: true,
      etag: '"merged-etag"',
      consecutiveFailures: 0,
    });
    expect(observer.getPollState(projectId, "run-1")?.firstFailureAt).toBeUndefined();

    simulatedTime += 60_000;
    expect((await observer.tick()).mergedCards).toEqual([`${projectId}:run-1`]);
    expect(invokerCalls).toHaveLength(5);
    expect(observer.getPollState(projectId, "run-1")).toMatchObject({
      observedMergePending: false,
      etag: '"merged-etag"',
      consecutiveFailures: 0,
    });
    expect(getPrUnreachableInboxItems(observer, projDb)).toEqual([]);
  });

  it("starts the GitHub outage clock on schedule during a 16 minute af retry backoff", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(simulatedTime);
    commitBoard("PR_OPEN");
    const onInboxRaise = vi.fn();
    const failingAf = async (call: AfCall): Promise<AfResult> => ({
      ...(await fakeAf(call)),
      code: 3,
    });
    const observer = new AfPrObserver({
      invoker: failingAf,
      db: projDb,
      fetch: fakeFetch,
      onInboxRaise,
    });

    httpConfig = { handler: mergedPrResponse };
    observer.start();
    try {
      await observer.tick();
      await vi.advanceTimersByTimeAsync(15 * 60_000);
      expect(invokerCalls).toHaveLength(5);
      const readsBeforeOutage = httpRequests.length;
      const lastAfFailureAt = Date.now();

      httpConfig = { status: 503 };
      await vi.advanceTimersByTimeAsync(59_999);
      expect(httpRequests).toHaveLength(readsBeforeOutage);
      await vi.advanceTimersByTimeAsync(1);
      const firstFailureAt = Date.now();
      expect(firstFailureAt).toBe(lastAfFailureAt + 60_000);
      expect(httpRequests).toHaveLength(readsBeforeOutage + 1);
      expect(readsBeforeOutage).toBe(16);
      expect(observer.getPollState(projectId, "run-1")).toMatchObject({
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
      expect(getPrUnreachableInboxItems(observer, projDb)).toHaveLength(1);
      expect(httpRequests).toHaveLength(readsBeforeOutage + 4);
      expect(invokerCalls).toHaveLength(5);
    } finally {
      await observer.stop();
    }
  });

  it("continues polling GitHub while an observed merge is in flight at the next poll", async () => {
    commitBoard("PR_OPEN");
    httpConfig = { handler: mergedPrResponse };
    const invoked = Promise.withResolvers<void>();
    const afResult = Promise.withResolvers<AfResult>();
    const invoker = vi.fn(() => {
      invoked.resolve();
      return afResult.promise;
    });
    const observer = new AfPrObserver(
      { invoker, db: projDb, fetch: fakeFetch },
      { now: () => simulatedTime },
    );
    const firstTick = observer.tick();
    await invoked.promise;

    try {
      simulatedTime += 60_000;
      await observer.tick();
      expect(httpRequests).toHaveLength(2);
      expect(invoker).toHaveBeenCalledTimes(1);

      httpConfig = { status: 503 };
      simulatedTime += 60_000;
      await observer.tick();
      expect(httpRequests).toHaveLength(3);
      expect(observer.getPollState(projectId, "run-1")?.firstFailureAt).toBe(simulatedTime);
      expect(invoker).toHaveBeenCalledTimes(1);
    } finally {
      afResult.resolve({ code: 0, stdout: "", stderr: "", timedOut: true });
      await firstTick;
    }
  });

  it("clears PR unreachable immediately when GitHub recovers with a merged PR even if af merge fails", async () => {
    commitBoard("PR_OPEN");
    const inboxChanges = vi.fn();
    let mergeCalls = 0;
    const failingThenPassingAf = async (call: AfCall): Promise<AfResult> => {
      const result = await fakeAf(call);
      mergeCalls += 1;
      return mergeCalls === 1 ? { ...result, code: 3 } : result;
    };
    const observer = new AfPrObserver(
      {
        invoker: failingThenPassingAf,
        db: projDb,
        fetch: fakeFetch,
        onInboxChange: inboxChanges,
      },
      { now: () => simulatedTime, pollIntervalMs: 60_000, unreachableThresholdMs: 600_000 },
    );

    httpConfig = { status: 503 };
    for (const at of [0, 60_000, 180_000, 420_000]) {
      simulatedTime = 1_700_000_000_000 + at;
      await observer.tick();
    }
    simulatedTime = 1_700_000_600_001;
    await observer.tick();
    expect(getPrUnreachableInboxItems(observer, projDb)).toHaveLength(1);
    expect(inboxChanges).toHaveBeenCalledTimes(1);

    simulatedTime = 1_700_000_900_000;
    httpConfig = { handler: mergedPrResponse };
    expect((await observer.tick()).mergedCards).toEqual([]);
    expect(invokerCalls).toHaveLength(1);
    expect(getPrUnreachableInboxItems(observer, projDb)).toEqual([]);
    expect(inboxChanges).toHaveBeenCalledTimes(2);
    expect(observer.getPollState(projectId, "run-1")).toMatchObject({
      observedMergePending: true,
      consecutiveFailures: 0,
    });
    expect(observer.getPollState(projectId, "run-1")?.firstFailureAt).toBeUndefined();

    simulatedTime += 60_000;
    expect((await observer.tick()).mergedCards).toEqual([`${projectId}:run-1`]);
    expect(invokerCalls).toHaveLength(2);
    expect(httpRequests.at(-1)?.headers.get("if-none-match")).toBe('"merged-etag"');
    expect(observer.getPollState(projectId, "run-1")?.etag).toBe('"merged-etag"');
  });

  it("invalid PR JSON response does not reset failures or advance etag", async () => {
    commitBoard("PR_OPEN", { merged: false, url: "https://github.com/acme/widgets/pull/42" });

    httpConfig = {
      status: 500,
      body: { message: "Initial server error" },
    };

    const observer = new AfPrObserver(
      {
        invoker: fakeAf,
        db: projDb,
        fetch: fakeFetch,
      },
      {
        now: () => simulatedTime,
        pollIntervalMs: 60_000,
      },
    );

    await observer.tick();
    let state = observer.getPollState(projectId, "run-1");
    expect(state?.consecutiveFailures).toBe(1);
    const firstFailureAt = simulatedTime;

    simulatedTime += 60_000;
    httpConfig = {
      status: 200,
      headers: { etag: '"etag-bad-body"' },
      body: { unexpected_field: true },
    };

    await observer.tick();
    state = observer.getPollState(projectId, "run-1");
    expect(state?.consecutiveFailures).toBe(2);
    expect(state?.firstFailureAt).toBe(firstFailureAt);
    expect(state?.etag).toBeUndefined();

    simulatedTime += 119_999;
    httpConfig.body = '{"brokenJson"';
    await observer.tick();
    expect(httpRequests).toHaveLength(2);

    simulatedTime += 1;
    await observer.tick();
    expect(httpRequests).toHaveLength(3);
    expect(state?.consecutiveFailures).toBe(3);
    expect(state?.firstFailureAt).toBe(firstFailureAt);
    expect(state?.githubBackoffUntil).toBe(simulatedTime + 240_000);
    expect(state?.etag).toBeUndefined();
    expect(invokerCalls).toHaveLength(0);
  });

  it("disallowed host does not receive github token", async () => {
    commitBoard("PR_OPEN", {
      merged: false,
      url: "http://attacker.example.com/repos/acme/widgets/pulls/42",
    });

    const githubToken = vi.fn(() => "test-gh-token");
    const observer = new AfPrObserver(
      {
        invoker: fakeAf,
        db: projDb,
        fetch: fakeFetch,
        githubToken,
      },
      {
        now: () => simulatedTime,
        pollIntervalMs: 60_000,
      },
    );

    await observer.tick();
    expect(httpRequests).toHaveLength(0);
    const state = observer.getPollState(projectId, "run-1");
    expect(state?.consecutiveFailures).toBe(1);
    expect(state?.lastError).toContain("Disallowed or invalid PR URL");
    expect(githubToken).not.toHaveBeenCalled();
  });

  it("only uses loopback transport overrides anonymously", async () => {
    commitBoard("PR_OPEN");
    const githubToken = vi.fn(() => "test-gh-token");
    const observer = new AfPrObserver(
      { invoker: fakeAf, db: projDb, fetch: fakeFetch, githubToken },
      { githubBaseUrl: "http://127.0.0.1:4000" },
    );

    await observer.tick();
    expect(httpRequests).toHaveLength(1);
    expect(httpRequests[0]?.url).toBe("http://127.0.0.1:4000/repos/acme/widgets/pulls/42");
    expect(httpRequests[0]?.headers.get("authorization")).toBeNull();
    expect(githubToken).not.toHaveBeenCalled();
  });

  it.each([{ run: 1 }, { url: {} }, { sha: null }, { merged: "false" }])(
    "rejects invalid projection PR row field %j",
    (invalidField) => {
      const snapshot = boardSnapshot("PR_OPEN");
      const project = snapshot.projects[0];
      const pr = project?.board.prs?.[0];
      if (!pr) throw new Error("Missing PR fixture");
      Object.assign(pr, invalidField);

      expect(() => projDb.applySnapshot(snapshot)).toThrow(/Invalid snapshot PR row/);
      expect(projDb.getCards()).toEqual([]);
    },
  );

  it.each(["headers", "body"] as const)(
    "stop() cancels in-flight fetch %s and prevents af merge",
    async (phase) => {
      commitBoard("PR_OPEN");
      const started = Promise.withResolvers<AbortSignal | null | undefined>();
      const response = Promise.withResolvers<Response>();
      const body = Promise.withResolvers<unknown>();
      httpConfig.handler = ({ signal }) => {
        if (phase === "headers") {
          started.resolve(signal);
          return response.promise;
        }
        return deferredPrBody(() => started.resolve(signal), body.promise);
      };
      const observer = new AfPrObserver({ invoker: fakeAf, db: projDb, fetch: fakeFetch });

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
      expect(observer.getPollState(projectId, "run-1")?.consecutiveFailures).toBe(0);
      expect(httpRequests).toHaveLength(1);
      expect(invokerCalls).toHaveLength(0);
    },
  );

  it.each([
    { remaining: "0", waitMs: 300_000 },
    { remaining: "1", waitMs: 600_000 },
  ])(
    "excludes rate-limit waits from outage duration (remaining=$remaining)",
    async ({ remaining, waitMs }) => {
      commitBoard("PR_OPEN");
      const observer = new AfPrObserver(
        { invoker: fakeAf, db: projDb, fetch: fakeFetch },
        { now: () => simulatedTime, secondaryLimitWaitMs: 600_000 },
      );
      const firstFailure = simulatedTime;
      httpConfig = { status: 500 };
      await observer.tick();

      simulatedTime += 60_000;
      const retryAt = simulatedTime + waitMs;
      httpConfig = {
        status: 403,
        headers: {
          "x-ratelimit-remaining": remaining,
          "x-ratelimit-reset": String((simulatedTime + 300_000) / 1_000),
        },
        body: { message: "You have exceeded a secondary rate limit" },
      };
      await observer.tick();
      expect(observer.getPollState(projectId, "run-1")).toMatchObject({
        consecutiveFailures: 1,
        firstFailureAt: firstFailure,
        rateLimitedUntil: retryAt,
      });

      simulatedTime = retryAt - 1;
      await observer.tick();
      expect(httpRequests).toHaveLength(2);
      simulatedTime = retryAt;
      httpConfig = { status: 500 };
      await observer.tick();
      expect(httpRequests).toHaveLength(3);

      simulatedTime = firstFailure + 600_000 + waitMs;
      expect(getPrUnreachableInboxItems(observer, projDb)).toEqual([]);
      simulatedTime += 1;
      expect(getPrUnreachableInboxItems(observer, projDb)).toHaveLength(1);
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
            id: projectId,
            path: projectPath,
            board: {
              schema: "af-board/1",
              cards: stalledRuns.map((run, index) => ({
                key: `c${index + 1}`,
                origin: `card:c${index + 1}`,
                title: `Card ${index + 1}`,
                provider: "claude",
                host: localHost,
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
            path: projectPath,
            board: {
              schema: "af-board/1",
              cards: [
                {
                  key: "c6",
                  origin: "card:c6",
                  title: "Healthy Card",
                  provider: "claude",
                  host: localHost,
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
      projDb.applySnapshot(snapshot);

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
      httpConfig.handler = ({ url, headers }) => {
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
      };

      const observer = new AfPrObserver(
        { invoker: fakeAf, db: projDb, fetch: fakeFetch, githubToken: lookup },
        { now: () => simulatedTime, requestTimeoutMs: 15_000 },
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
        expect(observer.getPollState(projectId, run)?.consecutiveFailures).toBe(0);
      }
      await vi.advanceTimersByTimeAsync(1);

      const tickResult = await tick;
      expect(tickResult.polledCards).toEqual([
        ...stalledRuns.map((run) => `${projectId}:${run}`),
        "z-project:run-6",
      ]);
      for (const [idx, body] of bodies.entries()) {
        body.resolve({ number: 42 + idx, state: "closed", merged: true });
      }
      expect(observer.getPollState("z-project", "run-6")?.consecutiveFailures).toBe(0);
      if (phase === "rejected token") {
        for (const run of stalledRuns) {
          expect(observer.getPollState(projectId, run)?.consecutiveFailures).toBe(0);
        }
        expect(httpRequests).toHaveLength(6);
      } else {
        for (const [idx, run] of stalledRuns.entries()) {
          expect(observer.getPollState(projectId, run)?.lastError).toContain("timed out");
          expect(observer.getPollState(projectId, run)?.consecutiveFailures).toBe(1);
          expect(
            httpRequests.find(({ url }) => url.endsWith(`/${42 + idx}`))?.signal?.aborted,
          ).toBe(phase === "token" ? undefined : true);
        }
      }
      expect(invokerCalls).toHaveLength(0);
    });
  }

  it("keeps a rate limit scoped to the GitHub credential that encountered it", async () => {
    const original = boardSnapshot("PR_OPEN");
    const other = boardSnapshot("PR_OPEN", {
      merged: false,
      url: "https://github.com/acme/other/pull/43",
    });
    const otherProject = other.projects[0];
    if (!otherProject) throw new Error("Missing second project fixture");
    otherProject.id = "z-project";
    original.projects.push(otherProject);
    projDb.applySnapshot(original);

    const githubToken = vi
      .fn()
      .mockReturnValueOnce("test-limited-token")
      .mockReturnValueOnce("test-independent-token");
    httpConfig.handler = ({ url }) =>
      url.endsWith("/42")
        ? new Response(null, { status: 429, headers: { "retry-after": "120" } })
        : Response.json(
            { number: 43, state: "open", merged: false },
            { headers: { etag: '"open"' } },
          );

    const observer = new AfPrObserver(
      { invoker: fakeAf, db: projDb, fetch: fakeFetch, githubToken },
      { now: () => simulatedTime },
    );
    expect((await observer.tick()).polledCards).toEqual([`${projectId}:run-1`, "z-project:run-1"]);
    expect(httpRequests.map(({ headers }) => headers.get("authorization"))).toEqual([
      "token test-limited-token",
      "token test-independent-token",
    ]);
    expect(observer.getPollState(projectId, "run-1")?.rateLimitedUntil).toBe(
      simulatedTime + 120_000,
    );
    expect(observer.getPollState("z-project", "run-1")?.rateLimitedUntil).toBeUndefined();
    expect(observer.getPollState("z-project", "run-1")?.etag).toBe('"open"');
  });

  it("cleans up tracked states when card leaves PR_OPEN", async () => {
    commitBoard("PR_OPEN");
    const observer = new AfPrObserver({ invoker: fakeAf, db: projDb, fetch: fakeFetch });

    await observer.tick();
    expect(observer.getPollState(projectId, "run-1")).toBeDefined();

    commitBoard("MERGED", { merged: true });
    await observer.tick();
    expect(observer.getPollState(projectId, "run-1")).toBeUndefined();
    expect(httpRequests).toHaveLength(1);
    expect(invokerCalls).toHaveLength(0);
  });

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
