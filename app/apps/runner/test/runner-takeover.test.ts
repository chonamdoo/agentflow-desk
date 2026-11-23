import { type ChildProcess, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import {
  existsSync,
  linkSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { createServer, Socket } from "node:net";
import { join } from "node:path";
import {
  RUNNER_PROTOCOL_VERSION,
  RUNNER_SHUTDOWN_GRACE_MS,
  type RunnerLock,
  type SessionOptions,
} from "@codeden/contracts";
import { FakeProvider, type ProviderSession } from "@codeden/providers";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import WebSocket from "ws";
import {
  isAlive,
  Journal,
  ProcessSupervisor,
  type RunningRunner,
  readLock,
  startRunner,
  stopRunner,
} from "../src";
import {
  assertSingleInstance,
  isLockOwner,
  readShutdownDeadline,
  readTreeCleanup,
} from "../src/lock";
import type { ProcessRow } from "../src/process/inside";
import * as table from "../src/process/table";
import * as tree from "../src/process/tree";
import { removeDir, TestServer, tempDir, waitUntil } from "./helpers";

let home: string;
let runner: RunningRunner | undefined;
const children: ChildProcess[] = [];

beforeEach(() => {
  home = tempDir("codeden-takeover-");
});
afterEach(async () => {
  await runner?.close();
  runner = undefined;
  for (const child of children.splice(0)) {
    if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
  }
  removeDir(home);
});

const lockOf = (over: Partial<RunnerLock>): RunnerLock => ({
  pid: 1,
  port: 1,
  token: "n".repeat(64),
  version: "test",
  protocolVersion: RUNNER_PROTOCOL_VERSION,
  runnerId: "other",
  startedAt: new Date().toISOString(),
  providers: [],
  ...over,
});

async function closedPort(): Promise<number> {
  const server = createServer();
  const listening = once(server, "listening");
  server.listen(0, "127.0.0.1");
  await listening;
  const { port } = server.address() as { port: number };
  await new Promise<void>((resolve) => server.close(() => resolve()));
  return port;
}

function writeLockFile(lock: RunnerLock): void {
  mkdirSync(join(home, "runner"), { recursive: true });
  writeFileSync(join(home, "runner", "runner.json"), JSON.stringify(lock));
}

function scriptPath(directory: string, filename: string): string {
  const dir = join(home, directory);
  mkdirSync(dir, { recursive: true });
  const path = join(dir, filename);
  writeFileSync(path, "");
  return path;
}

async function idleProcess(args: string[]): Promise<ChildProcess> {
  const dummyDir = mkdtempSync(join(home, "dummy-"));
  const dummy = join(dummyDir, "runner.js");
  writeFileSync(dummy, 'setInterval(() => {}, 1000); process.send("ready");');
  const child = spawn(process.execPath, [dummy, ...args], {
    stdio: ["ignore", "ignore", "ignore", "ipc"],
  });
  children.push(child);
  const message = await Promise.race([
    once(child, "message").then(([value]) => value),
    once(child, "exit").then(([code, signal]) => {
      throw new Error(`Idle runner exited before it was ready (${code ?? signal})`);
    }),
  ]);
  expect(message).toBe("ready");
  child.disconnect();
  return child;
}

describe("isLockOwner (#588)", () => {
  const lock = lockOf({ pid: 42, startedAt: "2026-11-21T10:00:05.000Z" });
  const row = (over: Partial<ProcessRow>): ProcessRow => ({
    pid: 42,
    ppid: 1,
    exe: null,
    commandLine: "node runner.js --home /home/me/.codeden",
    cwd: null,
    startedAt: Date.parse("2026-11-21T10:00:04.000Z"),
    ...over,
  });

  it("is the runner that started before its lock, for this home", () => {
    expect(isLockOwner(row({}), lock, "/home/me/.codeden")).toBe(true);
  });

  it.each([
    ["server.js", "-r", "runner.js"],
    ["server.js", "-r", "preload.js", "runner.js"],
    ["-r", "runner.js", "server.js"],
    ["-e", "runner.js"],
  ])("rejects a runner mention outside the entrypoint in %j", (...args) => {
    const argv = ["node", ...args, "--home", "/var/my home"];
    expect(isLockOwner(row({ argv }), lock, "/var/my home")).toBe(false);
    expect(isLockOwner(row({ commandLine: argv.join(" ") }), lock, "/var/my home")).toBe(false);
  });

  it("recognizes a flattened absolute runner script and loader path containing spaces", () => {
    const loader = scriptPath("First Second Third", "preload.js");
    const entry = scriptPath("Code Den App", "runner.js");
    const commandLine = `node -r ${loader} ${entry} --home /var/home`;
    expect(isLockOwner(row({ commandLine }), lock, "/var/home")).toBe(true);
  });

  it("does not merge an extensionless Node entrypoint with a later runner argument", () => {
    scriptPath("bin", "server");
    const entry = scriptPath("bin/server app", "runner.js");
    const commandLine = `node ${entry} --home /var/home`;
    expect(isLockOwner(row({ commandLine }), lock, "/var/home")).toBe(false);
  });

  it("does not match a bundle executable mentioned after another entrypoint", () => {
    const bundle = scriptPath("CodeDen.app/Contents/MacOS", "CodeDen");
    const commandLine = `node server.js ${bundle} runner --home /var/home`;
    expect(isLockOwner(row({ commandLine }), lock, "/var/home")).toBe(false);
  });

  it("keeps whitespace and flag-like suffixes in flattened homes", () => {
    const homeArg = "/var/my  home -old --fake-old ";
    const flat = row({ commandLine: `node runner.js --home ${homeArg} --fake` });
    expect(isLockOwner(flat, lock, homeArg)).toBe(true);
    expect(isLockOwner(flat, lock, "/var/my  home -old")).toBe(false);
  });

  it.each([["--home", "/var/my home"], ["--home=/var/my home"]])(
    "rejects --home after the runner's argument terminator in %j",
    (...args) => {
      const argv = ["node", "runner.js", "--", ...args];
      expect(isLockOwner(row({ argv }), lock, "/var/my home")).toBe(false);
      expect(isLockOwner(row({ commandLine: argv.join(" ") }), lock, "/var/my home")).toBe(false);
    },
  );

  it("is never a process that reused the pid later, one for another home or an unknown one", () => {
    const spacedEntry = scriptPath("Code Den", "runner.js");
    const bundle = scriptPath("AgentFlow Desk.app/Contents/MacOS", "AgentFlow Desk").replaceAll(
      "\\",
      "/",
    );
    const later = row({ startedAt: Date.parse("2026-11-21T11:00:00.000Z") });
    expect(isLockOwner(later, lock, "/home/me/.codeden")).toBe(false);
    expect(isLockOwner(row({}), lock, "/home/other/.codeden")).toBe(false);
    expect(isLockOwner(row({}), lock, "/home/me/.code")).toBe(false);
    const sibling = row({ commandLine: "node runner.js --home /home/me/.codeden-dev" });
    expect(isLockOwner(sibling, lock, "/home/me/.codeden")).toBe(false);
    const quoted = row({ commandLine: 'node runner.js --home "C:\\Users\\Me Too\\.codeden"' });
    expect(isLockOwner(quoted, lock, "C:\\Users\\Me Too\\.codeden")).toBe(true);
    expect(
      isLockOwner(
        row({ commandLine: "node runner.js --home=/home/me/.codeden" }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({ commandLine: "node server.js --home /home/me/.codeden" }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({ commandLine: "node runner.js /home/me/.codeden" }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({ commandLine: "node runner.js --dir /home/me/.codeden" }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({ commandLine: "/usr/bin/python3 --home /tmp/runner-test/home" }),
        lock,
        "/tmp/runner-test/home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine:
            'node "C:\\Program Files\\CodeDen\\runner.js" --home "C:\\Users\\Me Too\\.codeden"',
        }),
        lock,
        "C:\\Users\\Me Too\\.codeden",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: 'node server.js --config="runner.js" --home /home/me/.codeden',
        }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: "node server.js --config /settings/runner.js --home /home/me/.codeden",
        }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: ["/usr/bin/node", "/opt/Code Den/runner.js", "--home", "/var/my home"],
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: `node ${spacedEntry} --home /var/my home`,
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: `node ${spacedEntry} --home /var/my home-sibling`,
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: [
            "/opt/codeden/codeden",
            "/opt/codeden/resources/app/runner.js",
            "--home",
            "/var/my home",
          ],
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: [
            "/opt/custom-electron/electron",
            "/opt/custom-electron/runner.js",
            "--home",
            "/var/my home",
          ],
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: [
            "/usr/bin/node",
            "--import",
            "/repo/node_modules/tsx/dist/loader.mjs",
            "/repo/apps/runner/src/main.ts",
            "--home",
            "/var/my home",
          ],
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: "node --unknown-flag /opt/Code Den/runner.js other.js --home /var/my home",
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: [
            "/usr/bin/node",
            "/opt/Code Den/server.js",
            "--config",
            "/opt/Code Den/runner.js",
            "--home",
            "/var/my home",
          ],
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(row({ commandLine: "node main.js --home /var/my home" }), lock, "/var/my home"),
    ).toBe(false);
    expect(
      isLockOwner(row({ commandLine: "cat runner.js --home /var/my home" }), lock, "/var/my home"),
    ).toBe(false);
    expect(
      isLockOwner(row({ commandLine: "python main.js --home /var/my home" }), lock, "/var/my home"),
    ).toBe(false);
    expect(
      isLockOwner(
        row({ commandLine: 'echo "do not match --home /var/my home"' }),
        lock,
        "/var/my home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: ["/usr/bin/node", "main.js", "--home", "/var/my home"],
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: ["/usr/bin/node", "runner.js", "--home", "/var/my home-sibling"],
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({ commandLine: "codeden-runner --home /home/me/.codeden" }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({ commandLine: "codeden runner --home /home/me/.codeden" }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: ["node", "runner.js", "--home", "/first", "--home", "/second"],
        }),
        lock,
        "/second",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: ["node", "runner.js", "--home", "/first", "--home", "/second"],
        }),
        lock,
        "/first",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({ commandLine: "node runner.js --home /first --home /second" }),
        lock,
        "/second",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({ commandLine: "node runner.js --home /first --home /second" }),
        lock,
        "/first",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({ commandLine: "node runner.js --home /path/to/my long project/sub --fake" }),
        lock,
        "/path/to/my long project/sub",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({ commandLine: "node runner.js --home /path/to/my long project/sub --fake" }),
        lock,
        "/path/to/my",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: `${bundle} runner --home /var/my home`,
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: `${bundle} runner.js --home /var/my home`,
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: "node server.js runner.js --home /home/me/.codeden",
        }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: "node runner.js --home /path/to/my home -old",
        }),
        lock,
        "/path/to/my home -old",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: "node runner.js --home /path/to/my home -old",
        }),
        lock,
        "/path/to/my home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: ["node", "runner.js", '--home="/quoted/path"'],
        }),
        lock,
        '"/quoted/path"',
      ),
    ).toBe(true);
    expect(isLockOwner(row({ commandLine: null }), lock, "/home/me/.codeden")).toBe(false);
    expect(isLockOwner(row({ startedAt: null }), lock, "/home/me/.codeden")).toBe(false);
    expect(isLockOwner(row({ pid: 43 }), lock, "/home/me/.codeden")).toBe(false);
    expect(isLockOwner(undefined, lock, "/home/me/.codeden")).toBe(false);
  });
});

