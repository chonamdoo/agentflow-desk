import { spawn } from "node:child_process";
import { describe, expect, it } from "vitest";
import { CodexRpc, CodexRpcError, DEFAULT_CODEX_RPC_TIMEOUT_MS } from "../src/codex/rpc";

function spawnFakeCodexChild(script: string) {
  return spawn(process.execPath, ["-e", script], {
    stdio: ["pipe", "pipe", "pipe"],
  });
}

const INIT_PARAMS = {
  clientInfo: { name: "test", title: "test", version: "0.0.0" },
  capabilities: {
    experimentalApi: false,
    requestAttestation: false,
    optOutNotificationMethods: null,
  },
};

describe("CodexRpc request timeout and abort guards", () => {
  it("exports a 120s default timeout", () => {
    expect(DEFAULT_CODEX_RPC_TIMEOUT_MS).toBe(120_000);
  });

  it("times out a wedged initialize request even while notifications stream and closes the transport", async () => {
    const child = spawnFakeCodexChild(`
      const timer = setInterval(() => {
        process.stdout.write(JSON.stringify({ method: "skills/changed", params: {} }) + "\\n");
      }, 20);
      process.stdin.on("end", () => {
        clearInterval(timer);
        process.exit(0);
      });
    `);
    const notifications: string[] = [];
    const exited = Promise.withResolvers<number | null>();
    const rpc = new CodexRpc(
      child,
      {
        onNotification: (n) => notifications.push(n.method),
        onRequest: async () => ({}),
        onExit: (code) => exited.resolve(code),
      },
      undefined,
      { requestTimeoutMs: 120 },
    );

    let caught: unknown;
    try {
      await rpc.request("initialize", INIT_PARAMS);
    } catch (error) {
      caught = error;
    }

    expect(caught).toBeInstanceOf(CodexRpcError);
    expect((caught as CodexRpcError).code).toBe(-32001);
    expect((caught as CodexRpcError).message).toContain("initialize");

    await exited.promise;
    expect(rpc.isClosed).toBe(true);
    expect(notifications.length).toBeGreaterThan(0);
  });

  it("aborts a pending request via AbortSignal without killing the transport and still resolves subsequent requests", async () => {
    const child = spawnFakeCodexChild(`
      const readline = require("node:readline");
      const rl = readline.createInterface({ input: process.stdin });
      rl.on("line", (line) => {
        const msg = JSON.parse(line);
        if (msg.method === "model/list") {
          process.stdout.write(JSON.stringify({ id: msg.id, result: { data: [] } }) + "\\n");
        }
      });
      process.stdin.on("end", () => process.exit(0));
    `);
    const rpc = new CodexRpc(
      child,
      {
        onNotification: () => undefined,
        onRequest: async () => ({}),
        onExit: () => undefined,
      },
      undefined,
      { requestTimeoutMs: 5_000 },
    );

    const ac = new AbortController();
    const pending = rpc.request("initialize", INIT_PARAMS, { signal: ac.signal });
    ac.abort();

    let caught: unknown;
    try {
      await pending;
    } catch (error) {
      caught = error;
    }

    expect(caught).toBeInstanceOf(CodexRpcError);
    expect((caught as CodexRpcError).code).toBe(-32002);
    expect(rpc.isClosed).toBe(false);

    const models = await rpc.request<{ data: unknown[] }>("model/list", {});
    expect(models).toEqual({ data: [] });

    await rpc.close();
    expect(rpc.isClosed).toBe(true);
  });
});
