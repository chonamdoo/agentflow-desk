import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { vi } from "vitest";
import { type AfBoardAllSnapshot, ProjectionDb } from "../../src/af/projection-db";
import type { AfCall, AfInvokeFn, AfResult } from "../../src/af/routes-table";
import type { Exec } from "../../src/services/exec";
import { startInProcessServer } from "../support/in-process-server";

export interface FakeHttpRequest {
  url: string;
  method: string;
  headers: Headers;
  signal: AbortSignal | null | undefined;
  redirect: RequestInit["redirect"];
}

export interface FakeGithubConfig {
  status?: number;
  statusText?: string;
  headers?: Record<string, string>;
  body?: unknown;
  handler?: (req: FakeHttpRequest) => Response | Promise<Response>;
}

export const PR_PROJECT_ID = "proj-widget";
export const PR_PROJECT_PATH = "/tmp/af-repos/proj-widget";
export const PR_LOCAL_HOST = "host-local-1";
export const PR_SERVER_TOKEN = "s".repeat(64);

export function deferredPrBody(onRead: () => void, payload: Promise<unknown>): Response {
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

export function createPrObserverFixture() {
  const tempDir = mkdtempSync(join(tmpdir(), "af-c18-test-"));
  const projDbPath = join(tempDir, "projection.db");
  const projDb = new ProjectionDb(projDbPath);
  const invokerCalls: AfCall[] = [];
  const httpRequests: FakeHttpRequest[] = [];
  let httpConfig: FakeGithubConfig = {};
  let simulatedTime = 1_700_000_000_000;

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

  function startupInvoker(options?: {
    board?: () => AfBoardAllSnapshot | null;
    once?: boolean;
    recordStatus?: boolean;
    onOther?: AfInvokeFn;
  }): AfInvokeFn {
    let served = false;
    return async (call: AfCall): Promise<AfResult> => {
      if (call.argv.includes("--watch")) return new Promise<never>(() => {});
      if (call.argv[0] === "host" && call.argv[1] === "id") {
        return { code: 0, stdout: "host-1\n", stderr: "", timedOut: false };
      }
      if (call.argv[0] === "doctor") {
        return { code: 0, stdout: '{"doctor":{"scope":{}}}', stderr: "", timedOut: false };
      }
      if (call.argv[0] === "reconcile") {
        return { code: 0, stdout: "", stderr: "", timedOut: false };
      }
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        const snap = options?.board?.();
        if (snap && (!options?.once || !served)) {
          served = true;
          if (options?.recordStatus) invokerCalls.push(call);
          return { code: 0, stdout: JSON.stringify(snap), stderr: "", timedOut: false };
        }
        return { code: 1, stdout: "", stderr: "unavailable", timedOut: false };
      }
      return (options?.onOther ?? fakeAf)(call);
    };
  }

  function boardSnapshot(
    cardState: string,
    prState: { merged: boolean; sha?: string; url?: string } = { merged: false },
  ): AfBoardAllSnapshot {
    return {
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
                title: "PR Feature Card",
                provider: "claude",
                host: PR_LOCAL_HOST,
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
      token: PR_SERVER_TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      github: { sync: false, fetch: fakeFetch },
      invoker,
      exec,
    });
  }

  function close(): void {
    vi.useRealTimers();
    projDb.close();
    rmSync(tempDir, { recursive: true, force: true });
  }

  return {
    tempDir,
    projDbPath,
    projDb,
    invokerCalls,
    httpRequests,
    get httpConfig() {
      return httpConfig;
    },
    set httpConfig(next: FakeGithubConfig) {
      httpConfig = next;
    },
    get simulatedTime() {
      return simulatedTime;
    },
    set simulatedTime(next: number) {
      simulatedTime = next;
    },
    fakeFetch,
    mergedPrResponse,
    fakeAf,
    startupInvoker,
    boardSnapshot,
    commitBoard,
    startObservedServer,
    close,
  };
}

export type PrObserverFixture = ReturnType<typeof createPrObserverFixture>;