describe("a runner replaced by another (#588)", () => {
  it("shuts down once its lock names another runner, leaving the new runner's files alone", async () => {
    let shutdown = false;
    runner = await startRunner({
      home,
      enableFakeProvider: true,
      lockCheckMs: 20,
      onShutdown: () => {
        shutdown = true;
      },
    });
    const server = await TestServer.attach(runner);
    const takeover = lockOf({ pid: process.pid + 1 });
    const stateFile = join(home, "runner", "state.json");
    const state = `${JSON.stringify({ runnerId: "kept", lastSeq: 42, ackedSeq: 40 })}\n`;
    writeFileSync(stateFile, state);
    writeFileSync(runner.lockFile, JSON.stringify(takeover));

    await waitUntil(() => shutdown);
    await waitUntil(() => server.closeCode !== undefined);
    expect(server.closeCode).toBe(4001);
    expect(server.closeReason).toBe("superseded");
    expect(readLock(runner.lockFile)?.token).toBe(takeover.token);
    expect(readFileSync(stateFile, "utf8")).toBe(state);
    await server.close();
  });

  it("superseded runner never overwrites newer runner state on late ack or delayed persist", async () => {
    const shutdown = Promise.withResolvers<void>();
    runner = await startRunner({
      home,
      enableFakeProvider: true,
      journalPersistMs: 30,
      lockCheckMs: 20,
      onShutdown: () => shutdown.resolve(),
    });
    const server = await TestServer.attach(runner);
    await server.request({
      name: "session.start",
      sessionId: "s-persist",
      providerId: "fake",
      options: {
        sessionId: "s-persist",
        role: "agent",
        cwd: home,
        autonomy: "auto",
        mcpServers: [],
        additionalDirectories: [],
        planMode: false,
      },
    });
    await server.waitFor((message) => message.type === "event");
    const lastEvent = server.events().at(-1);
    if (!lastEvent) throw new Error("Missing runner event");
    const journal = runner.journal;
    if (!journal) throw new Error("Missing runner journal");
    const internals = journal as unknown as { persist(all: boolean): void; writeState(): void };
    const ack = journal.ack.bind(journal);
    const acked = Promise.withResolvers<void>();
    const ackSpy = vi.spyOn(journal, "ack").mockImplementationOnce((seq) => {
      ack(seq);
      acked.resolve();
    });
    const persistSpy = vi.spyOn(internals, "persist");
    const writeStateSpy = vi.spyOn(internals, "writeState");
    const takeover = lockOf({ pid: process.pid + 1 });
    const stateFile = join(home, "runner", "state.json");
    const state = `${JSON.stringify({ runnerId: "kept", lastSeq: 42, ackedSeq: 40 })}\n`;

    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      server.send({ type: "ack", seq: lastEvent.seq });
      await acked.promise;
      expect(journal.isPersistScheduled()).toBe(true);
      writeFileSync(stateFile, state);
      writeFileSync(runner.lockFile, JSON.stringify(takeover));

      vi.advanceTimersByTime(30);
      expect(persistSpy).toHaveBeenCalledExactlyOnceWith(false);
      expect(writeStateSpy).not.toHaveBeenCalled();
      journal.ack(42);
      expect(journal.isPersistScheduled()).toBe(false);
      expect(journal.isDisabled()).toBe(true);
      expect(existsSync(`${stateFile}.tmp`)).toBe(false);
      expect(readFileSync(stateFile, "utf8")).toBe(state);
      expect(server.closeCode).toBeUndefined();
    } finally {
      vi.useRealTimers();
      ackSpy.mockRestore();
      persistSpy.mockRestore();
      writeStateSpy.mockRestore();
    }

    await shutdown.promise;
    await waitUntil(() => server.closeCode !== undefined);
    expect(server.closeCode).toBe(4001);
    expect(server.closeReason).toBe("superseded");
    expect(readFileSync(stateFile, "utf8")).toBe(state);
    expect(readLock(runner.lockFile)?.token).toBe(takeover.token);
    await server.close();
  });

  it("passes delayed acknowledgement disk errors to the runner shutdown callback", async () => {
    const shutdown = Promise.withResolvers<Error | undefined>();
    runner = await startRunner({ home, journalPersistMs: 30, onShutdown: shutdown.resolve });
    const journal = runner.journal;
    if (!journal) throw new Error("Missing runner journal");
    const error = Object.assign(new Error("no space left on device"), { code: "ENOSPC" });
    const writeState = vi.spyOn(journal as unknown as { writeState(): void }, "writeState");
    writeState.mockImplementationOnce(() => {
      throw error;
    });

    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      journal.ack(journal.append({ kind: "runner.draining", reason: "persist" }).seq);
      vi.advanceTimersByTime(30);
      expect(writeState).toHaveBeenCalledOnce();
    } finally {
      vi.useRealTimers();
      writeState.mockRestore();
    }
    expect(await shutdown.promise).toBe(error);
  });

  it("ends sessions whose provider never finishes closing", async () => {
    class StuckClose extends FakeProvider {
      override async openSession(opts: SessionOptions): Promise<ProviderSession> {
        const session = await super.openSession(opts);
        return Object.assign(session, { close: () => new Promise<void>(() => {}) });
      }
    }
    const logs: string[] = [];
    runner = await startRunner({
      home,
      adapters: [new StuckClose()],
      closeGraceMs: 100,
      log: (m) => logs.push(m),
    });
    const server = await TestServer.attach(runner);
    await server.request({
      name: "session.start",
      sessionId: "s1",
      providerId: "fake",
      options: {
        sessionId: "s1",
        role: "agent",
        cwd: home,
        autonomy: "auto",
        mcpServers: [],
        additionalDirectories: [],
        planMode: false,
      },
    });
    await runner.close();
    expect(logs.some((l) => l.includes("did not close within 100 ms"))).toBe(true);
    await server.close();
  });

  it("bounds supervisor.killAll during close() so journal.close() and lock release still finish", async () => {
    const killAllGate = Promise.withResolvers<void>();
    const killAllSpy = vi
      .spyOn(ProcessSupervisor.prototype, "killAll")
      .mockImplementation(() => killAllGate.promise);
    const logs: string[] = [];
    try {
      runner = await startRunner({
        home,
        closeGraceMs: 50,
        killAllGraceMs: 50,
        journalPersistMs: 60_000,
        log: (m) => logs.push(m),
      });
      const activeRunner = runner;
      const journal = activeRunner.journal;
      if (!journal) throw new Error("Missing runner journal");
      const appended = journal.append({ kind: "runner.draining", reason: "test" });
      journal.ack(appended.seq);

      await activeRunner.close();
      runner = undefined;

      expect(logs.some((l) => l.includes("processes did not stop within 50 ms"))).toBe(true);
      expect(existsSync(activeRunner.lockFile)).toBe(false);
      expect(JSON.parse(readFileSync(join(home, "runner", "state.json"), "utf8"))).toMatchObject({
        ackedSeq: appended.seq,
        lastSeq: appended.seq,
      });
    } finally {
      killAllGate.resolve();
      killAllSpy.mockRestore();
    }
  });
});

