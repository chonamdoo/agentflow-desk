import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CODEDEN_VERSION, type HostMode } from "@codeden/contracts";
import {
  ensureHome,
  isLoginShellPathApplied,
  RemoteAccessStore,
  resetLoginShellPathApplied,
} from "@codeden/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { parseCli } from "../src/args";
import { runCommand } from "../src/commands";
import { type HostctlAction, hostCommand } from "../src/host-command";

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

function writeMode(modeFile: string, mode: string): void {
  writeFileSync(modeFile, `${mode}\n`, "utf8");
}

function seedAdoptableHome(homeDir: string): {
  readonly oldInstallToken: string;
  readonly oldRunnerToken: string;
} {
  const paths = ensureHome(homeDir);
  const oldInstallToken = "old-install-token-cd6-000000000000000000000000000000000000000000";
  const oldRunnerToken = "old-runner-token-cd6-1111111111111111111111111111111111111111111";
  writeFileSync(paths.token, `${oldInstallToken}\n`, { mode: 0o600 });
  mkdirSync(paths.runnerDir, { recursive: true });
  writeFileSync(
    paths.runnerLock,
    `${JSON.stringify({
      pid: 999_999,
      port: 4999,
      token: oldRunnerToken,
      version: CODEDEN_VERSION,
      protocolVersion: 1,
      runnerId: "old-runner",
      startedAt: "2026-11-26T00:00:00.000Z",
      providers: [],
    })}\n`,
    { mode: 0o600 },
  );
  const store = new RemoteAccessStore(paths.remoteAccess);
  store.createSession({
    label: "Desktop Attach",
    address: "ssh-attach",
    scope: "desktop:attach",
    boundHost: "http://127.0.0.1:54327",
  });
  return { oldInstallToken, oldRunnerToken };
}

