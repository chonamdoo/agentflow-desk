import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, renameSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { CloneProjectResponse, Snapshot } from "@codeden/contracts";
import { expect, it, vi } from "vitest";
import { canonicalPath } from "../../src/af/legacy-guard";
import { type AfBoardAllSnapshot, ProjectionDb } from "../../src/af/projection-db";
import { openDatabase } from "../../src/db/client";
import { type Exec, runTool } from "../../src/services/exec";
import { mountAfApi } from "../support/af-api";
import { removeTree } from "../support/remove-tree";

it.each(["folder", "clone", "clone then AF rejection", "clone then snapshot failure"])(
  "registers %s without a server project write",
  async (source) => {
    const home = mkdtempSync(join(tmpdir(), "codeden-af-project-add-"));
    const db = openDatabase(":memory:");
    const projection = new ProjectionDb(":memory:");
    const path = source === "folder" ? join(home, "repo") : join(home, "clones", "repo");
    const board: AfBoardAllSnapshot = { schema: "af-board/1", projects: [] };
    let rejectRegistration = source === "clone then AF rejection";
    let failSnapshot = source === "clone then snapshot failure";
    const exec = vi.fn<Exec>(async (_, args) => {
      let stdout = "";
      if (args[0] === "clone") mkdirSync(join(path, ".git"), { recursive: true });
      else if (args[2] === "rev-parse") stdout = path;
      else if (args[2] === "config") stdout = "git@github.com:Owner/Repo.git\0";
      else if (args[2] === "remote")
        stdout = source === "folder" ? "" : "git@github.com:Owner/Repo.git";
      else if (args[2] === "symbolic-ref") {
        stdout = args.at(-1) === "refs/remotes/origin/HEAD" ? "origin/release" : "feature";
      } else throw new Error(`Unexpected git args: ${args.join(" ")}`);
      return { code: 0, stdout, stderr: "", notFound: false, timedOut: false, path: "git" };
    });
    const invoke = vi.fn(async ({ argv }: { argv: string[] }) => {
      if (argv.includes("--watch")) return new Promise<never>(() => {});
      if (argv[0] === "doctor") return doctorResult;
      if (argv.includes("--board")) {
        if (failSnapshot && board.projects.length > 0) {
          return { code: 1, stdout: "", stderr: "board unavailable", timedOut: false };
        }
        return { code: 0, stdout: JSON.stringify(board), stderr: "", timedOut: false };
      }
      if (rejectRegistration)
        return { code: 2, stdout: "", stderr: "project moved", timedOut: false };
      const added = board.projects.length === 0;
      if (added) board.projects.push({ id: "af-new", path, board: { cards: [], runs: [] } });
      return {
        code: 0,
        stdout: JSON.stringify({
          project: { id: "af-new", path },
          added,
          kit: { action: "installed", version: "0.2.0", capabilities: [] },
        }),
        stderr: "",
        timedOut: false,
      };
    });
    const { app, wiring, services } = mountAfApi({ home, db, projection, exec }, invoke);
    const post = (route: string, data: object) =>
      app.request(route, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(data),
      });
    try {
      wiring.start();
      await wiring.projector?.refresh();
      const seq = services.store.headSeq();
      if (source === "folder") {
        mkdirSync(path);
        expect(exec).not.toHaveBeenCalled();
      } else {
        const response = await post("/api/projects/clone", { url: "owner/repo" });
        expect(response.status).toBe(201);
        expect(CloneProjectResponse.parse(await response.json())).toEqual({ path });
        expect(exec).toHaveBeenCalledExactlyOnceWith(
          "git",
          ["clone", "--", "https://github.com/owner/repo.git", path],
          expect.anything(),
        );
        expect(services.projects.list({ includeArchived: true })).toEqual([]);
      }

      const response = await post("/api/af/project-add", { path });
      expect(await response.json()).toMatchObject(
        rejectRegistration
          ? { code: 2 }
          : {
              registration: { project: { id: "af-new", path } },
            },
      );
      expect(invoke).toHaveBeenCalledWith(
        expect.objectContaining({ argv: ["project", "add", path] }),
      );
      await wiring.projector?.refresh();
      const readSnapshot = async () =>
        Snapshot.parse(await (await app.request("/api/snapshot")).json());
      if (rejectRegistration || failSnapshot) {
        expect((await readSnapshot()).projects).toEqual([]);
        rejectRegistration = false;
        failSnapshot = false;
        const retry = await post("/api/projects/clone", { url: "owner/repo" });
        expect(retry.status).toBe(201);
        expect(CloneProjectResponse.parse(await retry.json())).toEqual({ path });
        expect(exec.mock.calls.filter(([, args]) => args[0] === "clone")).toHaveLength(1);
        const registration = await post("/api/af/project-add", { path });
        expect(await registration.json()).toMatchObject({
          registration: { project: { id: "af-new", path } },
        });
        expect(invoke.mock.calls.filter(([call]) => call.argv[0] === "project")).toHaveLength(2);
        await wiring.projector?.refresh();
      }
      await expect
        .poll(async () => (await readSnapshot()).projects)
        .toMatchObject([
          source === "folder"
            ? { id: "af-new", path, kind: "local" }
            : {
                id: "af-new",
                path,
                kind: "github",
                defaultBranch: "release",
                github: { owner: "Owner", repo: "Repo", defaultBranch: "release" },
              },
        ]);
      for (const resource of ["files", "checks", "sessions/archived"]) {
        const response = await app.request(`/api/projects/af-new/${resource}`);
        expect(response.status).toBe(200);
      }
      expect(services.projects.list({ includeArchived: true })).toEqual([]);
      expect(services.store.headSeq()).toBe(seq);
    } finally {
      wiring.stop();
      projection.close();
      db.close();
      await removeTree(home);
    }
  },
);

