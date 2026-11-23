import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Snapshot } from "@codeden/contracts";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { type AfBoardAllSnapshot, ProjectionDb } from "../../src/af/projection-db";
import type { AfInvokeFn, AfResult } from "../../src/af/routes-table";
import type { wireAfServer } from "../../src/af/server-wiring";
import { type Database, openDatabase } from "../../src/db/client";
import { mountAfApi } from "../support/af-api";
import { removeTree } from "../support/remove-tree";

let home: string;
let db: Database;
let projection: ProjectionDb;
let af: ReturnType<typeof wireAfServer> | undefined;

beforeEach(() => {
  home = mkdtempSync(join(tmpdir(), "af-projection-readiness-"));
  db = openDatabase(":memory:");
  projection = new ProjectionDb(":memory:");
});

afterEach(async () => {
  af?.stop();
  af = undefined;
  projection.close();
  db.close();
  await removeTree(home);
});

function mount(invoke: AfInvokeFn, resolveStateRoot?: () => Promise<string>) {
  const mounted = mountAfApi({ home, db, projection }, invoke, resolveStateRoot);
  af = mounted.wiring;
  return mounted;
}

function board(worktree?: string): AfBoardAllSnapshot {
  const path = join(home, "repo");
  return {
    schema: "af-board/1",
    state_root: join(home, "machine"),
    projects: [
      {
        id: "project-1",
        path,
        board: {
          cards: [],
          project: { id: "project-1", path, registered: true, state_root: join(home, "other") },
          runs: worktree
            ? [
                {
                  run: "run-1",
                  worktree,
                  desired: "live",
                  card_state: "WORKING",
                  intent_pending: false,
                  origin: null,
                  request_id: null,
                  attempt: null,
                  waiting_on: "none",
                  lock: { held: false },
                  scope: { frozen: false, leaves: [] },
                  cleanup: { pending: [], recovery: [] },
                },
              ]
            : [],
        },
      },
    ],
  };
}

const boardResult = (value: AfBoardAllSnapshot): AfResult => ({
  code: 0,
  stdout: JSON.stringify(value),
  stderr: "",
  timedOut: false,
});

it("publishes the host state root after the first board failure without enabling AF actions", async () => {
  const firstBoard = Promise.withResolvers<AfResult>();
  const machineStateRoot = join(home, "machine");
  const invoke = vi.fn<AfInvokeFn>((call) =>
    call.argv.includes("--board") ? firstBoard.promise : new Promise(() => {}),
  );
  const { app, wiring, onProjectionUpdated } = mount(invoke);
  const snapshot = async () => Snapshot.parse(await (await app.request("/api/snapshot")).json());
  const hold = () =>
    app.request("/api/af/hold", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ project: "project-1", mode: "pause" }),
    });

  wiring.start();
  expect(wiring.projectionStatus()).toBe("pending");
  expect((await snapshot()).af).toBeUndefined();
  expect((await hold()).status).toBe(404);
  expect(onProjectionUpdated).not.toHaveBeenCalled();

  firstBoard.resolve({ code: 1, stdout: "", stderr: "board unavailable", timedOut: false });
  await wiring.projector?.refresh();
  expect(wiring.projectionStatus()).toBe("unavailable");
  expect(wiring.projector?.getStats().lastRefreshAt).toBeNull();
  expect(onProjectionUpdated).toHaveBeenCalledTimes(1);
  const state = {
    state_root: null,
    host_state_root: machineStateRoot,
    state_root_mismatch: false,
    state_root_warning: null,
    hold: null,
    projects: [],
    cards: [],
    runs: [],
  };
  expect((await snapshot()).af).toEqual(state);
  expect(await (await app.request("/api/af/state")).json()).toEqual(state);
  const blocked = await hold();
  expect(blocked.status).toBe(503);
  expect(await blocked.json()).toMatchObject({ error: { code: "projection_unavailable" } });
  expect(invoke.mock.calls.every(([call]) => call.kind === "read")).toBe(true);
});