describe("starting beside a runner that does not answer (#588)", () => {
  it.each([
    "late child alone",
    "late Linux child after root recheck",
    "group change",
    "session change",
    "unknown ownership",
  ])("handles %s after the first post-TERM inventory fails", async (scenario) => {
    const lockFile = join(home, "runner", "runner.json");
    const linux = scenario === "late Linux child after root recheck";
    const lock = lockOf({ pid: 500_000 });
    const root = {
      pid: lock.pid,
      ppid: 1,
      pgid: lock.pid,
      sessionId: String(lock.pid),
      sessionLeader: true,
      startedAt: Date.parse(lock.startedAt) - 1_000,
      processInstance: "boot:root",
    };
    const known = {
      pid: root.pid + 1,
      ppid: root.pid,
      pgid: root.pid,
      sessionId: root.sessionId,
      startedAt: root.startedAt + 5,
      processInstance: "boot:known",
      parentInstance: root.processInstance,
    };
    const changesGroup = scenario === "group change" || scenario === "session change";
    const moved = {
      ...known,
      ppid: 1,
      pgid: known.pid,
      sessionId: scenario === "session change" ? String(known.pid) : root.sessionId,
      sessionLeader: scenario === "session change",
    };
    let now = Date.parse(lock.startedAt) + 1;
    const late = {
      ...moved,
      pid: root.pid + 2,
      pgid: root.pid + 2,
      sessionId: root.sessionId,
      sessionLeader: false,
      startedAt: now + 10,
      processInstance: "boot:late",
      parentInstance: linux
        ? undefined
        : scenario === "unknown ownership"
          ? "boot:reused-root"
          : root.processInstance,
    };
    const unrelated = {
      ...late,
      pid: root.pid + 3,
      pgid: root.pid + 3,
      sessionId: String(root.pid + 3),
      sessionLeader: true,
      processInstance: "boot:unrelated",
      parentInstance: "boot:other",
    };
    writeLockFile(lock);
    let rows: tree.PosixProcessEntry[] = changesGroup
      ? [root, known, unrelated]
      : [root, unrelated];
    let failed = false;
    const signals: Array<[number, NodeJS.Signals]> = [];
    const ops: tree.KillTreeOps = {
      platform: linux ? "linux" : "darwin",
      isAlive: (pid) => rows.some((row) => row.pid === pid),
      isGroupAlive: (pgid) => rows.some((row) => row.pgid === pgid),
      now: () => now,
      sleep: async (ms) => {
        now += ms;
      },
      windowsTable: async () => [],
      posixTable: async () => {
        if (signals.length && !failed) {
          failed = true;
          throw new Error("process table unavailable");
        }
        return rows;
      },
      signalTable: async (pids) => rows.filter((row) => pids.includes(row.pid)),
      killProcess: vi.fn(),
      signal: (pid, signal) => {
        signals.push([pid, signal]);
        if (pid === -root.pid && signal === "SIGTERM") {
          now += 20;
          rows = linux
            ? [root, late, unrelated]
            : changesGroup
              ? [moved, late, unrelated]
              : [late, unrelated];
        } else if (signal === "SIGKILL") {
          rows = rows.filter((row) => row.pid !== pid);
        }
      },
    };
    const killTree = tree.killTree;
    const kill = vi
      .spyOn(tree, "killTree")
      .mockImplementation((pid, grace, verify, options) =>
        killTree(pid, grace, verify, { ...options, ops }),
      );
    const alive = vi.spyOn(tree, "isAlive").mockImplementation(ops.isAlive);
    const start = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(root.startedAt);
    const fetch = vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("Runner is silent"));
    const lookup = vi.spyOn(table, "processTable").mockResolvedValue([
      {
        ...root,
        argv: [process.execPath, "runner.js", "--home", home],
        exe: null,
        commandLine: null,
        cwd: null,
      },
    ]);
    try {
      await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Failed to stop previous runner",
      );
      if (linux) {
        expect(readTreeCleanup(lockFile, lock)?.sessionObservedAt).toBe(now);
        rows = [late, unrelated];
      }
      expect(readLock(lockFile)).toEqual(lock);
      expect(readTreeCleanup(lockFile, lock)?.known.map((row) => row.pid)).toEqual(
        changesGroup ? [root.pid, known.pid] : [root.pid],
      );
      expect(signals).toEqual([[-root.pid, "SIGTERM"]]);

      if (scenario === "unknown ownership") {
        await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
          "Failed to stop previous runner",
        );
        expect(readLock(lockFile)).toEqual(lock);
        expect(signals).toEqual([[-root.pid, "SIGTERM"]]);
        expect(rows).toEqual([late, unrelated]);
      } else {
        const claim = await assertSingleInstance(lockFile, home);
        try {
          const expected = changesGroup ? [known.pid, late.pid] : [late.pid];
          expect(signals).toEqual([
            [-root.pid, "SIGTERM"],
            ...expected.map((pid) => [pid, "SIGKILL"]),
          ]);
          expect(rows).toEqual([unrelated]);
          expect(existsSync(`${lockFile}.cleanup`)).toBe(false);
        } finally {
          claim.release();
        }
      }
      expect(lookup).toHaveBeenCalledExactlyOnceWith(root.pid);
    } finally {
      lookup.mockRestore();
      fetch.mockRestore();
      start.mockRestore();
      alive.mockRestore();
      kill.mockRestore();
    }
  });

  it("keeps the Windows lock when the verified owner exits before the first CIM inventory", async () => {
    const lockFile = join(home, "runner", "runner.json");
    const lock = lockOf({ pid: 500_000 });
    const root = {
      pid: lock.pid,
      ppid: 1,
      startedAt: Date.parse(lock.startedAt) - 1_000,
      windowsCreationTime: "133444736000000000",
    };
    writeLockFile(lock);
    let rootAlive = true;
    const ops: tree.KillTreeOps = {
      platform: "win32",
      isAlive: (pid) => pid === root.pid && rootAlive,
      isGroupAlive: () => false,
      now: () => Date.parse(lock.startedAt) + 1,
      sleep: async () => {},
      windowsTable: async () => {
        if (!rootAlive) return [];
        rootAlive = false;
        throw new Error("CIM unavailable");
      },
      posixTable: async () => [],
      killProcess: vi.fn(),
      signal: vi.fn(),
    };
    const killTree = tree.killTree;
    const kill = vi
      .spyOn(tree, "killTree")
      .mockImplementation((pid, grace, verify, options) =>
        killTree(pid, grace, verify, { ...options, ops }),
      );
    const alive = vi.spyOn(tree, "isAlive").mockImplementation(ops.isAlive);
    const start = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(root.startedAt);
    const fetch = vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("Runner is silent"));
    const lookup = vi.spyOn(table, "processTable").mockResolvedValue([
      {
        ...root,
        argv: [process.execPath, "runner.js", "--home", home],
        exe: null,
        commandLine: null,
        cwd: null,
      },
    ]);
    try {
      await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Failed to stop previous runner",
      );
      expect(readTreeCleanup(lockFile, lock)?.root).toEqual(root);
      await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Failed to stop previous runner",
      );
      expect(readLock(lockFile)).toEqual(lock);
      expect(ops.killProcess).not.toHaveBeenCalled();
      expect(lookup).toHaveBeenCalledExactlyOnceWith(root.pid);
    } finally {
      lookup.mockRestore();
      fetch.mockRestore();
      start.mockRestore();
      alive.mockRestore();
      kill.mockRestore();
    }
  });

  it("retains Windows descendant identities when CIM fails after the runner dies", async () => {
    const lockFile = join(home, "runner", "runner.json");
    const now = Date.now();
    const root = { pid: 500_000, ppid: 1, startedAt: now - 1_000 };
    const parent = { pid: 500_001, ppid: root.pid, startedAt: now - 900 };
    const child = { pid: 500_002, ppid: parent.pid, startedAt: now - 800 };
    const reused = { ...parent, ppid: 1, startedAt: now + 1 };
    const lock = lockOf({ pid: root.pid });
    writeLockFile(lock);
    let rows: tree.ProcessEntry[] = [root, parent, child];
    let clock = now;
    const windowsTable = vi.fn(async () => rows);
    windowsTable
      .mockImplementationOnce(async () => rows)
      .mockRejectedValueOnce(new Error("CIM failed"));
    const killProcess = vi.fn((pid: number) => {
      rows = pid === root.pid ? [reused, child] : rows.filter((row) => row.pid !== pid);
    });
    const ops: tree.KillTreeOps = {
      platform: "win32",
      isAlive: (pid) => rows.some((row) => row.pid === pid),
      isGroupAlive: () => false,
      now: () => clock,
      sleep: async (ms) => {
        clock += ms;
      },
      windowsTable,
      posixTable: async () => [],
      signalTable: async (pids) => rows.filter((row) => pids.includes(row.pid)),
      killProcess,
      signal: vi.fn(),
    };
    const alive = vi.spyOn(tree, "isAlive").mockImplementation(ops.isAlive);
    const start = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(root.startedAt);
    const health = vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("Runner is silent"));
    const lookup = vi.spyOn(table, "processTable").mockResolvedValue([
      {
        ...root,
        argv: [process.execPath, "runner.js", "--home", home],
        exe: null,
        commandLine: null,
        cwd: null,
      },
    ]);
    const killTree = tree.killTree;
    const kill = vi
      .spyOn(tree, "killTree")
      .mockImplementation((pid, grace, verify, options) =>
        killTree(pid, grace, verify, { ...options, ops }),
      );
    try {
      await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Failed to stop previous runner",
      );
      expect(readLock(lockFile)).toEqual(lock);
      expect(existsSync(`${lockFile}.cleanup`)).toBe(true);
      expect(killProcess.mock.calls).toEqual([[root.pid]]);

      rows = [reused, { ...child, startedAt: null }];
      await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Failed to stop previous runner",
      );
      expect(existsSync(`${lockFile}.cleanup`)).toBe(true);
      expect(killProcess.mock.calls).toEqual([[root.pid]]);

      rows = [reused, child];
      const ownership = await assertSingleInstance(lockFile, home);
      try {
        expect(killProcess.mock.calls).toEqual([[root.pid], [child.pid]]);
        expect(rows).toEqual([reused]);
        expect(existsSync(`${lockFile}.cleanup`)).toBe(false);
        expect(lookup).toHaveBeenCalledExactlyOnceWith(root.pid);
      } finally {
        ownership.release();
      }
    } finally {
      kill.mockRestore();
      lookup.mockRestore();
      health.mockRestore();
      start.mockRestore();
      alive.mockRestore();
    }
  });

  it.each([
    ["stop", "darwin"],
    ["takeover", "darwin"],
    ["stop", "linux"],
    ["takeover", "linux"],
  ] as const)(
    "rejects a same-tick replacement before %s can signal it on %s",
    async (action, platform) => {
      const lockFile = join(home, "runner", "runner.json");
      const written = Date.parse("2026-11-21T10:00:05.500Z");
      const old = lockOf({ pid: 42, startedAt: new Date(written).toISOString() });
      writeLockFile(old);
      writeFileSync(
        `${lockFile}.shutdown`,
        JSON.stringify({
          generation: createHash("sha256").update(old.token).digest("hex"),
          deadline: Date.now() - 1,
        }),
      );
      const owner = {
        pid: old.pid,
        ppid: 1,
        pgid: old.pid,
        sessionId: String(old.pid),
        sessionLeader: true,
        exe: process.execPath,
        argv: [process.execPath, "runner.js", "--home", home],
        commandLine: null,
        cwd: home,
        startedAt: platform === "linux" ? written - 10 : written - 0.25,
        processInstance: platform === "linux" ? "boot:device:old" : undefined,
      };
      const replacement =
        platform === "linux"
          ? { ...owner, processInstance: "boot:device:new" }
          : { ...owner, startedAt: written + 0.25 };
      const signal = vi.fn();
      const ops: tree.KillTreeOps = {
        platform,
        isAlive: () => true,
        isGroupAlive: () => true,
        now: () => 0,
        sleep: async () => {},
        windowsTable: async () => [],
        posixTable: async () => [replacement],
        killProcess: vi.fn(),
        signal,
      };
      const killTree = tree.killTree;
      const alive = vi.spyOn(tree, "isAlive").mockReturnValue(true);
      const startTime = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(written);
      const tableSpy = vi.spyOn(table, "processTable").mockResolvedValue([owner]);
      const kill = vi
        .spyOn(tree, "killTree")
        .mockImplementation((pid, grace, verify, options) =>
          killTree(pid, grace, verify, { ...options, ops }),
        );
      try {
        if (action === "stop") {
          await expect(stopRunner(lockFile)).resolves.toBeUndefined();
        } else {
          await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
            "process identity changed",
          );
        }
        expect(kill).toHaveBeenCalledOnce();
        expect(signal).not.toHaveBeenCalled();
        expect(readLock(lockFile)).toEqual(old);
      } finally {
        kill.mockRestore();
        tableSpy.mockRestore();
        startTime.mockRestore();
        alive.mockRestore();
      }
    },
  );

  it("yields the claim while the previous runner is shutting down and lets it release its lock", async () => {
    const lockFile = join(home, "runner", "runner.json");
    const old = lockOf({ pid: process.pid + 1 });
    writeLockFile(old);
    const alive = vi.spyOn(tree, "isAlive").mockImplementation(() => true);
    const startTime = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(10_000);
    const kill = vi.spyOn(tree, "killTree").mockResolvedValue(undefined);
    const health = vi
      .spyOn(globalThis, "fetch")
      .mockImplementation(async () => Response.json({ ok: false, shuttingDown: true }));
    const starting = assertSingleInstance(lockFile, home);
    void starting.catch(() => undefined);
    try {
      await waitUntil(() => health.mock.calls.length > 0 && !existsSync(`${lockFile}.claim`));
      expect(readLock(lockFile)).toEqual(old);
      expect(kill).not.toHaveBeenCalled();
      unlinkSync(lockFile);
      await starting;
      expect(kill).not.toHaveBeenCalled();
    } finally {
      if (existsSync(lockFile)) unlinkSync(lockFile);
      (await starting.catch(() => undefined))?.release();
      health.mockRestore();
      kill.mockRestore();
      startTime.mockRestore();
      alive.mockRestore();
    }
  });

  it("waits past 20s during slow graceful shutdown so journal.close() completes without killTree", async () => {
    const runnerDir = join(home, "runner");
    const lockFile = join(runnerDir, "runner.json");
    const old = lockOf({ pid: process.pid + 1 });
    writeLockFile(old);
    const journal = new Journal(runnerDir, {
      persistMs: 60_000,
      isLockHeld: () => readLock(lockFile)?.token === old.token,
    });
    const appended = journal.append({ kind: "runner.draining", reason: "slow-shutdown" });
    journal.ack(appended.seq);

    let oldAlive = true;
    const alive = vi
      .spyOn(tree, "isAlive")
      .mockImplementation((pid) => (pid === old.pid ? oldAlive : true));
    const startTime = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(10_000);
    const kill = vi.spyOn(tree, "killTree").mockResolvedValue(undefined);
    const health = vi
      .spyOn(globalThis, "fetch")
      .mockImplementation(async () => Response.json({ ok: false, shuttingDown: true }));

    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
    const starting = assertSingleInstance(lockFile, home);
    void starting.catch(() => undefined);
    try {
      await vi.advanceTimersByTimeAsync(100);
      expect(health).toHaveBeenCalled();
      expect(existsSync(`${lockFile}.claim`)).toBe(false);

      await vi.advanceTimersByTimeAsync(25_000);
      expect(kill).not.toHaveBeenCalled();
      expect(readLock(lockFile)).toEqual(old);

      journal.close();
      unlinkSync(lockFile);
      oldAlive = false;
      await vi.advanceTimersByTimeAsync(100);
      await starting;

      expect(kill).not.toHaveBeenCalled();
      expect(JSON.parse(readFileSync(join(runnerDir, "state.json"), "utf8"))).toMatchObject({
        ackedSeq: appended.seq,
        lastSeq: appended.seq,
      });
      expect(readFileSync(join(runnerDir, "journal.jsonl"), "utf8")).toBe("");
    } finally {
      vi.useRealTimers();
      health.mockRestore();
      kill.mockRestore();
      startTime.mockRestore();
      alive.mockRestore();
      journal.disable();
      if (existsSync(lockFile)) unlinkSync(lockFile);
      (await starting.catch(() => undefined))?.release();
    }
  });

  it("falls back to killTree only after grace expires even if shutdown health stops answering", async () => {
    const lockFile = join(home, "runner", "runner.json");
    const targetPid = process.pid + 1;
    const ownerRow = (startedAt: number): ProcessRow => ({
      pid: targetPid,
      ppid: process.pid,
      argv: [process.execPath, "runner.js", "--home", home],
      exe: process.execPath,
      commandLine: null,
      cwd: home,
      startedAt,
    });

    for (const mode of ["unreachable", "grace_expired"] as const) {
      const startedAt = Date.now() - 1_000;
      const old = lockOf({ pid: targetPid, startedAt: new Date(startedAt + 1_000).toISOString() });
      writeLockFile(old);
      let oldAlive = true;
      let answering = true;
      const alive = vi
        .spyOn(tree, "isAlive")
        .mockImplementation((pid) => (pid === targetPid ? oldAlive : true));
      const startTime = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(10_000);
      const tableSpy = vi.spyOn(table, "processTable").mockResolvedValueOnce([ownerRow(startedAt)]);
      const kill = vi.spyOn(tree, "killTree").mockImplementationOnce(async () => {
        oldAlive = false;
      });
      const waitExitSpy = vi.spyOn(tree, "waitForExit").mockResolvedValueOnce(true);
      const health = vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
        if (!answering) throw new Error("ECONNREFUSED");
        return Response.json({ ok: false, shuttingDown: true });
      });

      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
      const starting = assertSingleInstance(lockFile, home);
      void starting.catch(() => undefined);
      try {
        await vi.advanceTimersByTimeAsync(100);
        expect(kill).not.toHaveBeenCalled();

        if (mode === "unreachable") {
          answering = false;
          await vi.advanceTimersByTimeAsync(1_200);
          expect(kill).not.toHaveBeenCalled();
        }
        await vi.advanceTimersByTimeAsync(RUNNER_SHUTDOWN_GRACE_MS - 2_000);
        expect(kill).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(2_000);

        await starting;
        expect(kill).toHaveBeenCalledOnce();
      } finally {
        vi.useRealTimers();
        health.mockRestore();
        waitExitSpy.mockRestore();
        kill.mockRestore();
        tableSpy.mockRestore();
        startTime.mockRestore();
        alive.mockRestore();
        if (existsSync(lockFile)) unlinkSync(lockFile);
        (await starting.catch(() => undefined))?.release();
      }
    }
  });

  it("waits for the deadline published while its initial health probe is in flight", async () => {
    const lockFile = join(home, "runner", "runner.json");
    const old = lockOf({ pid: process.pid + 1 });
    writeLockFile(old);
    const response = Promise.withResolvers<Response>();
    const probing = Promise.withResolvers<void>();
    const alive = vi.spyOn(tree, "isAlive").mockReturnValue(true);
    const startTime = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(10_000);
    const tableSpy = vi.spyOn(table, "processTable").mockResolvedValue([
      {
        pid: old.pid,
        ppid: process.pid,
        argv: [process.execPath, "runner.js", "--home", home],
        exe: process.execPath,
        commandLine: null,
        cwd: home,
        startedAt: Date.parse(old.startedAt) - 1_000,
      },
    ]);
    const kill = vi.spyOn(tree, "killTree").mockResolvedValue(undefined);
    const health = vi.spyOn(globalThis, "fetch").mockImplementation(() => {
      probing.resolve();
      return response.promise;
    });
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
    const starting = assertSingleInstance(lockFile, home);
    void starting.catch(() => undefined);
    try {
      await probing.promise;
      writeFileSync(
        `${lockFile}.shutdown`,
        JSON.stringify({
          generation: createHash("sha256").update(old.token).digest("hex"),
          deadline: Date.now() + RUNNER_SHUTDOWN_GRACE_MS,
        }),
      );
      response.resolve(new Response(null, { status: 503 }));
      await vi.advanceTimersByTimeAsync(RUNNER_SHUTDOWN_GRACE_MS - 1);
      expect(kill).not.toHaveBeenCalled();
      expect(existsSync(`${lockFile}.claim`)).toBe(false);
      unlinkSync(lockFile);
      await vi.advanceTimersByTimeAsync(1);
      await starting;
      expect(kill).not.toHaveBeenCalled();
    } finally {
      response.resolve(new Response(null, { status: 503 }));
      if (existsSync(lockFile)) unlinkSync(lockFile);
      await vi.advanceTimersByTimeAsync(RUNNER_SHUTDOWN_GRACE_MS);
      vi.useRealTimers();
      (await starting.catch(() => undefined))?.release();
      health.mockRestore();
      kill.mockRestore();
      tableSpy.mockRestore();
      startTime.mockRestore();
      alive.mockRestore();
    }
  });

  it("stops the lock's runner when it is alive but silent", async () => {
    const hung = await idleProcess(["--home", home]);
    const exited = new Promise((resolve) => hung.once("exit", resolve));
    const lock = lockOf({ pid: hung.pid, port: await closedPort() });
    writeLockFile(lock);

    runner = await startRunner({ home, enableFakeProvider: true });
    expect(isAlive(hung.pid ?? 0)).toBe(false);
    await exited;
    expect(readLock(runner.lockFile)?.token).toBe(runner.token);
  });

  it("leaves a process alone that only reused the lock's pid", async () => {
    const other = await idleProcess(["--home", join(home, "elsewhere")]);
    const lock = lockOf({
      pid: other.pid,
      port: await closedPort(),
      startedAt: new Date(0).toISOString(),
    });
    writeLockFile(lock);

    runner = await startRunner({ home, enableFakeProvider: true });
    expect(isAlive(other.pid ?? 0)).toBe(true);
  });

  it("keeps the published lock when a live previous process cannot be identified", async () => {
    const child = await idleProcess(["--home", home]);
    const lock = lockOf({ pid: child.pid });
    writeLockFile(lock);
    const processTable = vi.spyOn(table, "processTable").mockResolvedValueOnce([]);
    const lockFile = join(home, "runner", "runner.json");
    try {
      await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Could not verify previous runner process",
      );
      expect(readLock(lockFile)).toEqual(lock);
      expect(existsSync(`${lockFile}.claim`)).toBe(false);
    } finally {
      processTable.mockRestore();
    }
  });

  it("aborts when the lock generation changes as the previous process exits", async () => {
    const hung = await idleProcess(["--home", home]);
    const exited = once(hung, "exit");
    writeLockFile(lockOf({ pid: hung.pid }));
    const processTable = vi.spyOn(table, "processTable").mockResolvedValueOnce([
      {
        pid: hung.pid ?? 0,
        ppid: process.pid,
        argv: [process.execPath, "runner.js", "--home", home],
        exe: process.execPath,
        commandLine: null,
        cwd: home,
        startedAt: Date.now() - 1_000,
      },
    ]);
    const replacement = lockOf({ pid: process.pid, token: "replacement".repeat(4) });
    const kill = vi.spyOn(tree, "killTree").mockImplementationOnce(async (_pid, _grace, verify) => {
      writeLockFile(replacement);
      hung.kill("SIGKILL");
      await exited;
      verify?.(false, null);
    });
    const lockFile = join(home, "runner", "runner.json");
    try {
      await expect(startRunner({ home })).rejects.toThrow("Lock generation changed");
      expect(kill).toHaveBeenCalledOnce();
      expect(readLock(lockFile)).toEqual(replacement);
      expect(existsSync(`${lockFile}.claim`)).toBe(false);
    } finally {
      processTable.mockRestore();
      kill.mockRestore();
    }
  });

  it("waits for a live claim regardless of its age", async () => {
    const lockFile = join(home, "runner", "runner.json");
    mkdirSync(join(home, "runner"), { recursive: true });
    const claimFile = `${lockFile}.claim`;
    const claim = JSON.stringify({ pid: process.pid, time: Date.now() - 20_000 });
    writeFileSync(claimFile, claim);
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
    try {
      const rejected = expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Failed to acquire runner lock claim within timeout",
      );
      await vi.advanceTimersByTimeAsync(5_000);
      await rejected;
      expect(readFileSync(claimFile, "utf8")).toBe(claim);
    } finally {
      vi.useRealTimers();
    }
  });

  it("reclaims an empty claim whose creator exited", async () => {
    const creator = await idleProcess(["--home", home]);
    const exited = once(creator, "exit");
    const lockFile = join(home, "runner", "runner.json");
    mkdirSync(join(home, "runner"), { recursive: true });
    const claimFile = `${lockFile}.claim`;
    const ownerFile = `${claimFile}.${creator.pid}.e4a4909e-fea1-4821-bd6c-ab9f0bd40830`;
    writeFileSync(ownerFile, "");
    linkSync(ownerFile, claimFile);
    creator.kill("SIGKILL");
    await exited;

    const ownership = await assertSingleInstance(lockFile, home);
    try {
      expect(JSON.parse(readFileSync(claimFile, "utf8"))).toMatchObject({ pid: process.pid });
      expect(existsSync(ownerFile)).toBe(false);
    } finally {
      ownership.release();
    }
    expect(existsSync(claimFile)).toBe(false);
  });

  it("refuses to start when stopping previous runner times out or fails", async () => {
    const hung = await idleProcess(["--home", home]);
    const lock = lockOf({ pid: hung.pid, port: await closedPort() });
    writeLockFile(lock);

    const spy = vi.spyOn(tree, "waitForExit").mockResolvedValue(false);
    try {
      await expect(assertSingleInstance(join(home, "runner", "runner.json"), home)).rejects.toThrow(
        `Failed to stop previous runner (pid ${hung.pid}); refusing to start duplicate runner`,
      );
    } finally {
      spy.mockRestore();
    }
  });

  it.each(["takeover", "stop"])("retries pending tree cleanup started by %s", async (initiator) => {
    const lockFile = join(home, "runner", "runner.json");
    const root = {
      pid: 500_000,
      ppid: 1,
      pgid: 500_000,
      sessionId: "500000",
      sessionLeader: true,
      startedAt: Date.now() - 1_000,
    };
    const late = {
      pid: root.pid + 1,
      ppid: 1,
      pgid: root.pid,
      sessionId: root.sessionId,
      startedAt: Date.now(),
    };
    const unrelated = { ...late, pid: late.pid + 1, sessionId: "other", pgid: late.pid + 1 };
    const reused = { ...root, startedAt: late.startedAt + 1 };
    const lock = lockOf({ pid: root.pid });
    writeLockFile(lock);
    let rows: tree.PosixProcessEntry[] = [root, unrelated];
    let now = Date.now();
    let canExit = false;
    const signals: Array<[number, NodeJS.Signals]> = [];
    const ops: tree.KillTreeOps = {
      platform: "darwin",
      isAlive: (pid) => rows.some((row) => row.pid === pid),
      isGroupAlive: (pgid) => rows.some((row) => row.pgid === pgid),
      now: () => now,
      sleep: async (ms) => {
        now += ms;
      },
      windowsTable: async () => [],
      posixTable: async () => rows,
      killProcess: () => {},
      signal: (pid, signal) => {
        signals.push([pid, signal]);
        if (pid === -root.pid && signal === "SIGTERM") rows = [late, unrelated];
        if (pid === late.pid && signal === "SIGKILL" && canExit) rows = [unrelated];
      },
    };
    const alive = vi.spyOn(tree, "isAlive").mockImplementation(ops.isAlive);
    const start = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(root.startedAt);
    const health = vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("Runner is silent"));
    const lookup = vi.spyOn(table, "processTable").mockResolvedValue([
      {
        ...root,
        argv: [process.execPath, "runner.js", "--home", home],
        exe: null,
        commandLine: null,
        cwd: null,
      },
    ]);
    const killTree = tree.killTree;
    const kill = vi
      .spyOn(tree, "killTree")
      .mockImplementation((pid, grace, verify, options) =>
        killTree(pid, grace, verify, { ...options, ops }),
      );
    try {
      if (initiator === "stop") {
        writeFileSync(
          `${lockFile}.shutdown`,
          JSON.stringify({
            generation: createHash("sha256").update(lock.token).digest("hex"),
            deadline: Date.now() - 1,
          }),
        );
        await expect(stopRunner(lockFile)).resolves.toBeUndefined();
      } else {
        await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
          "Failed to stop previous runner",
        );
      }
      expect(readLock(lockFile)).toEqual(lock);
      expect(existsSync(`${lockFile}.cleanup`)).toBe(true);
      expect(existsSync(`${lockFile}.claim`)).toBe(false);
      expect(signals).toEqual([
        [-root.pid, "SIGTERM"],
        [late.pid, "SIGKILL"],
      ]);

      rows = [reused, late, unrelated];
      await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "process identity changed",
      );
      expect(signals).toHaveLength(2);
      expect(readLock(lockFile)).toEqual(lock);

      rows = [late, unrelated];
      await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Failed to stop previous runner",
      );
      expect(signals).toHaveLength(3);
      canExit = true;
      const ownership = await assertSingleInstance(lockFile, home);
      try {
        expect(existsSync(`${lockFile}.cleanup`)).toBe(false);
        expect(rows).toEqual([unrelated]);
        expect(signals).toEqual([
          [-root.pid, "SIGTERM"],
          [late.pid, "SIGKILL"],
          [late.pid, "SIGKILL"],
          [late.pid, "SIGKILL"],
        ]);
        expect(lookup).toHaveBeenCalledExactlyOnceWith(root.pid);
      } finally {
        ownership.release();
      }
    } finally {
      kill.mockRestore();
      lookup.mockRestore();
      health.mockRestore();
      start.mockRestore();
      alive.mockRestore();
    }
  });

  it("reclaims a stale claim whose pid was reused by another process", async () => {
    const other = await idleProcess(["--home", join(home, "elsewhere")]);
    const lockFile = join(home, "runner", "runner.json");
    mkdirSync(join(home, "runner"), { recursive: true });
    const claimFile = `${lockFile}.claim`;
    const nonce = "e4a4909e-fea1-4821-bd6c-ab9f0bd40830";
    const ownerFile = `${claimFile}.${other.pid}.${nonce}`;
    writeFileSync(ownerFile, JSON.stringify({ pid: other.pid, startedAt: 1_000, nonce }));
    linkSync(ownerFile, claimFile);

    const ownership = await assertSingleInstance(lockFile, home);
    try {
      const current = JSON.parse(readFileSync(claimFile, "utf8")) as {
        pid: number;
        startedAt?: number;
        nonce: string;
      };
      expect(current.pid).toBe(process.pid);
      expect(typeof current.startedAt).toBe("number");
      expect(current.nonce).not.toBe(nonce);
      expect(existsSync(ownerFile)).toBe(false);
      expect(isAlive(other.pid ?? 0)).toBe(true);
    } finally {
      ownership.release();
    }
    expect(existsSync(claimFile)).toBe(false);
  });

  it("waits on a claim whose live creator matches pid and startedAt", async () => {
    const creator = await idleProcess(["--home", home]);
    await waitUntil(() => creator.pid !== undefined && isAlive(creator.pid));
    const actualStart = await tree.getProcessStartTime(creator.pid ?? 0);
    expect(actualStart).not.toBeNull();
    const lockFile = join(home, "runner", "runner.json");
    mkdirSync(join(home, "runner"), { recursive: true });
    const claimFile = `${lockFile}.claim`;
    const nonce = "a1b2c3d4-fea1-4821-bd6c-ab9f0bd40831";
    const payload = JSON.stringify({ pid: creator.pid, startedAt: actualStart, nonce });
    writeFileSync(claimFile, payload);
    const startSpy = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(actualStart);
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
    try {
      const rejected = expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Failed to acquire runner lock claim within timeout",
      );
      await vi.advanceTimersByTimeAsync(5_000);
      await rejected;
      expect(readFileSync(claimFile, "utf8")).toBe(payload);
    } finally {
      vi.useRealTimers();
      startSpy.mockRestore();
    }
  });
});