const doctorResult = {
  code: 0,
  stdout: '{"doctor":{"scope":{"containment":"none"}}}',
  stderr: "",
  timedOut: false,
};

it.each([
  "cold",
  "cached",
  "cached session failure",
  "cached PATCH failure",
  "transient failure",
  "local",
] as const)(
  "uses validated Git metadata on the first write for a CLI-registered repository (%s)",
  async (cache) => {
    const home = mkdtempSync(join(tmpdir(), "codeden-af-first-session-"));
    const db = openDatabase(":memory:");
    const projection = new ProjectionDb(":memory:");
    const path = join(home, "registered");
    const otherPath = join(home, "other");
    const id = "019aaf64-11c0-7f13-8232-e9269531468b";
    const board: AfBoardAllSnapshot = {
      schema: "af-board/1",
      projects: [
        { id, path, board: { cards: [], runs: [] } },
        {
          id: "019aaf64-33c0-7e11-9012-b39cff7551ac",
          path: otherPath,
          board: { cards: [], runs: [] },
        },
      ],
    };
    const gitPending = Promise.withResolvers<Awaited<ReturnType<Exec>>>();
    const cached = cache.startsWith("cached");
    const patch = cache === "cached PATCH failure";
    let failOrigin = false;
    const timeout = { ...doctorResult, code: null, notFound: false, path: "git", timedOut: true };
    const exec = vi.fn<Exec>((command, args, opts) => {
      if (args[1] === otherPath) return gitPending.promise;
      if (failOrigin && args[2] === "remote") return Promise.resolve(timeout);
      return runTool(command, args, opts);
    });
    const { app, wiring, services } = mountAfApi(
      { home, db, projection, exec },
      async ({ argv }) => {
        if (argv.includes("--watch")) return new Promise<never>(() => {});
        if (argv[0] === "doctor") return doctorResult;
        return { code: 0, stdout: JSON.stringify(board), stderr: "", timedOut: false };
      },
    );
    try {
      mkdirSync(path);
      mkdirSync(otherPath);
      execFileSync("git", ["init", "-q", "--initial-branch=feature"], { cwd: path });
      const remoteUrl =
        cache === "local" ? "git@git.example:Owner/Repo.git" : "git@github.com:Owner/Repo.git";
      execFileSync("git", ["remote", "add", "origin", remoteUrl], { cwd: path });
      execFileSync(
        "git",
        [
          "symbolic-ref",
          "refs/remotes/origin/HEAD",
          `refs/remotes/origin/${cached ? "feature" : "release"}`,
        ],
        { cwd: path },
      );
      if (cached) {
        projection.applySnapshot(board);
        const project = projection.getProjects()[0];
        if (!project) throw new Error("Missing registered project");
        projection.rememberProjectGit(
          project,
          path,
          await services.projects.detectRegisteredProjectGit(path),
        );
        expect(projection.getProjectGit(id, canonicalPath(path))).toMatchObject({
          defaultBranch: "feature",
          ready: true,
        });
        execFileSync(
          "git",
          ["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/release"],
          { cwd: path },
        );
        exec.mockClear();
      }
      failOrigin = cache.endsWith("failure");
      wiring.start();
      await wiring.projector?.refresh();
      expect(services.projects.list({ includeArchived: true })).toEqual([]);
      const cacheKey = `github_display:${id}`;
      const originalCache = projection.getMeta(cacheKey);
      if (cached) {
        expect(await (await app.request(`/api/projects/${id}`)).json()).toMatchObject({
          defaultBranch: "feature",
        });
        expect(exec.mock.calls.filter(([, args]) => args[1] === path)).toEqual([]);
      }

      const atStart = vi.fn();
      const start = vi.spyOn(services.sessions, "start").mockImplementation(async (request) => {
        atStart(services.projects.get(request.projectId ?? ""), request.workspace);
        return { status: "skipped" };
      });
      const workspace =
        cache === "local" ? { mode: "worktree", baseRef: "explicit" } : { mode: "worktree" };
      const write = () =>
        app.request(patch ? `/api/projects/${id}` : "/api/sessions", {
          method: patch ? "PATCH" : "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(
            patch ? { name: "Updated project" } : { projectId: id, provider: "fake", workspace },
          ),
        });
      if (failOrigin) {
        const seq = services.store.headSeq();
        const failed = await write();
        expect(failed.status).toBe(503);
        expect(await failed.json()).toMatchObject({ error: { code: "project_git_unavailable" } });
        expect(start).not.toHaveBeenCalled();
        expect(services.projects.list({ includeArchived: true })).toEqual([]);
        expect(services.store.headSeq()).toBe(seq);
        expect(projection.getMeta(cacheKey)).toBe(originalCache);
        expect(await (await app.request(`/api/projects/${id}`)).json()).toMatchObject({
          id,
          path,
          defaultBranch: cached ? "feature" : "release",
        });
        failOrigin = false;
      }
      const response = await write();
      const expected = {
        id,
        path,
        defaultBranch: "release",
        ...(cache === "local"
          ? { kind: "local" }
          : {
              kind: "github",
              github: { owner: "Owner", repo: "Repo", defaultBranch: "release", remoteUrl },
            }),
      };
      expect(response.status).toBe(200);
      if (patch) {
        expect(await response.json()).toMatchObject({ ...expected, name: "Updated project" });
        expect(start).not.toHaveBeenCalled();
      } else {
        expect(start).toHaveBeenCalledTimes(1);
        expect(atStart).toHaveBeenCalledWith(expect.objectContaining(expected), workspace);
      }
      expect(services.projects.get(id)).toMatchObject(expected);
      expect(
        exec.mock.calls.filter(([, args]) => args[1] === path && args[2] === "rev-parse"),
      ).toHaveLength(cache.endsWith("failure") ? 2 : 1);
    } finally {
      wiring.stop();
      gitPending.resolve({ ...doctorResult, code: 128, notFound: false, path: "git" });
      projection.close();
      db.close();
      await removeTree(home);
    }
  },
);

