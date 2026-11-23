import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { Snapshot, UiServerMessage } from "@codeden/contracts";
import type { WSContext } from "hono/ws";
import { expect, it, vi } from "vitest";
import { type AfBoardAllSnapshot, ProjectionDb } from "../../src/af/projection-db";
import type { AfInvokeFn, AfResult } from "../../src/af/routes-table";
import { openDatabase } from "../../src/db/client";
import { WsHub } from "../../src/realtime/hub";
import type { Exec } from "../../src/services/exec";
import { mountAfApi } from "../support/af-api";
import { afAssemblyBoard } from "../support/af-assembly-board";
import { removeTree } from "../support/remove-tree";

it("resyncs an open inbox once when an unchanged aborting card passes 30 seconds", async () => {
  const home = mkdtempSync(join(tmpdir(), "af-projection-cleanup-inbox-"));
  const db = openDatabase(":memory:");
  const projection = new ProjectionDb(":memory:");
  const recovery = "af reconcile --run run-1";
  const board = afAssemblyBoard(home);
  const project = board.projects[0];
  const card = project?.board.cards?.[0];
  const run = project?.board.runs?.[0];
  if (!card || !run) throw new Error("Expected card and run in assembly fixture");
  card.card_state = "ABORTING";
  run.card_state = "ABORTING";
  run.desired = "aborted";
  run.waiting_on = "none";
  run.actions = [];
  run.cleanup = { pending: ["workers"], recovery: [recovery] };
  const stdout = JSON.stringify(board);
  const ok = { code: 0, stdout: "", stderr: "", timedOut: false };
  let boardAvailable = true;
  const invoke = vi.fn<AfInvokeFn>(async ({ argv }) => {
    if (argv.includes("--watch")) return new Promise(() => {});
    if (argv.includes("--board")) {
      return boardAvailable ? { ...ok, stdout } : { ...ok, code: 124, timedOut: true };
    }
    return ok;
  });
  const exec: Exec = async () => ({ ...ok, code: 128, notFound: false, path: "git" });
  vi.useFakeTimers();
  const { app, wiring, services, onProjectionUpdated } = mountAfApi(
    { home, db, projection, exec },
    invoke,
  );
  const seq = services.store.headSeq();
  const hub = new WsHub(services.store, db.db, () => ({
    runner: {
      state: "disconnected",
      runnerId: null,
      version: null,
      providers: [],
      lastError: null,
    },
    runners: [],
  }));
  const readInbox = async () =>
    Snapshot.parse(await (await app.request("/api/snapshot")).json()).inbox;
  const sent: UiServerMessage[] = [];
  const snapshots: Array<ReturnType<typeof readInbox>> = [];
  const ws = {
    readyState: 1,
    send: (data: string) => {
      const message = UiServerMessage.parse(JSON.parse(data));
      sent.push(message);
      if (message.type === "resync") snapshots.push(readInbox());
    },
    close: () => {},
  } as unknown as WSContext;
  try {
    wiring.start();
    await vi.advanceTimersByTimeAsync(0);
    const handlers = hub.handlers();
    handlers.onOpen?.({} as never, ws);
    handlers.onMessage?.(
      { data: JSON.stringify({ type: "subscribe", fromSeq: seq }) } as never,
      ws,
    );
    onProjectionUpdated.mockImplementation(() => hub.broadcastResync("projection_updated"));
    expect(await readInbox()).toEqual([]);
    sent.length = 0;

    await vi.advanceTimersByTimeAsync(30_000);
    expect(wiring.projector?.getStats().refreshCount).toBe(4);
    expect(sent).toEqual([]);
    expect(snapshots).toHaveLength(0);

    await vi.advanceTimersByTimeAsync(10_000);
    const resync = { type: "resync", reason: "projection_updated", seq };
    expect(wiring.projector?.getStats().refreshCount).toBe(5);
    expect(sent).toEqual([resync]);
    expect(snapshots).toHaveLength(1);
    expect(await snapshots[0]).toMatchObject([
      {
        kind: "cleanup_failed",
        body: recovery,
        resolution: { af: { op: "reconcile", body: { project: "p1", run: "run-1" } } },
      },
    ]);

    await vi.advanceTimersByTimeAsync(20_000);
    expect(wiring.projector?.getStats().refreshCount).toBe(7);
    expect(sent).toEqual([resync]);

    const id = `af:p1:${card.key}:cleanup_failed`;
    const list = async () => (await app.request("/api/inbox")).json();
    const bulk = (operation: "dismiss" | "restore", body: object) =>
      app.request(`/api/inbox/${operation}`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(body),
      });
    const filter = { filter: { projectId: "p1", kinds: ["cleanup_failed"] } };
    expect(await list()).toMatchObject([{ id }]);
    expect(await (await bulk("dismiss", filter)).json()).toMatchObject({ skippedAfIds: [id] });

    boardAvailable = false;
    await wiring.projector?.refresh();
    expect(wiring.projectionStatus()).toBe("unavailable");
    expect(projection.isInitialized()).toBe(true);
    expect(await list()).toEqual([]);
    expect(await (await bulk("dismiss", filter)).json()).not.toHaveProperty("skippedAfIds");
    expect(await (await bulk("dismiss", { ids: [id] })).json()).toMatchObject({
      dismissed: 0,
      skippedAfIds: [id],
    });
    expect(await (await bulk("restore", { ids: [id] })).json()).toMatchObject({
      restored: 0,
      skippedAfIds: [id],
    });

    boardAvailable = true;
    await wiring.projector?.refresh();
    expect(await list()).toMatchObject([{ id }]);
    expect(await (await bulk("dismiss", filter)).json()).toMatchObject({ skippedAfIds: [id] });
    expect(services.store.headSeq()).toBe(seq);
  } finally {
    wiring.stop();
    hub.close();
    vi.useRealTimers();
    projection.close();
    db.close();
    await removeTree(home);
  }
});

