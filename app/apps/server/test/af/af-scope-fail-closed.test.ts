import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { RunnerCommandName, RunnerCommandOf } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { AfAttachLoop } from "../../src/af/attach-loop";
import { ProjectionDb } from "../../src/af/projection-db";
import {
  AfToolsError,
  isLoginShellPathApplied,
  markLoginShellPathApplied,
  resetLoginShellPathApplied,
} from "../../src/af/tools";
import { McpTokenStore } from "../../src/mcp/tokens";
import { ServiceError } from "../../src/services/errors";
import type { ProjectService } from "../../src/services/projects/project-service";
import type { RunnerPort } from "../../src/services/runner-port";
import { SessionLauncher } from "../../src/services/sessions/launcher";
import { createGithubEnv, type GithubEnv } from "../support/github-env";
import { attachSnapshot } from "./attach-loop-fixture";

const UNSUPPORTED_PROVIDERS = [
  "gemini",
  "cursor",
  "grok",
  "agy",
  "opencode",
  "generic-acp",
  "custom-cli",
] as const;

const LOCKED_PROVIDERS = ["claude", "codex"] as const;

describe("Decision 2: afScope fail-closed guard and role afPath refresh", () => {
  const localHost = "desktop-local-guard";
  let env: GithubEnv;
  let db: ProjectionDb;
  let worktreePath: string;
  let runnerCalls: Array<RunnerCommandOf<RunnerCommandName>>;
  let hostedSessionIds: Set<string>;
  let logs: string[];
  let tokens: McpTokenStore;
  let runner: RunnerPort;
  let launcher: SessionLauncher;
  let stateRoot: string;
  let prevLoginShellApplied: boolean;

  beforeEach(() => {
    prevLoginShellApplied = isLoginShellPathApplied();
    env = createGithubEnv();
    stateRoot = join(env.dir, "af-state");
    worktreePath = join(env.dir, "int-run-worktree");
    mkdirSync(stateRoot, { recursive: true });
    mkdirSync(worktreePath, { recursive: true });
    db = new ProjectionDb(join(env.dir, "projection.db"));
    runnerCalls = [];
    hostedSessionIds = new Set<string>();
    logs = [];
    tokens = new McpTokenStore(env.db.db);

    runner = {
      isConnected: () => true,
      runnerId: () => "runner-guard",
      providers: () => [
        {
          id: "claude",
          displayName: "Claude",
          capabilities: { resume: true, vendorHistory: false },
        },
        { id: "codex", displayName: "Codex", capabilities: { resume: true, vendorHistory: false } },
        {
          id: "gemini",
          displayName: "Gemini",
          capabilities: { resume: true, vendorHistory: false },
        },
        {
          id: "cursor",
          displayName: "Cursor",
          capabilities: { resume: true, vendorHistory: false },
        },
        { id: "grok", displayName: "Grok", capabilities: { resume: true, vendorHistory: false } },
        {
          id: "opencode",
          displayName: "OpenCode",
          capabilities: { resume: true, vendorHistory: false },
        },
      ],
      mcpProxyUrl: () => "http://127.0.0.1:4123/mcp",
      waitForConnection: async () => true,
      request: (async (command: RunnerCommandOf<RunnerCommandName>) => {
        runnerCalls.push(command);
        if (command.name === "runner.status") {
          return {
            draining: false,
            sessions: Array.from(hostedSessionIds).map((sessionId) => ({ sessionId })),
          };
        }
        if (command.name === "workspace.prepare") {
          return { cwd: worktreePath, branch: null, created: true, setup: [] };
        }
        if (command.name === "session.start") {
          hostedSessionIds.add(command.sessionId);
          return { resumeToken: `resume-${command.sessionId}` };
        }
        return {};
      }) as RunnerPort["request"],
    } as unknown as RunnerPort;

    launcher = new SessionLauncher({
      repo: env.repo,
      projects: {
        get: (id: string) => (id === env.githubProject.id ? env.githubProject : env.localProject),
      } as unknown as ProjectService,
      runner,
      inbox: env.inbox,
      home: env.dir,
      worktreesDir: join(env.dir, "wt"),
      orchestratorDir: join(env.dir, "orchestrator"),
      tokens,
      resolveAfStateRoot: async () => stateRoot,
      log: (message) => logs.push(message),
    });
  });

  afterEach(async () => {
    if (prevLoginShellApplied) markLoginShellPathApplied();
    else resetLoginShellPathApplied();
    db.close();
    await env.close();
  });

  function createLoop(): AfAttachLoop {
    return new AfAttachLoop(
      {
        db,
        invoker: {
          af: async () => ({ code: 0, stdout: `${localHost}\n`, stderr: "", timedOut: false }),
          resolveStateRoot: async () => stateRoot,
        },
        runner,
        tokens,
        launcher,
        repo: env.repo,
        stateRoot,
        getHostId: () => localHost,
        log: (message) => logs.push(message),
      },
      {
        lockedAfPath: "/opt/af/bin/af",
        statusDir: join(env.dir, "af-status"),
      },
    );
  }

  function applyIdleCard(opts: {
    key: string;
    run: string;
    cardProvider?: string | null;
    runProvider?: string | null;
  }): void {
    db.applySnapshot(
      attachSnapshot(
        env.githubProject,
        [
          {
            key: opts.key,
            origin: opts.key,
            title: `Card ${opts.key}`,
            provider: opts.cardProvider ?? null,
            host: localHost,
            request_id: `req-${opts.run}`,
            run: opts.run,
            card_state: "IDLE",
          },
        ],
        [
          {
            run: opts.run,
            desired: "live",
            intent_pending: false,
            origin: opts.key,
            request_id: `req-${opts.run}`,
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
            ...(opts.runProvider !== undefined ? { provider: opts.runProvider } : {}),
          },
        ],
      ),
    );
  }

  function writeExecutableAf(name: string): string {
    const afPath = join(env.dir, name);
    writeFileSync(afPath, "#!/bin/sh\nexit 0\n");
    chmodSync(afPath, 0o755);
    return afPath;
  }

  describe("AfAttachLoop fail-closed provider validation", () => {
    it.each(UNSUPPORTED_PROVIDERS)(
      "refuses scoped worker launch for unsupported provider %s without creating session or spawning worker",
      async (provider) => {
        applyIdleCard({
          key: `card:${provider}`,
          run: `run-${provider}`,
          cardProvider: provider,
          runProvider: provider,
        });

        const loop = createLoop();
        const res = await loop.tick();
        await loop.stop();

        const compositeKey = `${env.githubProject.id}:card:${provider}`;
        expect(res.attachedCardKeys).toEqual([]);
        expect(res.skippedCardKeys).toEqual([compositeKey]);
        expect(runnerCalls.filter((c) => c.name === "session.start")).toHaveLength(0);
        expect(env.repo.list()).toHaveLength(0);
        expect(
          logs.some(
            (line) =>
              line.includes(provider) &&
              line.includes("afScope") &&
              line.includes("claude") &&
              line.includes("codex"),
          ),
        ).toBe(true);
        expect(loop.getScopeRefusals()).toMatchObject([
          {
            compositeKey,
            project: env.githubProject.id,
            cardKey: `card:${provider}`,
            run: `run-${provider}`,
            provider,
            code: "unsupported",
          },
        ]);
      },
    );

    it("does not fall back to claude when run.provider is empty string and card.provider is unsupported", async () => {
      applyIdleCard({
        key: "card:empty-run-provider",
        run: "run-empty-provider",
        cardProvider: "gemini",
        runProvider: "",
      });

      const loop = createLoop();
      const res = await loop.tick();
      await loop.stop();

      expect(res.attachedCardKeys).toEqual([]);
      expect(res.skippedCardKeys).toEqual([`${env.githubProject.id}:card:empty-run-provider`]);
      expect(runnerCalls.filter((c) => c.name === "session.start")).toHaveLength(0);
      expect(env.repo.list()).toHaveLength(0);
      expect(loop.getScopeRefusals()[0]?.provider).toBe("gemini");
    });

    it("refuses unsupported cards while still attaching claude and codex cards in the same tick", async () => {
      db.applySnapshot(
        attachSnapshot(
          env.githubProject,
          [
            {
              key: "card:agy-blocked",
              origin: "card:agy-blocked",
              title: "Blocked agy",
              provider: "agy",
              host: localHost,
              request_id: "req-agy",
              run: "run-agy",
              card_state: "IDLE",
            },
            {
              key: "card:claude-ok",
              origin: "card:claude-ok",
              title: "Allowed claude",
              provider: "claude",
              host: localHost,
              request_id: "req-claude",
              run: "run-claude",
              card_state: "IDLE",
            },
            {
              key: "card:codex-ok",
              origin: "card:codex-ok",
              title: "Allowed codex",
              provider: "codex",
              host: localHost,
              request_id: "req-codex",
              run: "run-codex",
              card_state: "IDLE",
            },
          ],
          [
            {
              run: "run-agy",
              desired: "live",
              intent_pending: false,
              origin: "card:agy-blocked",
              request_id: "req-agy",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "IDLE",
              worktree: worktreePath,
              provider: "agy",
            },
            {
              run: "run-claude",
              desired: "live",
              intent_pending: false,
              origin: "card:claude-ok",
              request_id: "req-claude",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "IDLE",
              worktree: worktreePath,
              provider: "claude",
            },
            {
              run: "run-codex",
              desired: "live",
              intent_pending: false,
              origin: "card:codex-ok",
              request_id: "req-codex",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "IDLE",
              worktree: worktreePath,
              provider: "codex",
            },
          ],
        ),
      );

      const loop = createLoop();
      const res = await loop.tick();
      await loop.stop();

      expect(res.attachedCardKeys).toEqual([
        `${env.githubProject.id}:card:claude-ok`,
        `${env.githubProject.id}:card:codex-ok`,
      ]);
      expect(res.skippedCardKeys).toEqual([`${env.githubProject.id}:card:agy-blocked`]);
      const starts = runnerCalls.filter((c) => c.name === "session.start");
      expect(starts).toHaveLength(2);
      expect(starts.map((s) => s.providerId)).toEqual(["claude", "codex"]);
    });

    it("clears stale scopeRefusals when the card leaves IDLE", async () => {
      applyIdleCard({
        key: "card:cursor-refused",
        run: "run-cursor",
        cardProvider: "cursor",
        runProvider: "cursor",
      });

      const loop = createLoop();
      await loop.tick();
      expect(loop.getScopeRefusals()).toHaveLength(1);

      db.applySnapshot(attachSnapshot(env.githubProject, [], []));
      await loop.tick();
      await loop.stop();

      expect(loop.getScopeRefusals()).toEqual([]);
    });

    it("rejects fake provider fail-closed by default unless allowFakeAfScope is enabled", async () => {
      applyIdleCard({
        key: "card:fake-prod",
        run: "run-fake-prod",
        cardProvider: "fake",
        runProvider: "fake",
      });

      const loop = createLoop();
      const res = await loop.tick();
      await loop.stop();

      expect(res.attachedCardKeys).toEqual([]);
      expect(res.skippedCardKeys).toEqual([`${env.githubProject.id}:card:fake-prod`]);
      expect(runnerCalls.filter((c) => c.name === "session.start")).toHaveLength(0);
    });
  });

  describe("SessionLauncher fail-closed afScope enforcement", () => {
    it.each(UNSUPPORTED_PROVIDERS)(
      "rejects %s with afScope in sessionOptions, resume, and launch without starting a runner session",
      async (provider) => {
        const session = env.addSession({
          status: "starting",
          provider,
          afScope: {
            run: `run-${provider}`,
            task: "t1",
            attempt: 1,
            statusFile: join(env.dir, `status-${provider}.json`),
            afPath: "/opt/af/bin/af",
          },
        });

        let syncError: unknown;
        try {
          launcher.sessionOptions(session, null, stateRoot);
        } catch (error) {
          syncError = error;
        }
        expect(syncError).toBeInstanceOf(ServiceError);
        expect(syncError).toMatchObject({ status: 400, code: "unsupported" });

        await expect(launcher.resume(session)).rejects.toMatchObject({
          status: 400,
          code: "unsupported",
        });

        await launcher.launch(session.id, {
          workspace: { mode: "worktree" },
        });

        expect(runnerCalls).toHaveLength(0);
        const stored = env.repo.get(session.id);
        expect(stored.status).toBe("stopped");
        expect(stored.endedAt).not.toBeNull();
        expect(logs.some((line) => line.includes(provider) && line.includes("afScope"))).toBe(true);
      },
    );

    it("rejects fake provider with afScope by default unless allowFakeAfScope is enabled", async () => {
      const session = env.addSession({
        status: "idle",
        provider: "fake",
        afScope: {
          run: "run-fake-default-denied",
          task: "t1",
          attempt: 1,
          statusFile: join(env.dir, "status-fake.json"),
        },
      });

      expect(() => launcher.sessionOptions(session, null, stateRoot)).toThrow(ServiceError);
      await expect(launcher.resume(session)).rejects.toMatchObject({ code: "unsupported" });
      expect(runnerCalls).toHaveLength(0);

      const allowedLauncher = new SessionLauncher({
        repo: env.repo,
        projects: {
          get: (id: string) => (id === env.githubProject.id ? env.githubProject : env.localProject),
        } as unknown as ProjectService,
        runner,
        inbox: env.inbox,
        home: env.dir,
        worktreesDir: join(env.dir, "wt"),
        orchestratorDir: join(env.dir, "orchestrator"),
        tokens,
        resolveAfStateRoot: async () => stateRoot,
        allowFakeAfScope: true,
        log: (message) => logs.push(message),
      });
      const opts = allowedLauncher.sessionOptions(session, null, stateRoot);
      expect(opts.afScope?.run).toBe("run-fake-default-denied");
    });

    it.each(["gemini", "cursor", "grok", "opencode"] as const)(
      "allows unscoped sessions (without afScope) for %s",
      (provider) => {
        const session = env.addSession({
          status: "idle",
          provider,
          afScope: undefined,
          af_run: undefined,
        });

        const opts = launcher.sessionOptions(session, null, stateRoot);
        expect(opts.afScope).toBeUndefined();
      },
    );

    it.each(LOCKED_PROVIDERS)(
      "allows %s with afScope and preserves afScope and AGENT_FLOW_STATE_ROOT",
      async (provider) => {
        const session = env.addSession({
          status: "idle",
          provider,
          afScope: {
            run: `run-${provider}-ok`,
            task: "t1",
            attempt: 1,
            statusFile: join(env.dir, `status-${provider}-ok.json`),
            afPath: "/opt/af/bin/af",
          },
        });

        const opts = launcher.sessionOptions(session, null, stateRoot);
        expect(opts.afScope?.run).toBe(`run-${provider}-ok`);
        expect(opts.env?.AGENT_FLOW_STATE_ROOT).toBe(stateRoot);

        await launcher.resume(session);
        const startCmd = runnerCalls.find((c) => c.name === "session.start");
        expect(startCmd).toMatchObject({
          name: "session.start",
          sessionId: session.id,
          providerId: provider,
        });
      },
    );
  });

  describe("SessionLauncher role afScope.afPath refresh from tools.lock.json", () => {
    it.each([
      ["orchestrator", "claude"],
      ["pm", "codex"],
    ] as const)(
      "heals stale persisted afScope.afPath on %s (%s) role sessions from tools.lock.json",
      async (role, provider) => {
        const newAfPath = writeExecutableAf(`af-upgraded-${role}`);
        writeFileSync(
          join(stateRoot, "tools.lock.json"),
          JSON.stringify({
            schema: 1,
            af: { path: newAfPath, version: "2.0.0" },
          }),
        );
        markLoginShellPathApplied();

        const roleSession = env.addSession({
          role,
          projectId: role === "pm" ? env.githubProject.id : null,
          status: "idle",
          provider,
          afScope: {
            role,
            project: role === "pm" ? env.githubProject.id : "global",
            statusFile: join(env.dir, `role-${role}.json`),
            afPath: "/stale/old-version/bin/af",
          },
        });

        const directOpts = launcher.sessionOptions(roleSession, null, stateRoot);
        expect(directOpts.afScope?.afPath).toBe(newAfPath);
        expect(directOpts.env?.AGENT_FLOW_STATE_ROOT).toBe(stateRoot);

        await launcher.resume(roleSession);
        const startCmd = runnerCalls.find((c) => c.name === "session.start");
        expect(startCmd).toBeDefined();
        if (startCmd && startCmd.name === "session.start") {
          expect(startCmd.options.afScope?.afPath).toBe(newAfPath);
          expect(startCmd.options.env?.AGENT_FLOW_STATE_ROOT).toBe(stateRoot);
        }
      },
    );

    it("does not overwrite pinned afScope.afPath on worker agent sessions", () => {
      const newAfPath = writeExecutableAf("af-upgraded-worker");
      writeFileSync(
        join(stateRoot, "tools.lock.json"),
        JSON.stringify({
          schema: 1,
          af: { path: newAfPath, version: "2.0.0" },
        }),
      );
      markLoginShellPathApplied();

      const workerSession = env.addSession({
        role: "agent",
        status: "idle",
        provider: "claude",
        afScope: {
          run: "run-pinned",
          task: "t1",
          attempt: 1,
          statusFile: join(env.dir, "worker-pinned.json"),
          afPath: "/pinned/run/bin/af",
        },
      });

      const opts = launcher.sessionOptions(workerSession, null, stateRoot);
      expect(opts.afScope?.afPath).toBe("/pinned/run/bin/af");
    });

    it("gracefully keeps existing afScope.afPath when tools.lock.json is missing or login-shell PATH is unapplied", () => {
      const roleSession = env.addSession({
        role: "orchestrator",
        projectId: null,
        status: "idle",
        provider: "claude",
        afScope: {
          role: "orchestrator",
          project: "global",
          statusFile: join(env.dir, "role-missing-lock.json"),
          afPath: "/existing/af",
        },
      });

      markLoginShellPathApplied();
      expect(launcher.sessionOptions(roleSession, null, stateRoot).afScope?.afPath).toBe(
        "/existing/af",
      );

      const newAfPath = writeExecutableAf("af-unapplied-shell");
      writeFileSync(
        join(stateRoot, "tools.lock.json"),
        JSON.stringify({
          schema: 1,
          af: { path: newAfPath, version: "2.0.0" },
        }),
      );
      resetLoginShellPathApplied();
      const opts = launcher.sessionOptions(roleSession, null, stateRoot);
      expect(opts.afScope?.afPath).toBe(process.platform === "darwin" ? "/existing/af" : newAfPath);
    });

    it("fails closed when tools.lock.json is corrupted for a role session", async () => {
      writeFileSync(join(stateRoot, "tools.lock.json"), "{invalid-json");
      markLoginShellPathApplied();

      const roleSession = env.addSession({
        role: "pm",
        status: "idle",
        provider: "claude",
        afScope: {
          role: "pm",
          project: env.githubProject.id,
          statusFile: join(env.dir, "role-corrupt-lock.json"),
          afPath: "/stale/af",
        },
      });

      expect(() => launcher.sessionOptions(roleSession, null, stateRoot)).toThrow(AfToolsError);
      await expect(launcher.resume(roleSession)).rejects.toMatchObject({
        code: "tools_lock_invalid",
      });
      expect(runnerCalls).toHaveLength(0);
    });
  });
});