it.each([
  ["legacy", "success"],
  ["legacy", "transient failure"],
  ["expired", "success"],
  ["expired", "transient failure"],
] as const)(
  "waits for the repository's in-flight Git refresh with %s metadata and %s",
  async (cache, refresh) => {
    const home = mkdtempSync(join(tmpdir(), "codeden-af-stale-session-"));
    const db = openDatabase(":memory:");
    const projectionPath = join(home, "projection.db");
    const projection = new ProjectionDb(projectionPath);
    const id = "019aaf64-11c0-7f13-8232-e9269531468b";
    const path = join(home, "registered");
    const otherPath = join(home, "other");
    const remoteUrl = "git@github.com:Owner/Repo.git";
    const oldBranch = cache === "legacy" ? "main" : "feature";
    const key = `github_display:${id}`;
    const board: AfBoardAllSnapshot = {
      schema: "af-board/1",
      projects: [
        { id, path, board: { cards: [], runs: [] } },
        { id: "other", path: otherPath, board: { cards: [], runs: [] } },
      ],
    };
    const git = { code: 0, stdout: "", stderr: "", timedOut: false, notFound: false, path: "git" };
    const origin = Promise.withResolvers<Awaited<ReturnType<Exec>>>();
    const other = Promise.withResolvers<Awaited<ReturnType<Exec>>>();
    const exec = vi.fn<Exec>(async (_, args) => {
      if (args[1] === otherPath) return other.promise;
      if (args[2] === "rev-parse") return { ...git, stdout: path };
      if (args[2] === "remote") return origin.promise;
      return { ...git, stdout: args.at(-1) === "HEAD" ? "feature" : "origin/release" };
    });
    vi.useFakeTimers();
    const { app, wiring, services } = mountAfApi(
      { home, db, projection, exec },
      async ({ argv }) => {
        if (argv.includes("--watch")) return new Promise<never>(() => {});
        if (argv[0] === "doctor") return doctorResult;
        return { ...doctorResult, stdout: JSON.stringify(board) };
      },
    );
    const workspace = { mode: "worktree", ...(cache === "expired" ? { baseRef: "explicit" } : {}) };
    try {
      mkdirSync(path);
      mkdirSync(otherPath);
      const stale = JSON.stringify({
        path: canonicalPath(path),
        ...(cache === "legacy"
          ? { github: { owner: "Owner", repo: "Repo", remoteUrl, defaultBranch: oldBranch } }
          : { github: null, defaultBranch: oldBranch }),
        retryAfter: cache === "legacy" ? null : Date.now(),
      });
      const cacheDb = new DatabaseSync(projectionPath);
      cacheDb.prepare("INSERT INTO meta (k, v) VALUES (?, ?)").run(key, stale);
      cacheDb.close();
      const seq = services.store.headSeq();
      const atStart = vi.fn();
      const start = vi.spyOn(services.sessions, "start").mockImplementation(async (request) => {
        atStart(services.projects.get(id), request.workspace);
        return { status: "skipped" };
      });
      wiring.start();
      await wiring.projector?.refresh();

      const responded = vi.fn();
      const session = Promise.resolve(
        app.request("/api/sessions", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ projectId: id, provider: "fake", workspace }),
        }),
      );
      void session.then(responded);
      const details = vi.fn();
      const list = vi.fn();
      void Promise.resolve(app.request(`/api/projects/${id}`))
        .then((response) => response.json())
        .then(details);
      void Promise.resolve(app.request("/api/projects"))
        .then((response) => response.json())
        .then(list);
      await vi.advanceTimersByTimeAsync(0);
      const displayed = expect.objectContaining({ id, defaultBranch: oldBranch });
      expect(details).toHaveBeenCalledWith(displayed);
      expect(list).toHaveBeenCalledWith([
        displayed,
        expect.objectContaining({ id: "other", defaultBranch: null }),
      ]);
      expect(responded).not.toHaveBeenCalled();
      expect(start).not.toHaveBeenCalled();
      expect(services.store.headSeq()).toBe(seq);
      expect(exec.mock.calls.filter(([, args]) => args[2] === "rev-parse")).toEqual([
        ["git", ["-C", path, "rev-parse", "--show-toplevel"], { timeoutMs: 10_000 }],
        ["git", ["-C", otherPath, "rev-parse", "--show-toplevel"], { timeoutMs: 10_000 }],
      ]);

      origin.resolve(
        refresh === "success"
          ? { ...git, stdout: remoteUrl }
          : { ...git, code: null, timedOut: true },
      );
      await vi.advanceTimersByTimeAsync(0);
      expect(responded).toHaveBeenCalledTimes(1);
      const response = await session;
      if (refresh === "success") {
        const expected = { id, kind: "github", defaultBranch: "release" };
        expect(response.status).toBe(200);
        expect(atStart).toHaveBeenCalledExactlyOnceWith(
          expect.objectContaining(expected),
          workspace,
        );
        expect(services.projects.get(id)).toMatchObject(expected);
      } else {
        expect(response.status).toBe(503);
        expect(await response.json()).toMatchObject({ error: { code: "project_git_unavailable" } });
        expect(start).not.toHaveBeenCalled();
        expect(services.projects.list({ includeArchived: true })).toEqual([]);
        expect(services.store.headSeq()).toBe(seq);
        expect(projection.getMeta(key)).toBe(stale);
      }
    } finally {
      wiring.stop();
      origin.resolve({ ...git, code: null, timedOut: true });
      other.resolve({ ...git, code: 128 });
      vi.useRealTimers();
      projection.close();
      db.close();
      await removeTree(home);
    }
  },
);