it.each(["github", "origin", "doctor", "both"] as const)(
  "resyncs once when the periodic projector recovers %s on the same board",
  async (recovery) => {
    const home = mkdtempSync(join(tmpdir(), "af-projection-enrichment-"));
    const db = openDatabase(":memory:");
    const projectionPath = join(home, "projection.db");
    const projection = new ProjectionDb(projectionPath);
    const first = join(home, "first");
    const second = join(home, "second");
    mkdirSync(first);
    mkdirSync(second);
    const board: AfBoardAllSnapshot = {
      schema: "af-board/1",
      projects: [
        { id: "first", path: first, board: { cards: [], runs: [] } },
        { id: "second", path: second, board: { cards: [], runs: [] } },
      ],
    };
    const ok: AfResult = { code: 0, stdout: "", stderr: "", timedOut: false };
    const timeout = { ...ok, code: 124, timedOut: true };
    const unavailable = { ...ok, code: 2 };
    let gitReady = recovery === "doctor";
    let doctorReady = recovery === "github" || recovery === "origin";
    if (recovery === "both") {
      const cache = new DatabaseSync(projectionPath);
      cache.prepare("INSERT INTO meta (k, v) VALUES (?, ?)").run(
        "github_display:first",
        JSON.stringify({
          path: first,
          github: {
            owner: "Owner",
            repo: "Repo",
            remoteUrl: "git@github.com:Owner/Repo.git",
            defaultBranch: "feature",
          },
        }),
      );
      cache.close();
    }
    const exec: Exec = async (command, args) => {
      expect(command).toBe("git");
      const git = { ...ok, notFound: false, path: "git" };
      if (args[1] === second) return { ...git, code: 128 };
      if (args[2] === "rev-parse") return { ...git, stdout: first };
      if (args[2] === "remote") {
        if (!gitReady && recovery === "origin") return { ...git, code: 128 };
        return { ...git, stdout: "git@github.com:Owner/Repo.git" };
      }
      if (args.at(-1) === "HEAD") return { ...git, stdout: "feature" };
      expect(args.at(-1)).toBe("refs/remotes/origin/HEAD");
      return gitReady || recovery === "origin"
        ? { ...git, stdout: "origin/release" }
        : { ...git, ...timeout, code: null };
    };
    const invoke = vi.fn<AfInvokeFn>(async (call) => {
      if (call.argv.includes("--watch")) return new Promise(() => {});
      if (call.argv.includes("--board")) return { ...ok, stdout: JSON.stringify(board) };
      if (call.argv[0] === "reconcile") return ok;
      expect(call.argv).toEqual(["doctor"]);
      if (call.cwd === first) {
        return new Promise((resolve) => {
          if (call.timeoutMs !== undefined) {
            setTimeout(() => resolve(timeout), call.timeoutMs);
          } else {
            call.signal?.addEventListener("abort", () => resolve(timeout), { once: true });
          }
        });
      }
      expect(call.cwd).toBe(second);
      return doctorReady
        ? { ...ok, stdout: '{"doctor":{"scope":{"containment":"landlock"}}}' }
        : unavailable;
    });
    vi.useFakeTimers();
    const { app, wiring, services, onProjectionUpdated } = mountAfApi(
      { home, db, projection, exec },
      invoke,
    );
    const seq = services.store.headSeq();
    const hub = new WsHub(services.store, db.db, () => ({
      runner: {
        state: "disconnected",
        runnerId: null,
        version: null,
        providers: [],
        lastError: null,
      },
      runners: [],
    }));
    const sent: unknown[] = [];
    const ws = {
      readyState: 1,
      send: (data: string) => sent.push(UiServerMessage.parse(JSON.parse(data))),
      close: () => {},
    } as unknown as WSContext;
    const handlers = hub.handlers();
    handlers.onOpen?.({} as never, ws);
    handlers.onMessage?.(
      { data: JSON.stringify({ type: "subscribe", fromSeq: seq }) } as never,
      ws,
    );
    onProjectionUpdated.mockImplementation(() => hub.broadcastResync("projection_updated"));
    const doctorPaths = () =>
      invoke.mock.calls.filter(([call]) => call.argv[0] === "doctor").map(([call]) => call.cwd);

    try {
      wiring.start();
      await vi.advanceTimersByTimeAsync(5_000);
      if (!gitReady) {
        expect(projection.getProjectGit("first", first)).toMatchObject({ ready: false });
      }
      expect(doctorPaths()).toEqual([first, second]);
      expect(
        Snapshot.parse(await (await app.request("/api/snapshot")).json()).projects[0],
      ).toMatchObject(gitReady ? { kind: "github", defaultBranch: "release" } : { kind: "local" });

      await vi.advanceTimersByTimeAsync(5_000);
      expect(doctorPaths()).toEqual([first, second]);
      await vi.advanceTimersByTimeAsync(15_000);
      expect(doctorPaths()).toEqual(doctorReady ? [first, second] : [first, second, first, second]);
      await vi.advanceTimersByTimeAsync(34_000);
      sent.length = 0;
      gitReady = true;
      doctorReady = true;
      const resync = { type: "resync", reason: "projection_updated", seq };
      await vi.advanceTimersByTimeAsync(1_000);
      expect(sent).toEqual(recovery === "doctor" ? [] : [resync]);
      await vi.advanceTimersByTimeAsync(5_001);
      const expected = recovery === "both" ? [resync, resync] : [resync];
      expect(sent).toEqual(expected);
      const snapshot = Snapshot.parse(await (await app.request("/api/snapshot")).json());
      expect(snapshot.projects[0]).toMatchObject({ kind: "github", defaultBranch: "release" });
      expect(snapshot.af?.projects.map((project) => project.scope?.containment)).toEqual([
        "landlock",
        "landlock",
      ]);
      await vi.advanceTimersByTimeAsync(20_000);
      expect(sent).toEqual(expected);
      expect(services.store.headSeq()).toBe(seq);
      expect(
        invoke.mock.calls
          .filter(([call]) => call.kind === "write")
          .every(([call]) => call.argv[0] === "reconcile"),
      ).toBe(true);
    } finally {
      wiring.stop();
      hub.close();
      vi.useRealTimers();
      projection.close();
      db.close();
      await removeTree(home);
    }
  },
);