it("notifies when the same board recovers from a failed refresh", async () => {
  const ready = boardResult(board());
  const failed = { ...ready, code: 1, stdout: "", stderr: "board unavailable" };
  let result = ready;
  const { app, wiring, onProjectionUpdated } = mount(async (call) =>
    call.argv.includes("--board") ? result : new Promise(() => {}),
  );
  const refresh = async (next: AfResult) => {
    result = next;
    await wiring.projector?.refresh();
    return Snapshot.parse(await (await app.request("/api/snapshot")).json()).af?.projects ?? [];
  };

  wiring.start();
  expect(await refresh(ready)).toMatchObject([{ id: "project-1" }]);
  expect(onProjectionUpdated).toHaveBeenCalledTimes(1);
  expect(await refresh(failed)).toEqual([]);
  expect(wiring.projectionStatus()).toBe("unavailable");
  expect(await refresh(ready)).toMatchObject([{ id: "project-1" }]);
  expect(wiring.projectionStatus()).toBe("ready");
  expect(onProjectionUpdated).toHaveBeenCalledTimes(3);
  await refresh(ready);
  expect(onProjectionUpdated).toHaveBeenCalledTimes(3);
});

it("publishes a missing kit and the refusal for the card's exact request", async () => {
  const current = board();
  current.projects.push({
    id: "project-2",
    path: join(home, "repo-without-kit"),
    kit: { version: null, digest: null, capabilities: [], differs_from_machine: false },
    board: { cards: [], runs: [] },
  });
  const projectBoard = current.projects[0]?.board;
  if (!projectBoard) throw new Error("Missing test project board");
  const card = { title: null, host: null, provider: null, run: null };
  projectBoard.cards = [
    { ...card, key: "card:c", origin: "card:c", request_id: "new", card_state: "CANCELLED" },
    { ...card, key: "run:r", origin: null, run: "r", request_id: null, card_state: "CANCELLED" },
  ];
  const request = {
    origin: "card:c",
    run: null,
    title: null,
    provider: null,
    state: "cancelled" as const,
    cleanup: { pending: [], recovery: [] },
  };
  projectBoard.requests = [
    { ...request, request_id: "old", refused: "wrong" },
    { ...request, request_id: "new", refused: "dirty_leader" },
  ];
  const { app, wiring } = mount(async (call) =>
    call.argv.includes("--board") ? boardResult(current) : new Promise(() => {}),
  );
  wiring.start();
  await wiring.projector?.refresh();

  const snapshot = Snapshot.parse(await (await app.request("/api/snapshot")).json());
  expect(snapshot.af?.projects).toMatchObject([
    { id: "project-1" },
    { id: "project-2", kit: { version: null, digest: null } },
  ]);
  expect(snapshot.af?.projects[0]?.cards).toEqual(snapshot.af?.cards);
  expect(snapshot.af?.cards?.find((card) => card.key === "card:c")?.refused).toBe("dirty_leader");
  expect(snapshot.af?.cards?.find((card) => card.key === "run:r")?.refused).toBeUndefined();
});

