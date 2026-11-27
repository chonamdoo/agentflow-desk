import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Project, Settings } from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  AFDESK_FACTORY_ENV,
  AFDESK_LESSONS_AUTO_INJECT_ENV,
  createLiveAfdeskFlags,
  isAfdeskFeatureEnabled,
  readAfdeskEnvFlags,
} from "../afdesk-flags";
import { type RunningServer, startServer } from "../server";
import { FactoryService } from "../services/factory/factory-service";

const tempDirs: string[] = [];

function createTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "factory-settings-toggle-"));
  tempDirs.push(dir);
  return dir;
}

function startToggleTestServer(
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
    factory: { autoTick: false },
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
  vi.restoreAllMocks();
  vi.unstubAllEnvs();
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("factory settings live toggle", () => {
  it("supports live toggling of factory and lessonsAutoInject via GET/PATCH /api/settings", async () => {
    const dir = createTempDir();
    const token = "factory-settings-toggle-token";
    const running = await startToggleTestServer(dir, token);
    try {
      const project = await createLocalProject(running, token, dir, "toggle-proj");

      const initialSettings = await apiJson(running.url, token, "/api/settings");
      expect(initialSettings.status).toBe(200);
      expect((initialSettings.body as Settings).factory).toEqual({
        enabled: false,
        lessonsAutoInject: false,
        killSwitch: false,
      });
      expect(isAfdeskFeatureEnabled(running.services.flags, "factory")).toBe(false);
      expect(isAfdeskFeatureEnabled(running.services.flags, "lessonsAutoInject")).toBe(false);

      const disabledFactoryRes = await apiJson(
        running.url,
        token,
        `/api/projects/${project.id}/factory`,
      );
      expect(disabledFactoryRes.status).toBe(404);
      expect(disabledFactoryRes.body).toEqual({ error: "feature_disabled", feature: "factory" });

      const preEnableLessonsRes = await apiJson(running.url, token, "/api/settings", {
        method: "PATCH",
        body: JSON.stringify({ factory: { lessonsAutoInject: true } }),
      });
      expect(preEnableLessonsRes.status).toBe(200);
      expect((preEnableLessonsRes.body as Settings).factory).toEqual({
        enabled: false,
        lessonsAutoInject: true,
        killSwitch: false,
      });
      expect(isAfdeskFeatureEnabled(running.services.flags, "factory")).toBe(false);
      expect(isAfdeskFeatureEnabled(running.services.flags, "lessonsAutoInject")).toBe(false);

      const resetLessonsRes = await apiJson(running.url, token, "/api/settings", {
        method: "PATCH",
        body: JSON.stringify({ factory: { lessonsAutoInject: false } }),
      });
      expect(resetLessonsRes.status).toBe(200);

      const startSpy = vi.spyOn(running.services.factory, "start");
      const stopSpy = vi.spyOn(running.services.factory, "stop");

      const enableFactoryRes = await apiJson(running.url, token, "/api/settings", {
        method: "PATCH",
        body: JSON.stringify({ factory: { enabled: true } }),
      });
      expect(enableFactoryRes.status).toBe(200);
      expect((enableFactoryRes.body as Settings).factory).toEqual({
        enabled: true,
        lessonsAutoInject: false,
        killSwitch: false,
      });
      expect(startSpy).toHaveBeenCalledTimes(1);
      expect(stopSpy).not.toHaveBeenCalled();
      expect(isAfdeskFeatureEnabled(running.services.flags, "factory")).toBe(true);
      expect(isAfdeskFeatureEnabled(running.services.flags, "lessonsAutoInject")).toBe(false);

      const enabledFactoryRes = await apiJson(
        running.url,
        token,
        `/api/projects/${project.id}/factory`,
      );
      expect(enabledFactoryRes.status).toBe(200);

      const enableLessonsRes = await apiJson(running.url, token, "/api/settings", {
        method: "PATCH",
        body: JSON.stringify({ factory: { lessonsAutoInject: true } }),
      });
      expect(enableLessonsRes.status).toBe(200);
      expect((enableLessonsRes.body as Settings).factory).toEqual({
        enabled: true,
        lessonsAutoInject: true,
        killSwitch: false,
      });
      expect(startSpy).toHaveBeenCalledTimes(1);
      expect(stopSpy).not.toHaveBeenCalled();
      expect(isAfdeskFeatureEnabled(running.services.flags, "factory")).toBe(true);
      expect(isAfdeskFeatureEnabled(running.services.flags, "lessonsAutoInject")).toBe(true);

      const disableFactoryRes = await apiJson(running.url, token, "/api/settings", {
        method: "PATCH",
        body: JSON.stringify({ factory: { enabled: false } }),
      });
      expect(disableFactoryRes.status).toBe(200);
      expect((disableFactoryRes.body as Settings).factory).toEqual({
        enabled: false,
        lessonsAutoInject: true,
        killSwitch: false,
      });
      expect(stopSpy).toHaveBeenCalledTimes(1);
      expect(isAfdeskFeatureEnabled(running.services.flags, "factory")).toBe(false);
      expect(isAfdeskFeatureEnabled(running.services.flags, "lessonsAutoInject")).toBe(false);

      const reDisabledFactoryRes = await apiJson(
        running.url,
        token,
        `/api/projects/${project.id}/factory`,
      );
      expect(reDisabledFactoryRes.status).toBe(404);
      expect(reDisabledFactoryRes.body).toEqual({ error: "feature_disabled", feature: "factory" });
    } finally {
      await running.close();
    }
  });

  it("starts factory at boot when persisted settings.json has factory.enabled=true", async () => {
    const dir = createTempDir();
    const token = "factory-settings-boot-token";
    writeFileSync(
      join(dir, "settings.json"),
      JSON.stringify({ factory: { enabled: true, lessonsAutoInject: true } }),
    );
    const startSpy = vi.spyOn(FactoryService.prototype, "start");
    const running = await startToggleTestServer(dir, token);
    try {
      expect(startSpy).toHaveBeenCalledTimes(1);
      expect(isAfdeskFeatureEnabled(running.services.flags, "factory")).toBe(true);
      expect(isAfdeskFeatureEnabled(running.services.flags, "lessonsAutoInject")).toBe(true);
      const project = await createLocalProject(running, token, dir, "boot-proj");
      const factoryRes = await apiJson(running.url, token, `/api/projects/${project.id}/factory`);
      expect(factoryRes.status).toBe(200);
    } finally {
      await running.close();
    }
  });

  it("reads optional AFDESK_FACTORY and AFDESK_LESSONS_AUTO_INJECT env flags without auto-enabling", () => {
    expect(readAfdeskEnvFlags({})).toEqual({});
    expect(
      readAfdeskEnvFlags({
        [AFDESK_FACTORY_ENV]: "1",
        [AFDESK_LESSONS_AUTO_INJECT_ENV]: "true",
      }),
    ).toEqual({
      factory: true,
      lessonsAutoInject: true,
    });

    const state = { enabled: false, lessonsAutoInject: false };
    const live = createLiveAfdeskFlags(undefined, () => ({ factory: state }), {});
    expect(live.factory).toBe(false);
    expect(live.lessonsAutoInject).toBe(false);

    state.enabled = true;
    expect(live.factory).toBe(true);
    expect(live.lessonsAutoInject).toBe(false);

    state.lessonsAutoInject = true;
    expect(live.lessonsAutoInject).toBe(true);

    const envOverridden = createLiveAfdeskFlags(
      undefined,
      () => ({ factory: { enabled: false, lessonsAutoInject: false } }),
      {
        [AFDESK_FACTORY_ENV]: "1",
        [AFDESK_LESSONS_AUTO_INJECT_ENV]: "1",
      },
    );
    expect(envOverridden.factory).toBe(true);
    expect(envOverridden.lessonsAutoInject).toBe(true);
  });
});
