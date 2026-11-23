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
import { removeTree } from "../support/remove-tree";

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
      if (!gitReady) expect(projection.getGithubDisplay("first", first)).toBeNull();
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
      await vi.advanceTimersByTimeAsync(6_001);
      expect(sent).toEqual([{ type: "resync", reason: "projection_updated", seq }]);
      const snapshot = Snapshot.parse(await (await app.request("/api/snapshot")).json());
      expect(snapshot.projects[0]).toMatchObject({ kind: "github", defaultBranch: "release" });
      expect(snapshot.af?.projects.map((project) => project.scope?.containment)).toEqual([
        "landlock",
        "landlock",
      ]);
      await vi.advanceTimersByTimeAsync(20_000);
      expect(sent).toHaveLength(1);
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
