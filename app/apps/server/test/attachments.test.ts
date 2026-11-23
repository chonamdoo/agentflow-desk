import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import {
  type ItemRecord,
  type RawEventEnvelope,
  Settings,
  StartSessionRequest,
  type UserInput,
} from "@codeden/contracts";
import { classifyRead, FakeProvider } from "@codeden/providers";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type Database, openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { ArtifactService, MAX_ATTACHMENT_BYTES } from "../src/services/artifacts";
import { clientEvent, clientInput, clientItemRecord } from "../src/services/sessions/client-items";
import { type LauncherDeps, SessionLauncher } from "../src/services/sessions/launcher";
import { type LifecycleDeps, SessionLifecycle } from "../src/services/sessions/lifecycle";
import { SessionRepo } from "../src/services/sessions/repo";
import { SessionService, type SessionServiceDeps } from "../src/services/sessions/session-service";
import { sampleSession } from "./helpers";
import { removeTree } from "./support/remove-tree";

vi.mock(import("node:fs"), async (load) => {
  const fs = await load();
  return { ...fs, writeFileSync: vi.fn(fs.writeFileSync) };
});

const PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

let dir: string;
let artifactsDir: string;
let database: Database;
let store: EventStore;
let artifacts: ArtifactService;

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "codeden-attach-"));
  artifactsDir = join(dir, "artifacts");
  database = openDatabase(join(dir, "codeden.db"));
  store = new EventStore(database.db);
  store.append([{ type: "session.created", sessionId: "s1", payload: { session: sampleSession } }]);
  artifacts = new ArtifactService(database.db, store, artifactsDir);
});

afterEach(async () => {
  database.close();
  await removeTree(dir);
});

const pasted: UserInput = {
  text: "look at this",
  attachments: [
    {
      type: "image",
      mediaType: "image/png",
      name: "image.png",
      source: { type: "base64", data: PNG_B64 },
    },
    { type: "file", path: "src/app.ts", name: "app.ts" },
  ],
};
const owner = { sessionId: "s1", projectId: null };
const markdown = "# Notes\n\nShip the fix.\n";
const uploaded: UserInput = {
  text: "Read the notes",
  attachments: [
    {
      type: "file",
      name: "notes.md",
      path: "C:\\Users\\person\\notes.md",
      mediaType: "text/markdown",
      source: { type: "base64", data: Buffer.from(markdown).toString("base64") },
    },
    { type: "file", name: "README.md", path: "docs/README.md" },
  ],
};

/** The input as the old code stored it: the image pointing at the artifact's absolute path. */
function legacyInput(): { input: UserInput; artifactId: string; path: string } {
  const artifact = artifacts.save({
    bytes: Buffer.from(PNG_B64, "base64"),
    name: "image.png",
    mediaType: "image/png",
    kind: "image",
    sessionId: "s1",
  });
  const path = artifacts.filePath(artifact);
  return {
    artifactId: artifact.id,
    path,
    input: {
      text: "legacy",
      attachments: [
        {
          type: "image",
          mediaType: "image/png",
          name: "image.png",
          source: { type: "path", path },
        },
      ],
    },
  };
}

const record = (input: UserInput): ItemRecord => ({
  sessionId: "s1",
  threadId: "t1",
  turnId: "u1",
  position: 0,
  createdAt: "2026-11-08T10:00:00.000Z",
  updatedAt: "2026-11-08T10:00:00.000Z",
  item: { id: "i1", kind: "user_message", status: "completed", input },
});

