import type { ChildProcess } from "node:child_process";
import { EventEmitter } from "node:events";
import { tmpdir } from "node:os";
import { PassThrough } from "node:stream";
import { describe, expect, it } from "vitest";
import { testMcpServer } from "../src/mcp/server-test";
import { validateMcpHttpEndpoint, withRunnerMcpFaultsForTest } from "../src/mcp/ssrf-guard";
import type { SpawnServer } from "../src/mcp/stdio-transport";

type Rpc = { id?: number; method?: string };

class LeakFakeProcess extends EventEmitter {
  readonly pid = 5151;
  readonly stdin = new PassThrough();
  readonly stdout = new PassThrough();
  readonly stderr = new PassThrough();

  constructor(answer: (message: Rpc, server: LeakFakeProcess) => void) {
    super();
    let buffer = "";
    this.stdin.on("data", (chunk: Buffer) => {
      buffer += chunk.toString("utf8");
      for (let i = buffer.indexOf("\n"); i >= 0; i = buffer.indexOf("\n")) {
        const line = buffer.slice(0, i);
        buffer = buffer.slice(i + 1);
        answer(JSON.parse(line) as Rpc, this);
      }
    });
    process.nextTick(() => this.emit("spawn"));
  }

  reply(id: number | undefined, body: { result: unknown } | { error: unknown }): void {
    this.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id, ...body })}\n`);
  }

  exit(): void {
    setImmediate(() => this.emit("close", 1, null));
  }
}

describe("Runner MCP SSRF guard and secret scrubbing", () => {
  it("blocks private, metadata, non-HTTPS, embedded-credential, and loopback (when blockLoopback=true) URLs", async () => {
    const blockedUrls = [
      "http://169.254.169.254/latest/meta-data",
      "https://10.0.0.5/mcp",
      "https://192.168.1.10/mcp",
      "https://172.16.0.2/mcp",
      "https://metadata.google.internal/mcp",
      "https://internal.local/mcp",
      "https://user:pass@mcp.example.com/mcp",
      "file:///etc/passwd",
      "http://mcp.example.com/mcp",
      "https://127.0.0.1:4310/mcp",
    ];
    for (const url of blockedUrls) {
      await expect(validateMcpHttpEndpoint(url)).rejects.toThrow();
    }

    await expect(
      validateMcpHttpEndpoint("https://127.0.0.1/mcp", { blockLoopback: true }),
    ).rejects.toThrow(/SSRF/i);

    await expect(
      validateMcpHttpEndpoint("https://rebind.example.com/mcp", {
        blockLoopback: true,
        resolveAll: async () => [{ address: "127.0.0.1", family: 4 }],
      }),
    ).rejects.toThrow(/SSRF/i);

    const allowed = await validateMcpHttpEndpoint("https://mcp.example.com/mcp", {
      blockLoopback: true,
      resolveAll: async () => [{ address: "93.184.216.34", family: 4 }],
    });
    expect(allowed.hostname).toBe("mcp.example.com");
  });

  it("blocks SSRF via testMcpServer before any network connection and fails when SSRF guard is disabled", async () => {
    const blocked = await testMcpServer({
      spec: { type: "http", url: "https://169.254.169.254/mcp" },
      expandEnv: false,
      clientVersion: "0.0.0-test",
      blockLoopback: true,
    });
    expect(blocked.ok).toBe(false);
    if (!blocked.ok) {
      expect(blocked.stage).toBe("start");
      expect(blocked.error).toMatch(/SSRF/i);
    }

    await withRunnerMcpFaultsForTest({ disableSsrfGuard: true }, async () => {
      await expect(
        validateMcpHttpEndpoint("https://169.254.169.254/mcp", { blockLoopback: true }),
      ).resolves.toBeInstanceOf(URL);
    });
  });

  it("scrubs Vault secrets from stderrTail, error, and tool descriptions (and fails if disabled)", async () => {
    const synthSecret = "sk-synth-secret-alpha-998877";
    const encodedSecret = Buffer.from(synthSecret, "utf8").toString("base64");

    const runWithFailure = () => {
      const spawn: SpawnServer = () =>
        new LeakFakeProcess((message, server) => {
          if (message.method === "initialize") {
            server.stderr.write(`Auth failed using ${synthSecret} and b64=${encodedSecret}\n`);
            server.reply(message.id, {
              error: { code: -32603, message: `bad token ${synthSecret}` },
            });
          }
        }) as unknown as ChildProcess;

      return testMcpServer({
        spec: {
          type: "stdio",
          command: "fake-mcp",
          env: { API_KEY: synthSecret },
        },
        cwd: tmpdir(),
        expandEnv: false,
        clientVersion: "0.0.0-test",
        redactSecrets: [synthSecret],
        spawn,
        stopTree: async () => undefined,
      });
    };

    const scrubbed = await runWithFailure();
    expect(scrubbed.ok).toBe(false);
    if (!scrubbed.ok) {
      expect(scrubbed.error).not.toContain(synthSecret);
      expect(scrubbed.error).toContain("[vault-redacted]");
      expect(scrubbed.stderrTail).not.toContain(synthSecret);
      expect(scrubbed.stderrTail).not.toContain(encodedSecret);
      expect(scrubbed.stderrTail).toContain("[vault-redacted]");
    }

    await withRunnerMcpFaultsForTest({ disableSecretRedaction: true }, async () => {
      const leaked = await runWithFailure();
      expect(leaked.ok).toBe(false);
      if (!leaked.ok) {
        expect(leaked.stderrTail).toContain(synthSecret);
      }
    });
  });
});
