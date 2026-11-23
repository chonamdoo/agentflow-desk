import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  CODEDEN_VERSION,
  RUNNER_PROTOCOL_VERSION,
  type RunnerLock,
  type RunnerToServerMessage,
  type RunnerWelcome,
  type ServerToRunnerMessage,
} from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type WebSocket, WebSocketServer } from "ws";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { RunnerClient } from "../src/runner/client";
import { findOrStartRunner } from "../src/runner/transport-loopback";
import { removeTree } from "./support/remove-tree";

it("waits for a shutting-down runner's lock to change before attaching to its replacement", async () => {
  const dir = mkdtempSync(join(tmpdir(), "codeden-shutdown-health-"));
  const lockFile = join(dir, "runner.json");
  const lock: RunnerLock = {
    pid: process.pid,
    port: 1,
    token: "test-token-heartbeat-watchdog",
    version: CODEDEN_VERSION,
    protocolVersion: RUNNER_PROTOCOL_VERSION,
    runnerId: "r-test",
    startedAt: new Date().toISOString(),
    providers: [],
  };
  writeFileSync(lockFile, JSON.stringify(lock));
  const next = { ...lock, token: "test-token-next-runner" };
  const onStarting = vi.fn();
  const oldProbes = vi.fn();
  const fetchHealth = vi.spyOn(globalThis, "fetch").mockImplementation(async (_url, opts) => {
    if (new Headers(opts?.headers).get("authorization") !== `Bearer ${lock.token}`) {
      return Response.json({ ok: true });
    }
    oldProbes();
    const response = Response.json({ ok: false, shuttingDown: true });
    if (oldProbes.mock.calls.length === 2) {
      vi.spyOn(response, "json").mockRejectedValue(
        new DOMException("Health response timed out", "TimeoutError"),
      );
    }
    return response;
  });
  const abort = new AbortController();
  const finding = findOrStartRunner({
    home: dir,
    lockFile,
    launch: null,
    onStarting,
    onSlow: vi.fn(),
    signal: abort.signal,
  });
  void finding.catch(() => undefined);
  try {
    await vi.waitUntil(() => oldProbes.mock.calls.length >= 3, { timeout: 5_000 });
    expect(onStarting).not.toHaveBeenCalled();
    writeFileSync(lockFile, JSON.stringify(next));
    await expect(finding).resolves.toEqual(next);
    expect(onStarting).not.toHaveBeenCalled();
  } finally {
    abort.abort();
    await finding.catch(() => undefined);
    fetchHealth.mockRestore();
    await removeTree(dir);
  }
});

