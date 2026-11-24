import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type {
  BrowserDialog,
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

async function flushMicrotasks(turns = 8): Promise<void> {
  for (let i = 0; i < turns; i += 1) await Promise.resolve();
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

  it("resyncs only affected streams when backed up during flush", async () => {
    vi.useFakeTimers();
    const { database, hub } = setupHub(20);
    try {
      const { ws, sent, raw } = mockWs(0);
      const h = hub.handlers();
      h.onOpen?.(new Event("open"), ws);
      h.onMessage?.(
        new MessageEvent("message", {
          data: JSON.stringify({ type: "subscribe", fromSeq: 0, agentEvents: false }),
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

      expect(sent).toContainEqual(
        expect.objectContaining({ type: "transcript_resync", sessionId: "s1" }),
      );
      expect(sent.some((m) => m.type === "resync")).toBe(false);

      sent.length = 0;
      (hub as unknown as { onEvents: (events: RawEventEnvelope[]) => void }).onEvents([
        {
          seq: 2,
          sessionId: "s1",
          type: "session.updated",
          payload: { session: sampleSession },
          ts: "2026-11-24T00:00:00.000Z",
        },
      ]);
      await vi.advanceTimersByTimeAsync(25);

      expect(sent).toContainEqual(expect.objectContaining({ type: "resync", reason: "gap" }));
      expect(sent.some((m) => m.type === "events")).toBe(false);
    } finally {
      hub.close();
      database.close();
    }
  });

  it("replays watch_session in chunks, rejects new watches past cap without evicting active ones, and cleans up on close", () => {
    const { database, store, hub } = setupHub(20);
    try {
      const listSpy = vi.spyOn(store, "listAfter");
      const { ws, sent } = mockWs(0);
      const h = hub.handlers();
      h.onOpen?.(new Event("open"), ws);

      for (let i = 0; i < 70; i += 1) {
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
      expect(client?.watches.has("s-0")).toBe(true);
      expect(client?.watches.has("s-64")).toBe(false);
      expect(sent.filter((m) => m.type === "transcript").length).toBe(64);
      expect(
        sent.filter((m) => m.type === "error" && m.error.code === "too_many_watches").length,
      ).toBe(6);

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
  it("cleans sockets and runners after pty.exited+close, failed pty.open, and early close", async () => {
    let failOpen = false;
    const runner = {
      isConnected: () => true,
      providers: () => [],
      request: async (cmd: { name: string }) => {
        if (cmd.name === "pty.open" && failOpen) throw new Error("spawn failed");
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
      await flushMicrotasks();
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
      await flushMicrotasks();
      h.onClose?.(new CloseEvent("close"), ws);
    }
    expect(internal.sockets.size).toBe(0);
    expect(internal.runners.size).toBe(0);

    let release!: () => void;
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
    await flushMicrotasks();
    expect((earlyBridge as unknown as { sockets: Map<string, Set<WSContext>> }).sockets.size).toBe(
      0,
    );
  });

  it("closes slow consumer sockets with 1013 instead of silently dropping terminal bytes", async () => {
    const runner = {
      isConnected: () => true,
      providers: () => [],
      request: async () => ({ pid: 7 }),
    };
    const bridge = new TerminalBridge({ runner: runner as never, cwdFor: () => "/tmp" });
    let ptyId = "";
    const raw = { bufferedAmount: 0 };
    const chunks: string[] = [];
    const closes: Array<[number | undefined, string | undefined]> = [];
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
      close: (code?: number, reason?: string) => closes.push([code, reason]),
    } as unknown as WSContext;
    const h = bridge.handlers({ cols: 80, rows: 24 });
    h.onOpen?.(new Event("open"), ws);
    await flushMicrotasks();

    bridge.onStream({ kind: "pty.output", ptyId, data: "ok" });
    raw.bufferedAmount = 8 * 1024 * 1024;
    bridge.onStream({ kind: "pty.output", ptyId, data: "stalled-chunk" });
    raw.bufferedAmount = 0;
    bridge.onStream({ kind: "pty.output", ptyId, data: "after-detach" });

    expect(chunks).toEqual(["ok"]);
    expect(closes).toEqual([[1013, "slow consumer"]]);
    expect((bridge as unknown as { sockets: Map<string, Set<WSContext>> }).sockets.size).toBe(0);
  });
});

describe("BrowserBridge, orchestration, updates and usage cache bounds", () => {
  it("clears browser engine state on close, bounds orphan sessions, and preserves pending dialogs", async () => {
    const tab: BrowserTab = {
      tabId: "t1",
      url: "http://localhost:3000",
      title: "App",
      active: true,
    };
    const dialog: BrowserDialog = {
      dialogId: "d1",
      tabId: "t1",
      type: "confirm",
      message: "Proceed?",
    };
    let resolveTabs!: (value: {
      open: boolean;
      tabs: BrowserTab[];
      dialogs?: BrowserDialog[];
    }) => void;
    const bridge = new BrowserBridge({
      browser: {
        tabs: () =>
          new Promise<{ open: boolean; tabs: BrowserTab[]; dialogs?: BrowserDialog[] }>(
            (resolve) => {
              resolveTabs = resolve;
            },
          ),
        open: async () => ({ tabs: [] }),
        command: async () => ({}),
      } as unknown as BrowserService,
    });
    const internal = bridge as unknown as {
      engines: Map<string, string>;
      dialogs: Map<string, BrowserDialog[]>;
    };

    const earlyWs = {
      readyState: 1,
      raw: {},
      send: () => {},
      close: () => {},
    } as unknown as WSContext;
    const earlyHandlers = bridge.handlers({ sessionId: "active-dialog" });
    earlyHandlers.onOpen?.(new Event("open"), earlyWs);
    bridge.onStream({ kind: "browser.dialogs", sessionId: "active-dialog", dialogs: [dialog] });
    earlyHandlers.onClose?.(new CloseEvent("close"), earlyWs);
    resolveTabs({ open: true, tabs: [tab], dialogs: [dialog] });
    await flushMicrotasks();

    bridge.onStream({
      kind: "browser.tabs",
      sessionId: "active-dialog",
      engine: "runner",
      tabs: [tab],
    });
    expect(internal.dialogs.get("active-dialog")).toEqual([dialog]);

    for (let i = 0; i < 800; i += 1) {
      bridge.onStream({
        kind: "browser.tabs",
        sessionId: `closed-${i}`,
        engine: "runner",
        tabs: [tab],
      });
      bridge.onStream({ kind: "browser.tabs", sessionId: `closed-${i}`, tabs: [] });
    }
    expect(internal.engines.size).toBe(1);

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

  it("prunes expired WakeScheduler history and bounds DB-backed LoopGuard userTurns", () => {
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
    const persistedGuard = new LoopGuard({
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
    const persistedInternal = persistedGuard as unknown as { userTurns: Map<string, boolean> };

    for (let i = 0; i < 2_500; i += 1) {
      const sess: Session = { ...sampleSession, id: `pm-${i}`, role: "pm", projectId: `p-${i}` };
      persistedGuard.turnStarted(sess, "user");
    }
    expect(persistedInternal.userTurns.size).toBe(2000);
    expect(persistedGuard.humanLed({ caller: "mcp", sessionId: "pm-0" })).toBe(true);

    const memoryOnlyGuard = new LoopGuard({
      wakes,
      notices: { create: () => ({}) as never, undelivered: () => [] },
      wakePm: async () => "empty",
    });
    const memInternal = memoryOnlyGuard as unknown as { userTurns: Map<string, boolean> };
    for (let i = 0; i < 2_100; i += 1) {
      const sess: Session = { ...sampleSession, id: `m-${i}`, role: "pm", projectId: `p-${i}` };
      memoryOnlyGuard.turnStarted(sess, "user");
    }
    expect(memoryOnlyGuard.humanLed({ caller: "mcp", sessionId: "m-0" })).toBe(true);
    memoryOnlyGuard.dispose();
    expect(memInternal.userTurns.size).toBe(0);

    persistedGuard.dispose();
    wakes.dispose();
    expect(persistedInternal.userTurns.size).toBe(0);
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
