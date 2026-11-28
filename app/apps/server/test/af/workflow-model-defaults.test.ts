import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Project, Settings } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { startAfPmCard } from "../../src/af/pm-af";
import type { ProjectionDb } from "../../src/af/projection-db";
import type { AfCall } from "../../src/af/routes-table";
import { type RunningServer, startServer } from "../../src/server";
import { SettingsStore } from "../../src/settings-store";

const tempDirs: string[] = [];

function createTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "af-wf-defaults-"));
  tempDirs.push(dir);
  return dir;
}

function startTestServer(dataDir: string, token: string): Promise<RunningServer> {
  return startServer({
    port: 0,
    dataDir,
    token,
    runner: false,
    secrets: "memory",
    checkSetupOnStart: false,
    factory: { autoTick: false },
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

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("workflow model defaults settings persistence and PM af integration", () => {
  it("saves and resets af.workflowDefaults via PATCH /api/settings without resurrecting deleted keys", async () => {
    const dir = createTempDir();
    const token = "wf-defaults-token";
    const running = await startTestServer(dir, token);
    try {
      const saveRes = await apiJson(running.url, token, "/api/settings", {
        method: "PATCH",
        body: JSON.stringify({
          af: {
            workflowDefaults: {
              "core-stage1": { provider: "claude", model: "opus", effort: "high" },
              "fast-flow": { provider: "codex", model: "gpt-6.1-sol", effort: "medium" },
            },
          },
        }),
      });
      expect(saveRes.status).toBe(200);
      expect((saveRes.body as Settings).af.workflowDefaults).toEqual({
        "core-stage1": { provider: "claude", model: "opus", effort: "high" },
        "fast-flow": { provider: "codex", model: "gpt-6.1-sol", effort: "medium" },
      });

      const resetRes = await apiJson(running.url, token, "/api/settings", {
        method: "PATCH",
        body: JSON.stringify({
          af: {
            workflowDefaults: {
              "core-stage1": null,
            },
          },
        }),
      });
      expect(resetRes.status).toBe(200);
      expect((resetRes.body as Settings).af.workflowDefaults).toEqual({
        "fast-flow": { provider: "codex", model: "gpt-6.1-sol", effort: "medium" },
      });

      const getRes = await apiJson(running.url, token, "/api/settings");
      expect(getRes.status).toBe(200);
      expect((getRes.body as Settings).af.workflowDefaults).toEqual({
        "fast-flow": { provider: "codex", model: "gpt-6.1-sol", effort: "medium" },
      });

      const persisted = SettingsStore.read(join(dir, "settings.json"));
      expect(persisted.af.workflowDefaults).toEqual({
        "fast-flow": { provider: "codex", model: "gpt-6.1-sol", effort: "medium" },
      });
      const rawDisk = JSON.parse(readFileSync(join(dir, "settings.json"), "utf8")) as {
        af: { workflowDefaults: Record<string, unknown> };
      };
      expect("core-stage1" in rawDisk.af.workflowDefaults).toBe(false);
    } finally {
      await running.close();
    }
  });

  it("applies workflow default provider/managed/model/effort in startAfPmCard for normalized compositions", async () => {
    const homeDir = createTempDir();
    mkdirSync(homeDir, { recursive: true });
    writeFileSync(
      join(homeDir, "settings.json"),
      JSON.stringify({
        af: {
          workflowDefaults: {
            "fast-flow": { provider: "codex", model: "gpt-6.1-sol", effort: "high" },
            bugfix: { provider: "codex", model: null, effort: null },
          },
        },
      }),
    );

    const calls: AfCall[] = [];
    const afInvoker = async (call: AfCall) => {
      calls.push(call);
      const reqId = call.argv[call.argv.indexOf("--request-id") + 1] ?? "req-1";
      const origin = call.argv[call.argv.indexOf("--origin") + 1] ?? "card:c-1";
      const line = JSON.stringify({ requested: reqId, origin, card: "c-1" });
      call.onLine?.(line);
      return { code: 0, stdout: `${line}\n`, stderr: "", timedOut: false };
    };

    const project = {
      id: "af-proj-1",
      name: "AF Repo",
      path: "/tmp/af-repo",
      kind: "local",
      defaultProvider: "claude",
      autonomy: "auto",
      archivedAt: null,
      createdAt: "2026-01-01T00:00:00.000Z",
      updatedAt: "2026-01-01T00:00:00.000Z",
    } as unknown as Project;

    await startAfPmCard({
      projectionDb: { isInitialized: () => false } as unknown as ProjectionDb,
      afInvoker,
      afHostId: async () => "host-1",
      homeDir,
      canPmStartCard: () => ({
        ok: true,
        provenance: "user",
        userTurnId: "u-1",
        turnNo: 1,
      }),
      afProject: { id: "af-proj-1", path: "/tmp/af-repo", kit: null },
      project,
      sessionId: "pm-1",
      input: {
        prompt: "Implement feature",
        purpose: "Implement feature",
        card: "c-fast",
        composition: ".agent-flow/compositions/fast-flow.yaml",
      },
    });

    expect(calls).toHaveLength(1);
    const fastArgv = calls[0]?.argv ?? [];
    expect(fastArgv).toContain("--managed");
    expect(fastArgv[fastArgv.indexOf("--provider") + 1]).toBe("codex");
    expect(fastArgv[fastArgv.indexOf("--model") + 1]).toBe("worker=gpt-6.1-sol");
    expect(fastArgv[fastArgv.indexOf("--effort") + 1]).toBe("worker=high");

    calls.length = 0;
    await startAfPmCard({
      projectionDb: { isInitialized: () => false } as unknown as ProjectionDb,
      afInvoker,
      afHostId: async () => "host-1",
      homeDir,
      canPmStartCard: () => ({
        ok: true,
        provenance: "user",
        userTurnId: "u-2",
        turnNo: 2,
      }),
      afProject: { id: "af-proj-1", path: "/tmp/af-repo", kit: null },
      project,
      sessionId: "pm-1",
      input: {
        prompt: "Fix bug",
        purpose: "Fix bug",
        card: "c-bugfix",
        composition: "bugfix",
      },
    });

    expect(calls).toHaveLength(1);
    const bugfixArgv = calls[0]?.argv ?? [];
    expect(bugfixArgv[bugfixArgv.indexOf("--provider") + 1]).toBe("codex");
    expect(bugfixArgv).not.toContain("--managed");
    expect(bugfixArgv).not.toContain("--model");
    expect(bugfixArgv).not.toContain("--effort");
  });
});
