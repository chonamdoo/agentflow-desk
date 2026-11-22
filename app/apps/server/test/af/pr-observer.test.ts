import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { InboxItem } from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import {
  AfPrObserver,
  getPrUnreachableInboxItems,
  resolvePrApiUrl,
} from "../../src/af/pr-observer";
import { type AfBoardAllSnapshot, ProjectionDb } from "../../src/af/projection-db";
import type { AfCall, AfResult } from "../../src/af/routes-table";
import { afRoutes } from "../../src/routes/af";

interface FakeHttpRequest {
  url: string;
  method: string;
  headers: Headers;
}

interface FakeGithubConfig {
  status?: number;
  statusText?: string;
  headers?: Record<string, string>;
  body?: unknown;
  handler?: (req: FakeHttpRequest) => Response | Promise<Response>;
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

  function fakeFetch(
    input: Parameters<typeof fetch>[0],
    init?: Parameters<typeof fetch>[1],
  ): Promise<Response> {
    const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    const method = (init?.method ?? "GET").toUpperCase();
    const headers = new Headers(init?.headers);
    const req: FakeHttpRequest = { url, method, headers };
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
        : JSON.stringify(httpConfig.body ?? { merged: false, state: "open" });
    return Promise.resolve(new Response(bodyText, { status, statusText, headers: resHeaders }));
  }

  const fakeAf = async (call: AfCall): Promise<AfResult> => {
    invokerCalls.push(call);
    return { code: 0, stdout: "", stderr: "", timedOut: false };
  };