describe("new session attachments", () => {
  function startWith(input: UserInput, queued = false) {
    const repo = new SessionRepo(database.db, store);
    if (queued) {
      repo.update("s1", (session) => ({
        ...session,
        projectId: "p1",
        workKey: "request:upload-notes",
        scope: { projectId: "p1" },
      }));
    }
    const launch = vi.fn(async (_id: string, _start: { input?: UserInput }) => {});
    const fake = new FakeProvider();
    const service = new SessionService({
      repo,
      artifacts,
      projects: { get: () => ({ id: "p1", path: dir, isGitRepo: false, archivedAt: null }) },
      runner: {
        isConnected: () => true,
        providers: () => [{ id: fake.id, capabilities: fake.capabilities() }],
      },
      launcher: { launch },
      settings: { get: () => Settings.parse({}) },
    } as unknown as SessionServiceDeps);
    const req = StartSessionRequest.parse({
      projectId: "p1",
      purpose: "Upload notes",
      provider: fake.id,
      input,
      ...(queued ? { conflict: { resolution: "wait" } } : {}),
    });
    return { repo, launch, start: () => service.start(req), service };
  }

  function storedFiles() {
    if (!existsSync(artifactsDir)) return [];
    return readdirSync(artifactsDir, { recursive: true, withFileTypes: true }).filter((entry) =>
      entry.isFile(),
    );
  }

  it("removes complete and partial files when a later attachment write runs out of space", async () => {
    const fs = await vi.importActual<typeof import("node:fs")>("node:fs");
    vi.mocked(writeFileSync)
      .mockImplementationOnce(fs.writeFileSync)
      .mockImplementationOnce((fd) => {
        fs.writeFileSync(fd, "partial bytes");
        throw Object.assign(new Error("no space"), { code: "ENOSPC" });
      });
    const { start } = startWith({
      ...uploaded,
      attachments: [...uploaded.attachments, ...pasted.attachments],
    });
    const headSeq = store.headSeq();
    await expect(start()).rejects.toThrow("no space");
    expect(store.headSeq()).toBe(headSeq);
    expect(storedFiles()).toEqual([]);
  });

  it("removes attachment files when their event rolls back the session transaction", async () => {
    database.client.exec(
      "CREATE TRIGGER refuse_artifact BEFORE INSERT ON artifacts BEGIN SELECT RAISE(ABORT, 'refused'); END",
    );
    const { start, launch } = startWith(uploaded);
    const headSeq = store.headSeq();
    await expect(start()).rejects.toThrow();
    expect(store.headSeq()).toBe(headSeq);
    expect(artifacts.list()).toEqual([]);
    expect(storedFiles()).toEqual([]);
    expect(launch).not.toHaveBeenCalled();
  });

  it("keeps committed files when a post-commit listener fails", async () => {
    store.subscribe(() => {
      throw new Error("listener failed");
    });
    await expect(startWith(uploaded).start()).rejects.toThrow("listener failed");
    const [artifact] = artifacts.list();
    if (!artifact) throw new Error("expected a committed artifact");
    expect(readFileSync(artifacts.filePath(artifact), "utf8")).toBe(markdown);
  });

  it.each(["attachment_too_large", "unknown_artifact"])(
    "leaves no new session or artifact for %s",
    async (code) => {
      const invalid =
        code === "attachment_too_large"
          ? ({
              type: "file",
              path: "large.md",
              source: {
                type: "base64",
                data: Buffer.alloc(MAX_ATTACHMENT_BYTES + 1).toString("base64"),
              },
            } as const)
          : ({
              type: "image",
              mediaType: "image/png",
              source: { type: "artifact", artifactId: "missing" },
            } as const);
      const { repo, launch, start } = startWith({
        ...uploaded,
        attachments: [...uploaded.attachments, invalid],
      });
      const seq = store.headSeq();
      const sessions = repo.list();
      const published = vi.fn();
      store.subscribe(published);
      await expect(start()).rejects.toMatchObject({ code });
      expect(repo.list()).toEqual(sessions);
      expect(store.headSeq()).toBe(seq);
      expect(published).not.toHaveBeenCalled();
      expect(existsSync(artifactsDir)).toBe(false);
      expect(launch).not.toHaveBeenCalled();
    },
  );

  it("publishes the session with its committed artifact before launching", async () => {
    const { launch, start } = startWith(uploaded);
    const batches: string[][] = [];
    store.subscribe((events) => batches.push(events.map(({ type }) => type)));
    const result = await start();
    if (result.status !== "started") throw new Error(result.status);
    expect(batches).toEqual([["session.created", "artifact.created"]]);
    const [artifact] = artifacts.list({ sessionId: result.sessionId });
    if (!artifact) throw new Error("expected a stored artifact");
    const path = artifacts.filePath(artifact);
    expect(readFileSync(path, "utf8")).toBe(markdown);
    expect(launch).toHaveBeenCalledWith(
      result.sessionId,
      expect.objectContaining({
        input: expect.objectContaining({
          attachments: [
            expect.objectContaining({ path, source: { type: "path", path } }),
            uploaded.attachments[1],
          ],
        }),
      }),
    );
  });

  it("keeps a queued start's attachment as a committed artifact reference", async () => {
    const { repo, launch, start } = startWith(uploaded, true);
    const result = await start();
    if (result.status !== "queued") throw new Error(result.status);
    const [artifact] = artifacts.list({ sessionId: result.sessionId });
    if (!artifact) throw new Error("expected a stored artifact");
    expect(repo.find(result.sessionId)?.startMeta?.pending?.input?.attachments).toEqual([
      expect.objectContaining({
        name: "notes.md",
        path: "notes.md",
        source: { type: "artifact", artifactId: artifact.id },
      }),
      uploaded.attachments[1],
    ]);
    expect(readFileSync(artifacts.filePath(artifact), "utf8")).toBe(markdown);
    expect(launch).not.toHaveBeenCalled();
  });

  it("preserves the pending start when an uploaded file is missing and retries once restored", async () => {
    const { repo, launch, service, start } = startWith(uploaded, true);
    const result = await start();
    if (result.status !== "queued") throw new Error(result.status);
    const [artifact] = artifacts.list({ sessionId: result.sessionId });
    if (!artifact) throw new Error("expected a stored artifact");
    const original = repo.find(result.sessionId);
    if (!original) throw new Error("expected a queued session");
    const path = artifacts.filePath(artifact);
    rmSync(path);

    expect(() => service.startQueued(original.session)).toThrow(/has no file/);
    expect(repo.find(result.sessionId)).toEqual(original);
    expect(launch).not.toHaveBeenCalled();

    writeFileSync(path, markdown);
    service.startQueued(original.session);
    expect(repo.find(result.sessionId)?.startMeta?.pending).toBeNull();
    expect(repo.get(result.sessionId).status).toBe("starting");
    expect(launch).toHaveBeenCalledWith(
      result.sessionId,
      expect.objectContaining({
        input: expect.objectContaining({
          attachments: [
            expect.objectContaining({ source: { type: "path", path } }),
            uploaded.attachments[1],
          ],
        }),
      }),
    );
  });

  it.each(["status", "start_meta"])(
    "rolls back a queued start when SQLite refuses to write %s and retries on the queue timer",
    async (column) => {
      const { repo, launch, service, start } = startWith(uploaded, true);
      const result = await start();
      if (result.status !== "queued") throw new Error(result.status);
      const original = repo.find(result.sessionId);
      const [artifact] = artifacts.list({ sessionId: result.sessionId });
      if (!original || !artifact) throw new Error("expected a queued session with an artifact");
      expect(original.startMeta?.pending?.workspace.mode).toBe("repo_root");
      const path = artifacts.filePath(artifact);
      repo.update("s1", (session) => ({ ...session, status: "stopped" }));
      const seq = store.headSeq();
      const published = vi.fn();
      store.subscribe(published);
      database.client.exec(`
        CREATE TRIGGER refuse_queued_start BEFORE UPDATE OF ${column} ON sessions
        BEGIN SELECT RAISE(ABORT, 'queued start refused'); END
      `);
      const lifecycle = new SessionLifecycle({
        db: database.db,
        store,
        repo,
        sessions: service,
      } as LifecycleDeps);
      vi.useFakeTimers({
        toFake: ["setImmediate", "clearImmediate", "setTimeout", "clearTimeout"],
      });
      try {
        lifecycle.start();
        await vi.advanceTimersByTimeAsync(10);
        expect(repo.find(result.sessionId)).toEqual(original);
        expect(artifacts.list({ sessionId: result.sessionId })).toEqual([artifact]);
        expect(readFileSync(path, "utf8")).toBe(markdown);
        expect(store.headSeq()).toBe(seq);
        expect(published).not.toHaveBeenCalled();
        expect(launch).not.toHaveBeenCalled();
        expect(vi.getTimerCount()).toBe(1);

        database.client.exec("DROP TRIGGER refuse_queued_start");
        await vi.advanceTimersByTimeAsync(4_980);
        expect(launch).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(20);
        expect(repo.find(result.sessionId)?.startMeta?.pending).toBeNull();
        expect(repo.get(result.sessionId).status).toBe("starting");
        expect(artifacts.list({ sessionId: result.sessionId })).toEqual([artifact]);
        expect(published).toHaveBeenCalledOnce();
        expect(store.headSeq()).toBe(seq + 1);
        expect(launch).toHaveBeenCalledExactlyOnceWith(result.sessionId, {
          workspace: { mode: "repo_root" },
          input: {
            text: uploaded.text,
            attachments: [
              expect.objectContaining({ path, source: { type: "path", path } }),
              uploaded.attachments[1],
            ],
          },
        });
        expect(vi.getTimerCount()).toBe(0);

        service.startQueued(original.session);
        expect(launch).toHaveBeenCalledOnce();
        expect(store.headSeq()).toBe(seq + 1);
      } finally {
        lifecycle.stop();
        vi.useRealTimers();
      }
    },
  );

  it("starts independent queued sessions and retries missing attachments on the queue timer", async () => {
    const { repo, launch, service, start } = startWith(uploaded, true);
    const result = await start();
    if (result.status !== "queued") throw new Error(result.status);
    const original = repo.find(result.sessionId);
    const [artifact] = artifacts.list({ sessionId: result.sessionId });
    if (!original?.startMeta || !artifact)
      throw new Error("expected a queued session with an artifact");
    const path = artifacts.filePath(artifact);
    const otherId = "independent";
    repo.create(
      {
        ...original.session,
        id: otherId,
        projectId: "p2",
        scope: { projectId: "p2" },
        createdAt: "2099-01-01T00:00:00.000Z",
      },
      { ...original.startMeta, pending: { workspace: { mode: "worktree" } } },
    );
    repo.update("s1", (session) => ({ ...session, status: "stopped" }));
    rmSync(path);
    const lifecycle = new SessionLifecycle({
      db: database.db,
      store,
      repo,
      sessions: service,
    } as LifecycleDeps);
    vi.useFakeTimers({ toFake: ["setImmediate", "clearImmediate", "setTimeout", "clearTimeout"] });
    try {
      lifecycle.start();
      await vi.advanceTimersByTimeAsync(10);
      expect(repo.get(otherId).status).toBe("starting");
      expect(repo.find(result.sessionId)).toEqual(original);
      expect(launch.mock.calls.map(([id]) => id)).toEqual([otherId]);

      lifecycle.stop();
      expect(vi.getTimerCount()).toBe(0);
      lifecycle.start();
      await vi.advanceTimersByTimeAsync(10);
      expect(repo.find(result.sessionId)).toEqual(original);

      writeFileSync(path, markdown);
      await vi.advanceTimersByTimeAsync(5_000);
      expect(repo.find(result.sessionId)?.startMeta?.pending).toBeNull();
      expect(repo.get(result.sessionId).status).toBe("starting");
      expect(launch.mock.calls.map(([id]) => id)).toEqual([otherId, result.sessionId]);
      expect(launch).toHaveBeenLastCalledWith(
        result.sessionId,
        expect.objectContaining({
          input: expect.objectContaining({
            attachments: [
              expect.objectContaining({ source: { type: "path", path } }),
              uploaded.attachments[1],
            ],
          }),
        }),
      );
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      lifecycle.stop();
      vi.useRealTimers();
    }
  });
});

