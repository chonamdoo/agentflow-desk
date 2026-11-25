import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { afterEach, describe, expect, it } from "vitest";
import {
  isLoginShellPathApplied,
  markLoginShellPathApplied,
  resetLoginShellPathApplied,
} from "../../src/af/tools";
import { type Harness, startHarness, waitUntil } from "../support/harness";

const harnesses: Harness[] = [];

afterEach(async () => {
  while (harnesses.length > 0) {
    await harnesses.pop()?.close();
  }
});

async function connectMcp(url: string, bearer: string): Promise<Client> {
  const client = new Client({ name: "orchestrator-test", version: "0.0.0" });
  await client.connect(
    new StreamableHTTPClientTransport(new URL(url), {
      requestInit: { headers: { Authorization: `Bearer ${bearer}` } },
    }),
  );
  return client;
}

function makeLargeBoardSnapshot(projectCount: number) {
  const projects = Array.from({ length: projectCount }, (_, index) => {
    const id = `proj-${String(index + 1).padStart(2, "0")}`;
    return {
      id,
      path: `/tmp/repos/${id}`,
      kit: {
        version: "0.2.0",
        digest: "sha256:aaa",
        capabilities: ["afdesk/1"],
        differs_from_machine: false,
      },
      board: {
        schema: "af-board/1",
        runs: [
          {
            run: `run-${id}-1`,
            desired: "live",
            intent_pending: false,
            origin: `card:${id}-wait`,
            request_id: "11111111-1111-4111-8111-111111111111",
            attempt: { task: "secret-internal-task-name", n: 3 },
            waiting_on: "human",
            scope: {
              frozen: false,
              leaves: [{ leaf: "secret-leaf-name", members: 1, supervisor_alive: true }],
            },
            cleanup: { pending: [], recovery: [] },
            lock: { held: true, pid: 99999, verb: "secret-lock-verb", age_s: 4 },
            card_state: "NEEDS_YOU",
            waiting: { kind: "human", since: 100, retry_at: null, retries: 0, argv: null },
            actions: [
              { op: "approve", label: "Approve step", argv: ["continue", "--run", `run-${id}-1`] },
            ],
          },
          {
            run: `run-${id}-2`,
            desired: "live",
            intent_pending: false,
            origin: `card:${id}-bare-needs-you`,
            request_id: "33333333-3333-4333-8333-333333333333",
            attempt: null,
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "NEEDS_YOU",
            actions: [],
          },
        ],
        requests: [],
        cards: [
          {
            key: `card:${id}-wait`,
            origin: `card:${id}-wait`,
            title: `Waiting task ${"X".repeat(60)} ${id}`,
            provider: "fake",
            host: "h1",
            request_id: "11111111-1111-4111-8111-111111111111",
            run: `run-${id}-1`,
            card_state: "NEEDS_YOU",
          },
          {
            key: `card:${id}-bare-needs-you`,
            origin: `card:${id}-bare-needs-you`,
            title: `Bare needs-you ${id}`,
            provider: "fake",
            host: "h1",
            request_id: "33333333-3333-4333-8333-333333333333",
            run: `run-${id}-2`,
            card_state: "NEEDS_YOU",
          },
          {
            key: `card:${id}-queued`,
            origin: `card:${id}-queued`,
            title: `Queued task ${id}`,
            provider: "fake",
            host: "h1",
            request_id: "22222222-2222-4222-8222-222222222222",
            run: null,
            card_state: "QUEUED",
          },
        ],
      },
    };
  });
  return {
    schema: "af-board/1",
    state_root: "/tmp/af-state",
    global: { hold: null, roles: [] },
    projects,
  };
}

