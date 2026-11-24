import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type {
  BrowserTab,
  DesktopUpdateState,
  RawEventEnvelope,
  Session,
  UiServerMessage,
} from "@codeden/contracts";
import type { WSContext } from "hono/ws";
import { afterEach, describe, expect, it, vi } from "vitest";
import { openProjectionClient } from "../src/af/projection-sqlite";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { BrowserBridge } from "../src/realtime/browser";
import { WsHub } from "../src/realtime/hub";
import { TerminalBridge } from "../src/realtime/terminals";
import type { BrowserService } from "../src/services/browser/browser-service";
import { LoopGuard } from "../src/services/orchestration/loop-guard";
import { WakeScheduler } from "../src/services/orchestration/wake-scheduler";
import { DesktopUpdateService } from "../src/services/updates/desktop";
import { UpdateService } from "../src/services/updates/service";
import { dayKey } from "../src/services/usage/aggregate";
import { sampleSession } from "./helpers";

const dirs: string[] = [];

function tempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  dirs.push(dir);
  return dir;
}

afterEach(() => {
  vi.useRealTimers();
  for (const dir of dirs.splice(0)) rmSync(dir, { recursive: true, force: true });
});

describe("SQLite memory and WAL PRAGMA bounds", () => {
  it("applies bounded cache, WAL limit, mmap_size=0 and temp_store=FILE on main and projection DBs", () => {
    const dir = tempDir("af-mem-sqlite-");
    const mainDb = openDatabase(join(dir, "codeden.db"));
    try {
      expect(mainDb.client.prepare("PRAGMA cache_size").get()).toEqual({ cache_size: -2000 });
      expect(mainDb.client.prepare("PRAGMA wal_autocheckpoint").get()).toEqual({
        wal_autocheckpoint: 1000,
      });
      expect(mainDb.client.prepare("PRAGMA journal_size_limit").get()).toEqual({
        journal_size_limit: 33554432,
      });
      expect(mainDb.client.prepare("PRAGMA mmap_size").get()).toEqual({ mmap_size: 0 });
      expect(mainDb.client.prepare("PRAGMA temp_store").get()).toEqual({ temp_store: 1 });
    } finally {
      mainDb.close();
    }

    const proj = openProjectionClient(join(dir, "projection.db"));
    try {
      expect(proj.client.prepare("PRAGMA cache_size").get()).toEqual({ cache_size: -1024 });
      expect(proj.client.prepare("PRAGMA wal_autocheckpoint").get()).toEqual({
        wal_autocheckpoint: 1000,
      });
      expect(proj.client.prepare("PRAGMA journal_size_limit").get()).toEqual({
        journal_size_limit: 8388608,
      });
      expect(proj.client.prepare("PRAGMA mmap_size").get()).toEqual({ mmap_size: 0 });
      expect(proj.client.prepare("PRAGMA temp_store").get()).toEqual({ temp_store: 1 });
    } finally {
      proj.client.close();
    }
  });
});