describe("rejecting sessions and connections while runner closes", () => {
  it("reports shutdown health and immediately rejects new WebSockets and session creation during close()", async () => {
    const closeGate = Promise.withResolvers<void>();
    const opened = Promise.withResolvers<void>();
    class BlockingClose extends FakeProvider {
      override async openSession(opts: SessionOptions): Promise<ProviderSession> {
        const session = await super.openSession(opts);
        return Object.assign(session, {
          close: async () => {
            opened.resolve();
            await closeGate.promise;
          },
        });
      }
    }
    runner = await startRunner({
      home,
      adapters: [new BlockingClose()],
      closeGraceMs: 5_000,
    });
    const server = await TestServer.attach(runner);
    await server.request({
      name: "session.start",
      sessionId: "s-closing",
      providerId: "fake",
      options: {
        sessionId: "s-closing",
        role: "agent",
        cwd: home,
        autonomy: "auto",
        mcpServers: [],
        additionalDirectories: [],
        planMode: false,
      },
    });

    const activeRunner = runner;
    const closePromise = activeRunner.close();
    await opened.promise;

    const health = await fetch(`http://127.0.0.1:${activeRunner.port}/health`, {
      headers: { authorization: `Bearer ${activeRunner.token}` },
    });
    expect(health.status).toBe(200);
    expect(await health.json()).toMatchObject({ ok: false, shuttingDown: true });

    await expect(
      new Promise<void>((resolve, reject) => {
        const ws = new WebSocket(`ws://127.0.0.1:${activeRunner.port}/runner`, {
          headers: { authorization: `Bearer ${activeRunner.token}` },
        });
        ws.once("open", () => {
          ws.close();
          resolve();
        });
        ws.once("unexpected-response", (_req, res) => reject(new Error(`HTTP ${res.statusCode}`)));
        ws.once("error", reject);
      }),
    ).rejects.toThrow();

    await expect(
      server.request({
        name: "session.start",
        sessionId: "s-late",
        providerId: "fake",
        options: {
          sessionId: "s-late",
          role: "agent",
          cwd: home,
          autonomy: "auto",
          mcpServers: [],
          additionalDirectories: [],
          planMode: false,
        },
      }),
    ).rejects.toThrow(/draining/i);

    await expect(
      server.request({
        name: "workspace.prepare",
        sessionId: "s-late",
        repoPath: home,
        strategy: "repo_root",
        setupCommands: [],
      }),
    ).rejects.toThrow(/draining/i);

    closeGate.resolve();
    await closePromise;
    runner = undefined;
    await server.close();
  });

  it("closes and rejects an in-flight session.start when runner.close() starts mid-open", async () => {
    const enterOpen = Promise.withResolvers<void>();
    const finishOpen = Promise.withResolvers<void>();
    const providerClosed = vi.fn(async () => {});
    class SlowOpen extends FakeProvider {
      override async openSession(opts: SessionOptions): Promise<ProviderSession> {
        enterOpen.resolve();
        await finishOpen.promise;
        const session = await super.openSession(opts);
        return Object.assign(session, { close: providerClosed });
      }
    }
    runner = await startRunner({
      home,
      adapters: [new SlowOpen()],
      closeGraceMs: 5_000,
    });
    const server = await TestServer.attach(runner);
    const startPromise = server.request({
      name: "session.start",
      sessionId: "s-inflight",
      providerId: "fake",
      options: {
        sessionId: "s-inflight",
        role: "agent",
        cwd: home,
        autonomy: "auto",
        mcpServers: [],
        additionalDirectories: [],
        planMode: false,
      },
    });
    await enterOpen.promise;
    const closePromise = runner.close();
    finishOpen.resolve();
    await expect(startPromise).rejects.toThrow(/draining/i);
    await closePromise;
    expect(providerClosed).toHaveBeenCalledOnce();
    runner = undefined;
    await server.close();
  });

  it("rejects in-flight and new session starts immediately when runner.shutdown is accepted", async () => {
    const shutdown = Promise.withResolvers<void>();
    const enterOpen = Promise.withResolvers<void>();
    const finishOpen = Promise.withResolvers<void>();
    const enterClose = Promise.withResolvers<void>();
    const finishClose = Promise.withResolvers<void>();
    class SlowOpen extends FakeProvider {
      override async openSession(opts: SessionOptions): Promise<ProviderSession> {
        enterOpen.resolve();
        await finishOpen.promise;
        const session = await super.openSession(opts);
        return Object.assign(session, {
          close: async () => {
            enterClose.resolve();
            await finishClose.promise;
          },
        });
      }
    }
    runner = await startRunner({
      home,
      adapters: [new SlowOpen()],
      onShutdown: () => shutdown.resolve(),
    });
    const activeRunner = runner;
    const server = await TestServer.attach(activeRunner);
    const options: SessionOptions = {
      sessionId: "s-before-shutdown",
      role: "agent",
      cwd: home,
      autonomy: "auto",
      mcpServers: [],
      additionalDirectories: [],
      planMode: false,
    };
    const start = server.request({
      name: "session.start",
      sessionId: options.sessionId,
      providerId: "fake",
      options,
    });
    const result = start.then(
      () => "ready",
      (error: unknown) => error,
    );
    try {
      await enterOpen.promise;
      await server.request({ name: "runner.shutdown" });
      finishOpen.resolve();
      const opened = await Promise.race([enterClose.promise.then(() => "closing"), result]);
      expect(opened).toBe("closing");
      const health = await fetch(`http://127.0.0.1:${activeRunner.port}/health`, {
        headers: { authorization: `Bearer ${activeRunner.token}` },
      });
      expect(health.status).toBe(200);
      expect(await health.json()).toMatchObject({ ok: false, shuttingDown: true });
      await expect(
        server.request({
          name: "session.start",
          sessionId: "s-after-shutdown",
          providerId: "fake",
          options: { ...options, sessionId: "s-after-shutdown" },
        }),
      ).rejects.toThrow(/draining/i);
      finishClose.resolve();
      await expect(result).resolves.toMatchObject({ code: "draining" });
      await shutdown.promise;
      expect(
        server
          .events()
          .some(({ event }) => event.kind === "session.process" && event.state === "ready"),
      ).toBe(false);
    } finally {
      finishOpen.resolve();
      finishClose.resolve();
      await server.close();
    }
  });
});

