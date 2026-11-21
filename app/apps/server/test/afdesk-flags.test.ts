import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { UpdateController, type Updater } from "../../desktop/src/main/updates/controller";
import { DEFAULT_AFDESK_FLAGS } from "../src/afdesk-flags";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { startServer } from "../src/server";
import type { FactoryContext } from "../src/services/factory/context";
import { briefLessons } from "../src/services/factory/lessons";
import { FactoryStore } from "../src/services/factory/store";

const tempDirs: string[] = [];

function createTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-flags-test-"));
  tempDirs.push(dir);
  return dir;
}

async function apiJson(
  url: string,
  token: string,
  path: string,
  init: RequestInit = {},
): Promise<{ status: number; body: unknown }> {
  const headers = new Headers(init.headers);
  headers.set("authorization", `Bearer ${token}`);
  if (init.body && !headers.has("content-type")) {
    headers.set("content-type", "application/json");
  }
  const res = await fetch(`${url}${path}`, { ...init, headers });
  const body = (await res.json().catch(() => null)) as unknown;
  return { status: res.status, body };
}

function createFakeUpdater(): { updater: () => Promise<Updater>; calls: () => number } {
  let invoked = 0;
  const fake: Updater = {
    autoDownload: true,
    autoInstallOnAppQuit: true,
    on: () => fake,
    checkForUpdates: async () => ({ updateInfo: { version: "9.9.9" } }),
    downloadUpdate: async () => {},
    quitAndInstall: () => {},
  };
  return {
    updater: async () => {
      invoked += 1;
      return fake;
    },
    calls: () => invoked,
  };
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("afdesk feature flags SSOT", () => {
  it("exports frozen defaults with all six non-core features disabled", () => {
    expect(Object.isFrozen(DEFAULT_AFDESK_FLAGS)).toBe(true);
    expect(DEFAULT_AFDESK_FLAGS).toEqual({
      factory: false,
      automations: false,
      lessonsAutoInject: false,
      remoteAccess: false,
      dockerBackend: false,
      selfUpdate: false,
    });
  });

  it("disables factory HTTP routes and prevents background factory scheduling", async () => {
    const dir = createTempDir();
    const token = "afdesk-test-token";
    const running = await startServer({
      port: 0,
      dataDir: dir,
      token,
      enableFakeProvider: true,
    });
    try {
      const startSpy = vi.spyOn(running.services.factory, "checkNow");
      const getRes = await apiJson(running.url, token, "/api/projects/missing/factory");
      expect([404, 409]).toContain(getRes.status);
      expect(getRes.body).toEqual({ error: "feature_disabled", feature: "factory" });

      const putRes = await apiJson(running.url, token, "/api/projects/missing/autonomy", {
        method: "PUT",
        body: JSON.stringify({ mode: "software_factory" }),
      });
      expect([404, 409]).toContain(putRes.status);
      expect(putRes.body).toEqual({ error: "feature_disabled", feature: "factory" });

      const killRes = await apiJson(running.url, token, "/api/factory/kill-switch", {
        method: "POST",
        body: JSON.stringify({ on: true }),
      });
      expect([404, 409]).toContain(killRes.status);
      expect(killRes.body).toEqual({ error: "feature_disabled", feature: "factory" });
      expect(startSpy).not.toHaveBeenCalled();
    } finally {
      await running.close({ stopRunner: false });
    }
  });

  it("disables automations HTTP routes and scheduler execution", async () => {
    const dir = createTempDir();
    const token = "afdesk-test-token";
    const running = await startServer({
      port: 0,
      dataDir: dir,
      token,
      enableFakeProvider: true,
    });
    try {
      const listRes = await apiJson(running.url, token, "/api/automations");
      expect([404, 409]).toContain(listRes.status);
      expect(listRes.body).toEqual({ error: "feature_disabled", feature: "automations" });

      const starterRes = await apiJson(
        running.url,
        token,
        "/api/projects/proj-1/automations/starter",
        {
          method: "POST",
          body: JSON.stringify({ enable: true }),
        },
      );
      expect([404, 409]).toContain(starterRes.status);
      expect(starterRes.body).toEqual({ error: "feature_disabled", feature: "automations" });
      await expect(
        running.services.automations.run(
          "nonexistent",
          { projectId: "proj-1" },
          { byPerson: false },
        ),
      ).rejects.toThrow(/Automations are disabled/);
    } finally {
      await running.close({ stopRunner: false });
    }
  });

  it("blocks factory lessons auto-injection by default even when project tuning allows it", async () => {
    const dir = createTempDir();
    const database = openDatabase(join(dir, "lessons.db"));
    try {
      const events = new EventStore(database.db);
      const store = new FactoryStore(database.db, events);
      const now = new Date();
      const aged = new Date(now.getTime() - 48 * 3_600_000).toISOString();
      const projectId = "proj-lessons";
      const loop = store.loopOrNew(projectId, now);
      store.saveLoop({
        ...loop,
        tuning: { ...loop.tuning, learnFromReviews: true },
      });
      store.saveLesson({
        id: "lesson-1",
        projectId,
        key: "always-check-types",
        text: "Run typecheck after schema changes.",
        itemId: "item-prev",
        prNumber: 1,
        reviewerProvider: null,
        times: 1,
        createdAt: aged,
        lastSeenAt: aged,
        removedAt: null,
      });

      const item = store.createItem({
        projectId,
        workKey: "work-1",
        title: "Test item",
        summary: "Check lessons default disable",
        source: "issue",
        stage: "building",
      });

      const ctx = {
        store,
        github: { isGithubProject: () => false },
        now: () => now,
      } as unknown as FactoryContext;

      const injected = await briefLessons(ctx, item);
      expect(injected).toEqual({ lessons: [], learn: false, untrusted: [] });
    } finally {
      database.close();
    }
  });

  it("keeps remote access disabled on loopback and rejects network endpoints", async () => {
    const dir = createTempDir();
    writeFileSync(
      join(dir, "remote-access.json"),
      JSON.stringify({ enabled: true, passwordHash: "fake-hash", sessions: [] }),
    );
    const token = "afdesk-test-token";
    const running = await startServer({
      port: 0,
      dataDir: dir,
      token,
      enableFakeProvider: true,
    });
    try {
      expect(new URL(running.url).hostname).toBe("127.0.0.1");
      expect(running.network.enabled).toBe(false);

      const statusRes = await apiJson(running.url, token, "/api/network");
      expect([404, 409]).toContain(statusRes.status);
      expect(statusRes.body).toEqual({ error: "feature_disabled", feature: "remoteAccess" });

      const enableRes = await apiJson(running.url, token, "/api/network", {
        method: "PUT",
        body: JSON.stringify({ enabled: true }),
      });
      expect([404, 409]).toContain(enableRes.status);
      expect(enableRes.body).toEqual({ error: "feature_disabled", feature: "remoteAccess" });
    } finally {
      await running.close({ stopRunner: false });
    }
  });

  it("disables docker backend endpoints and blocks project switching to docker", async () => {
    const dir = createTempDir();
    const projectDir = join(dir, "repo");
    mkdirSync(projectDir, { recursive: true });
    const token = "afdesk-test-token";
    const running = await startServer({
      port: 0,
      dataDir: dir,
      token,
      enableFakeProvider: true,
    });
    try {
      const backendsRes = await apiJson(running.url, token, "/api/execution/backends");
      expect([404, 409]).toContain(backendsRes.status);
      expect(backendsRes.body).toEqual({ error: "feature_disabled", feature: "dockerBackend" });

      const createRes = await apiJson(running.url, token, "/api/projects", {
        method: "POST",
        body: JSON.stringify({
          source: { type: "local", path: projectDir },
          name: "local-proj",
        }),
      });
      expect(createRes.status).toBe(201);
      const created = createRes.body as { id: string };

      const patchRes = await apiJson(running.url, token, `/api/projects/${created.id}`, {
        method: "PATCH",
        body: JSON.stringify({ execution: { backend: "docker" } }),
      });
      expect([404, 409]).toContain(patchRes.status);
      expect(patchRes.body).toEqual({ error: "feature_disabled", feature: "dockerBackend" });
    } finally {
      await running.close({ stopRunner: false });
    }
  });

  it("disables server self-update endpoints and desktop UpdateController invocations", async () => {
    const dir = createTempDir();
    const token = "afdesk-test-token";
    const running = await startServer({
      port: 0,
      dataDir: dir,
      token,
      enableFakeProvider: true,
      selfUpdate: {
        source: "packaged",
        launcherVersion: "0.7.7",
        restartCommand: "restart",
      },
    });
    try {
      expect(running.services.updates.enabled).toBe(false);
      const statusRes = await apiJson(running.url, token, "/api/updates");
      expect([404, 409]).toContain(statusRes.status);
      expect(statusRes.body).toEqual({ error: "feature_disabled", feature: "selfUpdate" });

      const installRes = await apiJson(running.url, token, "/api/updates/install", {
        method: "POST",
        body: JSON.stringify({}),
      });
      expect([404, 409]).toContain(installRes.status);
      expect(installRes.body).toEqual({ error: "feature_disabled", feature: "selfUpdate" });
    } finally {
      await running.close({ stopRunner: false });
    }

    const fake = createFakeUpdater();
    const controller = new UpdateController({
      current: "0.7.7",
      unsupported: null,
      updater: fake.updater,
      beforeInstall: async () => {},
    });
    await expect(controller.run("check")).rejects.toThrow(/disabled/i);
    await expect(controller.run("download")).rejects.toThrow(/disabled/i);
    await controller.installOnQuit();
    expect(fake.calls()).toBe(0);
  });
});