describe("WsHub memory and backpressure bounds", () => {
  function setupHub(flushMs = 10) {
    const dir = tempDir("af-mem-hub-");
    const database = openDatabase(join(dir, "codeden.db"));
    const store = new EventStore(database.db);
    const hub = new WsHub(
      store,
      database.db,
      () => ({
        runner: {
          state: "connected",
          runnerId: "r1",
          version: "0.1.0",
          providers: [],
          lastError: null,
        },
        runners: [],
      }),
      {
        flushMs,
      },
    );
    return { database, store, hub };
  }

  function mockWs(bufferedAmount = 0) {
    const sent: UiServerMessage[] = [];
    const raw = { bufferedAmount };
    const ws = {
      readyState: 1,
      raw,
      send: (data: string) => sent.push(JSON.parse(data) as UiServerMessage),
      close: () => {},
    } as unknown as WSContext;
    return { ws, sent, raw };
  }

  it("resyncs slow clients when pending byte budget is exceeded before flush", () => {
    const { database, hub } = setupHub(60_000);
    try {
      const { ws, sent } = mockWs();
      const h = hub.handlers();
      h.onOpen?.(new Event("open"), ws);
      h.onMessage?.(
        new MessageEvent("message", {
          data: JSON.stringify({ type: "subscribe", fromSeq: 0, agentEvents: true }),
        }),
        ws,
      );
      sent.length = 0;

      const chunk = "a".repeat(32_768);
      const batch: RawEventEnvelope[] = [];
      for (let i = 1; i <= 100; i += 1) {
        batch.push({
          seq: i,
          sessionId: "s1",
          type: "agent.item.delta",
          payload: {
            type: "item.delta",
            threadId: "t1",
            turnId: "u1",
            itemId: `i-${i}`,
            delta: { type: "text", text: chunk },
          },
          ts: "2026-11-24T00:00:00.000Z",
        });
      }
      (hub as unknown as { onEvents: (events: RawEventEnvelope[]) => void }).onEvents(batch);

      expect(sent).toContainEqual(expect.objectContaining({ type: "resync", reason: "gap" }));
      expect(sent.some((m) => m.type === "events")).toBe(false);
    } finally {
      hub.close();
      database.close();
    }
  });

  it("resyncs backed-up sockets during flush instead of queuing unbounded outbound payloads", async () => {
    vi.useFakeTimers();
    const { database, hub } = setupHub(20);
    try {
      const { ws, sent, raw } = mockWs(0);
      const h = hub.handlers();
      h.onOpen?.(new Event("open"), ws);
      h.onMessage?.(
        new MessageEvent("message", {
          data: JSON.stringify({ type: "subscribe", fromSeq: 0, agentEvents: true }),
        }),
        ws,
      );
      h.onMessage?.(
        new MessageEvent("message", {
          data: JSON.stringify({ type: "watch_session", sessionId: "s1", fromSeq: 0 }),
        }),
        ws,
      );
      sent.length = 0;

      raw.bufferedAmount = 8 * 1024 * 1024;
      (hub as unknown as { onEvents: (events: RawEventEnvelope[]) => void }).onEvents([
        {
          seq: 1,
          sessionId: "s1",
          type: "agent.item.delta",
          payload: {
            type: "item.delta",
            threadId: "t1",
            turnId: "u1",
            itemId: "i1",
            delta: { type: "text", text: "hello" },
          },
          ts: "2026-11-24T00:00:00.000Z",
        },
      ]);
      await vi.advanceTimersByTimeAsync(25);

      expect(sent).toContainEqual(expect.objectContaining({ type: "resync", reason: "gap" }));
      expect(sent).toContainEqual(
        expect.objectContaining({ type: "transcript_resync", sessionId: "s1" }),
      );
      expect(sent.some((m) => m.type === "events")).toBe(false);
    } finally {
      hub.close();
      database.close();
    }
  });

  it("replays watch_session in chunks and caps per-client watches and cleanup on close", () => {
    const { database, store, hub } = setupHub(20);
    try {
      const listSpy = vi.spyOn(store, "listAfter");
      const { ws, sent } = mockWs(0);
      const h = hub.handlers();
      h.onOpen?.(new Event("open"), ws);

      for (let i = 0; i < 120; i += 1) {
        h.onMessage?.(
          new MessageEvent("message", {
            data: JSON.stringify({ type: "watch_session", sessionId: `s-${i}`, fromSeq: 0 }),
          }),
          ws,
        );
      }

      for (const call of listSpy.mock.calls) {
        expect(call[1]).toBeLessThanOrEqual(500);
      }
      const clients = (
        hub as unknown as {
          clients: Set<{ watches: Map<string, unknown>; pending: RawEventEnvelope[] }>;
        }
      ).clients;
      const [client] = [...clients];
      expect(client).toBeDefined();
      expect(client?.watches.size).toBe(64);
      expect(sent.filter((m) => m.type === "transcript").length).toBe(120);

      h.onClose?.(new CloseEvent("close"), ws);
      expect(clients.size).toBe(0);
      expect(client?.watches.size).toBe(0);
      expect(client?.pending).toHaveLength(0);
    } finally {
      hub.close();
      database.close();
    }
  });
});

