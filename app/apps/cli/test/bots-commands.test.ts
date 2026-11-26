import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CODEDEN_VERSION } from "@codeden/contracts";
import { ensureHome, ensureInstallToken } from "@codeden/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { parseCli } from "../src/args";
import { botsCommand } from "../src/bots-commands";
import { runCommand } from "../src/commands";

interface RecordedRequest {
  readonly method: string;
  readonly url: string;
  readonly authorization: string | undefined;
  readonly body: unknown;
}

let home: string;
let logs: string[];
let errors: string[];

function makeFetchMock(handler: (req: RecordedRequest) => { status: number; body: unknown }): {
  fetchImpl: typeof fetch;
  calls: RecordedRequest[];
} {
  const calls: RecordedRequest[] = [];
  const fetchImpl = (async (input: string | URL | Request, init?: RequestInit) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    const headers = new Headers(init?.headers);
    const rawBody = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
    const recorded: RecordedRequest = {
      method: init?.method ?? "GET",
      url,
      authorization: headers.get("authorization") ?? undefined,
      body: rawBody,
    };
    calls.push(recorded);
    const res = handler(recorded);
    return new Response(res.body === null ? "" : JSON.stringify(res.body), {
      status: res.status,
      headers: { "content-type": "application/json" },
    });
  }) as typeof fetch;
  return { fetchImpl, calls };
}

beforeEach(() => {
  home = mkdtempSync(join(tmpdir(), "codeden-cli-bots-"));
  logs = [];
  errors = [];
  vi.spyOn(console, "log").mockImplementation((...args) => void logs.push(args.join(" ")));
  vi.spyOn(console, "error").mockImplementation((...args) => void errors.push(args.join(" ")));
});

afterEach(() => {
  vi.restoreAllMocks();
  rmSync(home, { recursive: true, force: true });
});