it("blocks legacy creation and PTY attachment until a clean board excludes the path", async () => {
  const worktree = join(home, "run-worktree");
  projection.applySnapshot(board());
  const initial = Promise.withResolvers<AfResult>();
  let nextBoard = initial.promise;
  const { app, wiring, services } = mount((call) =>
    call.argv.includes("--board") ? nextBoard : new Promise(() => {}),
  );
  const start = vi.spyOn(services.sessions, "start").mockResolvedValue({ status: "skipped" });
  const create = () =>
    app.request("/api/sessions", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ projectId: null, workspace: { path: worktree } }),
    });
  app.notFound((c) => c.body(null, 204));
  const attach = () => app.request(`/ws/pty?ptyId=pty-test&cwd=${encodeURIComponent(worktree)}`);
  const checkBlocked = async (httpStatus: number, code: string) => {
    for (const response of [await create(), await attach()]) {
      expect(response.status).toBe(httpStatus);
      expect(await response.json()).toMatchObject({ error: { code } });
    }
    expect(start).not.toHaveBeenCalled();
  };

  wiring.start();
  await checkBlocked(503, "projection_unavailable");

  initial.resolve({ code: 1, stdout: "", stderr: "worktree list unavailable", timedOut: false });
  await wiring.projector?.refresh();
  await checkBlocked(503, "projection_unavailable");

  nextBoard = Promise.resolve(boardResult(board(worktree)));
  await wiring.projector?.refresh();
  await checkBlocked(409, "af_worktree_forbidden");
  expect(() => wiring.afGuard.assertTerminalOpenAllowed(null)).toThrow(
    "Cannot verify terminal path",
  );

  const getRuns = vi.spyOn(projection, "getRuns").mockImplementation(() => {
    throw new Error("cannot read run rows");
  });
  await checkBlocked(503, "projection_unavailable");
  getRuns.mockRestore();

  const malformed = boardResult(board(worktree));
  malformed.stdout = JSON.stringify(board(worktree), (key, value) =>
    key === "worktree" ? 42 : value,
  );
  nextBoard = Promise.resolve(malformed);
  await wiring.projector?.refresh();
  await checkBlocked(503, "projection_unavailable");

  nextBoard = Promise.resolve(boardResult(board()));
  await wiring.projector?.refresh();
  expect(() => wiring.afGuard.assertTerminalOpenAllowed(null)).not.toThrow();
  expect((await attach()).status).toBe(204);
  const created = await create();
  expect(created.status).toBe(200);
  expect(await created.json()).toEqual({ status: "skipped" });
  expect(start).toHaveBeenCalledTimes(1);
});

it("reports a project state-root mismatch after the startup probe recovers", async () => {
  const resolveStateRoot = vi
    .fn<() => Promise<string>>()
    .mockRejectedValueOnce(new Error("initial resolve failed"))
    .mockResolvedValue(join(home, "machine"));
  const { app, wiring, log } = mount(
    async (call) => (call.argv.includes("--board") ? boardResult(board()) : new Promise(() => {})),
    resolveStateRoot,
  );
  wiring.start();
  await wiring.projector?.refresh();
  expect(log).toHaveBeenCalledWith("Failed to resolve machine state root: initial resolve failed");
  expect(resolveStateRoot).toHaveBeenCalledTimes(1);

  const response = await app.request("/api/af/state");
  expect(response.status).toBe(200);
  const state = await response.json();
  expect(state).toMatchObject({
    host_state_root: join(home, "machine"),
    state_root_mismatch: true,
    state_root_warning: expect.stringContaining(join(home, "other")),
    projects: [{ id: "project-1", state_root_mismatch: true }],
  });
  const snapshot = await app.request("/api/snapshot");
  expect(snapshot.status).toBe(200);
  expect(await snapshot.json()).toMatchObject({ af: state });
});