describe("TerminalBridge lifecycle and backpressure bounds", () => {
  const tick = () => new Promise((r) => setTimeout(r, 0));

  it("cleans sockets and runners after pty.exited+close, failed pty.open, and early close", async () => {
    let failOpen = false;
    let holdOpen: (() => void) | undefined;
    const runner = {
      isConnected: () => true,
      providers: () => [],
      request: async (cmd: { name: string }) => {
        if (cmd.name === "pty.open" && failOpen) throw new Error("spawn failed");
        if (cmd.name === "pty.open" && holdOpen) {
          await new Promise<void>((resolve) => {
            holdOpen = resolve;
          });
        }
        return { pid: 42 };
      },
    };
    const bridge = new TerminalBridge({ runner: runner as never, cwdFor: () => "/tmp" });
    const internal = bridge as unknown as {
      sockets: Map<string, Set<WSContext>>;
      runners: Map<string, unknown>;
      exited: Set<string>;
    };

    for (let i = 0; i < 50; i += 1) {
      const sent: string[] = [];
      const ws = {
        readyState: 1,
        raw: { bufferedAmount: 0 },
        send: (d: string) => sent.push(d),
        close: () => {},
      } as unknown as WSContext;
      const h = bridge.handlers({ cols: 80, rows: 24 });
      h.onOpen?.(new Event("open"), ws);
      await tick();
      const opened = sent
        .map((m) => (m.startsWith("\u0000") ? JSON.parse(m.slice(1)) : null))
        .find((m) => m?.type === "opened");
      bridge.onEvents([
        {
          seq: i + 1,
          sessionId: null,
          type: "pty.exited",
          payload: { ptyId: opened.ptyId, exitCode: 0 },
          ts: "2026-11-24T00:00:00.000Z",
        },
      ]);
      h.onClose?.(new CloseEvent("close"), ws);
    }
    expect(internal.sockets.size).toBe(0);
    expect(internal.runners.size).toBe(0);
    expect(internal.exited.size).toBe(0);

    failOpen = true;
    for (let i = 0; i < 50; i += 1) {
      const ws = {
        readyState: 1,
        raw: { bufferedAmount: 0 },
        send: () => {},
        close: () => {},
      } as unknown as WSContext;
      const h = bridge.handlers({ cols: 80, rows: 24 });
      h.onOpen?.(new Event("open"), ws);
      await tick();
      h.onClose?.(new CloseEvent("close"), ws);
    }
    expect(internal.sockets.size).toBe(0);
    expect(internal.runners.size).toBe(0);

    failOpen = false;
    let release!: () => void;
    holdOpen = () => {};
    const slowRunner = {
      isConnected: () => true,
      providers: () => [],
      request: async () => {
        await new Promise<void>((resolve) => {
          release = resolve;
        });
        return { pid: 99 };
      },
    };
    const earlyBridge = new TerminalBridge({ runner: slowRunner as never, cwdFor: () => "/tmp" });
    const earlyWs = {
      readyState: 1,
      raw: { bufferedAmount: 0 },
      send: () => {},
      close: () => {},
    } as unknown as WSContext;
    const eh = earlyBridge.handlers({ cols: 80, rows: 24 });
    eh.onOpen?.(new Event("open"), earlyWs);
    eh.onClose?.(new CloseEvent("close"), earlyWs);
    release();
    await tick();
    expect((earlyBridge as unknown as { sockets: Map<string, Set<WSContext>> }).sockets.size).toBe(
      0,
    );
  });

  it("drops pty.output frames for sockets exceeding bufferedAmount limit or closed readyState", async () => {
    const runner = {
      isConnected: () => true,
      providers: () => [],
      request: async () => ({ pid: 7 }),
    };
    const bridge = new TerminalBridge({ runner: runner as never, cwdFor: () => "/tmp" });
    let ptyId = "";
    const raw = { bufferedAmount: 0 };
    const chunks: string[] = [];
    const ws = {
      readyState: 1,
      raw,
      send: (d: string) => {
        if (d.startsWith("\u0000")) {
          const parsed = JSON.parse(d.slice(1));
          if (parsed.type === "opened") ptyId = parsed.ptyId;
        } else {
          chunks.push(d);
        }
      },
      close: () => {},
    } as unknown as WSContext;
    const h = bridge.handlers({ cols: 80, rows: 24 });
    h.onOpen?.(new Event("open"), ws);
    await tick();

    bridge.onStream({ kind: "pty.output", ptyId, data: "ok" });
    raw.bufferedAmount = 8 * 1024 * 1024;
    bridge.onStream({ kind: "pty.output", ptyId, data: "dropped-backpressure" });
    raw.bufferedAmount = 0;
    (ws as unknown as { readyState: number }).readyState = 3;
    bridge.onStream({ kind: "pty.output", ptyId, data: "dropped-closed" });

    expect(chunks).toEqual(["ok"]);
  });
});