it.each(["expired", "display-only"] as const)(
  "requires authoritative Git for the first settings PATCH with %s metadata",
  async (cache) => {
    const home = mkdtempSync(join(tmpdir(), "codeden-af-project-settings-"));
    const db = openDatabase(":memory:");
    const projectionPath = join(home, "projection.db");
    const projection = new ProjectionDb(projectionPath);
    const id = "registered";
    const path = join(home, "repo");
    mkdirSync(path);
    const board: AfBoardAllSnapshot = {
      schema: "af-board/1",
      projects: [{ id, path, board: { cards: [], runs: [] } }],
    };
    const remoteUrl = "git@github.com:Owner/Repo.git";
    const branch = cache === "expired" ? "release" : "explicit";
    const settings = cache === "expired" ? { autonomy: "supervised" } : { defaultBranch: branch };
    const key = `github_display:${id}`;
    const stale = JSON.stringify({
      path: canonicalPath(path),
      github: { owner: "Owner", repo: "Repo", remoteUrl, defaultBranch: "feature" },
      ...(cache === "expired"
        ? { defaultBranch: "feature", retryAfter: Date.now() - 1 }
        : {
            retryAfter: null,
          }),
    });
    const cacheDb = new DatabaseSync(projectionPath);
    cacheDb.prepare("INSERT INTO meta (k, v) VALUES (?, ?)").run(key, stale);
    cacheDb.close();
    const origin = Promise.withResolvers<Awaited<ReturnType<Exec>>>();
    const git = { ...doctorResult, notFound: false, path: "git" };
    const timeout = { ...git, code: null, stdout: "", timedOut: true };
    let probe = origin.promise;
    const exec = vi.fn<Exec>(async (_, args) => {
      if (args[2] === "rev-parse") return { ...git, stdout: path };
      if (args[2] === "remote") return probe;
      return { ...git, stdout: args.at(-1) === "HEAD" ? "feature" : "origin/release" };
    });
    vi.useFakeTimers();
    const { app, wiring, services } = mountAfApi(
      { home, db, projection, exec },
      async ({ argv }) => {
        if (argv.includes("--watch")) return new Promise<never>(() => {});
        if (argv[0] === "doctor") return doctorResult;
        return { ...doctorResult, stdout: JSON.stringify(board) };
      },
    );
    const patch = (body: object) =>
      app.request(`/api/projects/${id}`, {
        method: "PATCH",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(body),
      });
    try {
      const seq = services.store.headSeq();
      wiring.start();
      await vi.advanceTimersByTimeAsync(0);
      expect(await (await app.request(`/api/projects/${id}`)).json()).toMatchObject({
        defaultBranch: "feature",
      });

      const responded = vi.fn();
      const pendingPatch = Promise.resolve(patch(settings));
      void pendingPatch.then(responded);
      await vi.advanceTimersByTimeAsync(0);
      expect(responded).not.toHaveBeenCalled();
      expect(exec.mock.calls.filter(([, args]) => args[2] === "rev-parse")).toHaveLength(1);

      origin.resolve(timeout);
      const failed = await pendingPatch;
      expect(failed.status).toBe(503);
      expect(await failed.json()).toMatchObject({ error: { code: "project_git_unavailable" } });
      expect(services.projects.list({ includeArchived: true })).toEqual([]);
      expect(services.store.headSeq()).toBe(seq);
      expect(projection.getMeta(key)).toBe(stale);

      probe = Promise.resolve({ ...git, stdout: remoteUrl });
      const saved = await patch(settings);
      const expected = {
        id,
        kind: "github",
        defaultBranch: branch,
        github: { owner: "Owner", repo: "Repo", remoteUrl, defaultBranch: "release" },
        ...settings,
      };
      expect(saved.status).toBe(200);
      expect(await saved.json()).toMatchObject(expected);
      expect(services.projects.list({ includeArchived: true })).toMatchObject([expected]);
      expect(services.store.headSeq()).toBe(seq + 1);

      probe = Promise.resolve(timeout);
      exec.mockClear();
      const changed = await patch({ name: "Updated project" });
      expect(changed.status).toBe(200);
      expect(await changed.json()).toMatchObject({ ...expected, name: "Updated project" });
      const start = vi.spyOn(services.sessions, "start").mockImplementation(async (request) => {
        expect(request.projectId).toBe(id);
        expect(services.projects.get(id)).toMatchObject(expected);
        return { status: "skipped" };
      });
      const session = await app.request("/api/sessions", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ projectId: id, provider: "fake", workspace: { mode: "worktree" } }),
      });
      expect(session.status).toBe(200);
      expect(start).toHaveBeenCalledTimes(1);
      expect(exec).not.toHaveBeenCalled();
    } finally {
      wiring.stop();
      origin.resolve(timeout);
      vi.useRealTimers();
      projection.close();
      db.close();
      await removeTree(home);
    }
  },
);

