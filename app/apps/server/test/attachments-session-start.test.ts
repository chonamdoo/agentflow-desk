import { existsSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { Settings, StartSessionRequest, type UserInput } from "@codeden/contracts";
import { FakeProvider } from "@codeden/providers";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Database } from "../src/db/client";
import type { EventStore } from "../src/events/store";
import { type ArtifactService, MAX_ATTACHMENT_BYTES } from "../src/services/artifacts";
import { type LifecycleDeps, SessionLifecycle } from "../src/services/sessions/lifecycle";
import { SessionRepo } from "../src/services/sessions/repo";
import { SessionService, type SessionServiceDeps } from "../src/services/sessions/session-service";
import { createAttachmentFixture, markdown, pasted, uploaded } from "./support/attachments";

vi.mock(import("node:fs"), async (load) => {
  const fs = await load();
  return { ...fs, writeFileSync: vi.fn(fs.writeFileSync) };
});

let fixture: ReturnType<typeof createAttachmentFixture>;
let dir: string;
let artifactsDir: string;
let database: Database;
let store: EventStore;
let artifacts: ArtifactService;

beforeEach(() => {
  fixture = createAttachmentFixture();
  ({ dir, artifactsDir, database, store, artifacts } = fixture);
});

afterEach(async () => {
  await fixture.close();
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
            { type: "file", name: "notes.md", path, mediaType: "text/markdown" },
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
            { type: "file", name: "notes.md", path, mediaType: "text/markdown" },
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
              { type: "file", name: "notes.md", path, mediaType: "text/markdown" },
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
              { type: "file", name: "notes.md", path, mediaType: "text/markdown" },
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
