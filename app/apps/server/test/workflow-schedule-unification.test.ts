import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import type { HostMode } from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  AFDESK_AUTOMATIONS_ENV,
  DEFAULT_AFDESK_FLAGS,
  readAfdeskEnvFlags,
  resolveAfdeskFlags,
} from "../src/afdesk-flags";
import { BotStore } from "../src/bots/core/bot-store";
import { createBotPlatformWiring } from "../src/bots/p45-wiring/adapters";
import { pollDueScheduledBotRoutines } from "../src/bots/p45-wiring/run-driver";
import { RoutinePowerGate } from "../src/bots/routines/power-gate";
import { TriggerPipeline } from "../src/bots/routines/trigger-pipeline";
import { SubscriptionManager } from "../src/bots/subscriptions/manager";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { isBootHoldBlockedStartPath } from "../src/host/host-mode";
import { ensureHome } from "../src/paths";
import { createBotRealtimeBroadcaster } from "../src/realtime/bot-events";
import { createApi } from "../src/routes/api";
import { type BotRouteActor, createBotsRoutes } from "../src/routes/bots";
import { createBotsP45Routes } from "../src/routes/bots-p45";
import { createServices } from "../src/services/container";
import type { RunnerPort } from "../src/services/runner-port";
import { MemorySecretStore } from "../src/services/secrets";
import { SettingsStore } from "../src/settings-store";

const stubRunner = () =>
  ({
    connected: () => false,
    providers: () => [],
    status: () => ({ connected: false, version: null, providers: [], detail: null }),
  }) as unknown as RunnerPort;

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  vi.unstubAllEnvs();
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function createBotRow(db: DatabaseSync, botId = "bot-wf-1"): void {
  const store = new BotStore(db, { now: () => 1_700_000_000_000 });
  store.createBot({
    botId,
    slug: "wf-bot",
    displayName: "워크플로우 봇",
    kind: "specialist",
    role: "테스트 자동화",
    soulSha256: "a".repeat(64),
    autonomyLevel: 1,
    execTier: 1,
  });
}