describe("attachment externalize / resolve", () => {
  it("stores uploaded Markdown in the session folder and preserves workspace mentions", () => {
    const stored = artifacts.externalizeAttachments(uploaded, owner);
    const [artifact] = artifacts.list({ sessionId: owner.sessionId });
    if (!artifact) throw new Error("expected a stored artifact");
    expect(artifact).toMatchObject({ kind: "file", name: "notes.md", mediaType: "text/markdown" });
    expect(stored.attachments).toEqual([
      {
        type: "file",
        name: "notes.md",
        path: "notes.md",
        mediaType: "text/markdown",
        source: { type: "artifact", artifactId: artifact.id },
      },
      uploaded.attachments[1],
    ]);
    expect(artifacts.externalizeAttachments(stored, owner)).toBe(stored);

    const resolved = artifacts.resolveAttachments(stored);
    const path = artifacts.filePath(artifact);
    expect(dirname(path)).toBe(artifacts.sessionDir(owner.sessionId));
    expect(readFileSync(path, "utf8")).toBe(markdown);
    expect(resolved.attachments[0]).toEqual({
      ...stored.attachments[0],
      path,
      source: { type: "path", path },
    });
    expect(resolved.attachments[1]).toBe(uploaded.attachments[1]);

    const item = record(resolved).item;
    const event: RawEventEnvelope = {
      seq: 1,
      sessionId: "s1",
      type: "agent.item.completed",
      ts: "2026-11-08T10:00:00.000Z",
      payload: { type: "item.completed", threadId: "t1", turnId: "u1", item },
    };
    expect(clientItemRecord(record(resolved), artifacts)).toEqual(record(stored));
    expect(clientEvent(event, artifacts).payload).toEqual({
      type: "item.completed",
      threadId: "t1",
      turnId: "u1",
      item: record(stored).item,
    });
  });

  it("moves a shared upload into the session's readable folder when retrying a start", () => {
    const shared = artifacts.externalizeAttachments(uploaded, { ...owner, sessionId: null });
    const stored = artifacts.externalizeAttachments(shared, owner);
    const resolved = artifacts.resolveAttachments(stored);
    const path = resolved.attachments[0];
    if (path?.type !== "file") throw new Error("expected uploaded file");
    expect(dirname(path.path)).toBe(artifacts.sessionDir(owner.sessionId));
    expect(readFileSync(path.path, "utf8")).toBe(markdown);
  });

  it("rejects oversized files before storing any upload in the same message", () => {
    const tooBig = {
      type: "file",
      path: "large.md",
      source: { type: "base64", data: Buffer.alloc(MAX_ATTACHMENT_BYTES + 1).toString("base64") },
    } as const;
    expect(() =>
      artifacts.externalizeAttachments(
        { ...uploaded, attachments: [...uploaded.attachments, tooBig] },
        owner,
      ),
    ).toThrow("Attachment is larger than 20 MB");
    expect(artifacts.list({ sessionId: owner.sessionId })).toEqual([]);
  });

  it("lets the read-only orchestrator read its own upload with launcher session options", () => {
    const launcher = new SessionLauncher({
      runner: { mcpProxyUrl: () => null },
      home: dir,
      artifacts,
    } as unknown as LauncherDeps);
    const options = launcher.sessionOptions({
      ...sampleSession,
      role: "orchestrator",
      projectId: null,
      cwd: join(dir, "orchestrator"),
    });
    const stored = artifacts.externalizeAttachments(uploaded, owner);
    const file = artifacts.resolveAttachments(stored).attachments[0];
    if (file?.type !== "file") throw new Error("expected uploaded file");
    expect(options.readOnly).toBe(true);
    expect(options.artifactsDir).toBe(dirname(file.path));
    expect(classifyRead(file.path, options)).toEqual({ risky: false });
    expect(classifyRead(join(dir, "artifacts", "other", "private.md"), options).risky).toBe(true);
    expect(options.systemPrompt).toContain("You may read files attached to your conversation");
  });

  it("stores pasted images as artifact references, never as a path or inline data", () => {
    const stored = artifacts.externalizeAttachments(pasted, owner);
    const image = stored.attachments[0];
    expect(image?.type === "image" && image.source.type).toBe("artifact");
    expect(stored.attachments[1]).toEqual(pasted.attachments[1]);
    const json = JSON.stringify(stored);
    expect(json).not.toContain(PNG_B64);
    expect(json).not.toContain(dir.replace(/\\/g, "\\\\"));
    expect(json).not.toContain(dir);
    // Already stored input passes through untouched.
    expect(artifacts.externalizeAttachments(stored, owner)).toBe(stored);
  });

  it("resolves artifacts to their file for the runner, and maps that path back", () => {
    const stored = artifacts.externalizeAttachments(pasted, owner);
    const resolved = artifacts.resolveAttachments(stored);
    const image = resolved.attachments[0];
    if (image?.type !== "image" || image.source.type !== "path") throw new Error("not a path");
    expect(existsSync(image.source.path)).toBe(true);
    expect(readFileSync(image.source.path).toString("base64")).toBe(PNG_B64);
    expect(image.source.path.startsWith(artifactsDir)).toBe(true);

    // The provider echoes the resolved input back; the browser sees the artifact again.
    const storedImage = stored.attachments[0];
    const id =
      storedImage?.type === "image" && storedImage.source.type === "artifact"
        ? storedImage.source.artifactId
        : undefined;
    expect(artifacts.artifactForPath(image.source.path)?.id).toBe(id);
    expect(clientInput(resolved, artifacts)).toEqual(stored);
  });

  it("rejects an unknown artifact instead of handing the runner nothing", () => {
    const input: UserInput = {
      text: "x",
      attachments: [
        { type: "image", mediaType: "image/png", source: { type: "artifact", artifactId: "nope" } },
      ],
    };
    expect(() => artifacts.resolveAttachments(input)).toThrow(/No artifact nope/);
  });
});