describe("RunnerClient heartbeat watchdog (#599)", () => {
  let dir: string;
  let wss: WebSocketServer;
  let server: ReturnType<typeof createServer>;
  let port: number;
  let autoPong = true;
  let activeSocket: WebSocket | undefined;
  const pingsReceived: string[] = [];
  const pongsReceived: string[] = [];

  beforeEach(async () => {
    dir = mkdtempSync(join(tmpdir(), "codeden-heartbeat-"));
    autoPong = true;
    pingsReceived.length = 0;
    pongsReceived.length = 0;
    server = createServer((_req, res) => {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ ok: true }));
    });
    wss = new WebSocketServer({ server });
    wss.on("connection", (ws) => {
      activeSocket = ws;
      ws.on("message", (raw) => {
        const msg = JSON.parse(raw.toString()) as ServerToRunnerMessage;
        if (msg.type === "hello") {
          const welcome: RunnerWelcome = {
            type: "welcome",
            protocolVersion: RUNNER_PROTOCOL_VERSION,
            runnerId: "r-test",
            runnerVersion: CODEDEN_VERSION,
            pid: process.pid,
            startedAt: new Date().toISOString(),
            capabilities: { pty: true, browser: false, git: true, mcpProxy: false },
            providers: [],
            sessions: [],
            journal: { lastSeq: 0, unacked: 0 },
            draining: false,
          };
          ws.send(JSON.stringify(welcome));
        } else if (msg.type === "ping") {
          pingsReceived.push(msg.id);
          if (autoPong) {
            const pong: RunnerToServerMessage = { type: "pong", id: msg.id };
            ws.send(JSON.stringify(pong));
          }
        } else if (msg.type === "pong") {
          pongsReceived.push(msg.id);
        }
      });
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    port = (server.address() as AddressInfo).port;
  });

  afterEach(async () => {
    if (activeSocket) {
      activeSocket.terminate();
      activeSocket = undefined;
    }
    await new Promise<void>((resolve) => wss.close(() => resolve()));
    await new Promise<void>((resolve) => server.close(() => resolve()));
    await removeTree(dir);
  });

  function setupClient(opts: {
    pingIntervalMs?: number;
    pongTimeoutMs?: number;
    onResponsivenessChange?: (unresponsive: boolean) => void;
  }) {
    const lock: RunnerLock = {
      pid: process.pid,
      port,
      token: "test-token-heartbeat-watchdog",
      version: CODEDEN_VERSION,
      protocolVersion: RUNNER_PROTOCOL_VERSION,
      runnerId: "r-test",
      startedAt: new Date().toISOString(),
      providers: [],
    };
    const lockDir = join(dir, "runner");
    mkdirSync(lockDir, { recursive: true });
    const lockFile = join(lockDir, "runner.json");
    writeFileSync(lockFile, JSON.stringify(lock));

    const database = openDatabase(join(dir, "codeden.db"));
    const store = new EventStore(database.db);
    const client = new RunnerClient({
      db: database.db,
      store,
      home: dir,
      lockFile,
      launch: null,
      pingIntervalMs: opts.pingIntervalMs,
      pongTimeoutMs: opts.pongTimeoutMs,
      onResponsivenessChange: opts.onResponsivenessChange,
    });
    return { client, database, lock, lockFile };
  }

  it("timely pongs keep runner responsive and healthy", async () => {
    const { client, database } = setupClient({ pingIntervalMs: 120, pongTimeoutMs: 300 });
    try {
      await client.start();
      await vi.waitUntil(() => pingsReceived.length >= 2, { timeout: 3_000, interval: 20 });
      expect(client.isUnresponsive()).toBe(false);
      expect(client.status.responsive).toBe(true);
      expect(client.status.lastError).toBeNull();
    } finally {
      await client.stop();
      database.close();
    }
  });

  it("missed pongs surface degraded state and subsequent pongs restore health", async () => {
    const changes: boolean[] = [];
    const { client, database } = setupClient({
      pingIntervalMs: 120,
      pongTimeoutMs: 300,
      onResponsivenessChange: (val) => changes.push(val),
    });
    try {
      await client.start();
      await vi.waitUntil(() => pingsReceived.length >= 1, { timeout: 3_000, interval: 20 });
      expect(client.isUnresponsive()).toBe(false);
      expect(client.status.responsive).toBe(true);

      autoPong = false;
      await vi.waitUntil(() => client.isUnresponsive() === true, { timeout: 3_000, interval: 20 });
      expect(client.status.responsive).toBe(false);
      expect(client.status.lastError).toBeNull();
      expect(changes).toEqual([true]);

      const stalePong: RunnerToServerMessage = { type: "pong", id: pingsReceived[0] ?? "" };
      activeSocket?.send(JSON.stringify(stalePong));
      const syncPing: RunnerToServerMessage = { type: "ping", id: "sync-after-stale-pong" };
      activeSocket?.send(JSON.stringify(syncPing));
      await vi.waitUntil(() => pongsReceived.includes("sync-after-stale-pong"), {
        timeout: 3_000,
        interval: 10,
      });
      expect(client.isUnresponsive()).toBe(true);
      expect(client.status.responsive).toBe(false);
      expect(changes).toEqual([true]);

      autoPong = true;
      await vi.waitUntil(() => client.isUnresponsive() === false, { timeout: 3_000, interval: 20 });
      expect(client.status.responsive).toBe(true);
      expect(client.status.lastError).toBeNull();
      expect(changes).toEqual([true, false]);
    } finally {
      await client.stop();
      database.close();
    }
  });

  it("disconnect clears active heartbeat timers and rejects in-flight requests", async () => {
    const { client, database } = setupClient({
      pingIntervalMs: 80,
      pongTimeoutMs: 3_000,
    });
    try {
      await client.start();
      autoPong = false;
      await vi.waitUntil(
        () => (client as unknown as { heartbeatId?: unknown }).heartbeatId !== undefined,
        { timeout: 3_000, interval: 20 },
      );
      expect((client as unknown as { heartbeatTimer?: unknown }).heartbeatTimer).toBeDefined();
      expect((client as unknown as { heartbeatId?: unknown }).heartbeatId).toBeDefined();

      const pingsBefore = pingsReceived.length;
      const inFlight = client.request({ name: "runner.shutdown" }, 5_000).catch((err) => err);
      server.close();
      activeSocket?.terminate();
      await vi.waitUntil(() => client.status.state === "disconnected", {
        timeout: 3_000,
        interval: 20,
      });
      expect(client.status.state).toBe("disconnected");
      expect(client.status.responsive).toBeUndefined();
      expect((client as unknown as { heartbeatTimer?: unknown }).heartbeatTimer).toBeUndefined();
      expect((client as unknown as { heartbeatId?: unknown }).heartbeatId).toBeUndefined();
      const err = await inFlight;
      expect(err).toBeInstanceOf(Error);
      expect(pingsReceived.length).toBe(pingsBefore);
    } finally {
      await client.stop();
      database.close();
    }
  });

  it("disconnect clears unresponsive state when already unresponsive", async () => {
    const changes: boolean[] = [];
    const { client, database } = setupClient({
      pingIntervalMs: 80,
      pongTimeoutMs: 200,
      onResponsivenessChange: (val) => changes.push(val),
    });
    try {
      await client.start();
      autoPong = false;
      await vi.waitUntil(() => client.isUnresponsive() === true, { timeout: 3_000, interval: 20 });
      expect(changes).toEqual([true]);
      server.close();
      activeSocket?.terminate();
      await vi.waitUntil(() => client.isUnresponsive() === false, { timeout: 3_000, interval: 20 });
      expect(client.status.state).toBe("disconnected");
      expect(client.status.responsive).toBeUndefined();
      expect(client.status.lastError).not.toBe("Runner is unresponsive to heartbeat");
      expect(changes).toEqual([true, false]);
    } finally {
      await client.stop();
      database.close();
    }
  });

  it("stop while ping in flight clears timers without late responsiveness callback and rejects in-flight requests", async () => {
    const changes: boolean[] = [];
    const { client, database } = setupClient({
      pingIntervalMs: 120,
      pongTimeoutMs: 300,
      onResponsivenessChange: (val) => changes.push(val),
    });
    try {
      await client.start();
      autoPong = false;
      await vi.waitUntil(() => pingsReceived.length >= 1, { timeout: 3_000, interval: 20 });
      const pingsBefore = pingsReceived.length;
      expect(pingsBefore).toBeGreaterThanOrEqual(1);
      expect(client.isUnresponsive()).toBe(false);
      expect((client as unknown as { heartbeatTimer?: unknown }).heartbeatTimer).toBeDefined();
      expect((client as unknown as { heartbeatId?: unknown }).heartbeatId).toBeDefined();
      const inFlight = client.request({ name: "runner.shutdown" }, 5_000).catch((err) => err);
      await client.stop();
      expect(client.isUnresponsive()).toBe(false);
      expect(client.status.state).toBe("disconnected");
      expect(client.status.responsive).toBeUndefined();
      expect(client.status.lastError).toBeNull();
      expect((client as unknown as { heartbeatTimer?: unknown }).heartbeatTimer).toBeUndefined();
      expect((client as unknown as { heartbeatId?: unknown }).heartbeatId).toBeUndefined();
      const err = await inFlight;
      expect(err).toBeInstanceOf(Error);
      const origProviders = client.status.providers;
      (client as unknown as { handle: (msg: unknown, cb: () => void) => void }).handle(
        { type: "providers", providers: [{ id: "bad-fake", name: "Bad", models: [] }] },
        () => {},
      );
      (client as unknown as { handle: (msg: unknown, cb: () => void) => void }).handle(
        { type: "result", id: "fake-id", ok: true, result: {} },
        () => {},
      );
      (client as unknown as { handle: (msg: unknown, cb: () => void) => void }).handle(
        { type: "pong", id: "fake-id" },
        () => {},
      );
      expect(client.status.providers).toEqual(origProviders);
      expect(client.isUnresponsive()).toBe(false);
      expect(changes.includes(true)).toBe(false);
      expect(pingsReceived.length).toBe(pingsBefore);
    } finally {
      database.close();
    }
  });
});