it("serves cards and inbox during hung Git and doctor, then resyncs each independently", async () => {
  const home = mkdtempSync(join(tmpdir(), "af-projection-doctor-hung-"));
  const db = openDatabase(":memory:");
  const projection = new ProjectionDb(":memory:");
  const repo = join(home, "first");
  const fallback = join(home, "second");
  const legacyPath = join(home, "local");
  mkdirSync(repo);
  mkdirSync(fallback);
  mkdirSync(legacyPath);
  const board = afAssemblyBoard(repo);
  board.projects.push({ id: "second", path: fallback, board: { cards: [], runs: [] } });
  const ok: AfResult = { code: 0, stdout: "", stderr: "", timedOut: false };
  const gitProbe = Promise.withResolvers<Awaited<ReturnType<Exec>>>();
  const startedGit = vi.fn();
  const hungDoctor = Promise.withResolvers<AfResult>();
  const doctorSignals: AbortSignal[] = [];
  const exec: Exec = async (_, args) => {
    const git = { ...ok, notFound: false, path: "git" };
    if (args[1] === legacyPath) return { ...git, code: 128 };
    if (args[2] === "rev-parse") return { ...git, stdout: args[1] ?? "" };
    if (args[2] === "remote") {
      if (args[1] === fallback) return { ...git, stdout: "git@github.com:Owner/Other.git" };
      startedGit();
      return gitProbe.promise;
    }
    return { ...git, stdout: args.at(-1) === "HEAD" ? "feature" : "origin/release" };
  };
  const invoke = vi.fn<AfInvokeFn>(async (call) => {
    if (call.argv.includes("--watch")) return new Promise(() => {});
    if (call.argv.includes("--board")) return { ...ok, stdout: JSON.stringify(board) };
    if (call.argv[0] === "reconcile") return ok;
    expect(call.argv).toEqual(["doctor"]);
    if (!call.signal) throw new Error("Doctor requires an abort signal");
    doctorSignals.push(call.signal);
    if (call.cwd === repo) return hungDoctor.promise;
    return { ...ok, stdout: '{"doctor":{"scope":{"containment":"landlock"}}}' };
  });
  vi.useFakeTimers();
  const { app, wiring, services, onProjectionUpdated } = mountAfApi(
    { home, db, projection, exec },
    invoke,
  );
  const readSnapshot = async () =>
    Snapshot.parse(await (await app.request("/api/snapshot")).json());
  try {
    const { project: legacy } = await services.projects.create({
      source: { type: "local", path: legacyPath },
    });
    wiring.start();
    await vi.advanceTimersByTimeAsync(0);
    expect(doctorSignals).toHaveLength(1);
    expect(startedGit).toHaveBeenCalledTimes(1);
    expect(onProjectionUpdated).toHaveBeenCalledTimes(2);

    const initialSnapshot = vi.fn();
    void readSnapshot().then(initialSnapshot);
    const inboxItems = vi.fn();
    void Promise.resolve(app.request("/api/inbox"))
      .then(async (response) => ({ status: response.status, items: await response.json() }))
      .then(inboxItems);
    const projects = vi.fn();
    const detail = vi.fn();
    const legacyDetail = vi.fn();
    void Promise.resolve(app.request("/api/projects"))
      .then((response) => response.json())
      .then(projects);
    void Promise.resolve(app.request("/api/projects/second"))
      .then((response) => response.json())
      .then(detail);
    void Promise.resolve(app.request(`/api/projects/${legacy.id}`))
      .then((response) => response.json())
      .then(legacyDetail);
    await vi.advanceTimersByTimeAsync(0);
    expect(projects).toHaveBeenCalledWith([
      expect.objectContaining({ id: "p1", path: repo, defaultBranch: null }),
      expect.objectContaining({
        id: "second",
        path: fallback,
        kind: "github",
        defaultBranch: "release",
      }),
    ]);
    expect(detail).toHaveBeenCalledWith(
      expect.objectContaining({
        id: "second",
        path: fallback,
        kind: "github",
        defaultBranch: "release",
      }),
    );
    expect(legacyDetail).toHaveBeenCalledWith(
      expect.objectContaining({ id: legacy.id, path: legacyPath, kind: "local" }),
    );
    expect(doctorSignals[0]?.aborted).toBe(false);
    expect(inboxItems).toHaveBeenCalledWith({
      status: 200,
      items: expect.arrayContaining([expect.objectContaining({ kind: "approval" })]),
    });
    expect(initialSnapshot).toHaveBeenCalledWith(
      expect.objectContaining({
        projects: expect.arrayContaining([expect.objectContaining({ id: "p1", kind: "local" })]),
        af: expect.objectContaining({
          cards: expect.arrayContaining([
            expect.objectContaining({ key: "card-1", card_state: "NEEDS_YOU" }),
          ]),
        }),
        inbox: expect.arrayContaining([expect.objectContaining({ kind: "approval" })]),
      }),
    );
    const beforeDoctor = initialSnapshot.mock.calls[0]?.[0] as Snapshot;
    expect(beforeDoctor.af?.projects[0]?.scope?.containment).toBeUndefined();
    expect(onProjectionUpdated).toHaveBeenCalledTimes(2);

    gitProbe.resolve({
      ...ok,
      path: "git",
      notFound: false,
      stdout: "git@github.com:Owner/Repo.git",
    });
    await vi.advanceTimersByTimeAsync(0);
    expect(doctorSignals[0]?.aborted).toBe(false);
    expect((await readSnapshot()).projects[0]).toMatchObject({
      id: "p1",
      kind: "github",
      defaultBranch: "release",
    });
    expect(onProjectionUpdated).toHaveBeenCalledTimes(3);

    await vi.advanceTimersByTimeAsync(5_000);
    expect(doctorSignals[0]?.aborted).toBe(true);
    expect(doctorSignals).toHaveLength(2);
    expect(onProjectionUpdated).toHaveBeenCalledTimes(4);
    expect((await readSnapshot()).af?.projects[0]?.scope?.containment).toBe("landlock");

    hungDoctor.resolve({ ...ok, stdout: '{"doctor":{"scope":{"containment":"none"}}}' });
    await vi.advanceTimersByTimeAsync(10_000);
    expect((await readSnapshot()).af?.projects[0]?.scope?.containment).toBe("landlock");
    expect(onProjectionUpdated).toHaveBeenCalledTimes(4);
  } finally {
    wiring.stop();
    vi.useRealTimers();
    projection.close();
    db.close();
    await removeTree(home);
  }
});