describe("legacy path attachments", () => {
  it("maps a path inside the artifacts folder back to its artifact", () => {
    const { input, artifactId, path } = legacyInput();
    expect(artifacts.artifactForPath(path)?.id).toBe(artifactId);
    const shown = clientItemRecord(record(input), artifacts);
    const image = shown.item.kind === "user_message" ? shown.item.input.attachments[0] : undefined;
    expect(image).toEqual({
      type: "image",
      mediaType: "image/png",
      name: "image.png",
      source: { type: "artifact", artifactId },
    });
  });

  it("only matches the artifact's own file inside the artifacts folder", () => {
    const { artifactId, path } = legacyInput();
    const outside = join(dir, "elsewhere", "s1", `${artifactId}.png`);
    expect(artifacts.artifactForPath(outside)).toBeUndefined();
    expect(
      artifacts.artifactForPath(join(artifactsDir, "s2", `${artifactId}.png`)),
    ).toBeUndefined();
    expect(artifacts.artifactForPath(join(artifactsDir, "s1", "other.png"))).toBeUndefined();
    expect(artifacts.artifactForPath(`${path}.png`)).toBeUndefined();
    if (process.platform === "win32") {
      const shouting = path.replace(artifactsDir, artifactsDir.toUpperCase());
      expect(artifacts.artifactForPath(shouting)?.id).toBe(artifactId);
    }
  });
});