it("rebuilds terminal-registered GitHub display from git and publishes it to snapshots", async () => {
  const home = mkdtempSync(join(tmpdir(), "codeden-af-project-display-"));
  const db = openDatabase(":memory:");
  const projectionPath = join(home, "projection.db");
  const path = join(home, "registered-repo");
  const rawRemote = "https://user:fixture-secret@github.com/Owner/Repo.git";
  const github = {
    owner: "Owner",
    repo: "Repo",
    remoteUrl: "https://***@github.com/Owner/Repo.git",
    defaultBranch: "release",
  };
  const expected = { id: "af-terminal", path, kind: "github", defaultBranch: "release", github };
  const board: AfBoardAllSnapshot = { schema: "af-board/1", projects: [] };
  const invoke = vi.fn(async ({ argv }: { argv: string[] }) => {
    if (argv.includes("--watch")) return new Promise<never>(() => {});
    if (argv[0] === "doctor") return doctorResult;
    expect(argv).toEqual(["status", "--all", "--board"]);
    return { code: 0, stdout: JSON.stringify(board), stderr: "", timedOut: false };
  });
  let projection = new ProjectionDb(projectionPath);
  let mounted = mountAfApi({ home, db, projection }, invoke);
  try {
    mkdirSync(path);
    execFileSync("git", ["init", "-q", "--initial-branch=feature"], { cwd: path });
    execFileSync("git", ["remote", "add", "origin", rawRemote], { cwd: path });
    execFileSync(
      "git",
      ["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/release"],
      {
        cwd: path,
      },
    );
    const seq = mounted.services.store.headSeq();
    mounted.wiring.start();
    await mounted.wiring.projector?.refresh();
    expect(await (await mounted.app.request("/api/projects")).json()).toEqual([]);

    board.projects.push({ id: expected.id, path, board: { cards: [], runs: [] } });
    await mounted.wiring.projector?.refresh();
    await expect
      .poll(async () => (await mounted.app.request(`/api/projects/${expected.id}`)).json())
      .toMatchObject(expected);
    expect(mounted.services.projects.get(expected.id)).toMatchObject(expected);

    const updatesBeforeRebuild = mounted.onProjectionUpdated.mock.calls.length;
    renameSync(projectionPath, join(home, "live-replaced-projection.db"));
    await mounted.wiring.projector?.refresh();
    expect(projection.getStats().rebuildCount).toBe(1);
    expect(mounted.onProjectionUpdated).toHaveBeenCalledTimes(updatesBeforeRebuild + 1);
    await expect
      .poll(async () => (await mounted.app.request("/api/projects")).json())
      .toMatchObject([expected]);
    const rebuilt = Snapshot.parse(await (await mounted.app.request("/api/snapshot")).json());
    expect(rebuilt.projects).toMatchObject([expected]);

    mounted.wiring.stop();
    projection.close();
    renameSync(projectionPath, join(home, "previous-projection.db"));
    projection = new ProjectionDb(projectionPath);
    const exec = vi.fn<Exec>(runTool);
    mounted = mountAfApi({ home, db, projection, exec }, invoke);
    mounted.wiring.start();
    await mounted.wiring.projector?.refresh();
    await expect
      .poll(
        async () =>
          Snapshot.parse(await (await mounted.app.request("/api/snapshot")).json()).projects,
      )
      .toMatchObject([expected]);
    expect(await (await mounted.app.request("/api/projects")).json()).toMatchObject([expected]);
    expect(JSON.stringify(projection.dumpSnapshot())).not.toContain("fixture-secret");
    expect(exec.mock.calls.filter(([, args]) => args[2] === "rev-parse")).toHaveLength(1);
    expect(mounted.services.projects.list({ includeArchived: true })).toEqual([]);
    expect(mounted.services.store.headSeq()).toBe(seq);
  } finally {
    mounted.wiring.stop();
    projection.close();
    db.close();
    await removeTree(home);
  }
});