describe("M3 C21 orchestrator tools-list and get_all_status", () => {
  it("exposes strictly get_all_status, message_pm, list_bots, and dispatch_bot to the orchestrator role", async () => {
    const h = await startHarness();
    harnesses.push(h);

    const listedNames = h.server.services.tools.list("orchestrator").map((t) => t.name);
    expect(listedNames).toEqual(["get_all_status", "message_pm", "list_bots", "dispatch_bot"]);

    const orchestrator = await h.server.services.orchestration.roles.ensure("orchestrator", null);
    await waitUntil(async () =>
      (await h.detail(orchestrator.id)).session.status === "idle" ? true : undefined,
    );
    const token = h.server.services.mcpTokens.mint({
      role: "orchestrator",
      sessionId: orchestrator.id,
      projectId: null,
    });
    const proxyUrl = h.server.runner?.mcpProxyUrl;
    expect(proxyUrl).toBeTruthy();
    const client = await connectMcp(proxyUrl as string, token);
    try {
      const mcpTools = (await client.listTools()).tools.map((t) => t.name);
      expect(mcpTools).toEqual(["get_all_status", "message_pm", "list_bots", "dispatch_bot"]);

      for (const forbidden of [
        "start_session",
        "stop_session",
        "create_project",
        "update_project",
        "ask_pm",
        "schedule_wakeup",
        "share_to_chat",
        "generate_image",
      ]) {
        const res = await client.callTool({ name: forbidden, arguments: {} });
        expect(res.isError).toBe(true);
      }
    } finally {
      await client.close();
    }

    const pmTools = h.server.services.tools.list("pm").map((t) => t.name);
    expect(pmTools).toContain("share_to_chat");
    expect(pmTools).toContain("schedule_wakeup");
  });

  it("summarizes af status --all --board within 4 KiB using stable fields only", async () => {
    const prevLoginShellApplied = isLoginShellPathApplied();
    markLoginShellPathApplied();
    try {
      const argvCalls: string[][] = [];
      const snapshot = makeLargeBoardSnapshot(45);
      const h = await startHarness({
        afInvoker: {
          resolveStateRoot: async () => "/tmp/af-state",
          af: async (call) => {
            argvCalls.push([...call.argv]);
            if (call.argv[0] === "status" && call.argv.includes("--watch")) {
              return new Promise((resolve) => {
                const done = () => resolve({ code: 0, stdout: "", stderr: "", timedOut: false });
                if (call.signal?.aborted) done();
                else call.signal?.addEventListener("abort", done, { once: true });
              });
            }
            if (call.argv[0] === "status" && call.argv.includes("--board")) {
              return { code: 0, stdout: JSON.stringify(snapshot), stderr: "", timedOut: false };
            }
            if (call.argv[0] === "host" && call.argv[1] === "id") {
              return { code: 0, stdout: "test-host\n", stderr: "", timedOut: false };
            }
            return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
          },
        },
      });
      harnesses.push(h);

      const orchestrator = await h.server.services.orchestration.roles.ensure("orchestrator", null);
      const result = await h.server.services.tools.call(
        "get_all_status",
        {},
        {
          role: "orchestrator",
          sessionId: orchestrator.id,
          projectId: null,
          caller: "mcp",
          signal: new AbortController().signal,
        },
      );
      expect(result.isError).toBe(false);
      expect(
        argvCalls.some(
          (argv) => argv[0] === "status" && argv.includes("--all") && argv.includes("--board"),
        ),
      ).toBe(true);
      expect(Buffer.byteLength(result.text, "utf8")).toBeLessThanOrEqual(4096);
      expect(result.text).toContain("proj-01");
      expect(result.text).toContain("NEEDS_YOU=2");
      expect(result.text).toContain("waiting_human=2");
      expect(result.text).toContain("Bare needs-you proj-01");
      expect(result.text).toContain("QUEUED=1");
      expect(result.text).not.toContain("secret-internal-task-name");
      expect(result.text).not.toContain("secret-leaf-name");
      expect(result.text).not.toContain("secret-lock-verb");
    } finally {
      if (!prevLoginShellApplied) resetLoginShellPathApplied();
    }
  });
});