it("retries doctor while Git is pending and stops scanning on shutdown", async () => {
  const home = mkdtempSync(join(tmpdir(), "af-projection-doctor-stop-"));
  const db = openDatabase(":memory:");
  const projection = new ProjectionDb(":memory:");
  const paths = [join(home, "first"), join(home, "second")];
  for (const path of paths) mkdirSync(path);
  const board: AfBoardAllSnapshot = {
    schema: "af-board/1",
    projects: paths.map((path) => ({ id: path, path, board: { cards: [], runs: [] } })),
  };
  const ok: AfResult = { code: 0, stdout: "", stderr: "", timedOut: false };
  const bad: AfResult = { ...ok, code: 2 };
  let activeDoctor: AbortSignal | undefined;
  const calls: string[] = [];
  const invoke: AfInvokeFn = async (call) => {
    if (call.argv.includes("--watch")) return new Promise(() => {});
    if (call.argv.includes("--board")) return { ...ok, stdout: JSON.stringify(board) };
    if (call.argv[0] === "reconcile") return ok;
    expect(call.argv).toEqual(["doctor"]);
    calls.push(call.cwd);
    if (calls.length !== 3) return bad;
    activeDoctor = call.signal;
    return new Promise((resolve) =>
      call.signal?.addEventListener("abort", () => resolve(bad), { once: true }),
    );
  };
  vi.useFakeTimers();
  const { wiring } = mountAfApi(
    { home, db, projection, exec: () => new Promise(() => {}) },
    invoke,
  );
  try {
    wiring.start();
    await vi.advanceTimersByTimeAsync(0);
    expect(calls).toEqual(paths);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(calls).toEqual([...paths, paths[0]]);
    wiring.stop();
    expect(activeDoctor?.aborted).toBe(true);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(calls).toEqual([...paths, paths[0]]);
  } finally {
    wiring.stop();
    vi.useRealTimers();
    projection.close();
    db.close();
    await removeTree(home);
  }
});