it("retries a transient Git failure and a normal missing origin/HEAD for a registered project", async () => {
  const home = mkdtempSync(join(tmpdir(), "codeden-af-project-display-retry-"));
  const db = openDatabase(":memory:");
  const projection = new ProjectionDb(":memory:");
  const path = join(home, "repo");
  const snapshot: AfBoardAllSnapshot = {
    schema: "af-board/1",
    projects: [{ id: "registered", path, board: { cards: [], runs: [] } }],
  };
  const exec = vi.fn<Exec>(runTool).mockResolvedValueOnce({
    code: null,
    stdout: "",
    stderr: "",
    notFound: false,
    timedOut: true,
    path: "git",
  });
  const { app, wiring, services } = mountAfApi({ home, db, projection, exec }, async ({ argv }) => {
    if (argv.includes("--watch")) return new Promise<never>(() => {});
    if (argv[0] === "doctor") return doctorResult;
    return { code: 0, stdout: JSON.stringify(snapshot), stderr: "", timedOut: false };
  });
  const readProjects = async () => (await app.request("/api/projects")).json();
  const time = vi.spyOn(Date, "now");
  try {
    mkdirSync(path);
    execFileSync("git", ["init", "-q", "--initial-branch=feature"], { cwd: path });
    execFileSync("git", ["remote", "add", "origin", "git@github.com:Owner/Repo.git"], {
      cwd: path,
    });
    const seq = services.store.headSeq();
    wiring.start();
    await wiring.projector?.refresh();
    expect(await readProjects()).toMatchObject([{ id: "registered", kind: "local" }]);
    expect(await readProjects()).toMatchObject([{ id: "registered", kind: "local" }]);
    expect(exec).toHaveBeenCalledTimes(1);

    time.mockReturnValue(Date.now() + 60_001);
    await expect
      .poll(readProjects)
      .toMatchObject([{ id: "registered", kind: "github", defaultBranch: "feature" }]);
    execFileSync(
      "git",
      ["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/release"],
      {
        cwd: path,
      },
    );
    expect(await readProjects()).toMatchObject([
      { id: "registered", kind: "github", defaultBranch: "feature" },
    ]);

    time.mockReturnValue(Date.now() + 60_001);
    await expect
      .poll(readProjects)
      .toMatchObject([{ id: "registered", kind: "github", defaultBranch: "release" }]);
    expect(services.store.headSeq()).toBe(seq);
  } finally {
    time.mockRestore();
    wiring.stop();
    projection.close();
    db.close();
    await removeTree(home);
  }
});

