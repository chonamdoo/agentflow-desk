import { mkdirSync, mkdtempSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CloneProjectResponse, Snapshot } from "@codeden/contracts";
import { expect, it, vi } from "vitest";
import { type AfBoardAllSnapshot, ProjectionDb } from "../../src/af/projection-db";
import { openDatabase } from "../../src/db/client";
import type { Exec } from "../../src/services/exec";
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
      expect((await readSnapshot()).projects).toMatchObject([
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
