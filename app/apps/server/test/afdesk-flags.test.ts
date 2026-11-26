import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Project } from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  AFDESK_HEADLESS_HOST_ENV,
  AFDESK_TAILSCALE_MOBILE_ENV,
  DEFAULT_AFDESK_FLAGS,
  readAfdeskEnvFlags,
  resolveAfdeskFlags,
  resolveCliHeadlessHost,
  resolveCliTailscaleMobile,
} from "../src/afdesk-flags";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { type RunningServer, startServer } from "../src/server";
import type { FactoryContext } from "../src/services/factory/context";
import { briefLessons } from "../src/services/factory/lessons";
import { FactoryStore } from "../src/services/factory/store";

const tempDirs: string[] = [];

function createTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-flags-test-"));
  tempDirs.push(dir);
  return dir;
}

function startFlagTestServer(
  dataDir: string,
  token: string,
  extra: Partial<Parameters<typeof startServer>[0]> = {},
): Promise<RunningServer> {
  return startServer({
    port: 0,
    dataDir,
    token,
    runner: false,
    secrets: "memory",
    checkSetupOnStart: false,
    ...extra,
  });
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

async function createLocalProject(
  running: RunningServer,
  token: string,
  dir: string,
  name: string,
): Promise<Project> {
  const projectDir = join(dir, name);
  mkdirSync(projectDir, { recursive: true });
  const createRes = await apiJson(running.url, token, "/api/projects", {
    method: "POST",
    body: JSON.stringify({
      source: { type: "local", path: projectDir },
      name,
    }),
  });
  expect(createRes.status).toBe(201);
  return (createRes.body as { project: Project }).project;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("afdesk feature flags SSOT", () => {
  it("exports frozen defaults with all eight non-core features disabled", () => {
    expect(Object.isFrozen(DEFAULT_AFDESK_FLAGS)).toBe(true);
    expect(DEFAULT_AFDESK_FLAGS).toEqual({
      factory: false,
      automations: false,
      lessonsAutoInject: false,
      remoteAccess: false,
      tailscaleMobile: false,
      headlessHost: false,
      dockerBackend: false,
      selfUpdate: false,
    });
  });

  it("disables factory HTTP routes, service mutations, tickAll, and factory MCP tools", async () => {
    const dir = createTempDir();
    const token = "afdesk-test-token";
    const running = await startFlagTestServer(dir, token);
    try {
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

      const created = await createLocalProject(running, token, dir, "factory-proj");
      await expect(
        running.services.factory.setMode(created.id, { mode: "software_factory" }),
      ).rejects.toMatchObject({ code: "feature_disabled", feature: "factory" });
      await expect(running.services.factory.tick(created.id)).rejects.toMatchObject({
        code: "feature_disabled",
        feature: "factory",
      });
      await expect(
        running.services.factory.admit(created.id, { itemId: "item-1" }, "user"),
      ).rejects.toMatchObject({ code: "feature_disabled", feature: "factory" });

      running.services.store.append([
        {
          type: "project.updated",
          sessionId: null,
          payload: { project: { ...created, autonomyMode: "software_factory" } },
        },
      ]);
      const tickSpy = vi.spyOn(running.services.factory, "tick");
      await running.services.factory.tickAll();
      expect(tickSpy).not.toHaveBeenCalled();
      expect(running.services.factory.loopSummary(created.id)).toBeNull();

      const pmTools = running.services.tools.list("pm", { projectId: created.id, sessionId: null });
      expect(pmTools.some((t) => t.name.startsWith("factory_"))).toBe(false);
    } finally {
      await running.close();
    }
  });

  it("disables automations HTTP routes, scheduler execution, service mutations, and MCP write tools", async () => {
    const dir = createTempDir();
    const token = "afdesk-test-token";
    const running = await startFlagTestServer(dir, token);
    try {
      const listRes = await apiJson(running.url, token, "/api/automations");
      expect([404, 409]).toContain(listRes.status);
      expect(listRes.body).toEqual({ error: "feature_disabled", feature: "automations" });

      const created = await createLocalProject(running, token, dir, "auto-proj");
      const starterRes = await apiJson(
        running.url,
        token,
        `/api/projects/${created.id}/automations/starter`,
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
          { projectId: created.id },
          { byPerson: false },
        ),
      ).rejects.toMatchObject({ code: "feature_disabled", feature: "automations" });
      await expect(
        running.services.automations.pause("nonexistent", created.id),
      ).rejects.toMatchObject({ code: "feature_disabled", feature: "automations" });
      await expect(
        running.services.automations.resume("nonexistent", created.id),
      ).rejects.toMatchObject({ code: "feature_disabled", feature: "automations" });
      await expect(
        running.services.automations.skipNextRun("nonexistent", created.id),
      ).rejects.toMatchObject({ code: "feature_disabled", feature: "automations" });

      const toolResult = await running.services.tools.call(
        "create_automation",
        {
          name: "daily-check",
          trigger: { type: "manual" },
          action: { type: "message_pm", message: "hello" },
        },
        {
          role: "pm",
          caller: "mcp",
          signal: new AbortController().signal,
          sessionId: "pm-sess",
          projectId: created.id,
        },
      );
      expect(toolResult.isError).toBe(true);
      expect(toolResult.text).toMatch(/Automations are disabled/);
    } finally {
      await running.close();
    }
  });

  it("blocks factory lessons auto-injection by default through server container flags wiring", async () => {
    const dir = createTempDir();
    const token = "afdesk-test-token";
    const running = await startFlagTestServer(dir, token);
    const database = openDatabase(join(dir, "lessons.db"));
    try {
      expect(running.services.flags).toEqual(DEFAULT_AFDESK_FLAGS);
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
        flags: running.services.flags,
      } as unknown as FactoryContext;

      const injected = await briefLessons(ctx, item);
      expect(injected).toEqual({ lessons: [], learn: false, untrusted: [] });
    } finally {
      database.close();
      await running.close();
    }
  });

  it("keeps remote access disabled on loopback and rejects network endpoints", async () => {
    const dir = createTempDir();
    writeFileSync(
      join(dir, "remote-access.json"),
      JSON.stringify({ enabled: true, passwordHash: "fake-hash", sessions: [] }),
    );
    const token = "afdesk-test-token";
    const running = await startFlagTestServer(dir, token);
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
      await running.close();
    }
  });

  it("disables docker backend endpoints, project switching, and pre-existing docker sessions", async () => {
    const dir = createTempDir();
    const token = "afdesk-test-token";
    const running = await startFlagTestServer(dir, token, {
      afInvoker: {
        resolveStateRoot: async () => dir,
        af: async ({ argv }) =>
          argv.includes("--watch")
            ? new Promise(() => {})
            : {
                code: 0,
                stdout: JSON.stringify({ schema: "af-board/1", projects: [] }),
                stderr: "",
                timedOut: false,
              },
      },
    });
    try {
      await running.projector?.refresh();
      const backendsRes = await apiJson(running.url, token, "/api/execution/backends");
      expect([404, 409]).toContain(backendsRes.status);
      expect(backendsRes.body).toEqual({ error: "feature_disabled", feature: "dockerBackend" });

      const created = await createLocalProject(running, token, dir, "docker-proj");

      const patchRes = await apiJson(running.url, token, `/api/projects/${created.id}`, {
        method: "PATCH",
        body: JSON.stringify({ execution: { backend: "docker" } }),
      });
      expect([404, 409]).toContain(patchRes.status);
      expect(patchRes.body).toEqual({ error: "feature_disabled", feature: "dockerBackend" });

      running.services.store.append([
        {
          type: "project.updated",
          sessionId: null,
          payload: { project: { ...created, execution: { backend: "docker" } } },
        },
      ]);

      const sessionRes = await apiJson(running.url, token, "/api/sessions", {
        method: "POST",
        body: JSON.stringify({ projectId: created.id, role: "agent" }),
      });
      expect(sessionRes.status).toBe(409);
      expect(sessionRes.body).toEqual({ error: "feature_disabled", feature: "dockerBackend" });
    } finally {
      await running.close();
    }
  });

  it("disables server self-update endpoints and update service mutations", async () => {
    const dir = createTempDir();
    const token = "afdesk-test-token";
    const running = await startFlagTestServer(dir, token, {
      selfUpdate: {
        source: "packaged",
        launcherVersion: "0.7.7",
        restartCommand: "restart",
      },
    });
    try {
      expect(running.services.updates.enabled).toBe(false);
      expect(running.services.updates.snapshot()).toMatchObject({
        enabled: false,
        updateAvailable: false,
      });
      expect(() => running.services.updates.install()).toThrow(/Self-update is disabled/);
      expect(() => running.services.updates.restartNow()).toThrow(/Self-update is disabled/);
      expect(() => running.services.updates.rollback()).toThrow(/Self-update is disabled/);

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
      await running.close();
    }
  });

  it("wires AFDESK_TAILSCALE_MOBILE=1 and --tailscale-mobile without changing frozen defaults", async () => {
    expect(readAfdeskEnvFlags({})).toEqual({});
    expect(readAfdeskEnvFlags({ [AFDESK_TAILSCALE_MOBILE_ENV]: "1" })).toEqual({
      tailscaleMobile: true,
    });
    expect(readAfdeskEnvFlags({ [AFDESK_TAILSCALE_MOBILE_ENV]: "true" })).toEqual({
      tailscaleMobile: true,
    });
    expect(readAfdeskEnvFlags({ [AFDESK_TAILSCALE_MOBILE_ENV]: "0" })).toEqual({
      tailscaleMobile: false,
    });
    expect(readAfdeskEnvFlags({ [AFDESK_TAILSCALE_MOBILE_ENV]: "invalid" })).toEqual({});

    expect(resolveCliTailscaleMobile(["--tailscale-mobile"], {})).toBe(true);
    expect(
      resolveCliTailscaleMobile(["--no-tailscale-mobile"], {
        [AFDESK_TAILSCALE_MOBILE_ENV]: "1",
      }),
    ).toBe(false);
    expect(resolveCliTailscaleMobile([], { [AFDESK_TAILSCALE_MOBILE_ENV]: "1" })).toBe(true);
    expect(resolveCliTailscaleMobile([], {})).toBeUndefined();

    expect(resolveAfdeskFlags(undefined, {})).toBe(DEFAULT_AFDESK_FLAGS);
    expect(resolveAfdeskFlags(undefined, { [AFDESK_TAILSCALE_MOBILE_ENV]: "1" })).toEqual({
      ...DEFAULT_AFDESK_FLAGS,
      tailscaleMobile: true,
    });
    expect(
      resolveAfdeskFlags({ tailscaleMobile: false }, { [AFDESK_TAILSCALE_MOBILE_ENV]: "1" }),
    ).toEqual(DEFAULT_AFDESK_FLAGS);

    const dir = createTempDir();
    const token = "afdesk-test-token";
    vi.stubEnv(AFDESK_TAILSCALE_MOBILE_ENV, "1");
    let running: RunningServer | undefined;
    try {
      running = await startFlagTestServer(dir, token);
      expect(running.services.flags.tailscaleMobile).toBe(true);
      expect(running.services.flags.remoteAccess).toBe(false);

      const tsRes = await apiJson(running.url, token, "/api/network/tailscale");
      expect(tsRes.status).toBe(200);
      expect(tsRes.body).toMatchObject({
        featureEnabled: true,
        state: "disabled",
        enabled: false,
      });

      const netRes = await apiJson(running.url, token, "/api/network");
      expect(netRes.status).toBe(200);
    } finally {
      await running?.close();
      vi.unstubAllEnvs();
    }
  });

  it("wires AFDESK_HEADLESS_HOST=1|true and CLI override without changing frozen defaults", () => {
    expect(AFDESK_HEADLESS_HOST_ENV).toBe("AFDESK_HEADLESS_HOST");
    expect(DEFAULT_AFDESK_FLAGS.headlessHost).toBe(false);
    expect(readAfdeskEnvFlags({})).toEqual({});
    expect(readAfdeskEnvFlags({ [AFDESK_HEADLESS_HOST_ENV]: "1" })).toEqual({
      headlessHost: true,
    });
    expect(readAfdeskEnvFlags({ [AFDESK_HEADLESS_HOST_ENV]: "true" })).toEqual({
      headlessHost: true,
    });
    expect(readAfdeskEnvFlags({ [AFDESK_HEADLESS_HOST_ENV]: "TRUE" })).toEqual({
      headlessHost: true,
    });
    expect(readAfdeskEnvFlags({ [AFDESK_HEADLESS_HOST_ENV]: "0" })).toEqual({
      headlessHost: false,
    });
    expect(readAfdeskEnvFlags({ [AFDESK_HEADLESS_HOST_ENV]: "false" })).toEqual({
      headlessHost: false,
    });
    expect(readAfdeskEnvFlags({ [AFDESK_HEADLESS_HOST_ENV]: "invalid" })).toEqual({});

    expect(resolveCliHeadlessHost(["--headless-host"], {})).toBe(true);
    expect(
      resolveCliHeadlessHost(["--no-headless-host"], { [AFDESK_HEADLESS_HOST_ENV]: "1" }),
    ).toBe(false);
    expect(resolveCliHeadlessHost([], { [AFDESK_HEADLESS_HOST_ENV]: "true" })).toBe(true);
    expect(resolveCliHeadlessHost([], {})).toBeUndefined();

    expect(resolveAfdeskFlags(undefined, {})).toBe(DEFAULT_AFDESK_FLAGS);
    expect(resolveAfdeskFlags(undefined, { [AFDESK_HEADLESS_HOST_ENV]: "1" })).toEqual({
      ...DEFAULT_AFDESK_FLAGS,
      headlessHost: true,
    });
    expect(resolveAfdeskFlags(undefined, { [AFDESK_HEADLESS_HOST_ENV]: "true" })).toEqual({
      ...DEFAULT_AFDESK_FLAGS,
      headlessHost: true,
    });
    expect(
      resolveAfdeskFlags({ headlessHost: false }, { [AFDESK_HEADLESS_HOST_ENV]: "1" }),
    ).toEqual(DEFAULT_AFDESK_FLAGS);
  });
});
