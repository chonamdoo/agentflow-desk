import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer as createHttpServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import {
  BotRealtimeEvent,
  type BotRealtimeEvent as BotRealtimeEventType,
} from "@codeden/contracts";
import {
  WalkthroughGraphSchema,
  type WorkflowDefinition,
  WorktreeCockpitSnapshotSchema,
} from "@codeden/contracts/bots";
import { Hono } from "hono";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  approveRequestRecord,
  createApprovalRequestRecord,
} from "../bots/core/bot-approvals-store";
import { BotStore } from "../bots/core/bot-store";
import { createBotPlatformWiring } from "../bots/p45-wiring/adapters";
import { PageStore } from "../bots/pages/page-store";
import { BotRunRuntime } from "../bots/runtime/run-fsm";
import { computeSkillPromotePayloadSha256 } from "../bots/runtime/skill-staging";
import { SkillCatalogStore } from "../bots/scenarios/skill-catalog-store";
import { WorktreeStore } from "../bots/worktrees/worktree-store";
import { createBotComputerStreamHub } from "../bots-computer-stream";
import { openDatabase } from "../db/client";
import { type BotRealtimeBroadcaster, createBotRealtimeBroadcaster } from "../realtime/bot-events";
import { runnerPort, singleRunner } from "../services/runner-port";
import { type BotsP45Actor, registerBotsP45Routes } from "./bots-p45";