it("shares authoritative doctor containment across snapshots and registered projects", async () => {
  const current = board();
  const first = current.projects[0];
  if (!first) throw new Error("Missing test project board");
  first.board.scope = { grade: "A", root: "/sys/fs/cgroup/afdesk" };
  const second = {
    id: "project-2",
    path: join(home, "repo-2"),
    board: { cards: [], runs: [], scope: null },
  };
  mkdirSync(first.path);
  mkdirSync(second.path);
  current.projects.push(second);
  const diagnostics = Promise.withResolvers<AfResult>();
  const doctorStarted = Promise.withResolvers<void>();
  const invoke = vi.fn<AfInvokeFn>(async (call) => {
    if (call.argv.includes("--board")) return boardResult(current);
    if (call.argv[0] === "doctor") {
      if (call.cwd === first.path) {
        return {
          code: 2,
          stdout: "",
          stderr: "af: doctor: repository unavailable",
          timedOut: false,
        };
      }
      doctorStarted.resolve();
      return diagnostics.promise;
    }
    return new Promise(() => {});
  });
  const { app, wiring } = mount(invoke);
  wiring.start();
  await wiring.projector?.refresh();
  await doctorStarted.promise;
  const readSnapshot = async () =>
    Snapshot.parse(await (await app.request("/api/snapshot")).json());
  const readState = async () => (await app.request("/api/af/state")).json();
  const initialScopes = [{ ...first.board.scope }, null];
  expect((await readSnapshot()).af?.projects.map((p) => p.scope)).toEqual(initialScopes);
  expect(await readState()).toMatchObject({
    projects: initialScopes.map((scope) => ({ scope })),
  });
  diagnostics.resolve({
    code: 1,
    stdout: JSON.stringify({
      doctor: {
        installed: false,
        warnings: ["agent-flow is not installed in this repository (`af install`)"],
        scope: {
          grade: "none",
          root: null,
          can_freeze: false,
          can_kill: false,
          lock_evidence: true,
          containment: "landlock",
        },
      },
    }),
    stderr: "",
    timedOut: false,
  });
  const expectedScopes = [
    { ...first.board.scope, containment: "landlock" },
    { root: null, containment: "landlock" },
  ];
  await vi.waitFor(async () =>
    expect((await readSnapshot()).af?.projects.map((p) => p.scope)).toEqual(expectedScopes),
  );
  expect(await readState()).toMatchObject({
    projects: expectedScopes.map((scope) => ({ scope })),
  });
  await wiring.projector?.refresh();
  await app.request("/api/snapshot");
  expect(
    invoke.mock.calls.map(([call]) => call).filter((call) => call.argv[0] === "doctor"),
  ).toEqual([
    {
      argv: ["doctor"],
      cwd: first.path,
      kind: "read",
      timeoutMs: 5_000,
      signal: expect.any(AbortSignal),
    },
    {
      argv: ["doctor"],
      cwd: second.path,
      kind: "read",
      timeoutMs: 5_000,
      signal: expect.any(AbortSignal),
    },
  ]);
});

it("fails closed on WORKING runs missing a valid absolute worktree and blocks only that worktree when present", async () => {
  const worktree = join(home, "wt", "run-1");
  const outsidePath = join(home, "outside");
  const snapshotWithWorktree = (wt: unknown): AfBoardAllSnapshot => ({
    schema: "af-board/1",
    state_root: join(home, "machine"),
    projects: [
      {
        id: "project-1",
        path: join(home, "repo"),
        board: {
          cards: [],
          runs: [
            {
              run: "run-1",
              desired: "live",
              card_state: "WORKING",
              intent_pending: false,
              origin: null,
              request_id: null,
              attempt: null,
              waiting_on: "none",
              lock: { held: false },
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              ...(wt === undefined ? {} : { worktree: wt as string }),
            },
          ],
        },
      },
    ],
  });

  let currentBoard = snapshotWithWorktree(undefined);
  const { app, wiring, services } = mount(async (call) =>
    call.argv.includes("--board") ? boardResult(currentBoard) : new Promise(() => {}),
  );
  app.notFound((c) => c.body(null, 204));
  const start = vi.spyOn(services.sessions, "start").mockResolvedValue({ status: "skipped" });

  const createInPath = (targetPath: string) =>
    app.request("/api/sessions", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ projectId: null, workspace: { path: targetPath } }),
    });
  const attachInPath = (targetPath: string) =>
    app.request(`/ws/pty?ptyId=pty-test&cwd=${encodeURIComponent(targetPath)}`);

  wiring.start();
  await wiring.projector?.refresh();
  for (const invalidWorktree of [undefined, null, "relative/worktree"]) {
    currentBoard = snapshotWithWorktree(invalidWorktree);
    await wiring.projector?.refresh();
    expect(wiring.projector?.isWorktreeProjectionReady()).toBe(false);
    for (const targetPath of [worktree, outsidePath]) {
      for (const response of [await createInPath(targetPath), await attachInPath(targetPath)]) {
        expect(response.status).toBe(503);
        expect(await response.json()).toMatchObject({ error: { code: "projection_unavailable" } });
      }
    }
    expect(start).not.toHaveBeenCalled();
  }

  currentBoard = snapshotWithWorktree(worktree);
  await wiring.projector?.refresh();
  expect(wiring.projector?.isWorktreeProjectionReady()).toBe(true);
  for (const response of [await createInPath(worktree), await attachInPath(worktree)]) {
    expect(response.status).toBe(409);
    expect(await response.json()).toMatchObject({ error: { code: "af_worktree_forbidden" } });
  }
  expect(start).not.toHaveBeenCalled();
  expect((await attachInPath(outsidePath)).status).toBe(204);
  const createdOutside = await createInPath(outsidePath);
  expect(createdOutside.status).toBe(200);
  expect(await createdOutside.json()).toEqual({ status: "skipped" });
  expect(start).toHaveBeenCalledTimes(1);

  const directDb = new ProjectionDb(":memory:");
  try {
    directDb.applySnapshot(snapshotWithWorktree(worktree));
    directDb.getProjects().forEach((p) => {
      expect(p.id).toBe("project-1");
    });
    const rawRun = directDb.getRun("project-1", "run-1");
    expect(rawRun).not.toBeNull();
    const client = (
      directDb as unknown as {
        client: { prepare: (s: string) => { run: (...a: unknown[]) => void } };
      }
    ).client;
    client
      .prepare("UPDATE runs SET row_json = ? WHERE project = ? AND run = ?")
      .run(JSON.stringify({ ...rawRun?.row, worktree: null }), "project-1", "run-1");
    const directGuard = wiring.afGuard;
    expect(directGuard).toBeDefined();
    const { createLiveAfLegacyGuard } = await import("../../src/af/live-legacy-guard");
    const sqliteGuard = createLiveAfLegacyGuard(
      directDb,
      async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }),
      home,
    );
    expect(() =>
      sqliteGuard.assertCreateSessionAllowed(
        { projectId: null, input: { text: "hi" }, workspace: { path: outsidePath } } as Parameters<
          typeof sqliteGuard.assertCreateSessionAllowed
        >[0],
        null,
      ),
    ).toThrow("af worktree projection is unavailable");
    expect(() => sqliteGuard.assertTerminalOpenAllowed(outsidePath)).toThrow(
      "af worktree projection is unavailable",
    );
  } finally {
    directDb.close();
  }
});