describe("no filesystem path reaches the client", () => {
  it("keeps only the file name of an image path that is not an artifact", () => {
    const foreign = join(dir, "private", "photo.png");
    const input: UserInput = {
      text: "x",
      attachments: [
        { type: "image", mediaType: "image/png", source: { type: "path", path: foreign } },
      ],
    };
    const shown = clientItemRecord(record(input), artifacts);
    const json = JSON.stringify(shown);
    expect(json).toContain("photo.png");
    expect(json).not.toContain("private");
  });

  it("maps user messages in streamed agent events as well", () => {
    const { input, artifactId, path } = legacyInput();
    const event: RawEventEnvelope = {
      seq: 1,
      sessionId: "s1",
      type: "agent.item.completed",
      ts: "2026-11-08T10:00:00.000Z",
      payload: { type: "item.completed", threadId: "t1", turnId: "u1", item: record(input).item },
    };
    const json = JSON.stringify(clientEvent(event, artifacts));
    expect(json).toContain(artifactId);
    expect(json).not.toContain(JSON.stringify(path).slice(1, -1));
    const other: RawEventEnvelope = { ...event, type: "session.updated", payload: {} };
    expect(clientEvent(other, artifacts)).toBe(other);
  });

  it("leaves records without path images as they are", () => {
    const plain = record({ text: "hi", attachments: [] });
    expect(clientItemRecord(plain, artifacts)).toBe(plain);
  });
});
