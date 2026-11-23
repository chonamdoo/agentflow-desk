import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AfStateSchema, type RunnerCommandName, type RunnerCommandOf } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { buildAfState } from "../../src/af/af-state";
import { AfAttachLoop, getAttachFailedInboxItems } from "../../src/af/attach-loop";
import type { AfInvoker } from "../../src/af/invoke";
import { AfProgressLoop, getWaitDeadlineInboxItems } from "../../src/af/progress-loop";
import { ProjectionDb } from "../../src/af/projection-db";
import type { AfCall } from "../../src/af/routes-table";
import { McpTokenStore } from "../../src/mcp/tokens";
import type { ProjectService } from "../../src/services/projects/project-service";
import type { RunnerPort } from "../../src/services/runner-port";
import { SessionLauncher } from "../../src/services/sessions/launcher";
import { type AfPmHarness, makeRunRow, startAfPmHarness } from "../pm/pm-test-harness";
import { createGithubEnv } from "../support/github-env";
import { waitUntil } from "../support/harness";
import { removeTree } from "../support/remove-tree";
import { admitWorker, attachSnapshot } from "./attach-loop-fixture";

describe("M2 C20 state projection and M2-9 B-off safety matrix", () => {
  const harnesses: AfPmHarness[] = [];
  const tempDirs: string[] = [];

  afterEach(async () => {
    delete process.env.AFDESK_B_OFF;
    while (harnesses.length > 0) {
      await harnesses.pop()?.close();
    }
    while (tempDirs.length > 0) {
      const dir = tempDirs.pop();
      if (dir) await removeTree(dir);
    }
  });

  it("exposes prs[], capacity (including unlimited 0), and presets[] in buildAfState and /api/af/state", async () => {
    const h = await startAfPmHarness();
    harnesses.push(h);

    writeFileSync(
      join(h.server.services.paths.home, "presets.json"),
      JSON.stringify({
        "claude-deep": {
          provider: "claude",
          model: "claude-opus-4-6",
          effort: "high",
          autonomy: "supervised",
        },
        "codex-fast": {
          provider: "codex",
          model: "gpt-5.4-mini",
          effort: "low",
        },
      }),
    );

    const expectedSha = "1234567890abcdef1234567890abcdef12345678";
    await h.setBoard({
      ...h.board,
      projects: [
        {
          id: h.afProjectId,
          path: h.repo,
          board: {
            runs: [
              makeRunRow({
                run: "run-pr-1",
                origin: "card:c-pr-1",
                title: "Open PR run",
                card_state: "PR_OPEN",
                desired: "live",
                worktree: h.repo,
              }),
            ],
            cards: [
              {
                key: "card:c-pr-1",
                origin: "card:c-pr-1",
                title: "Open PR run",
                provider: "claude",
                host: "test-host",
                request_id: "req-pr-1",
                run: "run-pr-1",
                card_state: "PR_OPEN",
              },
            ],
            requests: [],
            prs: [
              {
                run: "run-pr-1",
                sha: expectedSha,
                url: "https://github.com/org/repo/pull/77",
                merged: false,
              },
            ],
            capacity: { max_live_runs: 0, counted: 1 },
            roles: [],
          },
        },
      ],
    });

    const res = await h.api("GET", "/af/state");
    expect(res.status).toBe(200);
    const parsed = AfStateSchema.parse(res.body);
    expect(parsed.presets).toEqual([
      {
        name: "claude-deep",
        provider: "claude",
        model: "claude-opus-4-6",
        effort: "high",
        autonomy: "supervised",
      },
      {
        name: "codex-fast",
        provider: "codex",
        model: "gpt-5.4-mini",
        effort: "low",
      },
    ]);
    const proj = parsed.projects.find((p) => p.id === h.afProjectId);
    expect(proj?.capacity).toEqual({ max_live_runs: 0, counted: 1 });
    expect(proj?.prs).toEqual([
      {
        run: "run-pr-1",
        sha: expectedSha,
        url: "https://github.com/org/repo/pull/77",
        merged: false,
      },
    ]);

    const direct = buildAfState(
      h.server.services.afRuntime?.projectionDb,
      h.stateRoot,
      undefined,
      undefined,
      undefined,
      undefined,
      h.server.services.paths.home,
    );
    expect(direct.presets?.map((p) => p.name)).toEqual(["claude-deep", "codex-fast"]);
  });

  it("M2-9 B-off: disables PM turn cap and attach backoff while keeping X19(PM), X21(PM), provenance, M2-3, and M2-5 A-class guards enforced", async () => {
    process.env.AFDESK_B_OFF = "1";
    const h = await startAfPmHarness();
    harnesses.push(h);

    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    await waitUntil(() => h.server.services.sessionRepo.get(pm.id).status !== "starting");

    const listedPmTools = h.server.services.tools.list("pm").map((t) => t.name);
    for (const forbidden of ["stop_session", "abort", "approve", "merge", "decide"]) {
      expect(listedPmTools).not.toContain(forbidden);
    }

    for (let i = 0; i < 4; i += 1) {
      const wake = await h.server.services.orchestration.wakeRole("pm", h.projectId, {
        kind: "user_message",
        provenance: "user",
        userTurnId: "ut-b-off-1",
        input: { text: `User turn ${i + 1}`, attachments: [] },
      });
      expect(wake.status).not.toBe("capped");
    }

    await h.setBoard({
      ...h.board,
      projects: [
        {
          id: h.afProjectId,
          path: h.repo,
          board: {
            runs: [
              makeRunRow({
                run: "run-cancelled-boff",
                origin: "card:c-cancelled-boff",
                title: "Cancelled card",
                provider: "claude",
                card_state: "CANCELLED",
                desired: "aborted",
                worktree: h.repo,
              }),
            ],
            cards: [
              {
                key: "card:c-cancelled-boff",
                origin: "card:c-cancelled-boff",
                title: "Cancelled card",
                provider: "claude",
                host: "test-host",
                request_id: "req-cancelled",
                run: "run-cancelled-boff",
                card_state: "CANCELLED",
              },
            ],
            requests: [
              {
                request_id: "req-cancelled",
                origin: "card:c-cancelled-boff",
                run: "run-cancelled-boff",
                title: "Cancelled card",
                provider: "claude",
                state: "cancelled",
                cleanup: { pending: [], recovery: [] },
              },
            ],
            prs: [],
            capacity: { max_live_runs: 0, counted: 0 },
            roles: [],
          },
        },
      ],
    });

    const cancelledWorkerId = "worker-cancelled-boff";
    h.server.services.sessionRepo.create(
      {
        id: cancelledWorkerId,
        projectId: h.projectId,
        role: "agent",
        parentSessionId: null,
        startedBy: { kind: "pm", id: pm.id },
        purpose: "Cancelled worker",
        workKey: "card:c-cancelled-boff",
        scope: { projectId: h.projectId },
        progress: null,
        title: "Cancelled card",
        provider: "fake",
        model: null,
        effort: null,
        autonomy: "full",
        planMode: false,
        checks: null,
        status: "idle",
        cwd: h.repo,
        worktreePath: h.repo,
        branch: null,
        baseBranch: null,
        issue: null,
        pr: null,
        resumeToken: null,
        runnerId: null,
        automationRunId: null,
        rootThreadId: null,
        createdAt: new Date().toISOString(),
        updatedAt: new Date().toISOString(),
        endedAt: null,
        af_run: "run-cancelled-boff",
      },
      { workspaceMode: "worktree", workspaceFallback: null, forced: null, queuedBehind: [] },
    );

    const msgCancelled = await h.callTool(
      "pm",
      "message_session",
      { sessionId: cancelledWorkerId, text: "Revive please" },
      pm.id,
    );
    expect(msgCancelled.isError).toBe(true);
    expect(msgCancelled.text).toMatch(/409|cancelled|aborted|not live/i);

    await h.server.services.orchestration.wakeRole("pm", h.projectId, {
      kind: "user_message",
      provenance: "user",
      input: { text: "Try to revive c-cancelled-boff", attachments: [] },
    });
    await waitUntil(() => h.server.services.orchestration.canPmStartCard(pm.id).ok);

    const startCalls: AfCall[] = [];
    h.setResponder((call) => {
      if (call.argv[0] === "start") {
        startCalls.push(call);
        return { code: 2, stdout: "", stderr: "on_hold\n", timedOut: false };
      }
      if (call.argv[0] === "merge") {
        startCalls.push(call);
        return { code: 0, stdout: '{"merged":true}\n', stderr: "", timedOut: false };
      }
      return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
    });

    const reviveAttempt = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Revive cancelled card",
        purpose: "Revive",
        card: "c-cancelled-boff",
        origin: "card:c-cancelled-boff",
        composition: "core-stage1",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(reviveAttempt.text)).toMatchObject({ status: "needs_human" });
    expect(startCalls).toHaveLength(0);

    const holdAttempt = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Start during hold",
        purpose: "Hold test",
        card: "c-fresh-hold",
        composition: "core-stage1",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(holdAttempt.text)).toMatchObject({
      status: "needs_human",
      reason: "af_refused",
      code: 2,
      message: "on_hold",
    });
    expect(startCalls).toHaveLength(1);
    expect(startCalls[0]?.argv[0]).toBe("start");
    expect(startCalls[0]?.human).toBe(false);

    await waitUntil(() => h.server.services.sessionRepo.get(pm.id).status === "idle");
    await h.server.services.orchestration.wakeRole("pm", h.projectId, {
      kind: "notice_wake",
      provenance: "ledger",
      input: { text: "Card state changed", attachments: [] },
      whenBusy: "queue",
      from: "codeden",
    });
    await waitUntil(() => !h.server.services.orchestration.canPmStartCard(pm.id).ok);
    const ledgerStartCountBefore = startCalls.length;
    const provenanceAttempt = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Autonomous start on ledger wake",
        purpose: "Provenance test",
        card: "c-ledger-wake",
        composition: "core-stage1",
        provider: "claude",
      },
      pm.id,
    );
    expect(JSON.parse(provenanceAttempt.text)).toMatchObject({ status: "needs_human" });
    expect(startCalls).toHaveLength(ledgerStartCountBefore);

    const missingExpectRes = await h.api("POST", "/af/merge", {
      project: h.afProjectId,
      run: "run-pr-boff",
    });
    expect(missingExpectRes.status).toBe(400);

    const sha = "fedcba9876543210fedcba9876543210fedcba98";
    const mergeRes = await h.api("POST", "/af/merge", {
      project: h.afProjectId,
      run: "run-pr-boff",
      expect: sha,
    });
    expect(mergeRes.status).toBe(200);
    const mergeCall = startCalls.at(-1);
    expect(mergeCall?.argv).toEqual(["merge", "--run", "run-pr-boff", "--expect", sha]);
    expect(mergeCall?.human).toBe(true);

    const env = createGithubEnv();
    const dir = mkdtempSync(join(tmpdir(), "af-c20-boff-attach-"));
    tempDirs.push(dir);
    const wt = join(dir, "wt");
    mkdirSync(wt, { recursive: true });
    const db = new ProjectionDb(join(dir, "projection.db"));
    try {
      db.applySnapshot(
        attachSnapshot(
          env.githubProject,
          [
            {
              key: "card:c-boff",
              origin: "card:c-boff",
              title: "B-off worker",
              provider: "claude",
              host: "host-boff",
              request_id: "req-boff",
              run: "run-boff",
              card_state: "IDLE",
            },
          ],
          [
            makeRunRow({
              run: "run-boff",
              origin: "card:c-boff",
              title: "B-off worker",
              provider: "claude",
              card_state: "IDLE",
              desired: "live",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              host: "host-boff",
              worktree: wt,
            }),
          ],
        ),
      );
      let startCount = 0;
      let lastSessionId = "";
      let simulatedNow = 1_700_000_000_000;
      const hosted = new Set<string>();
      const runner = {
        isConnected: () => true,
        runnerId: () => "r-boff",
        providers: () => [
          {
            id: "claude",
            displayName: "Claude",
            capabilities: { resume: true, vendorHistory: false },
          },
        ],
        mcpProxyUrl: () => "http://127.0.0.1:4000/mcp",
        waitForConnection: async () => true,
        request: (async (command: RunnerCommandOf<RunnerCommandName>) => {
          if (command.name === "runner.status") {
            return {
              draining: false,
              sessions: Array.from(hosted).map((sessionId) => ({ sessionId })),
            };
          }
          if (command.name === "session.start") {
            startCount += 1;
            lastSessionId = command.sessionId;
            hosted.add(command.sessionId);
            if (command.options.afScope) admitWorker(command.options.afScope, simulatedNow);
            return { resumeToken: `resume-${command.sessionId}` };
          }
          return {};
        }) as RunnerPort["request"],
      } as unknown as RunnerPort;
      const tokens = new McpTokenStore(env.db.db);
      const launcher = new SessionLauncher({
        repo: env.repo,
        projects: {
          get: () => env.githubProject,
        } as unknown as ProjectService,
        runner,
        inbox: env.inbox,
        home: env.dir,
        worktreesDir: join(env.dir, "wt"),
        orchestratorDir: join(env.dir, "orchestrator"),
        tokens,
      });
      const invoker: AfInvoker = {
        af: async (call) => {
          if (call.argv[0] === "host" && call.argv[1] === "id") {
            return { code: 0, stdout: "host-boff\n", stderr: "", timedOut: false };
          }
          return { code: 0, stdout: "", stderr: "", timedOut: false };
        },
        resolveStateRoot: async () => dir,
      };
      const attachLoop = new AfAttachLoop(
        {
          db,
          invoker,
          runner,
          tokens,
          launcher,
          repo: env.repo,
          stateRoot: dir,
        },
        {
          lockedAfPath: "/opt/af/bin/af",
          statusDir: join(dir, "af-status"),
          now: () => simulatedNow,
          fastExitThresholdMs: 30_000,
          maxFastExits: 1,
          backoffMs: 60_000,
        },
      );

      for (let attempt = 1; attempt <= 3; attempt += 1) {
        await attachLoop.tick();
        expect(startCount).toBe(attempt);
        simulatedNow += 1_000;
        hosted.delete(lastSessionId);
        attachLoop.handleProcessEvent(
          {
            kind: "session.process",
            sessionId: lastSessionId,
            state: "exited",
            exitCode: 1,
          },
          simulatedNow,
        );
        expect(getAttachFailedInboxItems(attachLoop, db)).toEqual([]);
      }
      expect(startCount).toBe(3);

      const nowSec = Math.floor(simulatedNow / 1_000);
      db.applySnapshot(
        attachSnapshot(
          env.githubProject,
          [
            {
              key: "card:c-boff-retry",
              origin: "card:c-boff-retry",
              title: "B-off retry",
              provider: "claude",
              host: "host-boff",
              request_id: "req-boff-retry",
              run: "run-boff-retry",
              card_state: "IDLE",
            },
            {
              key: "card:c-boff-remote",
              origin: "card:c-boff-remote",
              title: "Remote host run",
              provider: "claude",
              host: "other-host",
              request_id: "req-boff-remote",
              run: "run-boff-remote",
              card_state: "IDLE",
            },
          ],
          [
            makeRunRow({
              run: "run-boff-retry",
              origin: "card:c-boff-retry",
              title: "B-off retry",
              provider: "claude",
              card_state: "IDLE",
              desired: "live",
              host: "host-boff",
              waiting: {
                kind: "provider_backoff",
                since: nowSec - 7_200,
                retry_at: nowSec - 10,
                retries: 99,
                argv: null,
              },
            }),
            makeRunRow({
              run: "run-boff-remote",
              origin: "card:c-boff-remote",
              title: "Remote host run",
              provider: "claude",
              card_state: "IDLE",
              desired: "live",
              host: "other-host",
              waiting: {
                kind: "controller",
                since: nowSec,
                retry_at: null,
                retries: 0,
                argv: ["continue", "--run", "run-boff-remote"],
              },
            }),
          ],
        ),
      );

      const progressCalls: AfCall[] = [];
      const progressLoop = new AfProgressLoop(
        {
          db,
          invoker: {
            af: async (call) => {
              progressCalls.push(call);
              return { code: 0, stdout: "", stderr: "", timedOut: false };
            },
          },
          localHostId: "host-boff",
        },
        { now: () => simulatedNow },
      );

      expect(getWaitDeadlineInboxItems(progressLoop, db, simulatedNow)).toEqual([]);
      const progressTick = await progressLoop.tick();
      await progressLoop.waitForInFlight();
      expect(progressTick.cappedRetryRuns).toEqual([]);
      expect(progressTick.startedRetryRuns).toEqual([`${env.githubProject.id}:run-boff-retry`]);
      expect(progressTick.startedControllerRuns).toEqual([]);
      expect(progressCalls.map((c) => c.argv)).toEqual([["continue", "--run", "run-boff-retry"]]);
    } finally {
      db.close();
      env.close();
    }
  });
});