describe("stopRunner forced takeover identity", () => {
  it("kills a hung runner only when entrypoint, --home, and start time match the lock", async () => {
    const hung = await idleProcess(["--home", home]);
    const exited = once(hung, "exit");
    const lockFile = join(home, "runner", "runner.json");
    writeLockFile(lockOf({ pid: hung.pid, port: await closedPort() }));

    const result = await stopRunner(lockFile, 50);
    expect(result).toBe(hung.pid);
    await exited;
    expect(existsSync(lockFile)).toBe(false);
  });

  it("refuses to kill a process whose command line belongs to another home", async () => {
    const other = await idleProcess(["--home", join(home, "elsewhere")]);
    const lockFile = join(home, "runner", "runner.json");
    const lock = lockOf({ pid: other.pid, port: await closedPort() });
    writeLockFile(lock);

    const result = await stopRunner(lockFile, 50);
    expect(result).toBeUndefined();
    expect(isAlive(other.pid ?? 0)).toBe(true);
    expect(readLock(lockFile)).toEqual(lock);
  });

  it("aborts forced kill if the lock generation changed before killTree runs", async () => {
    const hung = await idleProcess(["--home", home]);
    const lockFile = join(home, "runner", "runner.json");
    const lock = lockOf({ pid: hung.pid, port: await closedPort() });
    writeLockFile(lock);
    const replacement = lockOf({ pid: process.pid, token: "z".repeat(64) });
    const tableSpy = vi.spyOn(table, "processTable").mockImplementationOnce(async () => {
      writeLockFile(replacement);
      return [
        {
          pid: hung.pid ?? 0,
          ppid: process.pid,
          argv: [process.execPath, "runner.js", "--home", home],
          exe: process.execPath,
          commandLine: null,
          cwd: home,
          startedAt: Date.now() - 1_000,
        },
      ];
    });
    const killSpy = vi.spyOn(tree, "killTree");
    try {
      const result = await stopRunner(lockFile, 50);
      expect(result).toBeUndefined();
      expect(killSpy).not.toHaveBeenCalled();
      expect(isAlive(hung.pid ?? 0)).toBe(true);
      expect(readLock(lockFile)).toEqual(replacement);
    } finally {
      tableSpy.mockRestore();
      killSpy.mockRestore();
    }
  });

  it("lets concurrent stops share shutdown grace while the journal blocks health replies", async () => {
    const runnerDir = join(home, "runner");
    const lockFile = join(runnerDir, "runner.json");
    const targetPid = process.pid + 1;
    const old = lockOf({ pid: targetPid });
    writeLockFile(old);
    const journal = new Journal(runnerDir, {
      persistMs: 60_000,
      isLockHeld: () => readLock(lockFile)?.token === old.token,
    });
    const appended = journal.append({ kind: "runner.draining", reason: "stop-grace" });
    journal.ack(appended.seq);

    const alive = vi.spyOn(tree, "isAlive").mockReturnValue(true);
    const tableSpy = vi.spyOn(table, "processTable").mockResolvedValue([
      {
        pid: targetPid,
        ppid: process.pid,
        argv: [process.execPath, "runner.js", "--home", home],
        exe: process.execPath,
        commandLine: null,
        cwd: home,
        startedAt: Date.parse(old.startedAt) - 1_000,
      },
    ]);
    const kill = vi.spyOn(tree, "killTree").mockResolvedValue(undefined);
    const waitExit = vi.spyOn(tree, "waitForExit").mockResolvedValue(false);
    let connected = false;
    const connect = vi.spyOn(Socket.prototype, "connect").mockImplementation(function (
      this: Socket,
    ) {
      if (!connected) {
        connected = true;
        process.nextTick(() => this.destroy(new Error("Runner WebSocket is closed")));
      }
      return this;
    });

    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
    const startedAt = Date.now();
    const probed = Promise.withResolvers<void>();
    const health = vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      probed.resolve();
      const elapsed = Date.now() - startedAt;
      if (elapsed >= 45_000 && elapsed < 64_000) {
        await new Promise((resolve) => setTimeout(resolve, Math.min(3_000, 64_000 - elapsed)));
        if (Date.now() - startedAt < 64_000) {
          throw new DOMException("Health probe timed out", "TimeoutError");
        }
      }
      return Response.json({ ok: false, shuttingDown: true });
    });
    setTimeout(() => {
      journal.close();
      unlinkSync(lockFile);
    }, 64_000);
    const stopping = stopRunner(lockFile);
    void stopping.catch(() => undefined);
    let followUp: ReturnType<typeof stopRunner> | undefined;
    try {
      await probed.promise;
      await vi.advanceTimersByTimeAsync(46_000);
      followUp = stopRunner(lockFile);
      await vi.advanceTimersByTimeAsync(9_500);
      expect(connect).toHaveBeenCalledTimes(1);
      expect(kill).not.toHaveBeenCalled();
      expect(readLock(lockFile)).toEqual(old);

      await vi.advanceTimersByTimeAsync(8_600);
      await expect(stopping).resolves.toBe(targetPid);
      await expect(followUp).resolves.toBe(targetPid);
      expect(kill).not.toHaveBeenCalled();
      expect(JSON.parse(readFileSync(join(runnerDir, "state.json"), "utf8"))).toMatchObject({
        ackedSeq: appended.seq,
        lastSeq: appended.seq,
      });
      expect(readFileSync(join(runnerDir, "journal.jsonl"), "utf8")).toBe("");
    } finally {
      await vi.advanceTimersByTimeAsync(RUNNER_SHUTDOWN_GRACE_MS);
      vi.useRealTimers();
      journal.disable();
      if (existsSync(lockFile)) unlinkSync(lockFile);
      await stopping.catch(() => undefined);
      await followUp?.catch(() => undefined);
      health.mockRestore();
      connect.mockRestore();
      waitExit.mockRestore();
      kill.mockRestore();
      tableSpy.mockRestore();
      alive.mockRestore();
    }
  });

  it("honors the runner's published deadline without an in-flight stop in this process", async () => {
    const processes = Promise.withResolvers<void>();
    const killAll = vi
      .spyOn(ProcessSupervisor.prototype, "killAll")
      .mockReturnValue(processes.promise);
    runner = await startRunner({ home, killAllGraceMs: 100_000 });
    const { lockFile } = runner;
    const lock = readLock(lockFile);
    if (!lock) throw new Error("Runner did not publish its lock");
    const tableSpy = vi.spyOn(table, "processTable").mockResolvedValue([
      {
        pid: lock.pid,
        ppid: process.ppid,
        argv: [process.execPath, "runner.js", "--home", home],
        exe: process.execPath,
        commandLine: null,
        cwd: home,
        startedAt: Date.parse(lock.startedAt) - 1_000,
      },
    ]);
    const kill = vi.spyOn(tree, "killTree").mockResolvedValue(undefined);
    const waitExit = vi.spyOn(tree, "waitForExit").mockResolvedValue(false);
    const health = vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("No health response"));
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
    const deadline = Date.now() + RUNNER_SHUTDOWN_GRACE_MS;
    const closing = runner.close();
    let followUp: ReturnType<typeof stopRunner> | undefined;
    try {
      expect(readShutdownDeadline(lockFile, lock)).toBe(deadline);
      expect(readShutdownDeadline(lockFile, { ...lock, token: "other" })).toBeUndefined();
      await vi.advanceTimersByTimeAsync(46_000);
      followUp = stopRunner(lockFile);
      await vi.advanceTimersByTimeAsync(18_999);
      expect(kill).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1);
      await expect(followUp).resolves.toBeUndefined();
      expect(kill).toHaveBeenCalledExactlyOnceWith(lock.pid, 2_000, expect.any(Function), {
        waitForTreeMs: 5_000,
        cleanup: expect.objectContaining({ save: expect.any(Function) }),
        verifiedRoot: expect.objectContaining({
          pid: lock.pid,
          cwd: home,
          startedAt: Date.parse(lock.startedAt) - 1_000,
        }),
      });
      expect(health).not.toHaveBeenCalled();
    } finally {
      processes.resolve();
      await vi.advanceTimersByTimeAsync(RUNNER_SHUTDOWN_GRACE_MS);
      vi.useRealTimers();
      await closing;
      await followUp?.catch(() => undefined);
      expect(readShutdownDeadline(lockFile, lock)).toBeUndefined();
      health.mockRestore();
      waitExit.mockRestore();
      kill.mockRestore();
      tableSpy.mockRestore();
      killAll.mockRestore();
    }
  });
});