describe("codeden host status | resume | adopt", () => {
  let tempDir: string;
  let homeDir: string;
  let modeFile: string;
  let logs: string[];
  let errors: string[];
  const servers: RunningMockServer[] = [];

  beforeEach(() => {
    tempDir = mkdtempSync(join(tmpdir(), "codeden-cli-host-"));
    homeDir = join(tempDir, "home");
    modeFile = join(tempDir, "mode");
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
    rmSync(tempDir, { recursive: true, force: true });
  });

  it("reports host status from mode file when server is stopped (--json and human)", async () => {
    writeMode(modeFile, "quarantine");

    const code = await hostCommand(homeDir, ["status"], {
      json: true,
      modeFile,
      findServer: async () => undefined,
    });
    expect(code).toBe(0);
    expect(errors).toEqual([]);
    const parsed = JSON.parse(logs.join("\n")) as {
      mode: HostMode;
      headlessHost: boolean;
      canResume: boolean;
      instanceId: string | null;
      reason: string;
      serverRunning: boolean;
    };
    expect(parsed.mode).toBe("quarantine");
    expect(parsed.headlessHost).toBe(true);
    expect(parsed.canResume).toBe(false);
    expect(parsed.instanceId).toBeNull();
    expect(parsed.serverRunning).toBe(false);
    expect(parsed.reason.length).toBeGreaterThan(0);

    logs.length = 0;
    writeMode(modeFile, "boot-hold");
    const humanCode = await hostCommand(homeDir, ["status"], {
      json: false,
      modeFile,
      findServer: async () => undefined,
    });
    expect(humanCode).toBe(0);
    expect(logs.join("\n")).toContain("boot-hold");
    expect(logs.join("\n")).toContain("Can resume:");
  });

  it("reports host status from running local server /api/host/status", async () => {
    const installToken = "secret-install-token-status-test-0123456789abcdef";
    const paths = ensureHome(homeDir);
    writeFileSync(paths.token, `${installToken}\n`, { mode: 0o600 });
    writeMode(modeFile, "boot-hold");

    let seenAuth = "";
    const srv = await startHttpServer((req, res) => {
      if (req.url === "/api/health") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            ok: true,
            name: "agentflow",
            version: CODEDEN_VERSION,
            uptimeSec: 12,
            instanceId: "inst-cd6-001",
            hostMode: "boot-hold",
          }),
        );
        return;
      }
      if (req.url === "/api/host/status") {
        seenAuth = req.headers.authorization ?? "";
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            mode: "boot-hold",
            headlessHost: true,
            canResume: true,
            instanceId: "inst-cd6-001",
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
        startedAt: "2026-11-26T00:00:00.000Z",
      }),
    );

    const code = await hostCommand(homeDir, ["status"], {
      json: true,
      modeFile,
    });
    expect(code).toBe(0);
    expect(seenAuth).toBe(`Bearer ${installToken}`);
    const parsed = JSON.parse(logs.join("\n")) as {
      mode: HostMode;
      headlessHost: boolean;
      canResume: boolean;
      instanceId: string | null;
      reason: string;
      serverRunning: boolean;
    };
    expect(parsed).toMatchObject({
      mode: "boot-hold",
      headlessHost: true,
      canResume: true,
      instanceId: "inst-cd6-001",
      serverRunning: true,
    });
    expect(parsed.reason.length).toBeGreaterThan(0);
    expect(logs.join("\n")).not.toContain(installToken);
    expect(errors.join("\n")).not.toContain(installToken);
  });

  it("fails closed to quarantine when mode file is missing and server is stopped", async () => {
    const code = await hostCommand(homeDir, ["status"], {
      json: true,
      modeFile: join(tempDir, "missing-mode"),
      findServer: async () => undefined,
    });
    expect(code).toBe(0);
    const parsed = JSON.parse(logs.join("\n")) as {
      mode: HostMode;
      canResume: boolean;
      reason: string;
    };
    expect(parsed.mode).toBe("quarantine");
    expect(parsed.canResume).toBe(false);
    expect(parsed.reason).toMatch(/unreadable|mode file|ENOENT/i);
  });

  it("resumes ONLY in boot-hold mode (via running server POST /api/host/resume)", async () => {
    const installToken = "secret-install-token-resume-test-0123456789abcdef";
    const paths = ensureHome(homeDir);
    writeFileSync(paths.token, `${installToken}\n`, { mode: 0o600 });
    writeMode(modeFile, "boot-hold");

    let resumeCalled = 0;
    const srv = await startHttpServer((req, res) => {
      if (req.url === "/api/health") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            ok: true,
            name: "agentflow",
            version: CODEDEN_VERSION,
            uptimeSec: 5,
            instanceId: "inst-cd6-resume",
            hostMode: "boot-hold",
          }),
        );
        return;
      }
      if (req.url === "/api/host/status") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            mode: "boot-hold",
            headlessHost: true,
            canResume: true,
            instanceId: "inst-cd6-resume",
          }),
        );
        return;
      }
      if (req.url === "/api/host/resume" && req.method === "POST") {
        expect(req.headers.authorization).toBe(`Bearer ${installToken}`);
        resumeCalled += 1;
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify({ ok: true, mode: "normal", restarting: true }));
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
        startedAt: "2026-11-26T00:00:00.000Z",
      }),
    );

    const code = await hostCommand(homeDir, ["resume"], {
      json: true,
      modeFile,
    });
    expect(code).toBe(0);
    expect(resumeCalled).toBe(1);
    const parsed = JSON.parse(logs.join("\n")) as {
      ok: boolean;
      mode: string;
      restarting: boolean;
    };
    expect(parsed).toMatchObject({ ok: true, mode: "normal", restarting: true });
    expect(logs.join("\n")).not.toContain(installToken);
  });

  it("resumes in boot-hold via hostctl when server is stopped", async () => {
    writeMode(modeFile, "boot-hold");
    const hostctlCalls: HostctlAction[] = [];

    const code = await hostCommand(homeDir, ["resume"], {
      json: true,
      modeFile,
      findServer: async () => undefined,
      runHostctl: async (action) => {
        hostctlCalls.push(action);
        if (action.kind === "resume") writeMode(modeFile, "normal");
      },
    });
    expect(code).toBe(0);
    expect(hostctlCalls).toEqual([{ kind: "resume" }]);
    expect(readFileSync(modeFile, "utf8").trim()).toBe("normal");
  });

  it.each(["quarantine", "adopting", "normal"] as const)(
    "refuses resume when host mode is %s without calling hostctl",
    async (blockedMode) => {
      writeMode(modeFile, blockedMode);
      const hostctlCalls: HostctlAction[] = [];

      const code = await hostCommand(homeDir, ["resume"], {
        json: false,
        modeFile,
        findServer: async () => undefined,
        runHostctl: async (action) => {
          hostctlCalls.push(action);
        },
      });
      expect(code).not.toBe(0);
      expect(hostctlCalls).toEqual([]);
      expect(errors.join("\n")).toContain(blockedMode);
      expect(errors.join("\n")).toMatch(/boot-hold/i);
    },
  );

  it("refuses adopt (both stage and --commit) when Desk server is currently running", async () => {
    seedAdoptableHome(homeDir);
    const paths = ensureHome(homeDir);
    writeMode(modeFile, "adopting");

    const srv = await startHttpServer((req, res) => {
      if (req.url === "/api/health") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            ok: true,
            name: "agentflow",
            version: CODEDEN_VERSION,
            uptimeSec: 1,
            instanceId: "inst-running",
            hostMode: "boot-hold",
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
        startedAt: "2026-11-26T00:00:00.000Z",
      }),
    );

    const hostctlCalls: HostctlAction[] = [];
    const stageCode = await hostCommand(homeDir, ["adopt"], {
      modeFile,
      originalRetired: "i-old-001",
      runHostctl: async (action) => {
        hostctlCalls.push(action);
      },
    });
    expect(stageCode).not.toBe(0);
    expect(errors.join("\n")).toMatch(/running/i);
    expect(hostctlCalls).toEqual([]);

    errors.length = 0;
    const commitCode = await hostCommand(homeDir, ["adopt"], {
      commit: true,
      modeFile,
      readGlobalHold: async () => ({ mode: "pause", drained: true }),
      runHostctl: async (action) => {
        hostctlCalls.push(action);
      },
    });
    expect(commitCode).not.toBe(0);
    expect(errors.join("\n")).toMatch(/running|lock/i);
    expect(hostctlCalls).toEqual([]);
    expect(readFileSync(modeFile, "utf8").trim()).toBe("adopting");
  });

  it("refuses adopt when desk.server.lock is held by a live PID even without server.json", async () => {
    seedAdoptableHome(homeDir);
    writeMode(modeFile, "adopting");
    writeFileSync(join(homeDir, "desk.server.lock"), `${process.pid}\n`, "utf8");

    const hostctlCalls: HostctlAction[] = [];
    const code = await hostCommand(homeDir, ["adopt"], {
      commit: true,
      modeFile,
      findServer: async () => undefined,
      readGlobalHold: async () => ({ mode: "pause", drained: true }),
      runHostctl: async (action) => {
        hostctlCalls.push(action);
      },
    });
    expect(code).not.toBe(0);
    expect(errors.join("\n")).toMatch(/running|lock/i);
    expect(hostctlCalls).toEqual([]);
    expect(readFileSync(modeFile, "utf8").trim()).toBe("adopting");
  });

  it("runs two-phase adopt flow (quarantine -> adopting -> boot-hold, never normal)", async () => {
    const { oldInstallToken, oldRunnerToken } = seedAdoptableHome(homeDir);
    writeMode(modeFile, "quarantine");
    const hostctlCalls: HostctlAction[] = [];

    const missingRetireCode = await hostCommand(homeDir, ["adopt"], {
      modeFile,
      findServer: async () => undefined,
      runHostctl: async (action) => {
        hostctlCalls.push(action);
      },
    });
    expect(missingRetireCode).toBe(2);
    expect(errors.join("\n")).toMatch(/--original-retired/);
    expect(hostctlCalls).toEqual([]);

    errors.length = 0;
    logs.length = 0;
    const stageCode = await hostCommand(homeDir, ["adopt"], {
      json: true,
      modeFile,
      originalRetired: "i-0retired999",
      findServer: async () => undefined,
      runHostctl: async (action) => {
        hostctlCalls.push(action);
        if (action.kind === "adopt-begin") writeMode(modeFile, "adopting");
      },
    });
    expect(stageCode).toBe(0);
    expect(hostctlCalls).toEqual([{ kind: "adopt-begin", originalRetired: "i-0retired999" }]);
    expect(readFileSync(modeFile, "utf8").trim()).toBe("adopting");
    const stagePayload = JSON.parse(logs.join("\n")) as {
      ok: boolean;
      mode: HostMode;
      originalRetired: string;
    };
    expect(stagePayload).toMatchObject({
      ok: true,
      mode: "adopting",
      originalRetired: "i-0retired999",
    });

    logs.length = 0;
    errors.length = 0;
    const undrainedCode = await hostCommand(homeDir, ["adopt"], {
      commit: true,
      modeFile,
      findServer: async () => undefined,
      readGlobalHold: async () => ({ mode: "pause", drained: false }),
      runHostctl: async (action) => {
        hostctlCalls.push(action);
      },
    });
    expect(undrainedCode).not.toBe(0);
    expect(errors.join("\n")).toMatch(/drained|global hold/i);
    expect(readFileSync(modeFile, "utf8").trim()).toBe("adopting");

    logs.length = 0;
    errors.length = 0;
    const commitCode = await hostCommand(homeDir, ["adopt"], {
      commit: true,
      json: true,
      modeFile,
      findServer: async () => undefined,
      readGlobalHold: async () => ({ mode: "pause", drained: true }),
      runHostctl: async (action) => {
        hostctlCalls.push(action);
        if (action.kind === "adopt-commit") writeMode(modeFile, "boot-hold");
      },
    });
    expect(commitCode).toBe(0);
    expect(errors).toEqual([]);
    expect(hostctlCalls).toEqual([
      { kind: "adopt-begin", originalRetired: "i-0retired999" },
      { kind: "adopt-commit" },
    ]);
    expect(readFileSync(modeFile, "utf8").trim()).toBe("boot-hold");
    const commitPayload = JSON.parse(logs.join("\n")) as {
      ok: boolean;
      mode: HostMode;
      installTokenReissued: boolean;
      runnerTokenReissued: boolean;
      sessionsWiped: number;
    };
    expect(commitPayload.ok).toBe(true);
    expect(commitPayload.mode).toBe("boot-hold");
    expect(commitPayload.installTokenReissued).toBe(true);
    expect(commitPayload.runnerTokenReissued).toBe(true);
    expect(commitPayload.sessionsWiped).toBe(1);

    const paths = ensureHome(homeDir);
    const newInstallToken = readFileSync(paths.token, "utf8").trim();
    const newRunnerLock = JSON.parse(readFileSync(paths.runnerLock, "utf8")) as { token: string };
    expect(newInstallToken).not.toBe(oldInstallToken);
    expect(newRunnerLock.token).not.toBe(oldRunnerToken);
    expect(new RemoteAccessStore(paths.remoteAccess).liveSessions()).toEqual([]);
    expect(logs.join("\n")).not.toContain(newInstallToken);
    expect(logs.join("\n")).not.toContain(oldInstallToken);
    expect(existsSync(join(homeDir, "desk.server.lock"))).toBe(false);
  });

  it("dispatches codeden host status via parseCli and runCommand", async () => {
    writeMode(modeFile, "boot-hold");
    const args = ["host", "status", "--home", homeDir, "--mode-file", modeFile, "--json"];
    const code = await runCommand(args, parseCli(args));
    expect(code).toBe(0);
    const parsed = JSON.parse(logs.join("\n")) as { mode: HostMode; canResume: boolean };
    expect(parsed.mode).toBe("boot-hold");
    expect(parsed.canResume).toBe(true);
  });

  it("refuses adopt --commit directly from quarantine, normal, or boot-hold", async () => {
    seedAdoptableHome(homeDir);
    const hostctlCalls: HostctlAction[] = [];

    for (const disallowedMode of ["quarantine", "normal", "boot-hold"] as const) {
      errors.length = 0;
      writeMode(modeFile, disallowedMode);
      const code = await hostCommand(homeDir, ["adopt"], {
        commit: true,
        modeFile,
        findServer: async () => undefined,
        readGlobalHold: async () => ({ mode: "pause", drained: true }),
        runHostctl: async (action) => {
          hostctlCalls.push(action);
        },
      });
      expect(code).toBe(1);
      expect(errors.join("\n")).toContain(disallowedMode);
      expect(readFileSync(modeFile, "utf8").trim()).toBe(disallowedMode);
    }
    expect(hostctlCalls).toEqual([]);
  });

  it("leaves host in adopting mode if adopt sanitization fails before commit", async () => {
    seedAdoptableHome(homeDir);
    writeMode(modeFile, "adopting");
    const hostctlCalls: HostctlAction[] = [];

    const code = await hostCommand(homeDir, ["adopt"], {
      commit: true,
      modeFile,
      findServer: async () => undefined,
      readGlobalHold: async () => ({ mode: "pause", drained: true }),
      adoptHost: async () => {
        throw new Error("ENOSPC: no space left on device");
      },
      runHostctl: async (action) => {
        hostctlCalls.push(action);
        if (action.kind === "adopt-commit") writeMode(modeFile, "boot-hold");
      },
    });
    expect(code).toBe(1);
    expect(errors.join("\n")).toMatch(/ENOSPC/);
    expect(hostctlCalls).toEqual([]);
    expect(readFileSync(modeFile, "utf8").trim()).toBe("adopting");
  });

  it("refuses resume against a running server that is already in normal mode", async () => {
    const installToken = "secret-install-token-normal-resume-0123456789abcdef";
    const paths = ensureHome(homeDir);
    writeFileSync(paths.token, `${installToken}\n`, { mode: 0o600 });
    writeMode(modeFile, "normal");

    let resumeHits = 0;
    const srv = await startHttpServer((req, res) => {
      if (req.url === "/api/health") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            ok: true,
            name: "agentflow",
            version: CODEDEN_VERSION,
            uptimeSec: 5,
            instanceId: "inst-normal",
            hostMode: "normal",
          }),
        );
        return;
      }
      if (req.url === "/api/host/status") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            mode: "normal",
            headlessHost: true,
            canResume: false,
            instanceId: "inst-normal",
          }),
        );
        return;
      }
      if (req.url === "/api/host/resume") {
        resumeHits += 1;
        res.writeHead(409, { "content-type": "application/json" });
        res.end(JSON.stringify({ error: { code: "host_resume_forbidden", message: "forbidden" } }));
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
        startedAt: "2026-11-26T00:00:00.000Z",
      }),
    );

    const code = await hostCommand(homeDir, ["resume"], { modeFile });
    expect(code).toBe(1);
    expect(resumeHits).toBe(0);
    expect(errors.join("\n")).toMatch(/boot-hold/i);
    expect(errors.join("\n")).not.toContain(installToken);
  });

  it("initializes login-shell path for af global-hold check and adopts cleanly when stale server.json references a dead PID", async () => {
    const paths = ensureHome(homeDir);
    seedAdoptableHome(homeDir);
    writeMode(modeFile, "adopting");
    writeFileSync(
      paths.serverLock,
      JSON.stringify({
        pid: 999_999_999,
        port: 4317,
        version: CODEDEN_VERSION,
        startedAt: "2026-11-26T00:00:00.000Z",
      }),
      { mode: 0o600 },
    );

    const stateRoot = join(tempDir, "af-state");
    mkdirSync(stateRoot, { recursive: true });
    const fakeAf = join(tempDir, "fake-af.sh");
    writeFileSync(
      fakeAf,
      `#!/bin/sh
printf '{"global":{"hold":{"mode":"pause","drained":true}}}\n'
`,
      "utf8",
    );
    chmodSync(fakeAf, 0o755);
    writeFileSync(
      join(stateRoot, "tools.lock.json"),
      JSON.stringify({
        schema: 1,
        af: { path: fakeAf, sha256: "stub-sha256", version: "2.0.0-stub" },
        providers: {
          claude: { path: "/usr/local/bin/claude-stub", sha256: "claude-sha" },
          codex: null,
        },
        path_env: "/usr/local/bin:/usr/bin:/bin",
      }),
      "utf8",
    );

    const prevStateRoot = process.env.AGENT_FLOW_STATE_ROOT;
    process.env.AGENT_FLOW_STATE_ROOT = stateRoot;
    resetLoginShellPathApplied();
    try {
      expect(isLoginShellPathApplied()).toBe(false);
      const code = await hostCommand(homeDir, ["adopt"], {
        commit: true,
        json: true,
        modeFile,
        runHostctl: async (action) => {
          if (action.kind === "adopt-commit") writeMode(modeFile, "boot-hold");
        },
      });
      expect(code, errors.join("\n")).toBe(0);
      expect(isLoginShellPathApplied()).toBe(true);
      expect(readFileSync(modeFile, "utf8").trim()).toBe("boot-hold");
      expect(existsSync(paths.serverLock)).toBe(false);
    } finally {
      if (prevStateRoot === undefined) {
        delete process.env.AGENT_FLOW_STATE_ROOT;
      } else {
        process.env.AGENT_FLOW_STATE_ROOT = prevStateRoot;
      }
      resetLoginShellPathApplied();
    }
  });
});
