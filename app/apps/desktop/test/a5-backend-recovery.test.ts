import { type ChildProcess, fork, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { connect } from "../src/main/connection";
import {
  clearDesktopBackendRecord,
  type DesktopBackendRecord,
  homeFiles,
  inspectProcess,
  isProcessAlive,
  readDesktopBackendRecord,
  recordDesktopBackend,
  recoverOrphanedBackend,
  verifyBackendIdentity,
  writeDesktopBackendRecord,
} from "../src/main/server-plan";

const STUCK = resolve(__dirname, "support/stuck-server.mjs");
const dirs: string[] = [];
const children: ChildProcess[] = [];

function makeHome(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  dirs.push(dir);
  return dir;
}

function writeInstallToken(home: string): string {
  const token = "a".repeat(48);
  writeFileSync(homeFiles(home).token, `${token}\n`, "utf8");
  return token;
}

afterEach(async () => {
  for (const child of children.splice(0)) {
    try {
      child.kill("SIGKILL");
    } catch {}
  }
  for (const dir of dirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

describe("A5 backend identity verification (t3code#41401)", () => {
  it("matches exact identity including paths with spaces and rejects prefix collisions or mismatches", () => {
    const home = "/Users/tester/My Desk Home";
    const entry = "/Applications/AgentFlow Desk.app/Contents/Resources/app/dist/server.js";
    const commandLine = `/usr/bin/node ${entry} --home ${home} --port 4317`;
    const record: DesktopBackendRecord = {
      pid: 424242,
      port: 4317,
      home,
      entry,
      startedAt: "2026-11-24T00:00:00.000Z",
      processStartTime: "Tue Nov 24 04:30:12 2026",
      commandLine,
    };

    expect(
      verifyBackendIdentity(record, home, {
        startTime: "Tue Nov 24 04:30:12 2026",
        commandLine,
      }),
    ).toBe(true);

    expect(
      verifyBackendIdentity(record, home, {
        startTime: "Tue Nov 24 04:30:13 2026",
        commandLine,
      }),
    ).toBe(false);

    expect(
      verifyBackendIdentity(record, home, {
        startTime: "Tue Nov 24 04:30:12 2026",
        commandLine: `/usr/bin/node ${entry} --home ${home} 2 --port 4317`,
      }),
    ).toBe(false);

    expect(
      verifyBackendIdentity(record, "/Users/tester/Other Home", {
        startTime: "Tue Nov 24 04:30:12 2026",
        commandLine,
      }),
    ).toBe(false);

    expect(
      verifyBackendIdentity(
        {
          ...record,
          commandLine: "/usr/bin/sleep 999",
        },
        home,
        {
          startTime: "Tue Nov 24 04:30:12 2026",
          commandLine: "/usr/bin/sleep 999",
        },
      ),
    ).toBe(false);

    expect(verifyBackendIdentity(record, home, null)).toBe(false);
    expect(
      verifyBackendIdentity({ ...record, pid: 1 }, home, {
        startTime: record.processStartTime,
        commandLine,
      }),
    ).toBe(false);
    expect(
      verifyBackendIdentity({ ...record, pid: process.pid }, home, {
        startTime: record.processStartTime,
        commandLine,
      }),
    ).toBe(false);
  });

  it("never signals protected PIDs, foreign processes, or PIDs reused between SIGTERM and SIGKILL", async () => {
    const home = makeHome("afdesk-a5-guards-");
    const entry = "/opt/afdesk/dist/server.js";
    const commandLine = `/usr/bin/node ${entry} --home ${resolve(home)} --port 4317`;
    const sendSignal = vi.fn();

    for (const protectedPid of [1, process.pid, process.ppid]) {
      const record: DesktopBackendRecord = {
        pid: protectedPid,
        port: 4317,
        home: resolve(home),
        entry,
        startedAt: "2026-11-24T00:00:00.000Z",
        processStartTime: "12345",
        commandLine,
      };
      const removeBackend = vi.fn();
      const result = await recoverOrphanedBackend(home, {
        deps: {
          readBackend: () => record,
          removeBackend,
          readServerLock: () => null,
          removeServerLock: vi.fn(),
          isAlive: () => true,
          healthy: async () => false,
          inspectProcess: () => ({ startTime: "12345", commandLine }),
          sendSignal,
        },
      });
      expect(result).toEqual({ outcome: "refused-mismatch", pid: protectedPid });
      expect(removeBackend).toHaveBeenCalledOnce();
    }
    expect(sendSignal).not.toHaveBeenCalled();

    const reusedPid = 987654;
    const record: DesktopBackendRecord = {
      pid: reusedPid,
      port: 4317,
      home: resolve(home),
      entry,
      startedAt: "2026-11-24T00:00:00.000Z",
      processStartTime: "12345",
      commandLine,
    };
    let inspectCalls = 0;
    const toctouResult = await recoverOrphanedBackend(home, {
      termGraceMs: 20,
      killGraceMs: 20,
      pollIntervalMs: 5,
      deps: {
        readBackend: () => record,
        removeBackend: vi.fn(),
        readServerLock: () => null,
        removeServerLock: vi.fn(),
        isAlive: () => true,
        healthy: async () => false,
        inspectProcess: () => {
          inspectCalls += 1;
          return inspectCalls === 1
            ? { startTime: "12345", commandLine }
            : { startTime: "99999", commandLine: "/usr/bin/unrelated-daemon" };
        },
        sendSignal,
        sleep: async () => undefined,
        now: (() => {
          let t = 0;
          return () => {
            t += 25;
            return t;
          };
        })(),
      },
    });
    expect(toctouResult).toEqual({ outcome: "refused-mismatch", pid: reusedPid });
    expect(sendSignal).toHaveBeenCalledTimes(1);
    expect(sendSignal).toHaveBeenCalledWith(reusedPid, "SIGTERM");
  });

  it("clearDesktopBackendRecord preserves a newer PID record when an older PID exits", () => {
    const home = makeHome("afdesk-a5-clear-");
    const rec: DesktopBackendRecord = {
      pid: 22222,
      port: 4317,
      home: resolve(home),
      entry: "/opt/afdesk/dist/server.js",
      startedAt: "2026-11-24T00:00:00.000Z",
      processStartTime: "555",
      commandLine: `/usr/bin/node /opt/afdesk/dist/server.js --home ${resolve(home)} --port 4317`,
    };
    writeDesktopBackendRecord(home, rec);
    clearDesktopBackendRecord(home, 11111);
    expect(readDesktopBackendRecord(home)).toEqual(rec);
    clearDesktopBackendRecord(home, 22222);
    expect(readDesktopBackendRecord(home)).toBeNull();
  });
});

describe("A5 live process recovery and connect integration (t3code#41401)", () => {
  it("refuses to signal a real foreign process whose PID is forged into backend.json", async () => {
    const home = makeHome("afdesk-a5-foreign-");
    const foreign = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], {
      stdio: "ignore",
    });
    children.push(foreign);
    const foreignPid = foreign.pid;
    if (!foreignPid) throw new Error("foreign process did not spawn");

    const liveIdentity = inspectProcess(foreignPid);
    expect(liveIdentity).not.toBeNull();

    writeDesktopBackendRecord(home, {
      pid: foreignPid,
      port: 1,
      home: resolve(home),
      entry: STUCK,
      startedAt: new Date().toISOString(),
      processStartTime: liveIdentity?.startTime ?? "unknown",
      commandLine: `${process.execPath} ${STUCK} --home ${resolve(home)} --port 1`,
    });

    const logs: string[] = [];
    const result = await recoverOrphanedBackend(home, {
      log: (m) => logs.push(m),
      termGraceMs: 200,
      killGraceMs: 200,
    });
    expect(result).toEqual({ outcome: "refused-mismatch", pid: foreignPid });
    expect(isProcessAlive(foreignPid)).toBe(true);
    expect(readDesktopBackendRecord(home)).toBeNull();
    expect(logs.some((l) => l.includes("identity mismatch"))).toBe(true);
  });

  it("recovers a frozen own-app child ignoring SIGTERM via SIGKILL escalation and cleans locks", async () => {
    const home = makeHome("afdesk-a5-sigkill-");
    mkdirSync(homeFiles(home).desktop, { recursive: true });
    const child = fork(STUCK, ["--home", resolve(home), "--port", "1"], {
      stdio: ["ignore", "ignore", "ignore", "ipc"],
      env: { ...process.env, STUCK_SERVER_MODE: "ignore-term" },
    });
    children.push(child);
    await new Promise<void>((res, rej) => {
      child.once("message", () => res());
      child.once("error", rej);
    });
    const childPid = child.pid;
    if (!childPid) throw new Error("stuck child did not spawn");

    const recorded = recordDesktopBackend(home, { pid: childPid, port: 1, entry: STUCK });
    expect(recorded).not.toBeNull();
    writeFileSync(
      homeFiles(home).serverLock,
      JSON.stringify({
        pid: childPid,
        port: 1,
        version: "0.0.0",
        startedAt: new Date().toISOString(),
      }),
    );

    const logs: string[] = [];
    const result = await recoverOrphanedBackend(home, {
      log: (m) => logs.push(m),
      termGraceMs: 250,
      killGraceMs: 2_000,
      pollIntervalMs: 25,
    });
    expect(result).toEqual({ outcome: "recovered", pid: childPid, signal: "SIGKILL" });
    await vi.waitUntil(() => !isProcessAlive(childPid), { timeout: 2_000, interval: 20 });
    expect(readDesktopBackendRecord(home)).toBeNull();
    expect(existsSync(homeFiles(home).serverLock)).toBe(false);
    expect(logs.some((l) => l.includes("SIGKILL"))).toBe(true);
  });

  it("does not signal a healthy own-app backend", async () => {
    const home = makeHome("afdesk-a5-healthy-");
    const httpServer = createServer((req, res) => {
      if (req.url === "/api/health") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            ok: true,
            name: "codeden",
            version: "0.1.0",
            uptimeSec: 1,
          }),
        );
        return;
      }
      res.writeHead(404);
      res.end();
    });
    await new Promise<void>((res) => httpServer.listen(0, "127.0.0.1", res));
    const port = (httpServer.address() as AddressInfo).port;
    const child = fork(STUCK, ["--home", resolve(home), "--port", String(port)], {
      stdio: ["ignore", "ignore", "ignore", "ipc"],
    });
    children.push(child);
    try {
      await new Promise<void>((res, rej) => {
        child.once("message", () => res());
        child.once("error", rej);
      });
      const childPid = child.pid;
      if (!childPid) throw new Error("child did not spawn");
      const rec = recordDesktopBackend(home, { pid: childPid, port, entry: STUCK });
      expect(rec).not.toBeNull();

      const result = await recoverOrphanedBackend(home, { termGraceMs: 200, killGraceMs: 200 });
      expect(result).toEqual({ outcome: "healthy", pid: childPid, port });
      expect(isProcessAlive(childPid)).toBe(true);
      expect(readDesktopBackendRecord(home)?.pid).toBe(childPid);
    } finally {
      await new Promise<void>((res) => httpServer.close(() => res()));
    }
  });

  it("connect() recovers an orphaned frozen own-app backend via SIGTERM, writes fresh backend.json, and clears it on stop", async () => {
    const home = makeHome("afdesk-a5-connect-");
    writeInstallToken(home);

    const orphan = fork(STUCK, ["--home", resolve(home), "--port", "1"], {
      stdio: ["ignore", "ignore", "ignore", "ipc"],
    });
    children.push(orphan);
    await new Promise<void>((res, rej) => {
      orphan.once("message", () => res());
      orphan.once("error", rej);
    });
    const orphanPid = orphan.pid;
    if (!orphanPid) throw new Error("orphan did not spawn");
    const orphanRecord = recordDesktopBackend(home, { pid: orphanPid, port: 1, entry: STUCK });
    expect(orphanRecord).not.toBeNull();

    const logs: string[] = [];
    const conn = await connect({
      args: { home, port: 1, hidden: true, fake: true, deepLink: null },
      serverEntry: STUCK,
      onUpdateCommand: () => {},
      onUnexpectedExit: () => {},
      log: (m) => logs.push(m),
      recovery: { termGraceMs: 1_500, killGraceMs: 1_000, pollIntervalMs: 25 },
    });
    try {
      expect(isProcessAlive(orphanPid)).toBe(false);
      expect(conn.server).not.toBeNull();
      const freshPid = conn.server?.pid;
      expect(freshPid).toBeDefined();
      expect(freshPid).not.toBe(orphanPid);
      const freshRecord = readDesktopBackendRecord(home);
      expect(freshRecord).not.toBeNull();
      expect(freshRecord?.pid).toBe(freshPid);
      expect(freshRecord?.home).toBe(resolve(home));
      expect(freshRecord?.entry).toBe(STUCK);
      expect(logs.some((l) => l.includes(`recovering frozen own backend pid ${orphanPid}`))).toBe(
        true,
      );
    } finally {
      await conn.server?.stop({ stopRunner: false, timeoutMs: 200, graceMs: 500 });
    }
    expect(readDesktopBackendRecord(home)).toBeNull();
  });

  it("never signals an unhealthy server recorded only in server.json (CLI-started, no backend.json)", async () => {
    const home = makeHome("afdesk-a5-cli-only-");
    const external = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], {
      stdio: "ignore",
    });
    children.push(external);
    const externalPid = external.pid;
    if (!externalPid) throw new Error("external process did not spawn");

    writeFileSync(
      homeFiles(home).serverLock,
      JSON.stringify({
        pid: externalPid,
        port: 1,
        version: "0.1.0",
        startedAt: new Date().toISOString(),
      }),
    );

    const result = await recoverOrphanedBackend(home, { termGraceMs: 200, killGraceMs: 200 });
    expect(result).toEqual({ outcome: "none" });
    expect(isProcessAlive(externalPid)).toBe(true);
    expect(existsSync(homeFiles(home).serverLock)).toBe(true);
  });
});
