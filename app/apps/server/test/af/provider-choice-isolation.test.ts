import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { SessionOptions } from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import { AfAttachLoop } from "../../src/af/attach-loop";
import { ProjectionDb, projectionDbPath } from "../../src/af/projection-db";
import type { AfCall } from "../../src/af/routes-table";
import { openDatabase } from "../../src/db/client";
import { EventStore } from "../../src/events/store";
import { ensureHome } from "../../src/paths";
import { afRoutes } from "../../src/routes/af";
import { RunnerHub } from "../../src/runner/hub";
import { createServices } from "../../src/services/container";
import type { RunnerPort } from "../../src/services/runner-port";
import { MemorySecretStore } from "../../src/services/secrets";
import { SettingsStore } from "../../src/settings-store";
import { attachSnapshot } from "./attach-loop-fixture";

const dirs: string[] = [];

function tempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  dirs.push(dir);
  return dir;
}

function makeFakeAfBin(dir: string): { stateRoot: string; afPath: string } {
  const stateRoot = join(dir, "state");
  const afPath = join(dir, "fake-af");
  mkdirSync(stateRoot, { recursive: true });
  writeFileSync(afPath, "#!/bin/sh\nexit 0\n");
  chmodSync(afPath, 0o755);
  writeFileSync(
    join(stateRoot, "tools.lock.json"),
    JSON.stringify({ af: { path: afPath, version: "1.0.0" } }),
  );
  return { stateRoot, afPath };
}

