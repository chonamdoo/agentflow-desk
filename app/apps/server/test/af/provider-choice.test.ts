import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { SessionOptions } from "@codeden/contracts";
import { wrapperScript } from "@codeden/providers";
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
  writeFileSync(
    afPath,
    '#!/bin/sh\nif [ "$1" = "scope" ] && [ "$2" = "exec" ]; then\n  shift 2\n  while [ "$#" -gt 0 ]; do\n    if [ "$1" = "--" ]; then shift; exec "$@"; fi\n    shift\n  done\nfi\n',
  );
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

describe("M2 C17 presets, provider choice, and isolation", () => {
  it("preset resolves to provider and exec args", async () => {
    const home = tempDir("af-presets-home-");
    const repo = tempDir("af-presets-repo-");
    const wtFast = tempDir("af-presets-wt-fast-");
    const wtDeep = tempDir("af-presets-wt-deep-");
    const { stateRoot, afPath } = makeFakeAfBin(home);

    const fakeClaude = join(home, "fake-claude");
    const fakeArgvLog = join(home, "provider-argv.jsonl");
    writeFileSync(
      fakeClaude,
      `#!/bin/sh\nnode -e 'require("fs").appendFileSync(process.env.LOG_PATH, JSON.stringify({ role: process.env.CALLER_ROLE, argv: process.argv.slice(1) }) + "\\n")' -- "$@"\n`,
    );
    chmodSync(fakeClaude, 0o755);

    const presetsPath = join(home, "presets.json");
    writeFileSync(
      presetsPath,
      JSON.stringify({
        "claude-fast": {
          provider: "claude",
          model: "claude-haiku-4-5",
          effort: "low",
          autonomy: "supervised",
        },
        "claude-deep": {
          provider: "claude",
          model: "claude-opus-4-6",
          effort: "high",
          autonomy: "auto",
        },
      }),
    );

    const startCalls: AfCall[] = [];
    const routesApp = new Hono().route(
      "/",
      afRoutes({
        af: async (call) => {
          startCalls.push(call);
          const reqIdx = call.argv.indexOf("--request-id");
          const origIdx = call.argv.indexOf("--origin");
          const reqId = call.argv[reqIdx + 1] ?? "";
          const origin = call.argv[origIdx + 1] ?? "card:1";
          call.onLine?.(
            JSON.stringify({ requested: reqId, origin, run: `run-${startCalls.length}` }),
          );
          return { code: 0, stdout: "", stderr: "", timedOut: false };
        },
        projection: { getProjects: () => [{ id: "proj-1", path: repo }], getRun: () => null },
        hostId: "host-1",
        homeDir: home,
        testMode: true,
      }),
    );

    const resFast = await routesApp.request("/af/start", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-1",
        card: "c-fast",
        request_id: "11111111-1111-4111-8111-111111111111",
        title: "Fast work",
        provider: "claude-fast",
        composition: "core-stage1",
        task: "do fast",
      }),
    });
    expect(resFast.status).toBe(200);

    const resDeep = await routesApp.request("/af/start", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-1",
        card: "c-deep",
        request_id: "22222222-2222-4222-8222-222222222222",
        title: "Deep work",
        provider: "claude-deep",
        composition: "core-stage1",
        task: "do deep",
      }),
    });
    expect(resDeep.status).toBe(200);

    const extractExecArgs = (argv: string[]) => {
      const out: string[] = [];
      for (let i = 0; i < argv.length; i += 1) {
        if (argv[i] === "--exec-arg" && i + 1 < argv.length) {
          out.push(argv[i + 1] ?? "");
          i += 1;
        }
      }
      return out;
    };

    const fastProvider = startCalls[0]?.argv[startCalls[0].argv.indexOf("--provider") + 1];
    const deepProvider = startCalls[1]?.argv[startCalls[1].argv.indexOf("--provider") + 1];
    const fastExecArgs = extractExecArgs(startCalls[0]?.argv ?? []);
    const deepExecArgs = extractExecArgs(startCalls[1]?.argv ?? []);

    expect(fastProvider).toBe("claude");
    expect(deepProvider).toBe("claude");
    expect(fastExecArgs).not.toEqual(deepExecArgs);
    expect(fastExecArgs).toContain("claude-haiku-4-5");
    expect(deepExecArgs).toContain("claude-opus-4-6");

    writeFileSync(
      presetsPath,
      JSON.stringify({
        "claude-fast": { provider: "codex", model: "o3" },
      }),
    );

    const dbPath = projectionDbPath(home);
    rmSync(dbPath, { force: true });
    const db = new ProjectionDb(dbPath);
    db.applySnapshot(
      attachSnapshot(
        { id: "proj-1", path: repo },
        [
          {
            key: "card:c-fast",
            origin: "card:c-fast",
            title: "Fast work",
            provider: "claude",
            host: "host-1",
            request_id: "11111111-1111-4111-8111-111111111111",
            run: "run-fast",
            card_state: "IDLE",
            exec_args: fastExecArgs,
          },
          {
            key: "card:c-deep",
            origin: "card:c-deep",
            title: "Deep work",
            provider: "claude",
            host: "host-1",
            request_id: "22222222-2222-4222-8222-222222222222",
            run: "run-deep",
            card_state: "IDLE",
            exec_args: deepExecArgs,
          },
        ],
        [
          {
            run: "run-fast",
            origin: "card:c-fast",
            request_id: "11111111-1111-4111-8111-111111111111",
            desired: "live",
            intent_pending: false,
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            card_state: "IDLE",
            host: "host-1",
            provider: "claude",
            worktree: wtFast,
            exec_args: fastExecArgs,
            attempt: { task: "t1", n: 1 },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
          },
          {
            run: "run-deep",
            origin: "card:c-deep",
            request_id: "22222222-2222-4222-8222-222222222222",
            desired: "live",
            intent_pending: false,
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            card_state: "IDLE",
            host: "host-1",
            provider: "claude",
            worktree: wtDeep,
            exec_args: deepExecArgs,
            attempt: { task: "t1", n: 1 },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
          },
        ],
      ),
    );

    const startedSessions: Array<{ providerId: string; options: SessionOptions }> = [];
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

    const attachLoop = new AfAttachLoop(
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
          request: async (req: { name: string; providerId?: string; options?: SessionOptions }) => {
            if (req.name === "runner.status") return { draining: false, sessions: [] };
            if (req.name === "session.start" && req.providerId && req.options) {
              startedSessions.push({ providerId: req.providerId, options: req.options });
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

    await attachLoop.tick();
    expect(startedSessions).toHaveLength(2);
    const fastAttach = startedSessions.find((s) => s.options.afScope?.run === "run-fast");
    const deepAttach = startedSessions.find((s) => s.options.afScope?.run === "run-deep");
    expect(fastAttach?.providerId).toBe("claude");
    expect(deepAttach?.providerId).toBe("claude");
    expect(fastAttach?.options.afScope?.execArgs).toEqual(fastExecArgs);
    expect(deepAttach?.options.afScope?.execArgs).toEqual(deepExecArgs);

    if (!fastAttach?.options.afScope || !deepAttach?.options.afScope) {
      throw new Error("Expected both fast and deep afScope launches");
    }
    for (const [label, scope] of [
      ["fast", fastAttach.options.afScope],
      ["deep", deepAttach.options.afScope],
    ] as const) {
      const wrapFile = join(home, `wrap-${label}.sh`);
      writeFileSync(wrapFile, wrapperScript(scope, fakeClaude, afPath), { mode: 0o755 });
      chmodSync(wrapFile, 0o755);
      spawnSync(wrapFile, [], {
        env: { ...process.env, LOG_PATH: fakeArgvLog, CALLER_ROLE: `desk-${label}` },
      });
      execFileSync(
        afPath,
        ["scope", "exec", "--run", scope.run ?? "", "--", fakeClaude, ...(scope.execArgs ?? [])],
        {
          env: { ...process.env, LOG_PATH: fakeArgvLog, CALLER_ROLE: `af-work-${label}` },
        },
      );
    }

    const invocations = readFileSync(fakeArgvLog, "utf8")
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line) as { role: string; argv: string[] });
    const argvByRole = Object.fromEntries(invocations.map((row) => [row.role, row.argv]));
    expect(argvByRole["desk-fast"]).toEqual(argvByRole["af-work-fast"]);
    expect(argvByRole["desk-deep"]).toEqual(argvByRole["af-work-deep"]);
    expect(argvByRole["desk-fast"]).not.toEqual(argvByRole["desk-deep"]);

    attachLoop.stop();
    db.close();
    serverDb.close();
  });
});
