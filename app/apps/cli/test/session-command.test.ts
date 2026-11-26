import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CODEDEN_VERSION } from "@codeden/contracts";
import { ensureHome } from "@codeden/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { parseCli } from "../src/args";
import { runCommand } from "../src/commands";
import { sessionCommand } from "../src/session-command";

interface RunningMockServer {
  readonly port: number;
  readonly close: () => Promise<void>;
}

async function startHttpServer(
  handler: (req: IncomingMessage, res: ServerResponse) => void,
): Promise<RunningMockServer> {
  const server = createServer(handler);
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", () => resolve()));
  const address = server.address() as AddressInfo;
  return {
    port: address.port,
    close: () =>
      new Promise<void>((resolve, reject) =>
        server.close((error) => (error ? reject(error) : resolve())),
      ),
  };
}

describe("codeden session issue", () => {
  let homeDir: string;
  let logs: string[];
  let errors: string[];
  const servers: RunningMockServer[] = [];

  beforeEach(() => {
    homeDir = mkdtempSync(join(tmpdir(), "codeden-cli-session-"));
    logs = [];
    errors = [];
    vi.spyOn(console, "log").mockImplementation((...args) => void logs.push(args.join(" ")));
    vi.spyOn(console, "error").mockImplementation((...args) => void errors.push(args.join(" ")));
  });

  afterEach(async () => {
    while (servers.length > 0) {
      await servers.pop()?.close();
    }
    vi.restoreAllMocks();
    rmSync(homeDir, { recursive: true, force: true });
  });

  it("issues desktop:attach code via local ingress --json with zero install-token leakage", async () => {
    const installToken = "install-secret-token-never-print-9876543210fedcba9876543210fedcba";
    const paths = ensureHome(homeDir);
    writeFileSync(paths.token, `${installToken}\n`, { mode: 0o600 });

    let receivedAuth = "";
    let receivedBody: unknown;
    let receivedPath = "";
    const srv = await startHttpServer((req, res) => {
      if (req.url === "/api/health") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            ok: true,
            name: "agentflow",
            version: CODEDEN_VERSION,
            uptimeSec: 3,
            instanceId: "inst-cd6-attach",
            hostMode: "normal",
          }),
        );
        return;
      }
      if (req.url === "/api/auth/device/issue" && req.method === "POST") {
        receivedPath = req.url;
        receivedAuth = req.headers.authorization ?? "";
        const chunks: Buffer[] = [];
        req.on("data", (chunk: Buffer) => chunks.push(chunk));
        req.on("end", () => {
          receivedBody = JSON.parse(Buffer.concat(chunks).toString("utf8"));
          res.writeHead(200, { "content-type": "application/json" });
          res.end(
            JSON.stringify({
              code: "afd_test_one_time_code_xyz",
              instanceId: "inst-cd6-attach",
              version: CODEDEN_VERSION,
              expiresAt: "2026-11-26T22:02:00.000Z",
            }),
          );
        });
        return;
      }
      res.writeHead(404);
      res.end();
    });
    servers.push(srv);
    writeFileSync(
      paths.serverLock,
      JSON.stringify({
        pid: process.pid,
        port: srv.port,
        version: CODEDEN_VERSION,
        startedAt: "2026-11-26T22:00:00.000Z",
      }),
    );

    const args = ["session", "issue", "--scope", "desktop:attach", "--json", "--home", homeDir];
    const code = await runCommand(args, parseCli(args));
    expect(code).toBe(0);
    expect(receivedPath).toBe("/api/auth/device/issue");
    expect(receivedAuth).toBe(`Bearer ${installToken}`);
    expect(receivedBody).toEqual({ scope: "desktop:attach" });
    expect(errors).toEqual([]);

    const stdoutText = logs.join("\n");
    const stderrText = errors.join("\n");
    expect(stdoutText).not.toContain(installToken);
    expect(stderrText).not.toContain(installToken);

    const parsed = JSON.parse(stdoutText) as Record<string, unknown>;
    expect(parsed).toEqual({
      code: "afd_test_one_time_code_xyz",
      instanceId: "inst-cd6-attach",
      version: CODEDEN_VERSION,
      expiresAt: "2026-11-26T22:02:00.000Z",
    });
  });

  it("scrubs the install token from error output even if server error message echoes it", async () => {
    const installToken = "install-secret-token-echoed-in-error-00112233445566778899aabbccdd";
    const paths = ensureHome(homeDir);
    writeFileSync(paths.token, `${installToken}\n`, { mode: 0o600 });

    const srv = await startHttpServer((req, res) => {
      if (req.url === "/api/health") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            ok: true,
            name: "agentflow",
            version: CODEDEN_VERSION,
            uptimeSec: 3,
            instanceId: "inst-err",
            hostMode: "normal",
          }),
        );
        return;
      }
      if (req.url === "/api/auth/device/issue") {
        res.writeHead(401, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            error: {
              code: "unauthorized",
              message: `Rejected token ${installToken}`,
            },
          }),
        );
        return;
      }
      res.writeHead(404);
      res.end();
    });
    servers.push(srv);
    writeFileSync(
      paths.serverLock,
      JSON.stringify({
        pid: process.pid,
        port: srv.port,
        version: CODEDEN_VERSION,
        startedAt: "2026-11-26T22:00:00.000Z",
      }),
    );

    const code = await sessionCommand(homeDir, ["issue"], {
      scope: "desktop:attach",
      json: true,
    });
    expect(code).toBe(1);
    expect(logs.join("\n")).not.toContain(installToken);
    expect(errors.join("\n")).not.toContain(installToken);
    expect(errors.join("\n")).toContain("[REDACTED]");
  });

  it.each([undefined, "", "mobile:standard", "mobile:readonly", "qa:node", "admin"])(
    "rejects invalid or missing scope %s before calling server",
    async (badScope) => {
      const fetchSpy = vi.fn();
      const code = await sessionCommand(homeDir, ["issue"], {
        scope: badScope,
        json: true,
        fetchImpl: fetchSpy as unknown as typeof fetch,
      });
      expect(code).toBe(2);
      expect(fetchSpy).not.toHaveBeenCalled();
      expect(errors.join("\n")).toMatch(/desktop:attach/i);
    },
  );

  it("refuses non-loopback --url so the install token never leaves the host", async () => {
    const installToken = "install-secret-token-loopback-guard-aabbccddeeff0011223344556677";
    const paths = ensureHome(homeDir);
    writeFileSync(paths.token, `${installToken}\n`, { mode: 0o600 });

    const fetchSpy = vi.fn();
    const code = await sessionCommand(homeDir, ["issue"], {
      scope: "desktop:attach",
      url: "https://evil.example.com:4317",
      fetchImpl: fetchSpy as unknown as typeof fetch,
    });
    expect(code).toBe(2);
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(errors.join("\n")).toMatch(/loopback/i);
    expect(errors.join("\n")).not.toContain(installToken);
  });

  it("rejects unknown session subcommand with exit code 2", async () => {
    const code = await sessionCommand(homeDir, ["revoke"], { scope: "desktop:attach" });
    expect(code).toBe(2);
    expect(errors.join("\n")).toMatch(/Usage:/i);
  });

  it("prints human-readable session issue output without leaking the install token", async () => {
    const installToken = "install-secret-token-human-output-00112233445566778899aabbccdd";
    const paths = ensureHome(homeDir);
    writeFileSync(paths.token, `${installToken}\n`, { mode: 0o600 });

    const srv = await startHttpServer((req, res) => {
      if (req.url === "/api/auth/device/issue" && req.method === "POST") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            code: "afd_human_mode_code_123",
            instanceId: "inst-human-01",
            version: CODEDEN_VERSION,
            expiresAt: "2026-11-26T22:10:00.000Z",
          }),
        );
        return;
      }
      res.writeHead(404);
      res.end();
    });
    servers.push(srv);

    const code = await sessionCommand(homeDir, ["issue"], {
      scope: "desktop:attach",
      port: String(srv.port),
      json: false,
    });
    expect(code).toBe(0);
    expect(errors).toEqual([]);
    const out = logs.join("\n");
    expect(out).toContain("afd_human_mode_code_123");
    expect(out).toContain("inst-human-01");
    expect(out).toContain(CODEDEN_VERSION);
    expect(out).not.toContain(installToken);
  });

  it("refuses to emit response if server payload contains the install token", async () => {
    const installToken = "install-secret-token-payload-guard-00112233445566778899aabbcc";
    const paths = ensureHome(homeDir);
    writeFileSync(paths.token, `${installToken}\n`, { mode: 0o600 });

    const srv = await startHttpServer((req, res) => {
      if (req.url === "/api/auth/device/issue" && req.method === "POST") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            code: installToken,
            instanceId: "inst-bad",
            version: CODEDEN_VERSION,
            expiresAt: "2026-11-26T22:10:00.000Z",
          }),
        );
        return;
      }
      res.writeHead(404);
      res.end();
    });
    servers.push(srv);

    const code = await sessionCommand(homeDir, ["issue"], {
      scope: "desktop:attach",
      port: String(srv.port),
      json: true,
    });
    expect(code).toBe(1);
    expect(logs).toEqual([]);
    expect(errors.join("\n")).not.toContain(installToken);
    expect(errors.join("\n")).toMatch(/install token/i);
  });
});