describe("BrowserBridge, orchestration, updates and usage cache bounds", () => {
  it("clears browser engine state on close and bounds tracked sessions", () => {
    const tab: BrowserTab = {
      tabId: "t1",
      url: "http://localhost:3000",
      title: "App",
      active: true,
    };
    const bridge = new BrowserBridge({
      browser: {
        tabs: async () => ({ open: false, tabs: [] }),
        open: async () => ({ tabs: [] }),
        command: async () => ({}),
      } as unknown as BrowserService,
    });
    const internal = bridge as unknown as {
      engines: Map<string, string>;
      dialogs: Map<string, unknown>;
    };

    for (let i = 0; i < 800; i += 1) {
      bridge.onStream({
        kind: "browser.tabs",
        sessionId: `closed-${i}`,
        engine: "runner",
        tabs: [tab],
      });
      bridge.onStream({ kind: "browser.tabs", sessionId: `closed-${i}`, tabs: [] });
    }
    expect(internal.engines.size).toBe(0);

    for (let i = 0; i < 700; i += 1) {
      bridge.onStream({
        kind: "browser.tabs",
        sessionId: `orphan-${i}`,
        engine: "runner",
        tabs: [tab],
      });
      bridge.onStream({
        kind: "browser.dialogs",
        sessionId: `orphan-${i}`,
        dialogs: [{ dialogId: `d-${i}`, tabId: "t1", type: "alert", message: "hi" }],
      });
    }
    expect(internal.engines.size).toBe(512);
    expect(internal.dialogs.size).toBe(512);
  });

  it("prunes expired WakeScheduler history and bounds LoopGuard userTurns with DB reload", () => {
    let now = 0;
    const wakes = new WakeScheduler(async () => "sent", { windowMs: 1_000, now: () => now });
    const wakeInternal = wakes as unknown as { history: Map<string, number[]> };

    for (let i = 0; i < 2_500; i += 1) {
      now = i * 2_000;
      expect(wakes.allowed(`stale-${i}`)).toBe(true);
      wakes.recordWake(`active-${i}`);
    }
    expect(wakeInternal.history.size).toBeLessThanOrEqual(1024);

    const saved = new Map<string, boolean>();
    const guard = new LoopGuard({
      wakes,
      notices: { create: () => ({}) as never, undelivered: () => [] },
      wakePm: async () => "empty",
      turnOrigins: {
        load: (id) => saved.get(id),
        save: (id, fromUser) => {
          saved.set(id, fromUser);
        },
      },
    });
    const guardInternal = guard as unknown as { userTurns: Map<string, boolean> };

    for (let i = 0; i < 2_500; i += 1) {
      const sess: Session = { ...sampleSession, id: `pm-${i}`, role: "pm", projectId: `p-${i}` };
      guard.turnStarted(sess, "user");
    }
    expect(guardInternal.userTurns.size).toBe(2000);
    expect(guard.humanLed({ caller: "mcp", sessionId: "pm-0" })).toBe(true);

    guard.dispose();
    wakes.dispose();
    expect(guardInternal.userTurns.size).toBe(0);
    expect(wakeInternal.history.size).toBe(0);
  });

  it("bounds release notes caches on UpdateService and DesktopUpdateService and timezone formatters", async () => {
    const dir = tempDir("af-mem-updates-");
    const fakeFetch = (async (url: string) =>
      new Response(JSON.stringify({ body: `notes for ${url}`, html_url: "http://gh.test/r" }), {
        status: 200,
      })) as unknown as typeof fetch;
    const sources = {
      releaseApi: "http://gh.test/v{version}",
      changelog: "http://gh.test/CHANGELOG.md",
    };

    const npmUpdates = new UpdateService({
      home: dir,
      mode: () => "off",
      enabled: false,
      registry: "http://registry.test",
      notes: sources,
      fetch: fakeFetch,
    });
    for (let i = 0; i < 80; i += 1) await npmUpdates.notes(`1.0.${i}`);
    const npmCache = (npmUpdates as unknown as { notesCache: Map<string, unknown> }).notesCache;
    expect(npmCache.size).toBe(32);
    npmUpdates.stop();
    expect(npmCache.size).toBe(0);

    const idleState: DesktopUpdateState = {
      phase: "idle",
      current: "0.1.0",
      latest: null,
      percent: null,
      checkedAt: null,
      error: null,
      unsupported: null,
    };
    const desktopUpdates = new DesktopUpdateService({
      desktop: {
        state: () => idleState,
        onChange: () => () => {},
        run: async () => {},
      },
      mode: () => "off",
      enabled: false,
      notes: sources,
      fetch: fakeFetch,
    });
    for (let i = 0; i < 80; i += 1) await desktopUpdates.notes(`2.0.${i}`);
    const desktopCache = (desktopUpdates as unknown as { notesCache: Map<string, unknown> })
      .notesCache;
    expect(desktopCache.size).toBe(32);
    desktopUpdates.stop();
    expect(desktopCache.size).toBe(0);

    const zones = Intl.supportedValuesOf("timeZone").slice(0, 120);
    for (const tz of zones) {
      expect(dayKey("2026-11-24T00:00:00.000Z", tz)).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    }
  });
});