describe("bots CLI subcommands", () => {
  it("handles status, list, inspect, packs, approvals, estop, workflows, and watches in human and --json modes", async () => {
    const secretToken = "tok-super-secret-value";
    const statusPayload = {
      estop: false,
      estopEpoch: 3,
      runDriverRunning: true,
      classBEnabled: true,
      arbiterOwner: "bot-alpha",
      takeoverState: "idle",
      activeBrokerGrants: 2,
      afBridgeReady: true,
    };
    const listPayload = {
      bots: [
        {
          botId: "bot-alpha",
          slug: "research-watch",
          displayName: "Research Watch",
          kind: "primary",
          role: "researcher",
          autonomyLevel: 1,
          execTier: 1,
          policyEpoch: 4,
          state: "active",
        },
      ],
    };
    const inspectPayload = {
      bot: listPayload.bots[0],
      providerBinding: { bindingId: "bind-1", provider: "agy" },
      currentRunId: "run-42",
      computerState: "bot_control",
      ephemeralSessions: [],
      memoryNotes: [{ noteId: "n-1", title: "Note" }],
      guards: [{ guard: "daily_spend", mode: "enforce" }],
      capabilities: [{ capability: "net.fetch.public_https" }],
      connections: [{ connectorId: "web_feeds" }],
      routines: [{ routineId: "daily_watch", triggerKind: "watch", state: "active" }],
      deliverables: [{ deliverableId: "d-1" }],
      vaultCredentialRefs: [{ refId: "v-1" }],
      usageSummary: {
        windowHours: 24,
        tokens24h: 12000,
        runCount24h: 5,
        activeRunCount: 1,
        failedRunCount24h: 0,
        costUsd24h: 0.1234,
      },
    };
    const packsPayload = {
      packs: [
        {
          packId: "research_watch",
          packVersion: 1,
          title: "Research & Watch Bot",
          category: "research_watch",
          autonomyLevel: 0,
          execTier: 1,
        },
      ],
    };
    const approvalsPayload = {
      estop: false,
      approvals: [
        {
          approvalId: "appr-1",
          cardId: "card-1",
          botId: "bot-alpha",
          botName: "Research Watch",
          actionClass: "write_scoped",
          riskClass: "destructive",
          reversible: false,
          tainted: true,
          status: "pending",
        },
      ],
      cards: [],
    };
    const estopOnPayload = {
      estop: true,
      estopEpoch: 4,
      bumpedBots: 2,
      voidedApprovals: 1,
      voidedInstallApprovals: 0,
      estoppedRuns: 1,
      updatedSteps: 3,
      actorKind: "desktop_owner",
    };
    const estopOffPayload = {
      estop: false,
      estopEpoch: 5,
      clearedBy: "desktop_owner",
      channel: "desktop",
      pausedBots: 2,
      actorKind: "desktop_owner",
    };
    const workflowsPayload = {
      workflows: [
        {
          workflowRunId: "wf-run-1",
          workflowId: "wf-daily",
          botId: "bot-alpha",
          status: "running",
          completedSteps: 2,
          stepCount: 5,
        },
      ],
    };
    const watchesPayload = {
      watches: [
        {
          watchId: "watch-1",
          botId: "bot-alpha",
          routineId: "daily_watch",
          baselineRecorded: true,
          changeSeq: 7,
          consecutiveErrors: 0,
          watchDisabled: false,
        },
      ],
    };

    const { fetchImpl, calls } = makeFetchMock((req) => {
      const parsed = new URL(req.url);
      if (req.method === "GET" && parsed.pathname === "/api/bots/status") {
        return { status: 200, body: statusPayload };
      }
      if (req.method === "GET" && parsed.pathname === "/api/bots") {
        return { status: 200, body: listPayload };
      }
      if (req.method === "GET" && parsed.pathname === "/api/bots/bot%20alpha%2F1") {
        return { status: 200, body: inspectPayload };
      }
      if (req.method === "GET" && parsed.pathname === "/api/bots/packs") {
        return { status: 200, body: packsPayload };
      }
      if (req.method === "GET" && parsed.pathname === "/api/bots/approvals") {
        return { status: 200, body: approvalsPayload };
      }
      if (req.method === "POST" && parsed.pathname === "/api/bots/estop") {
        const active = (req.body as { active?: boolean } | undefined)?.active;
        return { status: 200, body: active ? estopOnPayload : estopOffPayload };
      }
      if (req.method === "GET" && parsed.pathname === "/api/bots/workflows") {
        return { status: 200, body: workflowsPayload };
      }
      if (req.method === "GET" && parsed.pathname === "/api/bots/watches") {
        return { status: 200, body: watchesPayload };
      }
      return { status: 404, body: { error: { code: "not_found", message: "Not found" } } };
    });

    const baseOpts = {
      fetchImpl,
      token: secretToken,
      findServer: async () => ({
        pid: process.pid,
        port: 4317,
        version: CODEDEN_VERSION,
        startedAt: "2026-11-25T00:00:00.000Z",
      }),
    };

    expect(await botsCommand(home, ["status"], baseOpts)).toBe(0);
    expect(logs.join("\n")).toContain("E-Stop:         OFF (epoch 3)");
    expect(logs.join("\n")).toContain("af bridge:      ready");
    logs.length = 0;

    expect(await botsCommand(home, ["status"], { ...baseOpts, json: true })).toBe(0);
    expect(JSON.parse(logs.join("\n"))).toEqual(statusPayload);
    logs.length = 0;

    expect(await botsCommand(home, ["list"], { ...baseOpts, all: true })).toBe(0);
    expect(calls.at(-1)?.url).toBe("http://127.0.0.1:4317/api/bots?includeArchived=true");
    expect(logs.join("\n")).toContain("bot-alpha");
    expect(logs.join("\n")).toContain("L1/T1");
    logs.length = 0;

    expect(await botsCommand(home, ["inspect", "bot alpha/1"], baseOpts)).toBe(0);
    expect(calls.at(-1)?.url).toBe("http://127.0.0.1:4317/api/bots/bot%20alpha%2F1");
    expect(logs.join("\n")).toContain("Research Watch (bot-alpha)");
    expect(logs.join("\n")).toContain("Computer state: bot_control");
    expect(logs.join("\n")).toContain("cost=$0.1234");
    logs.length = 0;

    expect(await botsCommand(home, ["packs"], baseOpts)).toBe(0);
    expect(logs.join("\n")).toContain("research_watch");
    expect(logs.join("\n")).toContain("Research & Watch Bot");
    logs.length = 0;

    expect(
      await botsCommand(home, ["approvals"], { ...baseOpts, bot: "bot-alpha", all: true }),
    ).toBe(0);
    expect(calls.at(-1)?.url).toBe(
      "http://127.0.0.1:4317/api/bots/approvals?botId=bot-alpha&status=all",
    );
    expect(logs.join("\n")).toContain("appr-1");
    expect(logs.join("\n")).toContain("[tainted,irreversible]");
    logs.length = 0;

    expect(await botsCommand(home, ["estop", "on"], { ...baseOpts, reason: "manual drill" })).toBe(
      0,
    );
    expect(calls.at(-1)?.method).toBe("POST");
    expect(calls.at(-1)?.body).toEqual({ active: true, reason: "manual drill" });
    expect(logs.join("\n")).toContain("Bot E-Stop ENGAGED (epoch 4).");
    logs.length = 0;

    expect(await botsCommand(home, ["estop", "off"], { ...baseOpts, json: true })).toBe(0);
    expect(calls.at(-1)?.body).toEqual({ active: false });
    expect(JSON.parse(logs.join("\n"))).toEqual(estopOffPayload);
    logs.length = 0;

    expect(
      await botsCommand(home, ["workflows"], {
        ...baseOpts,
        bot: "bot-alpha",
        status: "running",
        limit: "10",
      }),
    ).toBe(0);
    expect(calls.at(-1)?.url).toBe(
      "http://127.0.0.1:4317/api/bots/workflows?botId=bot-alpha&status=running&limit=10",
    );
    expect(logs.join("\n")).toContain("wf-run-1");
    expect(logs.join("\n")).toContain("2/5");
    logs.length = 0;

    expect(
      await botsCommand(home, ["watches"], {
        ...baseOpts,
        bot: "bot-alpha",
        routine: "daily_watch",
        limit: "5",
      }),
    ).toBe(0);
    expect(calls.at(-1)?.url).toBe(
      "http://127.0.0.1:4317/api/bots/watches?botId=bot-alpha&routineId=daily_watch&limit=5",
    );
    expect(logs.join("\n")).toContain("watch-1");
    expect(logs.join("\n")).toContain("seq=7");

    for (const call of calls) {
      expect(call.authorization).toBe(`Bearer ${secretToken}`);
    }
    expect(logs.join("\n")).not.toContain(secretToken);
    expect(errors.join("\n")).not.toContain(secretToken);
  });

  it("returns exit code 2 for usage and flag validation errors without making HTTP calls", async () => {
    const fetchImpl = vi.fn() as unknown as typeof fetch;
    const opts = { fetchImpl, url: "http://127.0.0.1:4317", token: "tok" };

    expect(await botsCommand(home, [], opts)).toBe(2);
    expect(await botsCommand(home, ["unknown"], opts)).toBe(2);
    expect(await botsCommand(home, ["status", "extra"], opts)).toBe(2);
    expect(await botsCommand(home, ["inspect"], opts)).toBe(2);
    expect(await botsCommand(home, ["inspect", "   "], opts)).toBe(2);
    expect(await botsCommand(home, ["estop"], opts)).toBe(2);
    expect(await botsCommand(home, ["estop", "toggle"], opts)).toBe(2);
    expect(await botsCommand(home, ["approvals"], { ...opts, status: "invalid" })).toBe(2);
    expect(await botsCommand(home, ["workflows"], { ...opts, limit: "0" })).toBe(2);
    expect(await botsCommand(home, ["watches"], { ...opts, limit: "-3" })).toBe(2);
    expect(await botsCommand(home, ["status"], { ...opts, url: "ftp://127.0.0.1:4317" })).toBe(2);
    expect(fetchImpl).not.toHaveBeenCalled();

    expect(await botsCommand(home, ["help"], opts)).toBe(0);
    expect(logs.join("\n")).toContain("codeden bots status");
  });

  it("returns exit code 1 when server is stopped, unreachable, or rejects the request", async () => {
    expect(await botsCommand(home, ["status"], { findServer: async () => undefined })).toBe(1);
    expect(errors.join("\n")).toContain("not running");
    errors.length = 0;

    const failingFetch = (async () => {
      throw new Error("ECONNREFUSED");
    }) as unknown as typeof fetch;
    expect(
      await botsCommand(home, ["status"], {
        fetchImpl: failingFetch,
        url: "http://127.0.0.1:4317",
        token: "tok",
      }),
    ).toBe(1);
    expect(errors.join("\n")).toContain("ECONNREFUSED");
    errors.length = 0;

    const { fetchImpl } = makeFetchMock(() => ({
      status: 403,
      body: { error: { code: "desktop_owner_required", message: "Desktop owner required" } },
    }));
    expect(
      await botsCommand(home, ["estop", "off"], {
        fetchImpl,
        url: "http://127.0.0.1:4317",
        token: "tok",
      }),
    ).toBe(1);
    expect(errors.join("\n")).toContain("desktop_owner_required");
    errors.length = 0;

    expect(
      await botsCommand(home, ["estop", "off"], {
        fetchImpl,
        url: "http://127.0.0.1:4317",
        token: "tok",
        json: true,
      }),
    ).toBe(1);
    expect(JSON.parse(errors.join("\n"))).toEqual({
      error: { code: "desktop_owner_required", message: "Desktop owner required" },
    });
    expect(logs).toEqual([]);
  });

  it("wires parseCli and runCommand end-to-end against a live loopback HTTP server", async () => {
    const paths = ensureHome(home);
    const token = ensureInstallToken(paths.token);
    const seen: Array<{ method: string; url: string; auth: string | undefined }> = [];

    const server = createServer((req: IncomingMessage, res: ServerResponse) => {
      seen.push({
        method: req.method ?? "",
        url: req.url ?? "",
        auth: req.headers.authorization,
      });
      if (req.url === "/api/health") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            ok: true,
            name: "agentflow",
            version: CODEDEN_VERSION,
            uptimeSec: 10,
          }),
        );
        return;
      }
      if (req.url === "/api/bots/status") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            estop: false,
            estopEpoch: 1,
            runDriverRunning: true,
            classBEnabled: false,
            arbiterOwner: null,
            takeoverState: null,
            activeBrokerGrants: 0,
            afBridgeReady: true,
          }),
        );
        return;
      }
      res.writeHead(404, { "content-type": "application/json" });
      res.end(JSON.stringify({ error: { code: "not_found", message: "Not found" } }));
    });

    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", () => resolve()));
    const address = server.address() as AddressInfo;
    writeFileSync(
      paths.serverLock,
      JSON.stringify({
        pid: process.pid,
        port: address.port,
        version: CODEDEN_VERSION,
        startedAt: "2026-11-25T00:00:00.000Z",
      }),
    );

    try {
      const args = ["--home", home, "bots", "status", "--json"];
      const exitCode = await runCommand(args, parseCli(args));
      expect(exitCode).toBe(0);
      expect(JSON.parse(logs.join("\n"))).toMatchObject({
        estop: false,
        estopEpoch: 1,
        runDriverRunning: true,
        afBridgeReady: true,
      });
      const statusReq = seen.find((entry) => entry.url === "/api/bots/status");
      expect(statusReq).toEqual({
        method: "GET",
        url: "/api/bots/status",
        auth: `Bearer ${token}`,
      });
    } finally {
      await new Promise<void>((resolve) => server.close(() => resolve()));
    }
  });
});