it.each([
  { kind: "plain folder" },
  { kind: "symlink" },
  { kind: "different root" },
  { kind: "different origin", remote: "https://github.com/other/repo.git" },
  { kind: "misleading origin URL", remote: "https://other.example?name@github.com/owner/repo.git" },
  {
    kind: "multiple origin URLs",
    remote: "https://github.com/owner/repo.git\0https://github.com/other/repo.git",
  },
])("refuses a nonempty clone destination with $kind", async ({ kind, remote }) => {
  const home = mkdtempSync(join(tmpdir(), "codeden-af-clone-identity-"));
  const db = openDatabase(":memory:");
  const projection = new ProjectionDb(":memory:");
  const path = join(home, "clones", "repo");
  mkdirSync(join(home, "clones"));
  if (kind === "symlink") {
    const target = join(home, "elsewhere");
    mkdirSync(join(target, ".git"), { recursive: true });
    symlinkSync(target, path, "dir");
  } else if (kind === "plain folder") {
    mkdirSync(path);
    writeFileSync(join(path, "keep.txt"), "keep");
  } else {
    mkdirSync(join(path, ".git"), { recursive: true });
  }
  const exec = vi.fn<Exec>(async (_, args) => {
    let stdout: string;
    if (args[2] === "rev-parse") stdout = kind === "different root" ? home : path;
    else if (args[2] === "config") stdout = `${remote ?? "https://github.com/owner/repo.git"}\0`;
    else throw new Error(`Unexpected git args: ${args.join(" ")}`);
    return { code: 0, stdout, stderr: "", notFound: false, timedOut: false, path: "git" };
  });
  const invoke = vi.fn();
  const { app, wiring } = mountAfApi({ home, db, projection, exec }, invoke);
  try {
    const response = await app.request("/api/projects/clone", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ url: "owner/repo" }),
    });
    expect(response.status).toBe(409);
    expect(await response.json()).toMatchObject({ error: { code: "destination_exists" } });
    expect(exec.mock.calls.some(([, args]) => args[0] === "clone")).toBe(false);
    expect(invoke).not.toHaveBeenCalled();
  } finally {
    wiring.stop();
    projection.close();
    db.close();
    await removeTree(home);
  }
});