function sha256(text: string): string {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

function createBotTestDb(): DatabaseSync {
  const db = new DatabaseSync(":memory:");
  const store = new BotStore(db);
  store.createBot({
    botId: "bot_alpha",
    slug: "alpha-bot",
    displayName: "Alpha Bot",
    kind: "primary",
    role: "Operations specialist",
    soulSha256: sha256("alpha-soul"),
    autonomyLevel: 1,
    execTier: 1,
    bindingId: null,
  });
  store.createBot({
    botId: "bot_beta",
    slug: "beta-bot",
    displayName: "Beta Bot",
    kind: "specialist",
    role: "Research specialist",
    soulSha256: sha256("beta-soul"),
    autonomyLevel: 1,
    execTier: 1,
    bindingId: null,
  });
  return db;
}

describe("routes/bots-p45", () => {
  const tempDirs: string[] = [];

  afterEach(() => {
    for (const dir of tempDirs.splice(0)) {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  function makeTempHome(): string {
    const dir = mkdtempSync(join(tmpdir(), "af-bots-p45-test-"));
    tempDirs.push(dir);
    return dir;
  }

  function createMountedApp(opts: {
    db: DatabaseSync;
    homeDir: string;
    actorRef: { current: BotsP45Actor | undefined };
    nowRef?: { current: number };
    watchTextRef?: { current: string };
    computerStream?: ReturnType<typeof createBotComputerStreamHub>;
    broadcaster?: BotRealtimeBroadcaster;
  }): Hono {
    const app = new Hono();
    const api = new Hono();
    registerBotsP45Routes(api, {
      db: opts.db,
      homeDir: opts.homeDir,
      broadcaster: opts.broadcaster,
      computerStream: opts.computerStream,
      nowMs: () => opts.nowRef?.current ?? 1_700_000_000_000,
      watchFetcher: opts.watchTextRef
        ? {
            fetchText: () => {
              const ref = opts.watchTextRef;
              return ref ? ref.current : "";
            },
          }
        : undefined,
      resolveActor: () => opts.actorRef.current,
      heartbeatIntervalMs: 0,
    });
    app.route("/api", api);
    return app;
  }

  it("enforces fail-closed auth matrix across unauthenticated, mobile_readonly, mobile_owner, and desktop_owner", async () => {
    const db = createBotTestDb();
    const homeDir = makeTempHome();
    const actorRef: { current: BotsP45Actor | undefined } = { current: undefined };
    const app = createMountedApp({ db, homeDir, actorRef });

    const unauthGet = await app.request("/api/bots/library");
    expect(unauthGet.status).toBe(401);
    const unauthStream = await app.request("/api/bots/bot_alpha/computer/stream?once=1");
    expect(unauthStream.status).toBe(401);

    actorRef.current = { kind: "mobile_readonly", id: "mob-ro-1" };
    expect((await app.request("/api/bots/library")).status).toBe(200);
    expect((await app.request("/api/bots/bot_alpha/library")).status).toBe(200);
    expect((await app.request("/api/bots/bot_alpha/walkthrough")).status).toBe(200);
    expect((await app.request("/api/bots/workflows")).status).toBe(200);
    expect((await app.request("/api/bots/watches")).status).toBe(200);
    expect((await app.request("/api/bots/rooms")).status).toBe(200);
    expect((await app.request("/api/bots/media-slots")).status).toBe(200);
    expect((await app.request("/api/bots/bot_alpha/computer/stream?once=1")).status).toBe(200);

    for (const path of [
      "/api/bots/workflows",
      "/api/bots/watches",
      "/api/bots/rooms",
      "/api/bots/media-slots",
    ]) {
      const res = await app.request(path, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: "{}",
      });
      expect(res.status).toBe(403);
      const body = (await res.json()) as { error: { code: string } };
      expect(body.error.code).toBe("mobile_scope_denied");
    }

    for (const [method, path] of [
      ["GET", "/api/bots/backups"],
      ["POST", "/api/bots/backups"],
      ["POST", "/api/bots/backups/restore"],
    ] as const) {
      const res = await app.request(path, {
        method,
        headers: method === "POST" ? { "content-type": "application/json" } : undefined,
        body: method === "POST" ? "{}" : undefined,
      });
      expect(res.status).toBe(403);
      const body = (await res.json()) as { error: { code: string } };
      expect(body.error.code).toBe("desktop_owner_required");
    }

    actorRef.current = { kind: "mobile_owner", id: "mob-owner-1" };
    for (const [method, path] of [
      ["GET", "/api/bots/backups"],
      ["POST", "/api/bots/backups"],
      ["POST", "/api/bots/backups/restore"],
    ] as const) {
      const res = await app.request(path, {
        method,
        headers: method === "POST" ? { "content-type": "application/json" } : undefined,
        body: method === "POST" ? "{}" : undefined,
      });
      expect(res.status).toBe(403);
      const body = (await res.json()) as { error: { code: string } };
      expect(body.error.code).toBe("desktop_owner_required");
    }

    actorRef.current = { kind: "desktop_owner", id: "local-human" };
    expect((await app.request("/api/bots/backups")).status).toBe(200);
  });

  it("serves BotLibraryIndex queries and SandboxedPageCompiler bundles with expiresAt, revokedAt, and tamper checks", async () => {
    const db = createBotTestDb();
    const homeDir = makeTempHome();
    const nowRef = { current: 1_700_000_000_000 };
    const actorRef: { current: BotsP45Actor | undefined } = {
      current: { kind: "desktop_owner", id: "local-human" },
    };

    const pageStore = new PageStore(db, homeDir);
    const saved = pageStore.saveCompiledPage({
      ownerId: "local-human",
      nowMs: nowRef.current,
      compileInput: {
        pageId: "page_kpi_1",
        botId: "bot_alpha",
        title: "Weekly KPI Report",
        sourceKind: "html_subset",
        htmlSource: "<section><p>Revenue up 12%</p><script>alert(1)</script></section>",
        assets: [],
      },
    });
    expect(saved.bundle.html).not.toContain("<script>");

    const app = createMountedApp({ db, homeDir, actorRef, nowRef });

    const libAll = await app.request("/api/bots/library?category=pages");
    expect(libAll.status).toBe(200);
    const libAllJson = (await libAll.json()) as {
      entries: Array<{ id: string; integrity: string }>;
      total: number;
    };
    expect(libAllJson.total).toBe(1);
    expect(libAllJson.entries[0]?.id).toBe("page_kpi_1");
    expect(libAllJson.entries[0]?.integrity).toBe("DRAFT");

    const libScoped = await app.request("/api/bots/bot_beta/library");
    const libScopedJson = (await libScoped.json()) as { botId: string; total: number };
    expect(libScopedJson.botId).toBe("bot_beta");
    expect(libScopedJson.total).toBe(0);

    const ownerBundleRes = await app.request("/api/bots/bot_alpha/pages/page_kpi_1/bundle");
    expect(ownerBundleRes.status).toBe(200);
    expect(ownerBundleRes.headers.get("content-security-policy")).toBe(saved.bundle.cspHeader);
    const ownerBundleJson = (await ownerBundleRes.json()) as {
      page: { pageId: string };
      bundle: { compiledSha256: string };
    };
    expect(ownerBundleJson.page.pageId).toBe("page_kpi_1");
    expect(ownerBundleJson.bundle.compiledSha256).toBe(saved.bundle.compiledSha256);

    actorRef.current = { kind: "mobile_owner", id: "mob-1" };
    const privateMobileRes = await app.request("/api/bots/bot_alpha/pages/page_kpi_1/bundle");
    expect(privateMobileRes.status).toBe(403);

    actorRef.current = { kind: "desktop_owner", id: "local-human" };
    const shareRes = pageStore.sharePage({
      pageId: "page_kpi_1",
      ownerId: "local-human",
      visibility: "link",
      allowedReaders: [],
      approvalId: "appr_share_1",
      expiresAt: nowRef.current + 60_000,
      nowMs: nowRef.current,
      approvalPort: {
        consumeShareApproval: () => ({ ok: true }),
      },
    });
    expect(shareRes.ok).toBe(true);

    actorRef.current = { kind: "mobile_readonly", id: "mob-ro" };
    const sharedReadRes = await app.request("/api/bots/bot_alpha/pages/page_kpi_1/bundle");
    expect(sharedReadRes.status).toBe(200);

    nowRef.current += 60_001;
    const expiredMobileRes = await app.request("/api/bots/bot_alpha/pages/page_kpi_1/bundle");
    expect(expiredMobileRes.status).toBe(410);
    const expiredBody = (await expiredMobileRes.json()) as { error: { code: string } };
    expect(expiredBody.error.code).toBe("page_expired");

    actorRef.current = { kind: "desktop_owner", id: "local-human" };
    const expiredOwnerRes = await app.request("/api/bots/bot_alpha/pages/page_kpi_1/bundle");
    expect(expiredOwnerRes.status).toBe(410);

    nowRef.current = 1_700_000_010_000;
    pageStore.revokePageShare({
      pageId: "page_kpi_1",
      ownerId: "local-human",
      nowMs: nowRef.current,
    });
    const revokedRes = await app.request("/api/bots/bot_alpha/pages/page_kpi_1/bundle");
    expect(revokedRes.status).toBe(410);
    const revokedBody = (await revokedRes.json()) as { error: { code: string } };
    expect(revokedBody.error.code).toBe("page_revoked");

    const saved2 = pageStore.saveCompiledPage({
      ownerId: "local-human",
      nowMs: nowRef.current,
      compileInput: {
        pageId: "page_tamper_1",
        botId: "bot_alpha",
        title: "Tamper Check",
        sourceKind: "html_subset",
        htmlSource: "<p>Original</p>",
        assets: [],
      },
    });
    writeFileSync(
      saved2.record.bundlePath,
      JSON.stringify({ ...saved2.bundle, html: "<p>Evil</p>" }),
    );
    const tamperedBundleRes = await app.request("/api/bots/bot_alpha/pages/page_tamper_1/bundle");
    expect(tamperedBundleRes.status).toBe(409);

    const libTampered = await app.request("/api/bots/bot_alpha/library?integrity=TAMPERED");
    const libTamperedJson = (await libTampered.json()) as {
      entries: Array<{ id: string; integrity: string }>;
    };
    expect(libTamperedJson.entries.some((e) => e.id === "page_tamper_1")).toBe(true);
  });

  it("serves WalkthroughSvgGraph and WorktreeCockpitSnapshot validated by contracts", async () => {
    const db = createBotTestDb();
    const homeDir = makeTempHome();
    const wtStore = new WorktreeStore(db);
    const wt = wtStore.allocateWorktree({
      worktreeId: "wt_alpha_1",
      botId: "bot_alpha",
      runId: "run_1",
      repoId: "repo_1",
      slug: "fix-auth-check",
      canonicalPath: join(homeDir, "worktrees", "fix-auth-check"),
      mirrorRepoPath: join(homeDir, "mirrors", "repo_1.git"),
      commitSha: "a".repeat(40),
      lockReason: "active bot task",
    });
    wtStore.transitionWorktreeStatus(wt.worktreeId, ["PREPARING"], "ACTIVE");

    const actorRef: { current: BotsP45Actor | undefined } = {
      current: { kind: "mobile_readonly", id: "mob-ro" },
    };
    const app = createMountedApp({ db, homeDir, actorRef });

    const wtGraphRes = await app.request("/api/bots/bot_alpha/walkthrough");
    expect(wtGraphRes.status).toBe(200);
    const wtGraphJson = (await wtGraphRes.json()) as { botId: string; graph: unknown };
    const parsedGraph = WalkthroughGraphSchema.parse(wtGraphJson.graph);
    expect(parsedGraph.nodes.length).toBeGreaterThanOrEqual(2);
    expect(parsedGraph.edges.some((e) => e.relation === "worktree")).toBe(true);

    const cockpitRes = await app.request("/api/bots/bot_alpha/worktrees/wt_alpha_1/cockpit");
    expect(cockpitRes.status).toBe(200);
    const cockpitJson = (await cockpitRes.json()) as { snapshot: unknown };
    const parsedCockpit = WorktreeCockpitSnapshotSchema.parse(cockpitJson.snapshot);
    expect(parsedCockpit.worktree.worktreeId).toBe("wt_alpha_1");
    expect(parsedCockpit.afCompletionStatus).toBe("pending");
    expect(parsedCockpit.afRunId).toBeNull();
    expect(parsedCockpit.afRunDoneEventSha256).toBeNull();

    wtStore.transitionWorktreeStatus(wt.worktreeId, ["ACTIVE"], "RELEASING");
    wtStore.retireWorktree(wt.worktreeId, "completed cleanup");
    const releasedNoReceipt = await app.request("/api/bots/bot_alpha/worktrees/wt_alpha_1/cockpit");
    expect(releasedNoReceipt.status).toBe(200);
    const releasedSnap = WorktreeCockpitSnapshotSchema.parse(
      ((await releasedNoReceipt.json()) as { snapshot: unknown }).snapshot,
    );
    expect(releasedSnap.worktree.status).toBe("RELEASED");
    expect(releasedSnap.afCompletionStatus).toBe("pending");

    const verifiedRunDoneSha = sha256("af-run-done-event");
    db.exec(`
      CREATE TABLE IF NOT EXISTS af_delegations (
        delegation_id TEXT PRIMARY KEY,
        request_id TEXT NOT NULL,
        bot_id TEXT NOT NULL,
        run_id TEXT NOT NULL,
        step_id TEXT NOT NULL,
        repo_id TEXT NOT NULL,
        task_sha256 TEXT NOT NULL,
        repeat_failed_task_key TEXT NOT NULL,
        taint INTEGER NOT NULL,
        af_run_id TEXT,
        status TEXT NOT NULL,
        observed_at INTEGER,
        run_done_event_sha256 TEXT,
        tamper_verdict_sha256 TEXT,
        receipt_json TEXT
      );
    `);
    db.prepare(
      `INSERT INTO af_delegations (
        delegation_id, request_id, bot_id, run_id, step_id, repo_id,
        task_sha256, repeat_failed_task_key, taint, af_run_id, status,
        observed_at, run_done_event_sha256, tamper_verdict_sha256, receipt_json
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 0, ?, 'DONE_VERIFIED', ?, ?, ?, ?)`,
    ).run(
      "del_af_1",
      "req_af_1",
      "bot_alpha",
      "run_1",
      "step_1",
      "repo_1",
      sha256("task"),
      sha256("repeat"),
      "af_run_001",
      1_700_000_000_000,
      verifiedRunDoneSha,
      sha256("tamper"),
      JSON.stringify({
        type: "af_run",
        afRunId: "af_run_001",
        runDoneEventSha256: verifiedRunDoneSha,
      }),
    );

    const verifiedCockpit = await app.request("/api/bots/bot_alpha/worktrees/wt_alpha_1/cockpit");
    expect(verifiedCockpit.status).toBe(200);
    const verifiedSnap = WorktreeCockpitSnapshotSchema.parse(
      ((await verifiedCockpit.json()) as { snapshot: unknown }).snapshot,
    );
    expect(verifiedSnap.afCompletionStatus).toBe("run_done_verified");
    expect(verifiedSnap.afRunId).toBe("af_run_001");
    expect(verifiedSnap.afRunDoneEventSha256).toBe(verifiedRunDoneSha);

    const missingBot = await app.request("/api/bots/nonexistent_bot/walkthrough");
    expect(missingBot.status).toBe(404);
  });

  it("handles Workflows, Watches, Rooms, and MediaSlotLedger CRUD with estop blocking", async () => {
    const db = createBotTestDb();
    const homeDir = makeTempHome();
    const nowRef = { current: 1_700_000_000_000 };
    const watchTextRef = { current: JSON.stringify({ items: [{ id: "i1", price: 10 }] }) };
    const actorRef: { current: BotsP45Actor | undefined } = {
      current: { kind: "desktop_owner", id: "local-human" },
    };
    const app = createMountedApp({ db, homeDir, actorRef, nowRef, watchTextRef });

    const definition: WorkflowDefinition = {
      workflowId: "wf_daily_check",
      version: 1,
      botId: "bot_alpha",
      steps: [
        {
          kind: "check",
          stepName: "has_input",
          predicate: { stateKey: "ready", op: "equals", expected: true },
        },
      ],
    };
    const wfCreate = await app.request("/api/bots/workflows", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        definition,
        initialState: { ready: true },
        taint: 1,
        authorityCeiling: 3,
      }),
    });
    expect(wfCreate.status).toBe(201);
    const wfCreateJson = (await wfCreate.json()) as {
      workflowRun: { workflowId: string; taint: number; authorityCeiling: number };
    };
    expect(wfCreateJson.workflowRun.workflowId).toBe("wf_daily_check");
    expect(wfCreateJson.workflowRun.taint).toBe(1);
    expect(wfCreateJson.workflowRun.authorityCeiling).toBe(1);

    const wfList = await app.request("/api/bots/workflows?botId=bot_alpha");
    expect(wfList.status).toBe(200);
    const wfListJson = (await wfList.json()) as { workflows: Array<{ workflowId: string }> };
    expect(wfListJson.workflows).toHaveLength(1);

    const watchBase = await app.request("/api/bots/watches", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        spec: {
          watchId: "watch_prices",
          botId: "bot_alpha",
          routineId: "rt_prices",
          routineRev: 1,
          sourceUrl: "https://feeds.example.com/prices.json",
          jsonPointer: "/items",
          itemKeyPointer: "/id",
        },
      }),
    });
    expect(watchBase.status).toBe(201);
    const watchBaseJson = (await watchBase.json()) as { result: { outcome: string } };
    expect(watchBaseJson.result.outcome).toBe("baseline_recorded");

    watchTextRef.current = JSON.stringify({
      items: [
        { id: "i1", price: 12 },
        { id: "i2", price: 20 },
      ],
    });
    nowRef.current += 5_000;
    const watchDelta = await app.request("/api/bots/watches", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        spec: {
          watchId: "watch_prices",
          botId: "bot_alpha",
          routineId: "rt_prices",
          routineRev: 1,
          sourceUrl: "https://feeds.example.com/prices.json",
          jsonPointer: "/items",
          itemKeyPointer: "/id",
        },
      }),
    });
    expect(watchDelta.status).toBe(200);
    const watchDeltaJson = (await watchDelta.json()) as {
      result: { outcome: string; taint: number; authorityCeiling: number; addedCount: number };
    };
    expect(watchDeltaJson.result.outcome).toBe("changed");
    expect(watchDeltaJson.result.taint).toBe(1);
    expect(watchDeltaJson.result.authorityCeiling).toBeLessThanOrEqual(1);
    expect(watchDeltaJson.result.addedCount).toBe(1);

    const watchesList = await app.request("/api/bots/watches?botId=bot_alpha");
    expect(watchesList.status).toBe(200);
    const watchesListJson = (await watchesList.json()) as {
      watches: Array<{ watchId: string; changeSeq: number }>;
    };
    expect(watchesListJson.watches[0]?.watchId).toBe("watch_prices");
    expect(watchesListJson.watches[0]?.changeSeq).toBe(1);

    const disableRes = await app.request("/api/bots/watches", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ action: "set_disabled", watchId: "watch_prices", disabled: true }),
    });
    expect(disableRes.status).toBe(200);

    const roomCreate = await app.request("/api/bots/rooms", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        roomId: "room_ops",
        name: "Ops Standup",
        mode: "pipeline",
        memberBotIds: ["bot_alpha", "bot_beta"],
      }),
    });
    expect(roomCreate.status).toBe(201);
    const roomCreateJson = (await roomCreate.json()) as {
      room: { roomId: string; memberCount: number; activeChainStatus: string };
    };
    expect(roomCreateJson.room.roomId).toBe("room_ops");
    expect(roomCreateJson.room.memberCount).toBe(2);
    expect(roomCreateJson.room.activeChainStatus).toBe("idle");

    const roomsList = await app.request("/api/bots/rooms?botId=bot_alpha");
    expect(roomsList.status).toBe(200);
    const roomsListJson = (await roomsList.json()) as { rooms: Array<{ roomId: string }> };
    expect(roomsListJson.rooms).toHaveLength(1);

    const reserveRes = await app.request("/api/bots/media-slots", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        action: "reserve",
        botId: "bot_alpha",
        runId: "run_media_1",
        slotIndex: 0,
        kind: "image",
        accountId: "acct_1",
        targetChannelOrRecipient: "x:@brand",
        approvedIntentSha256: sha256("intent-1"),
        artifactSha256: sha256("img-1"),
        estimatedCostMicros: 500_000,
        budgetCeilingMicros: 1_000_000,
      }),
    });
    expect(reserveRes.status).toBe(201);
    const reserveJson = (await reserveRes.json()) as {
      status: string;
      record: { effectId: string; state: string };
      budget: { pendingCostMicros: number };
    };
    expect(reserveJson.status).toBe("reserved");
    expect(reserveJson.budget.pendingCostMicros).toBe(500_000);

    const commitRes = await app.request("/api/bots/media-slots", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        action: "commit",
        effectId: reserveJson.record.effectId,
        remoteReceiptId: "rcpt_img_01",
        confirmedCostMicros: 450_000,
      }),
    });
    expect(commitRes.status).toBe(200);
    const commitJson = (await commitRes.json()) as {
      status: string;
      budget: { confirmedCostMicros: number; pendingCostMicros: number };
    };
    expect(commitJson.status).toBe("committed");
    expect(commitJson.budget.confirmedCostMicros).toBe(450_000);
    expect(commitJson.budget.pendingCostMicros).toBe(0);

    const slotsList = await app.request("/api/bots/media-slots?botId=bot_alpha");
    expect(slotsList.status).toBe(200);
    const slotsListJson = (await slotsList.json()) as {
      slots: Array<{ effectId: string }>;
      budget: { totalCostMicros: number };
    };
    expect(slotsListJson.slots).toHaveLength(1);
    expect(slotsListJson.budget.totalCostMicros).toBe(450_000);

    db.prepare(
      "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?)",
    ).run(nowRef.current);
    const blockedWf = await app.request("/api/bots/workflows", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ definition }),
    });
    expect(blockedWf.status).toBe(409);
    const blockedRoom = await app.request("/api/bots/rooms", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        name: "Blocked",
        mode: "standup",
        memberBotIds: ["bot_alpha"],
      }),
    });
    expect(blockedRoom.status).toBe(409);
  });

  it("creates, lists, and restores EncryptedBackups for desktop_owner only", async () => {
    const db = createBotTestDb();
    const homeDir = makeTempHome();
    mkdirSync(join(homeDir, "bots", "bot_alpha"), { recursive: true });
    writeFileSync(join(homeDir, "settings.json"), JSON.stringify({ theme: "dark" }), "utf8");
    writeFileSync(join(homeDir, "bots", "bot_alpha", "SOUL.md"), "# Alpha Bot", "utf8");

    const actorRef: { current: BotsP45Actor | undefined } = {
      current: { kind: "desktop_owner", id: "local-human" },
    };
    const app = createMountedApp({ db, homeDir, actorRef });

    const shortPassRes = await app.request("/api/bots/backups", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ passphrase: "short" }),
    });
    expect(shortPassRes.status).toBe(400);

    const passphrase = "correct-horse-battery-staple-2026";
    const createRes = await app.request("/api/bots/backups", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        passphrase,
        fileName: "test-snapshot.afbk",
        includeVault: false,
      }),
    });
    expect(createRes.status).toBe(201);
    const createJson = (await createRes.json()) as {
      fileName: string;
      fileCount: number;
      header: { vaultIncluded: boolean };
    };
    expect(createJson.fileName).toBe("test-snapshot.afbk");
    expect(createJson.fileCount).toBe(2);
    expect(createJson.header.vaultIncluded).toBe(false);
    expect(JSON.stringify(createJson)).not.toContain(passphrase);

    const listRes = await app.request("/api/bots/backups");
    expect(listRes.status).toBe(200);
    const listJson = (await listRes.json()) as {
      backups: Array<{ fileName: string; header: { bundleId: string } }>;
    };
    expect(listJson.backups).toHaveLength(1);
    expect(listJson.backups[0]?.fileName).toBe("test-snapshot.afbk");

    const wrongPassDir = makeTempHome();
    const wrongPassRes = await app.request("/api/bots/backups/restore", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        fileName: "test-snapshot.afbk",
        targetDir: wrongPassDir,
        passphrase: "wrong-passphrase-that-is-long-enough",
      }),
    });
    expect(wrongPassRes.status).toBe(403);

    const restoreDir = makeTempHome();
    const restoreRes = await app.request("/api/bots/backups/restore", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        fileName: "test-snapshot.afbk",
        targetDir: restoreDir,
        passphrase,
      }),
    });
    expect(restoreRes.status).toBe(200);
    const restoreJson = (await restoreRes.json()) as { restoredFileCount: number };
    expect(restoreJson.restoredFileCount).toBe(2);

    const nonEmptyRestoreRes = await app.request("/api/bots/backups/restore", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        fileName: "test-snapshot.afbk",
        targetDir: restoreDir,
        passphrase,
      }),
    });
    expect(nonEmptyRestoreRes.status).toBe(409);
  });

  it("streams live computer frames via GET /api/bots/:botId/computer/stream", async () => {
    const db = createBotTestDb();
    const homeDir = makeTempHome();
    const computerStream = createBotComputerStreamHub({ clock: () => 1_700_000_000_000 });
    const actorRef: { current: BotsP45Actor | undefined } = {
      current: { kind: "desktop_owner", id: "local-human" },
    };
    const app = createMountedApp({ db, homeDir, actorRef, computerStream });

    computerStream.publishFrame("bot_alpha", {
      mimeType: "image/jpeg",
      dataBase64: Buffer.from("snapshot-1").toString("base64"),
      width: 640,
      height: 360,
      dpr: 2,
      url: "https://example.com/live",
      title: "Live Computer View",
    });

    const sseRes = await app.request("/api/bots/bot_alpha/computer/stream?once=1");
    expect(sseRes.status).toBe(200);
    expect(sseRes.headers.get("content-type")).toContain("text/event-stream");
    const text = await sseRes.text();
    expect(text).toContain("event: status");
    expect(text).toContain("event: frame");
    expect(text).toContain("Live Computer View");
  });

  it("emits bot.workflow_updated, bot.page_updated, and bot.updated on P4.5 mutations while enforcing desktop_owner on page mutations", async () => {
    const db = createBotTestDb();
    const homeDir = makeTempHome();
    const nowRef = { current: 1_700_000_000_000 };
    const watchTextRef = { current: JSON.stringify({ items: [{ id: "i1", price: 10 }] }) };
    const actorRef: { current: BotsP45Actor | undefined } = {
      current: { kind: "mobile_owner", id: "mob-owner-1" },
    };
    const emitted: BotRealtimeEventType[] = [];
    const broadcaster = createBotRealtimeBroadcaster({
      hub: {
        broadcastBotEvent: (event) => {
          emitted.push(BotRealtimeEvent.parse(event));
        },
      },
      now: () => new Date(nowRef.current).toISOString(),
    });
    const app = createMountedApp({ db, homeDir, actorRef, nowRef, watchTextRef, broadcaster });

    const deniedPageRes = await app.request("/api/bots/bot_alpha/pages", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        pageId: "page_live_1",
        title: "Denied Page",
        sourceKind: "html_subset",
        htmlSource: "<p>Blocked</p>",
        assets: [],
      }),
    });
    expect(deniedPageRes.status).toBe(403);
    expect(emitted).toHaveLength(0);

    actorRef.current = { kind: "desktop_owner", id: "local-human" };

    const wfRes = await app.request("/api/bots/workflows", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        definition: {
          workflowId: "wf_live_1",
          version: 1,
          botId: "bot_alpha",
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
    });
    expect(wfRes.status).toBe(201);

    const createPageRes = await app.request("/api/bots/bot_alpha/pages", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        pageId: "page_live_1",
        title: "Live KPI Page",
        sourceKind: "html_subset",
        htmlSource: "<section><p>OK</p></section>",
        assets: [],
      }),
    });
    expect(createPageRes.status).toBe(201);

    const updatePageRes = await app.request("/api/bots/bot_alpha/pages", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        pageId: "page_live_1",
        title: "Live KPI Page v2",
        sourceKind: "html_subset",
        htmlSource: "<section><p>Updated</p></section>",
        assets: [],
      }),
    });
    expect(updatePageRes.status).toBe(200);

    const revokePageRes = await app.request("/api/bots/bot_alpha/pages/page_live_1/revoke", {
      method: "POST",
    });
    expect(revokePageRes.status).toBe(200);

    const watchEvalRes = await app.request("/api/bots/watches", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        spec: {
          watchId: "watch_live_1",
          botId: "bot_alpha",
          routineId: "rt_live_1",
          routineRev: 1,
          sourceUrl: "https://feeds.example.com/live.json",
          jsonPointer: "/items",
          itemKeyPointer: "/id",
        },
      }),
    });
    expect(watchEvalRes.status).toBe(201);

    const watchDisableRes = await app.request("/api/bots/watches", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ action: "set_disabled", watchId: "watch_live_1", disabled: true }),
    });
    expect(watchDisableRes.status).toBe(200);

    const roomRes = await app.request("/api/bots/rooms", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        roomId: "room_live_1",
        name: "Live Ops Room",
        mode: "pipeline",
        memberBotIds: ["bot_alpha", "bot_beta"],
      }),
    });
    expect(roomRes.status).toBe(201);

    expect(emitted.map((e) => e.type)).toEqual([
      "bot.workflow_updated",
      "bot.page_updated",
      "bot.page_updated",
      "bot.page_updated",
      "bot.updated",
      "bot.updated",
      "bot.updated",
      "bot.updated",
    ]);

    const pageEvents = emitted.filter(
      (e): e is Extract<BotRealtimeEventType, { type: "bot.page_updated" }> =>
        e.type === "bot.page_updated",
    );
    expect(pageEvents.map((e) => e.payload.action)).toEqual(["created", "updated", "revoked"]);
    expect(pageEvents[0]?.payload.pageId).toBe("page_live_1");
    expect(pageEvents[2]?.payload.visibility).toBe("private");
  });

  it("BLK-3: wires POST /api/bots/watches to botPlatform.subscriptions and triggerPipeline so abortRoutine and estop abort watches and queue wakes", async () => {
    const homeDir = makeTempHome();
    const opened = openDatabase(":memory:");
    try {
      new BotStore(opened.client, { skipSchemaInit: true }).createBot({
        botId: "bot_watch_p45",
        slug: "watch-p45",
        displayName: "Watch P45 Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256("watch-p45"),
        autonomyLevel: 1,
        execTier: 1,
      });
      opened.client
        .prepare(
          "INSERT INTO trigger_routine_state (routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state) VALUES (?, ?, NULL, 0, 'enabled')",
        )
        .run("rt_p45_watch", "bot_watch_p45");

      let feedItems: Array<{ id: string; price: number }> = [{ id: "i1", price: 10 }];
      const queuedRunIds: string[] = [];
      const botPlatform = createBotPlatformWiring({
        db: opened.client,
        homeDir,
        resolveRepoPath: () => homeDir,
        runners: singleRunner(runnerPort(() => undefined)),
        onTriggerRunQueued: (runId) => {
          queuedRunIds.push(runId);
        },
      });
      const app = new Hono();
      const api = new Hono();
      registerBotsP45Routes(api, {
        db: opened.client,
        homeDir,
        botPlatform,
        nowMs: () => 1_700_000_000_000,
        watchFetcher: {
          fetchText: () => JSON.stringify({ items: feedItems }),
        },
        resolveActor: () => ({ kind: "desktop_owner", id: "local-human" }),
        heartbeatIntervalMs: 0,
      });
      app.route("/api", api);

      const baseRes = await app.request("/api/bots/watches", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          spec: {
            watchId: "watch_p45_1",
            botId: "bot_watch_p45",
            routineId: "rt_p45_watch",
            routineRev: 1,
            sourceUrl: "https://feeds.example.com/p45.json",
            jsonPointer: "/items",
            itemKeyPointer: "/id",
          },
        }),
      });
      expect(baseRes.status).toBe(201);

      feedItems = [
        { id: "i1", price: 10 },
        { id: "i2", price: 42 },
      ];
      const changedRes = await app.request("/api/bots/watches", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          spec: {
            watchId: "watch_p45_1",
            botId: "bot_watch_p45",
            routineId: "rt_p45_watch",
            routineRev: 1,
            sourceUrl: "https://feeds.example.com/p45.json",
            jsonPointer: "/items",
            itemKeyPointer: "/id",
          },
        }),
      });
      expect(changedRes.status).toBe(200);
      expect(queuedRunIds).toHaveLength(1);
      const queuedRunId = queuedRunIds[0] ?? "";
      const queuedOccRow = opened.client
        .prepare("SELECT bot_id, routine_id FROM bot_occurrences WHERE run_id = ?")
        .get(queuedRunId) as { bot_id: string; routine_id: string } | undefined;
      expect(queuedOccRow).toEqual({
        bot_id: "bot_watch_p45",
        routine_id: "rt_p45_watch",
      });

      const abortedCount = botPlatform.subscriptions.abortRoutine("rt_p45_watch", "routine_paused");
      expect(abortedCount).toBeGreaterThanOrEqual(1);
      expect(botPlatform.triggerPipeline.setRoutineState("rt_p45_watch", "paused")).toBe(true);
      expect(botPlatform.triggerPipeline.getRoutine("rt_p45_watch")?.state).toBe("paused");
      feedItems = [
        { id: "i1", price: 10 },
        { id: "i2", price: 42 },
        { id: "i3", price: 99 },
      ];
      const abortedRes = await app.request("/api/bots/watches", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          spec: {
            watchId: "watch_p45_1",
            botId: "bot_watch_p45",
            routineId: "rt_p45_watch",
            routineRev: 1,
            sourceUrl: "https://feeds.example.com/p45.json",
            jsonPointer: "/items",
            itemKeyPointer: "/id",
          },
        }),
      });
      expect(abortedRes.status).toBe(200);
      const abortedJson = (await abortedRes.json()) as {
        result: { outcome: string; llmRunsTriggered: number };
      };
      expect(abortedJson.result.outcome).toBe("quiet_skip");
      expect(abortedJson.result.llmRunsTriggered).toBe(0);
      expect(queuedRunIds).toHaveLength(1);

      opened.client
        .prepare(
          "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?)",
        )
        .run(Date.now());
      const estopRes = await app.request("/api/bots/watches", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          spec: {
            watchId: "watch_p45_1",
            botId: "bot_watch_p45",
            routineId: "rt_p45_watch",
            routineRev: 1,
            sourceUrl: "https://feeds.example.com/p45.json",
            jsonPointer: "/items",
            itemKeyPointer: "/id",
          },
        }),
      });
      expect(estopRes.status).toBe(409);
    } finally {
      opened.close();
    }
  });

  it("MAJ-1+MJ6: promotes and activates owner-approved staged skill into bot_skill_catalog and bot_run_skill_activations", async () => {
    const homeDir = makeTempHome();
    const opened = openDatabase(":memory:");
    try {
      new BotStore(opened.client, { skipSchemaInit: true }).createBot({
        botId: "bot_promote_1",
        slug: "promote-1",
        displayName: "Promote Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256("promote-soul"),
        autonomyLevel: 1,
        execTier: 1,
      });
      const botPlatform = createBotPlatformWiring({
        db: opened.client,
        homeDir,
        resolveRepoPath: () => homeDir,
        runners: singleRunner(runnerPort(() => undefined)),
      });
      const skillUri = "skill://ops-audit";
      const skillMd = `---\nname: ops-audit\ndescription: Audit production telemetry safely\n---\nReview metrics and post concise report.\n`;
      vi.spyOn(botPlatform.outboundMcpClient, "skillsGet").mockResolvedValue({
        isDynamic: false,
        skill: {
          uri: skillUri,
          name: "ops-audit",
          description: "Audit production telemetry safely",
          resources: [
            {
              uri: `${skillUri}/SKILL.md`,
              digest: `sha256:${sha256(skillMd)}`,
              size: Buffer.byteLength(skillMd, "utf8"),
            },
          ],
        },
      } as never);
      vi.spyOn(botPlatform.outboundMcpClient, "resourcesRead").mockResolvedValue({
        contents: [
          {
            uri: `${skillUri}/SKILL.md`,
            text: skillMd,
          },
        ],
      } as never);

      const stagedRes = await botPlatform.skillStaging.stageAndVerifyFromMcp({
        botId: "bot_promote_1",
        serverId: "srv-skills",
        skillUri,
      });
      if (!stagedRes.ok) {
        throw new Error(`Expected stageAndVerifyFromMcp to succeed, got ${stagedRes.code}`);
      }

      const gitCommit = "f".repeat(40);
      const skillId = "ops-audit";
      const policyEpoch = 1;
      const runId = "run_promote_1";
      new BotRunRuntime(opened.client, {
        vault: botPlatform.ports.vault,
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "test" }) },
      }).createRun({
        runId,
        botId: "bot_promote_1",
        domain: "custom",
        chainId: "chain_promote_1",
        rootPrincipal: "owner",
        taint: false,
        authorityCeiling: 1,
        policyEpoch,
      });
      const payloadSha256 = computeSkillPromotePayloadSha256({
        botId: "bot_promote_1",
        serverId: "srv-skills",
        skillUri,
        manifestSha256: stagedRes.staged.manifestSha256,
        treeSha256: stagedRes.staged.treeSha256,
        skillId,
        gitCommit,
        policyEpoch,
      });
      const nowMs = Date.now();
      const createdApproval = createApprovalRequestRecord(
        opened.client,
        {
          approvalId: "appr_promote_1",
          botId: "bot_promote_1",
          runId,
          actionId: "act_promote_1",
          actionClass: "write_scoped",
          reversible: true,
          tainted: false,
          payloadSha256,
          ttlSec: 300,
        },
        nowMs,
      );
      approveRequestRecord(opened.client, createdApproval.approvalId, {
        channel: "desktop",
        approvedBy: "local-human",
        nowMs,
      });

      const app = new Hono();
      const api = new Hono();
      registerBotsP45Routes(api, {
        db: opened.client,
        homeDir,
        botPlatform,
        resolveActor: () => ({ kind: "desktop_owner", id: "local-human" }),
        heartbeatIntervalMs: 0,
      });
      app.route("/api", api);

      const promoteRes = await app.request(
        `/api/bots/bot_promote_1/skills/staged/${stagedRes.staged.stagingId}/promote`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            approvalId: createdApproval.approvalId,
            runId,
            skillId,
            gitCommit,
            policyEpoch,
          }),
        },
      );
      expect(promoteRes.status).toBe(200);
      const promoteJson = (await promoteRes.json()) as {
        promoted: boolean;
        skillId: string;
        activated: boolean;
      };
      expect(promoteJson.promoted).toBe(true);
      expect(promoteJson.skillId).toBe(skillId);
      expect(promoteJson.activated).toBe(true);

      const catalogStore = new SkillCatalogStore(opened.client, { skipSchemaInit: true });
      const catalogEntry = catalogStore.getSkill("bot_promote_1", skillId);
      expect(catalogEntry?.treeSha256).toBe(stagedRes.staged.treeSha256);
      const activations = catalogStore.listActivations(runId, "bot_promote_1");
      expect(activations).toHaveLength(1);
      expect(activations[0]?.skillId).toBe(skillId);
    } finally {
      opened.close();
    }
  });

  it("discovers and registers remote MCP connectors via HTTP route and on startup with graceful fallback when unreachable", async () => {
    const homeDir = mkdtempSync(join(tmpdir(), "bots-p45-mcp-"));
    const opened = openDatabase(":memory:");
    let discoverHits = 0;
    const mockMcpServer = createHttpServer((req, res) => {
      const chunks: Buffer[] = [];
      req.on("data", (chunk: Buffer) => chunks.push(chunk));
      req.on("end", () => {
        const body = JSON.parse(Buffer.concat(chunks).toString("utf8")) as {
          id?: unknown;
          method?: string;
        };
        if (body.method === "initialize" || body.method === "server/discover") {
          discoverHits += 1;
          res.writeHead(200, { "content-type": "application/json" });
          res.end(
            JSON.stringify({
              jsonrpc: "2.0",
              id: body.id ?? 1,
              result: {
                protocolVersion: "2026-07-28",
                resources: {},
                tools: { listChanged: false },
                tasks: { list: {}, cancel: {} },
                skills: {},
                files: {},
              },
            }),
          );
          return;
        }
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify({ jsonrpc: "2.0", id: body.id ?? 1, result: { ok: true } }));
      });
    });

    await new Promise<void>((resolveListen) => {
      mockMcpServer.listen(0, "127.0.0.1", () => resolveListen());
    });
    const addr = mockMcpServer.address();
    const port = typeof addr === "object" && addr ? addr.port : 0;
    const remoteMcpUrl = `http://127.0.0.1:${port}/mcp`;

    try {
      const botStore = new BotStore(opened.client);
      botStore.createBot({
        botId: "bot_mcp_remote",
        slug: "mcp-remote-bot",
        displayName: "MCP Remote Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256("soul-mcp-remote"),
        autonomyLevel: 1,
        execTier: 1,
      });

      const botPlatform = createBotPlatformWiring({
        db: opened.client,
        homeDir,
        runners: { home: () => ({}) as never } as never,
      });
      await botPlatform.extensionHost.init();

      const app = new Hono();
      const api = new Hono();
      registerBotsP45Routes(api, {
        db: opened.client,
        homeDir,
        botPlatform,
        resolveActor: () => ({ kind: "desktop_owner", id: "local-human" }),
        heartbeatIntervalMs: 0,
      });
      app.route("/api", api);

      const res = await app.request("/api/bots/bot_mcp_remote/mcp-connectors", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          connectorId: "remote_docs_mcp",
          url: remoteMcpUrl,
          verifiedReadOnly: true,
        }),
      });
      expect(res.status).toBe(201);
      const body = (await res.json()) as {
        ok: boolean;
        connectorId: string;
        discovered: boolean;
        capabilities?: { skills?: unknown; tasks?: unknown };
      };
      expect(body.ok).toBe(true);
      expect(body.connectorId).toBe("remote_docs_mcp");
      expect(body.discovered).toBe(true);
      expect(body.capabilities?.skills).toBeDefined();
      expect(discoverHits).toBeGreaterThanOrEqual(1);
      expect(botPlatform.nativeSkillServerIds.has("remote_docs_mcp")).toBe(true);

      const restartedPlatform = createBotPlatformWiring({
        db: opened.client,
        homeDir,
        runners: { home: () => ({}) as never } as never,
      });
      await restartedPlatform.extensionHost.init();
      const bootDiscovery = await restartedPlatform.discoverBotConnectionMcpEndpoints();
      expect(bootDiscovery).toEqual([{ serverId: "remote_docs_mcp", url: remoteMcpUrl, ok: true }]);
      expect(restartedPlatform.nativeSkillServerIds.has("remote_docs_mcp")).toBe(true);

      const unreachableRes = await app.request("/api/bots/bot_mcp_remote/mcp-connectors", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          connectorId: "offline_mcp",
          url: "http://127.0.0.1:1/mcp",
        }),
      });
      expect(unreachableRes.status).toBe(201);
      const unreachableBody = (await unreachableRes.json()) as {
        ok: boolean;
        discovered: boolean;
        discoveryError?: string;
      };
      expect(unreachableBody.ok).toBe(true);
      expect(unreachableBody.discovered).toBe(false);
      expect(unreachableBody.discoveryError).toBeTruthy();
    } finally {
      await new Promise<void>((resolveClose) => mockMcpServer.close(() => resolveClose()));
      opened.close();
      rmSync(homeDir, { recursive: true, force: true });
    }
  });
});
