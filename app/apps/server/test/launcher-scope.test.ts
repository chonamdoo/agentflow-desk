import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { RunnerCommandName, RunnerCommandOf } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { McpTokenStore } from "../src/mcp/tokens";
import { RunnerCommandError } from "../src/runner/client";
import type { ProjectService } from "../src/services/projects/project-service";
import type { RunnerPort } from "../src/services/runner-port";
import { planRetry } from "../src/services/sessions/auto-retry";
import { ChecksLoop } from "../src/services/sessions/checks-loop";
import { SessionLauncher } from "../src/services/sessions/launcher";
import { createGithubEnv, type GithubEnv } from "./support/github-env";

describe("SessionLauncher afScope and auxiliary process controls", () => {
  let env: GithubEnv;
  let calls: Array<RunnerCommandOf<RunnerCommandName>>;
  let launcher: SessionLauncher;

  beforeEach(() => {
    env = createGithubEnv();
    calls = [];
    const runner = {
      isConnected: () => true,
      runnerId: () => "r1",
      providers: () => [
        { id: "codex", displayName: "Codex", capabilities: { vendorHistory: false } },
        { id: "claude", displayName: "Claude", capabilities: { vendorHistory: false } },
      ],
      mcpProxyUrl: () => null,
      waitForConnection: async () => true,
      request: (async (command: RunnerCommandOf<RunnerCommandName>) => {
        calls.push(command);
        if (command.name === "workspace.prepare") {
          return { cwd: join(env.dir, "wt", "prepared"), branch: null, created: true, setup: [] };
        }
        return { resumeToken: null };
      }) as RunnerPort["request"],
    } as unknown as RunnerPort;

    const projects = {
      get: (id: string) => (id === env.githubProject.id ? env.githubProject : env.localProject),
    } as unknown as ProjectService;

    launcher = new SessionLauncher({
      repo: env.repo,
      projects,
      runner,
      inbox: env.inbox,
      home: env.dir,
      worktreesDir: join(env.dir, "wt"),
      orchestratorDir: join(env.dir, "orchestrator"),
      tokens: { mint: () => "token" } as unknown as McpTokenStore,
      resolveAfStateRoot: async () => env.dir,
    });
  });

  afterEach(() => env.close());

  it("refused is not failure or retry when error is scope_refused", () => {
    const statusFile = join(env.dir, "scope-status.json");
    const session = env.addSession({
      status: "starting",
      afScope: { run: "r-refused-1", task: "t1", attempt: 1, statusFile },
    });

    launcher.fail(
      session.id,
      "start",
      new RunnerCommandError("scope_refused", "Execution refused"),
    );

    const updated = env.repo.get(session.id);
    expect(updated.status).toBe("stopped");
    expect(updated.status).not.toBe("failed");

    const inboxItems = env.inbox.list({ sessionId: session.id });
    expect(inboxItems.filter((i) => i.kind === "run_failed")).toHaveLength(0);

    const retryDecision = planRetry(
      updated,
      [
        {
          id: "t1",
          threadId: "t-root",
          sessionId: session.id,
          status: "failed",
          startedAt: new Date().toISOString(),
          completedAt: null,
          error: { message: "refused", kind: "transient", retryable: true },
          usage: null,
        },
      ],
      { enabled: true, delaysMs: [1000], usageMarginMs: 1000 },
    );
    expect(retryDecision.action).toBe("none");
  });

  it("refused is not failure when status file records refused", () => {
    const statusFile = join(env.dir, "status-refused.json");
    writeFileSync(statusFile, JSON.stringify({ scope: "refused", code: "busy" }));
    const session = env.addSession({
      status: "starting",
      afScope: { run: "r-busy-1", task: "t1", attempt: 1, statusFile },
    });

    launcher.fail(session.id, "start", new Error("worker terminated immediately"));

    const updated = env.repo.get(session.id);
    expect(updated.status).toBe("stopped");
    expect(updated.status).not.toBe("failed");
    expect(env.inbox.list({ sessionId: session.id })).toHaveLength(0);
  });

  it("disable proof: non-af session failure marks failed and creates run_failed inbox item", () => {
    const normal = env.addSession({
      status: "starting",
      afScope: undefined,
      af_run: undefined,
    });

    launcher.fail(normal.id, "start", new RunnerCommandError("start_failed", "Process crash"));

    const updated = env.repo.get(normal.id);
    expect(updated.status).toBe("failed");
    const runFailedItems = env.inbox
      .list({ sessionId: normal.id })
      .filter((i) => i.kind === "run_failed");
    expect(runFailedItems).toHaveLength(1);
  });

  it("uses requested provider", async () => {
    const codexSession = env.addSession({
      status: "idle",
      provider: "codex",
      afScope: { run: "r1", task: "t1", attempt: 1, statusFile: join(env.dir, "status.json") },
    });
    const codexOpts = launcher.sessionOptions(codexSession);
    expect(codexOpts.afScope).toBeDefined();
    expect(codexOpts.afScope?.run).toBe("r1");

    await launcher.resume(codexSession);
    expect(calls).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          name: "session.start",
          sessionId: codexSession.id,
          providerId: "codex",
          options: expect.objectContaining({ env: { AGENT_FLOW_STATE_ROOT: env.dir } }),
        }),
      ]),
    );

    const claudeSession = env.addSession({
      status: "idle",
      provider: "claude",
      afScope: { run: "r2", task: "t2", attempt: 2, statusFile: join(env.dir, "status.json") },
    });
    const claudeOpts = launcher.sessionOptions(claudeSession);
    expect(claudeOpts.afScope).toBeDefined();
    expect(claudeOpts.afScope?.run).toBe("r2");

    await launcher.resume(claudeSession);
    expect(calls).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          name: "session.start",
          sessionId: claudeSession.id,
          providerId: "claude",
          options: expect.objectContaining({ env: { AGENT_FLOW_STATE_ROOT: env.dir } }),
        }),
      ]),
    );
  });

  it("no aux process after exit: an af session's workspace prepare carries no setup scripts", async () => {
    const af = env.addSession({
      status: "starting",
      projectId: env.githubProject.id,
      afScope: { run: "r-prep", task: "t1", attempt: 1, statusFile: join(env.dir, "s.json") },
    });
    const regular = env.addSession({ status: "starting", projectId: env.githubProject.id });

    for (const session of [af, regular]) {
      await launcher.launch(session.id, {
        workspace: { mode: "worktree", setupCommands: ["echo setup"] },
      });
    }

    const prepares = calls.filter((c) => c.name === "workspace.prepare");
    const forAf = prepares.find((c) => c.sessionId === af.id);
    const forRegular = prepares.find((c) => c.sessionId === regular.id);
    expect(forAf).toMatchObject({ setupCommands: [], runProjectSetup: false });
    expect(forRegular).toMatchObject({ setupCommands: ["echo setup"] });
    expect(forRegular).not.toHaveProperty("runProjectSetup");
  });

  it("no aux process after exit: an af session's restoreWorktree carries no setup scripts", async () => {
    const af = env.addSession({
      status: "stopped",
      projectId: env.githubProject.id,
      worktreePath: join(env.dir, "wt", "prepared-af"),
      worktreeRemovedAt: new Date().toISOString(),
      af_run: "r-restore",
    });
    const regular = env.addSession({
      status: "stopped",
      projectId: env.githubProject.id,
      worktreePath: join(env.dir, "wt", "prepared-reg"),
      worktreeRemovedAt: new Date().toISOString(),
    });

    await launcher.restoreWorktree(af);
    await launcher.restoreWorktree(regular);

    const prepares = calls.filter((c) => c.name === "workspace.prepare");
    const forAf = prepares.find((c) => c.sessionId === af.id);
    const forRegular = prepares.find((c) => c.sessionId === regular.id);
    expect(forAf).toMatchObject({ setupCommands: [], runProjectSetup: false });
    expect(forRegular).toMatchObject({ setupCommands: [] });
    expect(forRegular).not.toHaveProperty("runProjectSetup");
  });

  it("non-af ECONNREFUSED still fails and creates run_failed inbox item", () => {
    const normal = env.addSession({
      status: "starting",
      afScope: undefined,
      af_run: undefined,
    });

    launcher.fail(normal.id, "start", new Error("connect ECONNREFUSED 127.0.0.1:8080"));

    const updated = env.repo.get(normal.id);
    expect(updated.status).toBe("failed");
    const runFailedItems = env.inbox
      .list({ sessionId: normal.id })
      .filter((i) => i.kind === "run_failed");
    expect(runFailedItems).toHaveLength(1);
  });

  it("no aux process after exit: checks loop is off for af session", async () => {
    let checkExecuted = false;
    const runnerWithChecks = {
      isConnected: () => true,
      request: (async (cmd: RunnerCommandOf<RunnerCommandName>) => {
        if (cmd.name === "check.run") checkExecuted = true;
        return { exitCode: 0, output: "ok", timedOut: false, cancelled: false, truncated: false };
      }) as RunnerPort["request"],
    } as unknown as RunnerPort;

    const checksLoop = new ChecksLoop({
      db: env.db.db,
      store: env.store,
      repo: env.repo,
      runnerOf: () => runnerWithChecks,
      project: () => undefined,
      send: async () => {},
      hasPendingMessage: () => false,
    });

    const afSession = env.addSession({
      status: "idle",
      rootThreadId: "t-root",
      af_run: "run-af-check",
      checks: {
        commands: [{ command: "echo test", timeoutSec: 10 }],
        untilPass: true,
        maxRounds: 3,
      },
    });

    await (
      checksLoop as unknown as {
        afterTurn: (sessionId: string, event: unknown) => Promise<void>;
      }
    ).afterTurn(afSession.id, {
      type: "turn.completed",
      threadId: "t-root",
      turnId: "u1",
    });
    expect(checkExecuted).toBe(false);
  });

  it("disable proof: checks loop runs for regular sessions", async () => {
    let checkCalled = false;
    const runnerWithChecks = {
      isConnected: () => true,
      request: (async (cmd: RunnerCommandOf<RunnerCommandName>) => {
        if (cmd.name === "check.run") checkCalled = true;
        return { exitCode: 0, output: "ok", timedOut: false, cancelled: false, truncated: false };
      }) as RunnerPort["request"],
    } as unknown as RunnerPort;

    const checksLoop = new ChecksLoop({
      db: env.db.db,
      store: env.store,
      repo: env.repo,
      runnerOf: () => runnerWithChecks,
      project: () => undefined,
      send: async () => {},
      hasPendingMessage: () => false,
    });

    const regularSession = env.addSession({
      status: "idle",
      rootThreadId: "t-root",
      af_run: undefined,
      afScope: undefined,
      checks: {
        commands: [{ command: "echo test", timeoutSec: 10 }],
        untilPass: true,
        maxRounds: 3,
      },
    });

    await (
      checksLoop as unknown as {
        afterTurn: (sessionId: string, event: unknown) => Promise<void>;
      }
    ).afterTurn(regularSession.id, {
      type: "turn.completed",
      threadId: "t-root",
      turnId: "u1",
    });
    expect(checkCalled).toBe(true);
  });
});