it.each([false, true])("hides an incomplete initial WORKING board (cached=%s)", async (cached) => {
  const validPath = join(home, "valid-repo");
  const invalidPath = join(home, "invalid-repo");
  const validWorktree = join(home, "wt", "run-valid-2");
  const outsidePath = join(home, "outside-mixed");
  const makeMixedBoard = (invalidWt: unknown): AfBoardAllSnapshot => ({
    schema: "af-board/1",
    state_root: join(home, "machine"),
    projects: [
      {
        id: "project-valid",
        path: validPath,
        board: { cards: [], runs: [] },
      },
      {
        id: "project-invalid",
        path: invalidPath,
        board: {
          cards: [],
          runs: [
            {
              run: "run-bad",
              desired: "live",
              card_state: "WORKING",
              intent_pending: false,
              origin: null,
              request_id: null,
              attempt: null,
              waiting_on: "none",
              lock: { held: false },
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              ...(invalidWt === undefined ? {} : { worktree: invalidWt as string }),
            },
          ],
        },
      },
    ],
  });

  if (cached) projection.applySnapshot(board());
  let currentBoard = makeMixedBoard(undefined);
  let pendingStateRoot: Promise<string> | undefined;
  const stateRootRead = Promise.withResolvers<void>();
  const invokeCalls: string[][] = [];
  const { app, wiring, services } = mount(
    async (call) => {
      invokeCalls.push(call.argv);
      if (call.argv.includes("--board")) return boardResult(currentBoard);
      if (call.argv[0] === "hold")
        return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
      return new Promise(() => {});
    },
    async () => {
      if (!pendingStateRoot) return join(home, "machine");
      stateRootRead.resolve();
      return pendingStateRoot;
    },
  );
  app.notFound((c) => c.body(null, 204));
  const start = vi.spyOn(services.sessions, "start").mockResolvedValue({ status: "skipped" });

  wiring.start();
  await wiring.projector?.refresh();

  for (const invalidWt of [undefined, null, "relative/wt"]) {
    currentBoard = makeMixedBoard(invalidWt);
    await wiring.projector?.refresh();
    expect(projection.isInitialized()).toBe(cached);
    expect(wiring.getProjectionSnapshot()).toBeNull();
    expect(wiring.projector?.isWorktreeProjectionReady()).toBe(false);

    const projectsRes = await app.request("/api/projects");
    expect(projectsRes.status).toBe(200);
    expect(await projectsRes.json()).toEqual([]);

    const snapshotRes = await app.request("/api/snapshot");
    expect(snapshotRes.status).toBe(200);
    const snapJson = (await snapshotRes.json()) as { projects: unknown[]; af?: unknown };
    expect(snapJson.projects).toEqual([]);
    expect(snapJson.af).toMatchObject({
      state_root: null,
      host_state_root: join(home, "machine"),
      projects: [],
      cards: [],
      runs: [],
    });

    const afStateRes = await app.request("/api/af/state");
    expect(afStateRes.status).toBe(200);
    expect(await afStateRes.json()).toMatchObject({ projects: [], cards: [], runs: [] });

    const holdCallsBefore = invokeCalls.filter((argv) => argv[0] === "hold").length;
    const holdRes = await app.request("/api/af/hold", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ project: "project-valid", mode: "pause" }),
    });
    expect(holdRes.status).toBe(503);
    expect(await holdRes.json()).toMatchObject({ error: { code: "projection_unavailable" } });
    expect(invokeCalls.filter((argv) => argv[0] === "hold").length).toBe(holdCallsBefore);

    const sessRes = await app.request("/api/sessions", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ projectId: null, workspace: { path: outsidePath } }),
    });
    expect(sessRes.status).toBe(503);
    expect(await sessRes.json()).toMatchObject({ error: { code: "projection_unavailable" } });

    const ptyRes = await app.request(
      `/ws/pty?ptyId=pty-mixed&cwd=${encodeURIComponent(outsidePath)}`,
    );
    expect(ptyRes.status).toBe(503);
    expect(await ptyRes.json()).toMatchObject({ error: { code: "projection_unavailable" } });
    expect(start).not.toHaveBeenCalled();
  }

  currentBoard = makeMixedBoard(validWorktree);
  await wiring.projector?.refresh();
  expect(projection.isInitialized()).toBe(true);
  expect(wiring.projector?.isWorktreeProjectionReady()).toBe(true);

  const readyProjectsRes = await app.request("/api/projects");
  expect(readyProjectsRes.status).toBe(200);
  expect(((await readyProjectsRes.json()) as Array<{ id: string }>).map((p) => p.id)).toEqual([
    "project-valid",
    "project-invalid",
  ]);

  const readyHold = await app.request("/api/af/hold", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ project: "project-valid", mode: "pause" }),
  });
  expect(readyHold.status).toBe(200);

  const blockedSess = await app.request("/api/sessions", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ projectId: null, workspace: { path: validWorktree } }),
  });
  expect(blockedSess.status).toBe(409);
  expect(await blockedSess.json()).toMatchObject({ error: { code: "af_worktree_forbidden" } });

  const allowedSess = await app.request("/api/sessions", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ projectId: null, workspace: { path: outsidePath } }),
  });
  expect(allowedSess.status).toBe(200);
  expect(
    (await app.request(`/ws/pty?ptyId=pty-mixed&cwd=${encodeURIComponent(outsidePath)}`)).status,
  ).toBe(204);

  const stateRoot = Promise.withResolvers<string>();
  pendingStateRoot = stateRoot.promise;
  const snapshotWhileRefreshing = app.request("/api/snapshot");
  await stateRootRead.promise;
  currentBoard = makeMixedBoard(undefined);
  await wiring.projector?.refresh();
  stateRoot.resolve(join(home, "machine"));
  expect(await (await snapshotWhileRefreshing).json()).toMatchObject({
    af: { host_state_root: join(home, "machine"), projects: [], cards: [], runs: [] },
  });
});
