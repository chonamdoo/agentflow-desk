import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { readLoginShellPath } from "@codeden/providers";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { connect } from "../src/main/connection";
import { rotateLog, ServerProcess, ServerStartError } from "../src/main/server-process";
import { serverLog } from "../src/server/log";

const STUCK = resolve(__dirname, "support/stuck-server.mjs");
const dirs: string[] = [];

function isPidAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    if (process.platform === "linux") {
      const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
      return stat[stat.lastIndexOf(")") + 2] !== "Z";
    }
    return true;
  } catch {
    return false;
  }
}

function stuckServer(
  log: string[],
  home = mkdtempSync(join(tmpdir(), "codeden-server-process-")),
  opts: {
    platform?: NodeJS.Platform;
    readLoginShellPath?: (opts?: { signal?: AbortSignal }) => Promise<string | null>;
    startupTimeoutMs?: number;
  } = {},
) {
  dirs.push(home);
  return new ServerProcess({
    entry: STUCK,
    startupTimeoutMs: opts.startupTimeoutMs,
    home,
    port: 1,
    fake: true,
    logFile: join(home, "logs", "desktop-server.log"),
    onUpdateCommand: () => {},
    onUnexpectedExit: () => {},
    log: (m) => log.push(m),
    platform: opts.platform,
    readLoginShellPath: opts.readLoginShellPath,
  });
}

beforeEach(() => {
  vi.stubEnv("SHELL", join(tmpdir(), "codeden-test-missing-shell"));
});

afterEach(() => {
  vi.unstubAllEnvs();
  delete process.env.STUCK_SERVER_MODE;
  for (const dir of dirs.splice(0)) rmSync(dir, { recursive: true, force: true });
});

describe("ServerProcess.start", () => {
  it("passes the macOS login shell's PATH to the server", async () => {
    const home = mkdtempSync(join(tmpdir(), "codeden-shell-path-"));
    const systemPath = "/usr/bin:/bin:/usr/sbin:/sbin";
    const server = stuckServer([], home, {
      platform: "darwin",
      readLoginShellPath: async () => `/mock/nvm/bin:/mock/homebrew/bin:${systemPath}`,
    });
    vi.stubEnv("SHELL", "/bin/zsh");
    vi.stubEnv("ZDOTDIR", home);
    vi.stubEnv("PATH", systemPath);
    vi.stubEnv("STUCK_SERVER_MODE", "record-path");
    try {
      await server.start();
      const path = readFileSync(join(home, "server-path"), "utf8");
      expect(path.split(":").slice(0, 2)).toEqual(["/mock/nvm/bin", "/mock/homebrew/bin"]);
      expect(process.env.PATH).toBe(systemPath);
    } finally {
      await server.stop({ stopRunner: false, timeoutMs: 100, graceMs: 100 });
    }
  });

  it("skips reading the login shell PATH when CODEDEN_LOGIN_SHELL is 0", async () => {
    const home = mkdtempSync(join(tmpdir(), "codeden-shell-path-off-"));
    const systemPath = "/usr/bin:/bin:/usr/sbin:/sbin";
    const server = stuckServer([], home, {
      platform: "darwin",
    });
    vi.stubEnv("CODEDEN_LOGIN_SHELL", "0");
    vi.stubEnv("SHELL", "/bin/zsh");
    vi.stubEnv("ZDOTDIR", home);
    vi.stubEnv("PATH", systemPath);
    vi.stubEnv("STUCK_SERVER_MODE", "record-path");
    try {
      await server.start();
      const path = readFileSync(join(home, "server-path"), "utf8");
      expect(path).toBe(systemPath);
      expect(path).not.toContain("homebrew/bin");
    } finally {
      await server.stop({ stopRunner: false, timeoutMs: 100, graceMs: 100 });
    }
  });

  it("preserves launcher-provided PATH entries when merging macOS login shell PATH", async () => {
    const home = mkdtempSync(join(tmpdir(), "codeden-shell-launcher-path-"));
    dirs.push(home);
    const systemPath = "/custom/launcher/bin:/usr/bin:/bin:/usr/sbin:/sbin";
    const server = stuckServer([], home, {
      platform: "darwin",
      readLoginShellPath: async () => "/mock/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin",
    });
    vi.stubEnv("SHELL", "/bin/zsh");
    vi.stubEnv("ZDOTDIR", home);
    vi.stubEnv("PATH", systemPath);
    vi.stubEnv("STUCK_SERVER_MODE", "record-path");
    try {
      await server.start();
      const path = readFileSync(join(home, "server-path"), "utf8");
      expect(path.split(":").slice(0, 2)).toEqual(["/custom/launcher/bin", "/mock/homebrew/bin"]);
      expect(process.env.PATH).toBe(systemPath);
    } finally {
      await server.stop({ stopRunner: false, timeoutMs: 100, graceMs: 100 });
    }
  });

  it("tells the forked server to keep its PATH when the macOS login shell returns no PATH", async () => {
    const home = mkdtempSync(join(tmpdir(), "codeden-shell-path-unavailable-"));
    const read = vi.fn(async () => null);
    const server = stuckServer([], home, { platform: "darwin", readLoginShellPath: read });
    const path = process.env.PATH;
    vi.stubEnv("STUCK_SERVER_MODE", "record-path");
    vi.stubEnv("CODEDEN_LOGIN_SHELL_APPLIED", undefined);
    try {
      await server.start();
      expect(read).toHaveBeenCalledOnce();
      expect(readFileSync(join(home, "server-path"), "utf8")).toBe(path);
      expect(readFileSync(join(home, "server-shell-applied"), "utf8")).toBe("1");
    } finally {
      await server.stop({ stopRunner: false, timeoutMs: 100, graceMs: 100 });
    }
  });
  it("rejects startup and stops a child that never reports readiness", async () => {
    vi.stubEnv("STUCK_SERVER_MODE", "no-ready");
    const server = stuckServer([], undefined, { startupTimeoutMs: 100 });
    try {
      await expect(server.start()).rejects.toThrow("startup deadline");
    } finally {
      await server.stop({ stopRunner: false, timeoutMs: 100 });
    }
  });
});