afterEach(() => {
  while (dirs.length > 0) {
    const dir = dirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("M2 C17 provider isolation and model suffix handling", () => {
  it("two providers do not mix", async () => {
    const home = tempDir("af-mix-home-");
    const repo = tempDir("af-mix-repo-");
    const wtClaude = tempDir("af-mix-wt-claude-");
    const wtCodex = tempDir("af-mix-wt-codex-");
    const { stateRoot, afPath } = makeFakeAfBin(home);

    const db = new ProjectionDb(projectionDbPath(home));
    db.applySnapshot(
      attachSnapshot(
        { id: "proj-mix", path: repo },
        [
          {
            key: "card:claude-card",
            origin: "card:claude-card",
            title: "Claude card",
            provider: "claude",
            host: "host-1",
            request_id: "r-claude",
            run: "run-claude",
            card_state: "IDLE",
          },
          {
            key: "card:codex-card",
            origin: "card:codex-card",
            title: "Codex card",
            provider: "codex",
            host: "host-1",
            request_id: "r-codex",
            run: "run-codex",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-claude",
            origin: "card:claude-card",
            request_id: "r-claude",
            desired: "live",
            intent_pending: false,
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            card_state: "IDLE",
            host: "host-1",
            provider: "claude",
            worktree: wtClaude,
            exec_args: ["--model", "claude-sonnet-4-6"],
            attempt: { task: "t1", n: 1 },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
          },
          {
            run: "run-codex",
            origin: "card:codex-card",
            request_id: "r-codex",
            desired: "live",
            intent_pending: false,
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            card_state: "IDLE",
            host: "host-1",
            provider: "codex",
            worktree: wtCodex,
            exec_args: ["--model", "o3"],
            attempt: { task: "t1", n: 1 },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
          },
        ],
      ),
    );

    const started: Array<{ sessionId: string; providerId: string; options: SessionOptions }> = [];
    const paths = ensureHome(home);
    const serverDb = openDatabase(":memory:");
    const store = new EventStore(serverDb.db);
    const runners = new RunnerHub({ db: serverDb.db, store, mcpUpstreamUrl: () => "" });
    const services = createServices({
      db: serverDb.db,
      store,
      paths,
      settings: new SettingsStore(paths.settings),
      runner: runners.home(),
      secrets: new MemorySecretStore(),
      projectsDir: join(home, "clones"),
    });

    const loop = new AfAttachLoop(
      {
        db,
        invoker: {
          af: async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }),
          resolveStateRoot: async () => stateRoot,
        },
        runner: {
          isConnected: () => true,
          providers: () => [],
          runnerId: () => "runner-1",
          request: async (req: {
            name: string;
            sessionId?: string;
            providerId?: string;
            options?: SessionOptions;
          }) => {
            if (req.name === "runner.status") return { draining: false, sessions: [] };
            if (req.name === "session.start" && req.sessionId && req.providerId && req.options) {
              started.push({
                sessionId: req.sessionId,
                providerId: req.providerId,
                options: req.options,
              });
            }
            return {};
          },
        } as unknown as RunnerPort,
        tokens: services.mcpTokens,
        launcher: {
          sessionOptions: (s) => ({
            sessionId: s.id,
            role: s.role,
            cwd: s.cwd,
            autonomy: s.autonomy,
            planMode: Boolean(s.planMode),
            mcpServers: [],
            additionalDirectories: [],
            ...(s.afScope ? { afScope: s.afScope } : {}),
            ...(s.model ? { model: s.model } : {}),
            ...(s.effort ? { effort: s.effort } : {}),
          }),
        },
        stateRoot,
        getHostId: () => "host-1",
      },
      {
        lockedAfPath: afPath,
        isLoginShellApplied: () => false,
      },
    );

    await loop.tick();
    expect(started).toHaveLength(2);
    const claudeLaunch = started.find((s) => s.options.afScope?.run === "run-claude");
    const codexLaunch = started.find((s) => s.options.afScope?.run === "run-codex");
    expect(claudeLaunch?.providerId).toBe("claude");
    expect(codexLaunch?.providerId).toBe("codex");
    expect(claudeLaunch?.sessionId).not.toBe(codexLaunch?.sessionId);
    expect(claudeLaunch?.options.afScope?.statusFile).not.toBe(
      codexLaunch?.options.afScope?.statusFile,
    );
    expect(claudeLaunch?.options.afScope?.execArgs).toEqual(["--model", "claude-sonnet-4-6"]);
    expect(codexLaunch?.options.afScope?.execArgs).toEqual(["--model", "o3"]);
    expect(claudeLaunch?.options.cwd).toBe(wtClaude);
    expect(codexLaunch?.options.cwd).toBe(wtCodex);

    loop.stop();
    db.close();
    serverDb.close();
  });

  it("model-preset-preserves-suffix-and-rejects-ambiguous-provider-slug", async () => {
    const home = tempDir("af-suffix-home-");
    const repo = tempDir("af-suffix-repo-");
    writeFileSync(
      join(home, "presets.json"),
      JSON.stringify({
        "claude-1m": {
          provider: "claude",
          model: "claude-fix[1M]",
          effort: "high",
        },
        "cross-mismatched": {
          provider: "claude",
          model: "codex/o3",
        },
      }),
    );

    const calls: AfCall[] = [];
    const routesApp = new Hono().route(
      "/",
      afRoutes({
        af: async (call) => {
          calls.push(call);
          const reqIdx = call.argv.indexOf("--request-id");
          const origIdx = call.argv.indexOf("--origin");
          call.onLine?.(
            JSON.stringify({
              requested: call.argv[reqIdx + 1],
              origin: call.argv[origIdx + 1],
              run: "run-1m",
            }),
          );
          return { code: 0, stdout: "", stderr: "", timedOut: false };
        },
        projection: { getProjects: () => [{ id: "proj-1", path: repo }], getRun: () => null },
        hostId: "host-1",
        homeDir: home,
        testMode: true,
      }),
    );

    const validRes = await routesApp.request("/af/start", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-1",
        title: "1M suffix",
        provider: "claude-1m",
        composition: "core-stage1",
        task: "handle large file",
      }),
    });
    expect(validRes.status).toBe(200);
    expect(calls[0]?.argv).toContain("claude-fix[1M]");
    expect(calls[0]?.argv).toContain("--exec-arg");

    calls.length = 0;
    for (const badProvider of [
      "claude/o3",
      "codex/claude-sonnet-4-6",
      "unknown-preset",
      "cross-mismatched",
      "gemini",
    ]) {
      const badRes = await routesApp.request("/af/start", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          project: "proj-1",
          title: "Bad provider",
          provider: badProvider,
          composition: "core-stage1",
          task: "fail cleanly",
        }),
      });
      expect(badRes.status).toBe(400);
    }
    expect(calls).toHaveLength(0);
  });
});