describe("WF-1 & WF-2: Unified Workflows, Schedules, Boot-Hold, E-Stop & PowerGate", () => {
  it("supports AFDESK_AUTOMATIONS env override without mutating frozen defaults", () => {
    expect(AFDESK_AUTOMATIONS_ENV).toBe("AFDESK_AUTOMATIONS");
    expect(DEFAULT_AFDESK_FLAGS.automations).toBe(false);
    expect(readAfdeskEnvFlags({ [AFDESK_AUTOMATIONS_ENV]: "1" })).toEqual({ automations: true });
    expect(readAfdeskEnvFlags({ [AFDESK_AUTOMATIONS_ENV]: "0" })).toEqual({ automations: false });
    expect(resolveAfdeskFlags(undefined, { [AFDESK_AUTOMATIONS_ENV]: "1" }).automations).toBe(true);
    expect(
      resolveAfdeskFlags({ automations: false }, { [AFDESK_AUTOMATIONS_ENV]: "1" }).automations,
    ).toBe(false);
  });

  it("enforces boot-hold blocks across automations, workflows, watches, and bot messages", async () => {
    expect(isBootHoldBlockedStartPath("POST", "/api/automations/a1/run")).toBe(true);
    expect(isBootHoldBlockedStartPath("POST", "/api/bots/workflows")).toBe(true);
    expect(isBootHoldBlockedStartPath("POST", "/api/bots/bot-1/workflows/wf-1/run")).toBe(true);
    expect(isBootHoldBlockedStartPath("POST", "/api/bots/watches")).toBe(true);
    expect(isBootHoldBlockedStartPath("POST", "/api/bots/bot-1/messages")).toBe(true);
    expect(isBootHoldBlockedStartPath("PATCH", "/api/bots/bot-1/routines/rt-1")).toBe(false);

    const dir = makeTempDir("wf-boothold-");
    const paths = ensureHome(dir);
    const database = openDatabase(paths.db);
    try {
      let mode: HostMode = "boot-hold";
      const store = new EventStore(database.db);
      const settings = new SettingsStore(paths.settings);
      const runner = stubRunner();
      const services = createServices({
        db: database.db,
        botDb: database.client,
        store,
        settings,
        paths,
        runner,
        secrets: new MemorySecretStore(),
        afdeskFlags: { automations: true },
        hostMode: () => mode,
      });
      const projDir = join(dir, "repo");
      mkdirSync(projDir, { recursive: true });
      const { project } = await services.projects.create({
        source: { type: "local", path: projDir },
        name: "Repo",
      });
      const createdAuto = services.automations.definitions.create({
        projectId: project.id,
        name: "Nightly",
        trigger: { type: "manual" },
        action: { type: "message_pm", message: "hi" },
        enabled: true,
      });

      const botPlatform = createBotPlatformWiring({
        db: database.client,
        homeDir: dir,
        runners: services.runners,
      });
      createBotRow(database.client, "bot-bh-1");

      const api = createApi({
        services,
        runnerStatus: () => ({
          runner: {
            state: "disconnected",
            runnerId: null,
            version: null,
            providers: [],
            lastError: null,
          },
          runners: [],
        }),
        startedAt: Date.now(),
        shutdown: () => {},
        network: {
          network: { enabled: false } as never,
          tailscale: {} as never,
          sessionCookie: {} as never,
          tokenCookie: {} as never,
          token: "t",
        },
        botDb: database.client,
        botPlatform,
        hostMode: () => mode,
      });

      const localEnv = { incoming: { socket: { remoteAddress: "127.0.0.1" } } };
      const autoBlocked = await api.request(
        `/automations/${createdAuto.id}/run`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ projectId: project.id }),
        },
        localEnv,
      );
      expect(autoBlocked.status).toBe(409);
      expect(await autoBlocked.json()).toMatchObject({ error: { code: "host_boot_hold" } });

      const wfBlocked = await api.request(
        "/bots/workflows",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            execute: true,
            definition: {
              workflowId: "wf-bh-1",
              version: 1,
              botId: "bot-bh-1",
              steps: [
                {
                  kind: "check",
                  stepName: "ready",
                  predicate: { stateKey: "ok", op: "equals", expected: true },
                },
              ],
            },
            initialState: { ok: true },
          }),
        },
        localEnv,
      );
      expect(wfBlocked.status).toBe(409);
      expect(await wfBlocked.json()).toMatchObject({ error: { code: "host_boot_hold" } });

      const msgBlocked = await api.request(
        "/bots/bot-bh-1/messages",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ content: "hello" }),
        },
        localEnv,
      );
      expect(msgBlocked.status).toBe(409);
      expect(await msgBlocked.json()).toMatchObject({ error: { code: "host_boot_hold" } });

      const unpausedRoutineBlocked = await api.request(
        "/bots/bot-bh-1/routines",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            title: "BootHold Active",
            scheduleMode: "interval",
            intervalMinutes: 15,
            paused: false,
          }),
        },
        localEnv,
      );
      expect(unpausedRoutineBlocked.status).toBe(409);
      expect(await unpausedRoutineBlocked.json()).toMatchObject({
        error: { code: "host_boot_hold" },
      });

      const pausedRoutineAllowed = await api.request(
        "/bots/bot-bh-1/routines",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            title: "BootHold Paused",
            scheduleMode: "interval",
            intervalMinutes: 15,
            paused: true,
          }),
        },
        localEnv,
      );
      expect(pausedRoutineAllowed.status).toBe(201);
      const { routine: bhRoutine } = (await pausedRoutineAllowed.json()) as {
        routine: { routineId: string; paused: boolean };
      };
      expect(bhRoutine.paused).toBe(true);

      const unpauseBlocked = await api.request(
        `/bots/bot-bh-1/routines/${encodeURIComponent(bhRoutine.routineId)}`,
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ paused: false }),
        },
        localEnv,
      );
      expect(unpauseBlocked.status).toBe(409);
      expect(await unpauseBlocked.json()).toMatchObject({ error: { code: "host_boot_hold" } });

      mode = "normal";
      const wfAllowed = await api.request(
        "/bots/workflows",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            execute: true,
            definition: {
              workflowId: "wf-bh-1",
              version: 1,
              botId: "bot-bh-1",
              steps: [
                {
                  kind: "check",
                  stepName: "ready",
                  predicate: { stateKey: "ok", op: "equals", expected: true },
                },
              ],
            },
            initialState: { ok: true },
          }),
        },
        localEnv,
      );
      expect(wfAllowed.status).toBe(201);
      services.automations.stop();
    } finally {
      database.close();
    }
  });

  it("blocks CronScheduler ticks while E-Stop or boot-hold is active and resumes when cleared", async () => {
    const dir = makeTempDir("wf-estop-sched-");
    const paths = ensureHome(dir);
    const database = openDatabase(paths.db);
    try {
      let clock = new Date("2026-11-27T10:00:00.000Z");
      let estopped = true;
      let hostMode: HostMode = "normal";
      const store = new EventStore(database.db);
      const settings = new SettingsStore(paths.settings);
      settings.update({ automations: { enabled: true } });
      const services = createServices({
        db: database.db,
        botDb: database.client,
        store,
        settings,
        paths,
        runner: stubRunner(),
        secrets: new MemorySecretStore(),
        afdeskFlags: { automations: true },
        hostMode: () => hostMode,
        automations: { now: () => clock },
      });
      database.client
        .prepare(
          "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?)",
        )
        .run(clock.getTime());

      const projDir = join(dir, "repo");
      mkdirSync(projDir, { recursive: true });
      const { project } = await services.projects.create({
        source: { type: "local", path: projDir },
        name: "Repo",
      });
      const created = services.automations.definitions.create({
        projectId: project.id,
        name: "Every5",
        trigger: { type: "cron", expression: "*/5 * * * *", timezone: "UTC" },
        action: { type: "message_pm", message: "tick" },
        enabled: true,
        guards: { catchUpMissed: true },
      });
      services.automations.scheduler.start();
      clock = new Date("2026-11-27T10:06:00.000Z");
      await services.automations.scheduler.tick();
      expect(services.automations.runs.list({ automationId: created.id })).toHaveLength(0);

      database.client
        .prepare(
          "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop', '0', ?)",
        )
        .run(clock.getTime());
      estopped = false;
      hostMode = "boot-hold";
      await services.automations.scheduler.tick();
      expect(services.automations.runs.list({ automationId: created.id })).toHaveLength(0);
      expect(estopped).toBe(false);

      hostMode = "normal";
      const fireSpy = vi.spyOn(services.automations.executor, "fire").mockResolvedValue({
        status: "skipped",
        run: services.automations.executor.recordSkipped(
          services.automations.executor.newRun(
            {
              automation: created,
              project,
              triggeredBy: "catch_up",
              timezone: "UTC",
              vars: {},
              autonomy: undefined,
            },
            clock,
          ),
          "quiet_hours",
        ),
      });
      await services.automations.scheduler.tick();
      expect(fireSpy).toHaveBeenCalledTimes(1);
      services.automations.stop();
    } finally {
      database.close();
    }
  });

  it("coalesces missed laptop wake ticks and defers on low battery via RoutinePowerGate", async () => {
    const dir = makeTempDir("wf-powergate-");
    const database = openDatabase(join(dir, "desk.db"));
    try {
      const db = database.client;
      createBotRow(db, "bot-pg-1");
      const pipeline = new TriggerPipeline();
      const subscriptions = new SubscriptionManager(pipeline);
      const pushSpy = vi.fn().mockResolvedValue({
        delivered: true,
        outcome: { accepted: true },
      });
      vi.spyOn(subscriptions, "open").mockReturnValue({
        push: pushSpy,
        close: () => {},
      } as never);

      const firstDueMs = Date.parse("2026-11-27T10:00:00.000Z");
      const wokeAtMs = Date.parse("2026-11-27T10:22:00.000Z");

      const insertRoutine = (routineId: string, missedPolicy: string, maxCatchUp = 1) => {
        db.prepare(
          `INSERT INTO bot_watch_cursors (
             watch_id, bot_id, routine_id, baseline_recorded, change_seq,
             last_digest_sha256, watermark_json, consecutive_errors,
             needs_you_card_id, watch_disabled, updated_at
           ) VALUES (?, 'bot-pg-1', ?, 0, 0, NULL, ?, 0, NULL, 0, ?)`,
        ).run(
          `w_${routineId}`,
          routineId,
          JSON.stringify({
            routineMeta: {
              title: routineId,
              promptMd: "run check",
              cron: "*/5 * * * *",
              timezone: "UTC",
              nextRunAtMs: firstDueMs,
              missedPolicy,
              maxCatchUp,
            },
          }),
          firstDueMs,
        );
        db.prepare(
          `INSERT INTO trigger_routine_state (
             routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state
           ) VALUES (?, 'bot-pg-1', NULL, 0, 'enabled')`,
        ).run(routineId);
      };

      insertRoutine("bot-pg-1:rt-skip", "skip");
      insertRoutine("bot-pg-1:rt-once", "run_once_on_wake");
      insertRoutine("bot-pg-1:rt-catchup", "catch_up", 2);

      const powerGate = new RoutinePowerGate();

      const deferredCount = await pollDueScheduledBotRoutines({
        db,
        subscriptions,
        triggerPipeline: pipeline,
        nowMs: wokeAtMs,
        powerGate,
        powerState: () => ({
          profile: "laptop",
          onAcPower: false,
          batteryPercent: 12,
          lowPowerMode: false,
        }),
      });
      expect(deferredCount).toBe(0);
      expect(pushSpy).not.toHaveBeenCalled();

      const dispatchedCount = await pollDueScheduledBotRoutines({
        db,
        subscriptions,
        triggerPipeline: pipeline,
        nowMs: wokeAtMs,
        powerGate,
        powerState: () => ({
          profile: "laptop",
          onAcPower: true,
          batteryPercent: 95,
          lowPowerMode: false,
        }),
      });
      expect(dispatchedCount).toBe(3);
      expect(pushSpy).toHaveBeenCalledTimes(3);
    } finally {
      database.close();
    }
  });

  it("supports full Bot Routines CRUD (create interval, mobile_owner pause-only, delete)", async () => {
    const dir = makeTempDir("wf-routines-crud-");
    const database = openDatabase(join(dir, "desk.db"));
    try {
      const db = database.client;
      createBotRow(db, "bot-rt-1");
      const botPlatform = createBotPlatformWiring({
        db,
        homeDir: dir,
        runners: { home: () => stubRunner() } as never,
      });
      let currentActor: BotRouteActor = { kind: "desktop_owner", id: "desktop-1" };
      const routes = createBotsRoutes({
        db,
        botPlatform,
        broadcaster: createBotRealtimeBroadcaster({
          hub: { broadcastBotEvent: () => {} },
          store: new EventStore(database.db),
        }),
        resolveActor: () => currentActor,
      });

      const createRes = await routes.request("/bot-rt-1/routines", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          title: "15분마다 PR 점검",
          promptMd: "열린 PR 상태를 요약해 주세요.",
          scheduleMode: "interval",
          intervalMinutes: 15,
          missedPolicy: "catch_up",
          maxCatchUp: 2,
          overlapPolicy: "queue",
        }),
      });
      expect(createRes.status).toBe(201);
      const created = (await createRes.json()) as {
        routine: { routineId: string; cron: string; paused: boolean; missedPolicy: string };
      };
      expect(created.routine.paused).toBe(true);
      expect(created.routine.cron).toBe("*/15 * * * *");
      expect(created.routine.missedPolicy).toBe("catch_up");

      currentActor = { kind: "mobile_readonly", id: "mob-ro" };
      const roPause = await routes.request(
        `/bot-rt-1/routines/${encodeURIComponent(created.routine.routineId)}`,
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ paused: false }),
        },
      );
      expect(roPause.status).toBe(403);

      currentActor = { kind: "mobile_owner", id: "mob-rw" };
      const mobUnpause = await routes.request(
        `/bot-rt-1/routines/${encodeURIComponent(created.routine.routineId)}`,
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ paused: false }),
        },
      );
      expect(mobUnpause.status).toBe(200);
      expect(await mobUnpause.json()).toMatchObject({ paused: false, state: "active" });

      const mobMetaEdit = await routes.request(
        `/bot-rt-1/routines/${encodeURIComponent(created.routine.routineId)}`,
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ title: "hijack" }),
        },
      );
      expect(mobMetaEdit.status).toBe(403);
      expect(await mobMetaEdit.json()).toMatchObject({
        error: { code: "desktop_owner_required" },
      });

      currentActor = { kind: "desktop_owner", id: "desktop-1" };
      const delRes = await routes.request(
        `/bot-rt-1/routines/${encodeURIComponent(created.routine.routineId)}`,
        { method: "DELETE" },
      );
      expect(delRes.status).toBe(200);

      const cursorAfter = db
        .prepare("SELECT 1 FROM bot_watch_cursors WHERE bot_id = 'bot-rt-1' AND routine_id = ?")
        .get(created.routine.routineId);
      expect(cursorAfter).toBeUndefined();
    } finally {
      database.close();
    }
  });

  it("supports reusable Workflow definition CRUD, dry-run, step trace, and HTTP handoff resume", async () => {
    const dir = makeTempDir("wf-crud-handoff-");
    const database = openDatabase(join(dir, "desk.db"));
    try {
      const db = database.client;
      createBotRow(db, "bot-wf-crud");
      const botPlatform = createBotPlatformWiring({
        db,
        homeDir: dir,
        runners: { home: () => stubRunner() } as never,
      });
      const routes = createBotsP45Routes({
        db,
        homeDir: dir,
        botPlatform,
        broadcaster: createBotRealtimeBroadcaster({
          hub: { broadcastBotEvent: () => {} },
          store: new EventStore(database.db),
        }),
        resolveActor: () => ({ kind: "desktop_owner", id: "desktop-1" }),
      });

      const createDefRes = await routes.request("/bot-wf-crud/workflows", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          workflowId: "wf_release_gate",
          name: "릴리스 확인 워크플로우",
          description: "체크 후 오너 확인을 거쳐 마무리",
          trigger: { type: "manual" },
          steps: [
            {
              kind: "check",
              stepName: "preflight",
              predicate: { stateKey: "ready", op: "equals", expected: true },
              outputKey: "preflightOk",
            },
            {
              kind: "ask_owner",
              stepName: "confirm_release",
              question: "배포를 진행할까요?",
              inputStateKeys: ["preflightOk"],
              outputKey: "ownerReply",
              approvalLabel: "승인/거절 필요",
            },
          ],
        }),
      });
      expect(createDefRes.status).toBe(201);
      const createdDef = (await createDefRes.json()) as {
        workflow: { workflowId: string; version: number; enabled: boolean };
      };
      expect(createdDef.workflow.enabled).toBe(false);
      expect(createdDef.workflow.version).toBe(1);

      const dryRunRes = await routes.request("/bot-wf-crud/workflows/wf_release_gate/run", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ dryRun: true }),
      });
      expect(dryRunRes.status).toBe(200);
      const dryRun = (await dryRunRes.json()) as {
        dryRun: boolean;
        wouldRequireApproval: Array<{ stepName: string }>;
      };
      expect(dryRun.dryRun).toBe(true);
      expect(dryRun.wouldRequireApproval.map((s) => s.stepName)).toEqual(["confirm_release"]);

      const runRes = await routes.request("/bot-wf-crud/workflows/wf_release_gate/run", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ initialState: { ready: true } }),
      });
      expect(runRes.status).toBe(201);
      const runJson = (await runRes.json()) as {
        workflowRun: { workflowRunId: string; status: string };
        outcome: {
          pendingHandoff?: { handoffId: string; kind: string; rawToken?: string };
        };
      };
      expect(runJson.workflowRun.status).toBe("WAITING_HANDOFF");
      expect(runJson.outcome.pendingHandoff?.kind).toBe("ask_owner");
      expect(runJson.outcome.pendingHandoff?.rawToken).toBeUndefined();

      const stepsRes = await routes.request(
        `/workflows/${encodeURIComponent(runJson.workflowRun.workflowRunId)}/steps`,
      );
      expect(stepsRes.status).toBe(200);
      const stepsJson = (await stepsRes.json()) as {
        steps: Array<{ status: string }>;
        handoffs: Array<{ handoffId: string; state: string }>;
      };
      expect(stepsJson.steps.length).toBeGreaterThanOrEqual(2);
      expect(stepsJson.handoffs[0]?.state).toBe("dispatched");

      const handoffId = runJson.outcome.pendingHandoff?.handoffId ?? "";
      const resumeRes = await routes.request(
        `/workflows/${encodeURIComponent(runJson.workflowRun.workflowRunId)}/handoffs/${encodeURIComponent(handoffId)}/complete`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ output: { approved: true } }),
        },
      );
      expect(resumeRes.status).toBe(200);
      const resumed = (await resumeRes.json()) as {
        workflowRun: { status: string; completedSteps: number };
      };
      expect(resumed.workflowRun.status).toBe("SUCCEEDED");
      expect(resumed.workflowRun.completedSteps).toBe(2);

      const patchRes = await routes.request("/bot-wf-crud/workflows/wf_release_gate", {
        method: "PATCH",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ name: "릴리스 확인 v2", enabled: true }),
      });
      expect(patchRes.status).toBe(200);

      const delRes = await routes.request("/bot-wf-crud/workflows/wf_release_gate", {
        method: "DELETE",
      });
      expect(delRes.status).toBe(200);
      const listAfter = await routes.request("/bot-wf-crud/workflows");
      expect(await listAfter.json()).toEqual({ workflows: [] });
    } finally {
      database.close();
    }
  });
});