describe("ServerProcess.stop", () => {
  it("stops a server whose close never finishes", async () => {
    const log: string[] = [];
    const server = stuckServer(log);
    await server.start();
    const started = Date.now();
    await server.stop({ stopRunner: false, timeoutMs: 200, graceMs: 2_000 });
    expect(Date.now() - started).toBeLessThan(5_000);
    expect(server.pid).toBeUndefined();
    expect(log).toContain("server: did not exit in time; stopping it");
  });

  it("kills a server that also ignores SIGTERM, instead of waiting for it forever", async () => {
    process.env.STUCK_SERVER_MODE = "ignore-term";
    const log: string[] = [];
    const server = stuckServer(log);
    await server.start();
    const started = Date.now();
    await server.stop({ stopRunner: false, timeoutMs: 200, graceMs: 300 });
    expect(Date.now() - started).toBeLessThan(5_000);
    expect(server.pid).toBeUndefined();
    expect(log.includes("server: still running; killing it")).toBe(process.platform !== "win32");
  });

  it("aborts cleanly when stop is called before start finishes", async () => {
    process.env.STUCK_SERVER_MODE = "delayed-ready";
    const home = mkdtempSync(join(tmpdir(), "codeden-server-abort-"));
    dirs.push(home);
    const server = stuckServer([], home);
    const startPromise = server.start();
    await vi.waitUntil(() => server.pid !== undefined, { timeout: 3_000, interval: 20 });
    await server.stop({ stopRunner: false, timeoutMs: 100, graceMs: 100 });
    await expect(startPromise).rejects.toThrow("Server start cancelled");
    expect(server.pid).toBeUndefined();
  });

  it("aborts cleanly when signal is aborted before fork", async () => {
    const home = mkdtempSync(join(tmpdir(), "codeden-server-pre-fork-abort-"));
    dirs.push(home);
    const server = stuckServer([], home);
    const controller = new AbortController();
    controller.abort();
    await expect(server.start(controller.signal)).rejects.toThrow("Server start cancelled");
    expect(server.pid).toBeUndefined();
  });

  it("aborts cleanly and kills child when signal is aborted while waiting for ready", async () => {
    process.env.STUCK_SERVER_MODE = "delayed-ready";
    const home = mkdtempSync(join(tmpdir(), "codeden-server-in-flight-abort-"));
    dirs.push(home);
    const server = stuckServer([], home);
    const controller = new AbortController();
    const startPromise = server.start(controller.signal);
    await vi.waitUntil(() => server.pid !== undefined, { timeout: 3_000, interval: 20 });
    controller.abort();
    await expect(startPromise).rejects.toThrow("Server start cancelled");
    await vi.waitUntil(() => server.pid === undefined, { timeout: 3_000, interval: 20 });
    expect(server.pid).toBeUndefined();
  });

  it("aborts macOS login-shell PATH discovery and kills the hanging shell immediately", async () => {
    const home = mkdtempSync(join(tmpdir(), "codeden-shell-discovery-abort-"));
    const pidFile = join(home, "shell-pids.txt");
    const fakeShell = join(home, "hang-shell.sh");
    const probeStarted = Promise.withResolvers<void>();
    const probeAborted = vi.fn();
    if (process.platform !== "win32") {
      writeFileSync(
        fakeShell,
        `#!/bin/sh\nsleep 30 &\nbg=$!\nprintf "%s\\n%s\\n" "$$" "$bg" > "${pidFile}"\nwait\n`,
      );
      chmodSync(fakeShell, 0o755);
      vi.stubEnv("SHELL", fakeShell);
    }
    const server = stuckServer([], home, {
      platform: "darwin",
      readLoginShellPath: ({ signal } = {}) => {
        if (process.platform !== "win32") return readLoginShellPath({ timeoutMs: 30_000, signal });
        return new Promise((resolve) => {
          signal?.addEventListener(
            "abort",
            () => {
              probeAborted();
              resolve(null);
            },
            { once: true },
          );
          probeStarted.resolve();
        });
      },
    });
    const controller = new AbortController();
    const started = Date.now();
    const startPromise = server.start(controller.signal);
    try {
      if (process.platform === "win32") {
        await probeStarted.promise;
      } else {
        await vi.waitUntil(
          () =>
            existsSync(pidFile) && readFileSync(pidFile, "utf8").trim().split("\n").length === 2,
          { timeout: 3_000, interval: 20 },
        );
      }
      controller.abort();
      await expect(startPromise).rejects.toThrow("Server start cancelled");
      expect(Date.now() - started).toBeLessThan(3_000);
      expect(server.pid).toBeUndefined();
      if (process.platform === "win32") {
        expect(probeAborted).toHaveBeenCalledOnce();
      } else {
        const pids = readFileSync(pidFile, "utf8").trim().split("\n").map(Number);
        await vi.waitUntil(() => pids.every((pid) => !isPidAlive(pid)), {
          timeout: 3_000,
          interval: 20,
        });
        expect(pids.every((pid) => !isPidAlive(pid))).toBe(true);
      }
    } finally {
      controller.abort();
      await startPromise.catch(() => undefined);
    }
  });

  it("stops a child that installed its SIGTERM handler before reporting server readiness", async () => {
    process.env.STUCK_SERVER_MODE = "delayed-ignore-term";
    const home = mkdtempSync(join(tmpdir(), "codeden-server-sigkill-abort-"));
    dirs.push(home);
    const server = stuckServer([], home);
    const controller = new AbortController();
    const start = server.start(controller.signal);
    void start.catch(() => undefined);
    const stopOptions = { stopRunner: false, timeoutMs: 100, graceMs: 500 };
    try {
      await vi.waitUntil(() => existsSync(join(home, "server-listening")), {
        timeout: 3_000,
        interval: 20,
      });
      const childPid = server.pid;
      if (!childPid) throw new Error("fixture did not start");
      controller.abort();
      const stopping = server.stop(stopOptions);
      await expect(start).rejects.toThrow("Server start cancelled");
      expect(server.pid).toBeUndefined();
      expect(() => process.kill(childPid, 0)).toThrow();
      expect(existsSync(join(home, "server-sigterm"))).toBe(process.platform !== "win32");
      await stopping;
    } finally {
      await server.stop(stopOptions);
    }
  });

  it("aborts connect when signal is aborted before retry", async () => {
    const home = mkdtempSync(join(tmpdir(), "codeden-connect-abort-"));
    dirs.push(home);
    const controller = new AbortController();
    controller.abort();
    await expect(
      connect({
        args: { home, port: 4317, hidden: false, fake: true, deepLink: null },
        serverEntry: STUCK,
        signal: controller.signal,
        onUpdateCommand: () => {},
        onUnexpectedExit: () => {},
        log: () => {},
      }),
    ).rejects.toThrow("Server start cancelled");
  });

  it("stops retry on port 0 when connect is aborted after EADDRINUSE", async () => {
    const home = mkdtempSync(join(tmpdir(), "codeden-connect-port0-abort-"));
    dirs.push(home);
    const controller = new AbortController();
    const created: unknown[] = [];
    await expect(
      connect({
        args: { home, port: null, hidden: false, fake: true, deepLink: null },
        serverEntry: STUCK,
        signal: controller.signal,
        onServerCreated: (s) => {
          created.push(s);
          vi.spyOn(s, "start").mockImplementation(async () => {
            controller.abort();
            throw new ServerStartError("address already in use", "EADDRINUSE");
          });
        },
        onUpdateCommand: () => {},
        onUnexpectedExit: () => {},
        log: () => {},
      }),
    ).rejects.toThrow("Server start cancelled");
    expect(created.length).toBe(1);
  });
});

describe("the server log", () => {
  it("is moved aside once it grows past the limit, keeping one old copy", () => {
    const home = mkdtempSync(join(tmpdir(), "codeden-server-log-"));
    dirs.push(home);
    const file = join(home, "desktop-server.log");
    rotateLog(file, 10); // no log yet: nothing happens
    writeFileSync(file, "short\n");
    rotateLog(file, 10);
    expect(readFileSync(file, "utf8")).toBe("short\n");
    writeFileSync(file, "a much longer log\n");
    rotateLog(file, 10);
    expect(existsSync(file)).toBe(false);
    expect(readFileSync(`${file}.1`, "utf8")).toBe("a much longer log\n");
  });

  it("writes every server line with a timestamp, without CODEDEN_DEBUG", () => {
    const lines: string[] = [];
    const log = serverLog(
      (line) => lines.push(line),
      () => new Date("2026-11-10T12:00:00.000Z"),
    );
    log("worktree cleanup: could not remove C:\\wt\\demo\\abcd1234");
    expect(lines).toEqual([
      "2026-11-10T12:00:00.000Z [codeden] worktree cleanup: could not remove C:\\wt\\demo\\abcd1234",
    ]);
  });
});