  function commitBoard(
    cardState: string,
    prState: { merged: boolean; sha?: string; url?: string } = { merged: false },
    cardOverrides: Record<string, unknown> = {},
  ): void {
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
                title: "PR Feature Card",
                provider: "claude",
                host: localHost,
                request_id: "req-1",
                run: "run-1",
                card_state: cardState,
                ...cardOverrides,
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
    projDb.applySnapshot(snapshot);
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
    try {
      projDb.close();
    } catch {
      // ignore
    }
    rmSync(tempDir, { recursive: true, force: true });
  });

  it("merge button sends expected sha", async () => {
    const app = new Hono().route(
      "/api",
      afRoutes({
        af: fakeAf,
        projection: {
          getProjects: () => [{ id: projectId, path: projectPath }],
          getRun: () => null,
        },
        hostId: localHost,
        homeDir: "/tmp/af-home",
      }),
    );

    const res = await app.request("/api/af/merge", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: projectId,
        run: "run-merge-1",
        expect: "commit-sha-777",
      }),
    });

    expect(res.status).toBe(200);
    expect(invokerCalls).toHaveLength(1);
    expect(invokerCalls[0]).toEqual({
      argv: ["merge", "--run", "run-merge-1", "--expect", "commit-sha-777"],
      cwd: projectPath,
      kind: "write",
      human: true,
      timeoutMs: 60_000,
    });
  });

  it("observe calls af merge observed", async () => {
    commitBoard("PR_OPEN", { merged: false, url: "https://github.com/acme/widgets/pull/42" });

    httpConfig = {
      status: 200,
      headers: { etag: '"etag-merge-v1"' },
      body: {
        number: 42,
        state: "closed",
        merged: true,
        merged_at: "2026-11-22T10:00:00Z",
        merge_commit_sha: "merge-commit-sha-999",
      },
    };

    const observer = new AfPrObserver(
      {
        invoker: fakeAf,
        db: projDb,
        fetch: fakeFetch,
      },
      {
        now: () => simulatedTime,
      },
    );

    const tickResult = await observer.tick();
    expect(tickResult.polledCards).toEqual([`${projectId}:run-1`]);
    expect(tickResult.mergedCards).toEqual([`${projectId}:run-1`]);

    expect(httpRequests).toHaveLength(1);
    expect(httpRequests[0]?.url).toBe("https://api.github.com/repos/acme/widgets/pulls/42");

    expect(invokerCalls).toHaveLength(1);
    expect(invokerCalls[0]).toEqual({
      argv: ["merge", "--run", "run-1", "--observed"],
      cwd: projectPath,
      kind: "write",
      human: false,
      timeoutMs: 60_000,
    });
  });

  it("rate limit is wait not failure", async () => {
    commitBoard("PR_OPEN", { merged: false, url: "https://github.com/acme/widgets/pull/42" });

    httpConfig = {
      status: 429,
      headers: {
        "retry-after": "120",
      },
      body: { message: "Too Many Requests" },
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
    expect(invokerCalls).toHaveLength(0);

    const stateAfterRateLimit = observer.getPollState(projectId, "run-1");
    expect(stateAfterRateLimit).toBeDefined();
    expect(stateAfterRateLimit?.consecutiveFailures).toBe(0);
    expect(stateAfterRateLimit?.firstFailureAt).toBeUndefined();
    expect(stateAfterRateLimit?.rateLimitedUntil).toBe(simulatedTime + 120_000);

    simulatedTime += 60_000;
    const secondTick = await observer.tick();
    expect(secondTick.polledCards).toEqual([]);
    expect(secondTick.backedOffCards).toEqual([`${projectId}:run-1`]);
    expect(httpRequests).toHaveLength(1);
    expect(invokerCalls).toHaveLength(0);

    simulatedTime += 65_000;
    httpConfig = {
      status: 200,
      headers: { etag: '"etag-open"' },
      body: { number: 42, state: "open", merged: false },
    };

    const thirdTick = await observer.tick();
    expect(thirdTick.polledCards).toEqual([`${projectId}:run-1`]);
    expect(httpRequests).toHaveLength(2);
    expect(invokerCalls).toHaveLength(0);

    const stateAfterSuccess = observer.getPollState(projectId, "run-1");
    expect(stateAfterSuccess?.consecutiveFailures).toBe(0);
  });

  it("observer has no state", async () => {
    commitBoard("PR_OPEN", { merged: false, url: "https://github.com/acme/widgets/pull/42" });

    const serverDbMock = {
      wipe: () => {
        return true;
      },
    };

    serverDbMock.wipe();

    httpConfig = {
      status: 200,
      headers: { etag: '"etag-state-test"' },
      body: { number: 42, state: "closed", merged: true },
    };

    const freshObserver = new AfPrObserver(
      {
        invoker: fakeAf,
        db: () => projDb,
        fetch: fakeFetch,
      },
      {
        now: () => simulatedTime,
      },
    );

    const result = await freshObserver.tick();
    expect(result.polledCards).toEqual([`${projectId}:run-1`]);
    expect(result.mergedCards).toEqual([`${projectId}:run-1`]);

    expect(invokerCalls).toHaveLength(1);
    expect(invokerCalls[0]?.argv).toEqual(["merge", "--run", "run-1", "--observed"]);
    expect(invokerCalls[0]?.human).toBe(false);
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

  it("exponential backoff on consecutive failures raises INBOX after >10m unreachable", async () => {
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
    let state = observer.getPollState(projectId, "run-1");
    expect(state?.consecutiveFailures).toBe(1);
    expect(raisedInboxItems).toHaveLength(0);

    simulatedTime += 60_000;
    await observer.tick();
    state = observer.getPollState(projectId, "run-1");
    expect(state?.consecutiveFailures).toBe(2);
    expect(raisedInboxItems).toHaveLength(0);

    simulatedTime += 550_000;
    if (state) {
      state.forceNextPoll = true;
    }
    await observer.tick();

    expect(raisedInboxItems).toHaveLength(1);
    expect(raisedInboxItems[0]?.id).toBe(`af:${projectId}:c1:pr_unreachable`);
    expect(raisedInboxItems[0]?.notify).toBe("failure");
    expect(raisedInboxItems[0]?.title).toContain("PR unreachable");

    const queryItems = getPrUnreachableInboxItems(observer, projDb, simulatedTime);
    expect(queryItems).toHaveLength(1);
    expect(queryItems[0]?.id).toBe(`af:${projectId}:c1:pr_unreachable`);
  });

  it("cleans up tracked states when card leaves PR_OPEN", async () => {
    commitBoard("PR_OPEN", { merged: false, url: "https://github.com/acme/widgets/pull/42" });

    httpConfig = {
      status: 200,
      headers: { etag: '"etag-open"' },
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
      },
    );

    await observer.tick();
    expect(observer.getPollState(projectId, "run-1")).toBeDefined();

    commitBoard("MERGED", { merged: true });

    await observer.tick();
    expect(observer.getPollState(projectId, "run-1")).toBeUndefined();
  });

  it("resolvePrApiUrl handles full url and github base url overrides", () => {
    expect(resolvePrApiUrl("https://github.com/owner/repo/pull/123")).toBe(
      "https://api.github.com/repos/owner/repo/pulls/123",
    );
    expect(resolvePrApiUrl("https://github.com/owner/repo/pull/123", "http://127.0.0.1:4000")).toBe(
      "http://127.0.0.1:4000/repos/owner/repo/pulls/123",
    );
    expect(
      resolvePrApiUrl("https://api.github.com/repos/owner/repo/pulls/123", "http://127.0.0.1:4000"),
    ).toBe("http://127.0.0.1:4000/repos/owner/repo/pulls/123");
  });
});
