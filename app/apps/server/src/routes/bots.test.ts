import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  BotRealtimeEvent,
  type BotRealtimeEvent as BotRealtimeEventType,
} from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createContainmentReader } from "../af/containment";
import type { ProjectionDb } from "../af/projection-db";
import {
  computeAfRunArtifactSha256,
  computeAfRunCompositeSha256,
} from "../bots/af-delegation/af-delegation";
import { resolveDelegationHostCapabilities } from "../bots/af-delegation/delegation-capabilities";
import { DESK_SERVER_LOCK_FILENAME } from "../bots/backup/backup-constants-and-schemas";
import { restoreEncryptedBackup } from "../bots/backup/encrypted-backup";
import { createApprovalRequestRecord } from "../bots/core/bot-approvals-store";
import { BotStore } from "../bots/core/bot-store";
import { ensureMemorySqliteSchema } from "../bots/memory/memory-sqlite-store";
import { createBotPlatformWiring } from "../bots/p45-wiring/adapters";
import { pollDueScheduledBotRoutines } from "../bots/p45-wiring/run-driver";
import { createRunnerBotModelExecutor, executeBotRunLive } from "../bots/runtime/bot-live-run";
import { BotRunRuntime, computeNeedsYouResumePayloadSha256 } from "../bots/runtime/run-fsm";
import { BUILTIN_SCENARIO_PACK_IDS, getBuiltinScenarioPack } from "../bots/scenarios/builtin-packs";
import { SkillCatalogStore } from "../bots/scenarios/skill-catalog-store";
import { computeSkillTreeSha256 } from "../bots/scenarios/skill-tree-verify";
import {
  isRoutineActiveForOutboxDispatch,
  OccurrenceOutbox,
} from "../bots/watches/occurrence-outbox";
import { openDatabase } from "../db/client";
import { EventStore } from "../events/store";
import { ShimRegistry } from "../extensions/shim-registry";
import { reconcileUnshippedExtensions } from "../extensions/unship-guard";
import { NetworkAccess } from "../network/access";
import { setRequestMobileSession } from "../network/ingress";
import { HttpListener } from "../network/listener";
import { RemoteAccessStore } from "../network/store";
import { ensureHome } from "../paths";
import { createBotRealtimeBroadcaster } from "../realtime/bot-events";
import { RunnerHub } from "../runner/hub";
import { startServer } from "../server";
import { createServices } from "../services/container";
import { type RunnerPort, runnerPort, singleRunner } from "../services/runner-port";
import { MemorySecretStore } from "../services/secrets";
import { SettingsStore } from "../settings-store";
import { createApi, resolveBotRouteActor } from "./api";
import { createBotsRoutes } from "./bots";
import { createBotsP45Routes } from "./bots-p45";

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

const LOOPBACK_ENV = { incoming: { socket: { remoteAddress: "127.0.0.1" } } };
const REMOTE_ENV = { incoming: { socket: { remoteAddress: "100.64.0.9" } } };

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function createHarness() {
  const homeDir = makeTempDir("afdesk-bots-routes-");
  const opened = openDatabase(":memory:");
  const db = opened.client;
  const afCalls: Array<{ kind: string; argv: string[] }> = [];
  const botPlatform = createBotPlatformWiring({
    db,
    homeDir,
    afInvoker: async (call) => {
      afCalls.push({ kind: call.kind, argv: [...call.argv] });
      return { code: 0, stdout: "{}", stderr: "" };
    },
    resolveRepoPath: () => homeDir,
    runners: singleRunner(runnerPort(() => undefined)),
  });
  const eventStore = new EventStore(opened.db);
  const broadcastEvents: BotRealtimeEventType[] = [];
  const broadcaster = createBotRealtimeBroadcaster({
    hub: {
      broadcastBotEvent: (event) => {
        broadcastEvents.push(BotRealtimeEvent.parse(event));
      },
    },
    store: eventStore,
  });
  const routes = createBotsRoutes({
    db,
    botPlatform,
    broadcaster,
    resolveActor: resolveBotRouteActor,
  });
  return {
    homeDir,
    db,
    botPlatform,
    routes,
    afCalls,
    eventStore,
    broadcastEvents,
    close: () => opened.close(),
  };
}

describe("bots HTTP routes & actor boundaries", () => {
  it("allows mobile:readonly on GET /api/bots/* and fails closed with 403 on all mutations", async () => {
    const h = createHarness();
    try {
      const botStore = new BotStore(h.db, { skipSchemaInit: true });
      const created = botStore.createBot({
        botId: "bot-ro-1",
        slug: "bot-ro-1",
        displayName: "ReadOnly Target",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-ro-1"),
        autonomyLevel: 1,
        execTier: 1,
      });

      const roGetPaths = [
        "/status",
        "/delegation/capabilities",
        "/",
        "/packs",
        "/approvals",
        `/${created.bot.botId}`,
        `/${created.bot.botId}/pages`,
        `/${created.bot.botId}/worktrees`,
        `/${created.bot.botId}/skills`,
        `/${created.bot.botId}/playbooks`,
        `/${created.bot.botId}/runs`,
      ];
      for (const path of roGetPaths) {
        const req = new Request(`http://127.0.0.1${path}`, { method: "GET" });
        setRequestMobileSession(req, { id: "mob-ro-1", scope: "mobile:readonly" });
        const res = await h.routes.request(req, undefined, REMOTE_ENV);
        expect(res.status, `GET ${path} for mobile:readonly`).toBe(200);
      }

      const roMutations: Array<{ method: string; path: string; body?: unknown }> = [
        {
          method: "POST",
          path: "/",
          body: { slug: "ro-blocked", displayName: "Blocked", role: "ops" },
        },
        { method: "PATCH", path: `/${created.bot.botId}`, body: { autonomyLevel: 2 } },
        { method: "DELETE", path: `/${created.bot.botId}` },
        { method: "POST", path: "/estop", body: { active: true } },
        { method: "POST", path: "/estop", body: { active: false } },
        {
          method: "POST",
          path: "/tickets/issue",
          body: {
            approvalId: "apr-1",
            action: "approve",
            payloadSha256: sha256Hex("x"),
            policyEpoch: 1,
          },
        },
        {
          method: "POST",
          path: "/tickets/dispatch",
          body: { kind: "control", action: "take_control" },
        },
        { method: "POST", path: "/delegations/del-1/verify" },
        { method: "POST", path: "/workspace/scan", body: { workspaceRoot: "/tmp" } },
        { method: "POST", path: "/packs/preview", body: { format: "native_recipe_v2", files: [] } },
        { method: "POST", path: `/${created.bot.botId}/runs`, body: { prompt: "ro blocked" } },
        {
          method: "PATCH",
          path: `/${created.bot.botId}/routines/rt-1`,
          body: { paused: false },
        },
      ];
      for (const mut of roMutations) {
        const req = new Request(`http://127.0.0.1${mut.path}`, {
          method: mut.method,
          headers: mut.body ? { "content-type": "application/json" } : undefined,
          body: mut.body ? JSON.stringify(mut.body) : undefined,
        });
        setRequestMobileSession(req, { id: "mob-ro-1", scope: "mobile:readonly" });
        const res = await h.routes.request(req, undefined, REMOTE_ENV);
        expect(res.status, `${mut.method} ${mut.path} for mobile:readonly`).toBe(403);
        const json = (await res.json()) as { error?: { code?: string } };
        expect(json.error?.code).toBe("mobile_scope_denied");
      }

      const unauthGet = await h.routes.request("/status", undefined, REMOTE_ENV);
      expect(unauthGet.status).toBe(401);
      const unauthPost = await h.routes.request(
        "/estop",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ active: true }),
        },
        REMOTE_ENV,
      );
      expect(unauthPost.status).toBe(401);
    } finally {
      h.close();
    }
  });

  it("supports full Bot CRUD, detail hydration, policy epoch bumping, and P4.5 path passthrough", async () => {
    const h = createHarness();
    try {
      const botStore = new BotStore(h.db, { skipSchemaInit: true });
      botStore.upsertProviderBinding({
        bindingId: "bind-ollama-1",
        harness: "ollama",
        model: "llama3.2",
        authMode: "vault_ref",
        vaultRef: "vault:provider.ollama.key",
        endpoint: "http://127.0.0.1:11434",
      });

      const mobileCreateReq = new Request("http://127.0.0.1/", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          slug: "mob-denied-bot",
          displayName: "Denied",
          role: "ops",
        }),
      });
      setRequestMobileSession(mobileCreateReq, { id: "mob-owner-1", scope: "mobile:standard" });
      const mobileCreateRes = await h.routes.request(mobileCreateReq, undefined, REMOTE_ENV);
      expect(mobileCreateRes.status).toBe(403);
      expect(((await mobileCreateRes.json()) as { error?: { code?: string } }).error?.code).toBe(
        "desktop_owner_required",
      );

      const createRes = await h.routes.request(
        "/",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            botId: "bot-crud-1",
            slug: "research-alpha",
            displayName: "Research Alpha",
            kind: "primary",
            role: "research",
            instructionsMd: "Summarize verified feeds only.",
            autonomyLevel: 1,
            execTier: 1,
            bindingId: "bind-ollama-1",
            capabilities: [{ capability: "net.fetch.public_https", scopeJson: "{}" }],
            guards: [
              {
                guard: "send",
                mode: "daily_allowance",
                dailyCap: 5,
                perActionCapMinor: null,
                tz: "UTC",
              },
            ],
          }),
        },
        LOOPBACK_ENV,
      );
      expect(createRes.status).toBe(201);
      const createdJson = (await createRes.json()) as {
        bot: { botId: string; policyEpoch: number; autonomyLevel: number; state: string };
        warnings: unknown[];
      };
      expect(createdJson.bot.botId).toBe("bot-crud-1");
      expect(createdJson.bot.autonomyLevel).toBe(1);
      expect(createdJson.bot.policyEpoch).toBe(1);

      const dupPrimaryRes = await h.routes.request(
        "/",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            slug: "second-primary",
            displayName: "Second Primary",
            kind: "primary",
            role: "ops",
          }),
        },
        LOOPBACK_ENV,
      );
      expect(dupPrimaryRes.status).toBe(409);

      const badGuardRes = await h.routes.request(
        "/",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            slug: "bad-fin-guard",
            displayName: "Bad Guard",
            role: "finance",
            guards: [
              {
                guard: "financial",
                mode: "daily_allowance",
                dailyCap: 10,
                perActionCapMinor: null,
                tz: "UTC",
              },
            ],
          }),
        },
        LOOPBACK_ENV,
      );
      expect(badGuardRes.status).toBe(400);

      botStore.updatePermissions("bot-crud-1", {
        connections: [
          {
            connectorId: "mail.imap",
            toolManifestSha256: sha256Hex("manifest-mail"),
            verifiedReadOnly: true,
            vaultRef: "vault:mail.imap.cred",
          },
        ],
      });

      const nowMs = Date.now();
      ensureMemorySqliteSchema(h.db);
      h.db
        .prepare(
          `INSERT INTO p4_bot_memory_notes (
            bot_id, note_id, title, body, body_sha256, provenance, status, source_run_id,
            source_taint, source_ref, pinned, priority, expires_at, created_at, updated_at,
            expiry_notice_emitted
          ) VALUES (?, ?, ?, ?, ?, 'owner', 'active', NULL, 0, NULL, 1, 10, NULL, ?, ?, 0)`,
        )
        .run(
          "bot-crud-1",
          "note-1",
          "Scope rule",
          "Stay read-only.",
          sha256Hex("Stay read-only."),
          nowMs,
          nowMs,
        );

      const outbox = new OccurrenceOutbox(h.db);
      outbox.enqueueOccurrenceAtomic({
        botId: "bot-crud-1",
        routineId: "rt-watch-1",
        routineRev: 1,
        source: "watch",
        externalOccurrenceKey: "watch-key-1",
        taint: 1,
        authorityCeiling: 1,
        payload: { delta: 1 },
        nowMs,
        cursorUpdate: {
          watchId: "w-1",
          botId: "bot-crud-1",
          routineId: "rt-watch-1",
          baselineRecorded: true,
          changeSeq: 1,
          lastDigestSha256: sha256Hex("d1"),
          watermark: { k: sha256Hex("v1") },
          consecutiveErrors: 0,
          needsYouCardId: null,
        },
      });

      const runtime = new BotRunRuntime(h.db, {
        vault: { get: () => null },
        now: () => nowMs,
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      runtime.createRun({
        runId: "run-detail-1",
        botId: "bot-crud-1",
        domain: "research",
        chainId: "chain-1",
        rootPrincipal: "owner",
        policyEpoch: 2,
      });
      runtime.transitionRun("run-detail-1", "RUNNING");
      h.db
        .prepare("UPDATE bot_runs SET tokens_used = 4200, updated_at = ? WHERE run_id = ?")
        .run(nowMs, "run-detail-1");
      h.db
        .prepare(
          `INSERT INTO bot_deliverables (
            deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256, bytes,
            vault_ref, receipt_state, required, signoff_required
          ) VALUES (?, ?, ?, NULL, 'bot', 'research_report', ?, 512, 'sha256:abc', 'SEALED', 1, 0)`,
        )
        .run("deliv-1", "run-detail-1", "bot-crud-1", sha256Hex("report-1"));

      const detailRes = await h.routes.request("/bot-crud-1", undefined, LOOPBACK_ENV);
      expect(detailRes.status).toBe(200);
      const detail = (await detailRes.json()) as {
        bot: { botId: string; policyEpoch: number };
        providerBinding: { bindingId: string } | null;
        currentRunId: string | null;
        memoryNotes: Array<{ noteId: string }>;
        guards: Array<{ guard: string }>;
        capabilities: Array<{ capability: string }>;
        routines: Array<{ routineId: string }>;
        deliverables: Array<{ deliverableId: string; receiptState: string }>;
        vaultCredentialRefs: Array<{ refId: string; connectorId: string }>;
        usageSummary: {
          windowHours: number;
          tokens24h: number;
          runCount24h: number;
          activeRunCount: number;
        };
      };
      expect(detail.bot.botId).toBe("bot-crud-1");
      expect(detail.providerBinding?.bindingId).toBe("bind-ollama-1");
      expect(detail.currentRunId).toBe("run-detail-1");
      expect(detail.memoryNotes.map((n) => n.noteId)).toEqual(["note-1"]);
      expect(detail.guards.map((g) => g.guard)).toEqual(["send"]);
      expect(detail.capabilities.map((c) => c.capability)).toEqual(["net.fetch.public_https"]);
      expect(detail.routines.map((r) => r.routineId)).toEqual(["rt-watch-1"]);
      expect(detail.deliverables.map((d) => d.deliverableId)).toEqual(["deliv-1"]);
      expect(detail.vaultCredentialRefs.map((v) => v.refId).sort()).toEqual([
        "vault:mail.imap.cred",
        "vault:provider.ollama.key",
      ]);
      expect(detail.usageSummary.windowHours).toBe(24);
      expect(detail.usageSummary.tokens24h).toBe(4200);
      expect(detail.usageSummary.runCount24h).toBe(1);
      expect(detail.usageSummary.activeRunCount).toBe(1);

      const pendingApr = createApprovalRequestRecord(
        h.db,
        {
          approvalId: "apr-before-patch",
          botId: "bot-crud-1",
          runId: "run-detail-1",
          actionId: "act-patch",
          actionClass: "send",
          reversible: false,
          tainted: false,
          payloadSha256: sha256Hex("before-patch"),
          ttlSec: 300,
        },
        nowMs,
      );
      expect(pendingApr.policyEpoch).toBe(detail.bot.policyEpoch);

      const patchRes = await h.routes.request(
        "/bot-crud-1",
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            displayName: "Research Alpha Updated",
            autonomyLevel: 2,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(patchRes.status).toBe(200);
      const patched = (await patchRes.json()) as {
        bot: { displayName: string; autonomyLevel: number; policyEpoch: number };
      };
      expect(patched.bot.displayName).toBe("Research Alpha Updated");
      expect(patched.bot.autonomyLevel).toBe(2);
      expect(patched.bot.policyEpoch).toBe(detail.bot.policyEpoch + 1);
      const voidedRow = h.db
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = 'apr-before-patch'")
        .get() as { status: string };
      expect(voidedRow.status).toBe("void");

      const deleteRes = await h.routes.request("/bot-crud-1", { method: "DELETE" }, LOOPBACK_ENV);
      expect(deleteRes.status).toBe(200);
      const deleted = (await deleteRes.json()) as { archived: boolean; bot: { state: string } };
      expect(deleted.archived).toBe(true);
      expect(deleted.bot.state).toBe("archived");

      const listDefaultRes = await h.routes.request("/", undefined, LOOPBACK_ENV);
      const listDefault = (await listDefaultRes.json()) as { bots: Array<{ botId: string }> };
      expect(listDefault.bots).toHaveLength(0);

      const listAllRes = await h.routes.request("/?includeArchived=true", undefined, LOOPBACK_ENV);
      const listAll = (await listAllRes.json()) as { bots: Array<{ botId: string }> };
      expect(listAll.bots.map((b) => b.botId)).toEqual(["bot-crud-1"]);

      const patchArchivedRes = await h.routes.request(
        "/bot-crud-1",
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ displayName: "Should Fail" }),
        },
        LOOPBACK_ENV,
      );
      expect(patchArchivedRes.status).toBe(409);

      const combinedApp = new Hono().route("/bots", h.routes).route(
        "/bots",
        new Hono().get("/rooms", (c) => c.json({ rooms: [{ roomId: "r-1" }] })),
      );
      const roomsRes = await combinedApp.request("/bots/rooms", undefined, LOOPBACK_ENV);
      expect(roomsRes.status).toBe(200);
      expect(
        ((await roomsRes.json()) as { rooms: Array<{ roomId: string }> }).rooms[0]?.roomId,
      ).toBe("r-1");
    } finally {
      h.close();
    }
  });

  it("exposes all 8 built-in scenario packs via GET /api/bots/packs", async () => {
    const h = createHarness();
    try {
      const res = await h.routes.request("/packs", undefined, LOOPBACK_ENV);
      expect(res.status).toBe(200);
      const json = (await res.json()) as {
        packs: Array<{
          packId: string;
          autonomyLevel: number;
          providerBinding: unknown;
          enabledCapabilities: unknown[];
        }>;
      };
      expect(json.packs).toHaveLength(8);
      expect(json.packs.map((p) => p.packId)).toEqual([...BUILTIN_SCENARIO_PACK_IDS]);
      for (const pack of json.packs) {
        expect(pack.autonomyLevel).toBe(0);
        expect(pack.providerBinding).toBeNull();
        expect(pack.enabledCapabilities).toEqual([]);
      }
    } finally {
      h.close();
    }
  });

  it("lists pending approvals/cards and verifies desktop-owner ActionTicket issue + dispatch & NEEDS_YOU answer", async () => {
    const h = createHarness();
    try {
      const botStore = new BotStore(h.db, { skipSchemaInit: true });
      botStore.createBot({
        botId: "bot-apr-1",
        slug: "bot-apr-1",
        displayName: "Approvals Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-apr-1"),
        autonomyLevel: 1,
        execTier: 1,
      });

      const nowMs = Date.now();
      const sendSha = sha256Hex("send-email-1");
      createApprovalRequestRecord(
        h.db,
        {
          approvalId: "apr-send-1",
          botId: "bot-apr-1",
          runId: "run-apr-1",
          actionId: "mail.send",
          actionClass: "send",
          reversible: false,
          tainted: false,
          payloadSha256: sendSha,
          ttlSec: 300,
        },
        nowMs,
      );

      const signoffSha = sha256Hex("signoff-deck-1");
      createApprovalRequestRecord(
        h.db,
        {
          approvalId: "apr-signoff-1",
          botId: "bot-apr-1",
          runId: "run-apr-2",
          actionId: "deck.seal",
          actionClass: "deliverable_signoff",
          reversible: false,
          tainted: false,
          payloadSha256: signoffSha,
          ttlSec: 300,
        },
        nowMs,
      );

      h.db
        .prepare(
          "INSERT INTO trigger_routine_state (routine_id, last_precheck_sha256, consecutive_precheck_failures, state) VALUES ('rt-noisy-1', NULL, 0, 'enabled')",
        )
        .run();
      const pauseSha = sha256Hex("pause-rt-noisy-1");
      h.botPlatform.ticketStore.registerApproval({
        approvalId: "apr-gov-1",
        cardId: "rt-noisy-1",
        botId: "bot-apr-1",
        payloadSha256: pauseSha,
        policyEpoch: 1,
        riskClass: "governance",
      });

      const runtime = new BotRunRuntime(h.db, {
        vault: { get: () => null },
        now: () => nowMs,
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      runtime.createRun({
        runId: "run-needs-you-1",
        botId: "bot-apr-1",
        domain: "research",
        chainId: "chain-ny-1",
        rootPrincipal: "owner",
        policyEpoch: 1,
      });
      runtime.transitionRun("run-needs-you-1", "NEEDS_YOU", { reasonCode: "question_pending" });

      const approvalsRes = await h.routes.request("/approvals", undefined, LOOPBACK_ENV);
      expect(approvalsRes.status).toBe(200);
      const approvalsJson = (await approvalsRes.json()) as {
        estop: boolean;
        approvals: Array<{ approvalId: string; cardId: string; riskClass: string }>;
        cards: Array<{
          cardId: string;
          approvalId: string;
          kind: string;
          payloadSha256: string;
          policyEpoch: number;
          runId: string;
          botId: string;
        }>;
      };
      expect(approvalsJson.estop).toBe(false);
      expect(approvalsJson.approvals.map((a) => a.approvalId).sort()).toEqual([
        "apr-gov-1",
        "apr-send-1",
        "apr-signoff-1",
      ]);
      const cardKinds = approvalsJson.cards.map((c) => c.kind).sort();
      expect(cardKinds).toEqual(["approval", "governance", "question", "signoff"]);

      const mobileIssueReq = new Request("http://127.0.0.1/tickets/issue", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          approvalId: "apr-send-1",
          action: "approve",
          payloadSha256: sendSha,
          policyEpoch: 1,
        }),
      });
      setRequestMobileSession(mobileIssueReq, { id: "mob-owner-1", scope: "mobile:standard" });
      const mobileIssueRes = await h.routes.request(mobileIssueReq, undefined, REMOTE_ENV);
      // Issuing is harmless; the biometric gate is at dispatch (bots-biometric-signing.test.ts).
      expect(mobileIssueRes.status).toBe(201);
      expect(
        ((await mobileIssueRes.json()) as { ticket: { channel: string } }).ticket.channel,
      ).toBe("mobile");

      const issueSendRes = await h.routes.request(
        "/tickets/issue",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            approvalId: "apr-send-1",
            action: "approve",
            payloadSha256: sendSha,
            policyEpoch: 1,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(issueSendRes.status).toBe(201);
      const issuedSend = (await issueSendRes.json()) as {
        ticket: { mac: string; ticketId: string };
      };

      const tamperedRes = await h.routes.request(
        "/tickets/dispatch",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            kind: "ticket",
            ticket: { ...issuedSend.ticket, mac: "0".repeat(64) },
          }),
        },
        LOOPBACK_ENV,
      );
      expect(tamperedRes.status).toBe(403);
      expect(((await tamperedRes.json()) as { error?: { code?: string } }).error?.code).toBe(
        "invalid_mac",
      );

      const dispatchSendRes = await h.routes.request(
        "/tickets/dispatch",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ kind: "ticket", ticket: issuedSend.ticket }),
        },
        LOOPBACK_ENV,
      );
      expect(dispatchSendRes.status).toBe(200);
      expect(
        (
          h.db
            .prepare("SELECT status FROM bot_approvals WHERE approval_id = 'apr-send-1'")
            .get() as { status: string }
        ).status,
      ).toBe("approved");

      const replayRes = await h.routes.request(
        "/tickets/dispatch",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ kind: "ticket", ticket: issuedSend.ticket }),
        },
        LOOPBACK_ENV,
      );
      expect(replayRes.status).toBe(409);

      const issueSignoffRes = await h.routes.request(
        "/tickets/issue",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            approvalId: "apr-signoff-1",
            action: "signoff",
            payloadSha256: signoffSha,
            policyEpoch: 1,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(issueSignoffRes.status).toBe(201);
      const issuedSignoff = (await issueSignoffRes.json()) as { ticket: unknown };
      const dispatchSignoffRes = await h.routes.request(
        "/tickets/dispatch",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ kind: "ticket", ticket: issuedSignoff.ticket }),
        },
        LOOPBACK_ENV,
      );
      expect(dispatchSignoffRes.status).toBe(200);

      const issuePauseRes = await h.routes.request(
        "/tickets/issue",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            approvalId: "apr-gov-1",
            cardId: "rt-noisy-1",
            action: "pause_routine",
            payloadSha256: pauseSha,
            policyEpoch: 1,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(issuePauseRes.status).toBe(201);
      const issuedPause = (await issuePauseRes.json()) as { ticket: unknown };
      const dispatchPauseRes = await h.routes.request(
        "/tickets/dispatch",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ kind: "ticket", ticket: issuedPause.ticket }),
        },
        LOOPBACK_ENV,
      );
      expect(dispatchPauseRes.status).toBe(200);
      expect(
        (
          h.db
            .prepare("SELECT state FROM trigger_routine_state WHERE routine_id = 'rt-noisy-1'")
            .get() as { state: string }
        ).state,
      ).toBe("paused");

      const questionCard = approvalsJson.cards.find((c) => c.kind === "question");
      expect(questionCard).toBeDefined();
      const currentNyRun = runtime.requireRun("run-needs-you-1");
      expect(questionCard?.payloadSha256).toBe(
        computeNeedsYouResumePayloadSha256({
          runId: "run-needs-you-1",
          to: "RUNNING",
          lastEventSeq: currentNyRun.lastEventSeq,
          lastEventSha256: currentNyRun.lastEventSha256,
        }),
      );

      const mobileAnswerReq = new Request("http://127.0.0.1/tickets/dispatch", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          kind: "answer",
          cardId: questionCard?.cardId,
          botId: "bot-apr-1",
          runId: "run-needs-you-1",
          selectedOption: "Resume run",
          payloadSha256: questionCard?.payloadSha256,
          policyEpoch: 1,
        }),
      });
      setRequestMobileSession(mobileAnswerReq, { id: "mob-owner-1", scope: "mobile:standard" });
      expect((await h.routes.request(mobileAnswerReq, undefined, REMOTE_ENV)).status).toBe(403);

      const answerRes = await h.routes.request(
        "/tickets/dispatch",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            kind: "answer",
            cardId: questionCard?.cardId,
            botId: "bot-apr-1",
            runId: "run-needs-you-1",
            selectedOption: "Resume run",
            payloadSha256: questionCard?.payloadSha256,
            policyEpoch: 1,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(answerRes.status).toBe(200);
      const answerJson = (await answerRes.json()) as { nextState: string };
      expect(answerJson.nextState).toBe("RUNNING");
      expect(runtime.requireRun("run-needs-you-1").state).toBe("RUNNING");
    } finally {
      h.close();
    }
  });

  it("enforces E-Stop engage (mobile_owner + desktop_owner) vs clear (desktop_owner only) without touching af runs", async () => {
    const h = createHarness();
    try {
      const botStore = new BotStore(h.db, { skipSchemaInit: true });
      botStore.createBot({
        botId: "bot-es-1",
        slug: "bot-es-1",
        displayName: "Estop Target",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-es-1"),
        autonomyLevel: 1,
        execTier: 1,
      });

      const nowMs = Date.now();
      createApprovalRequestRecord(
        h.db,
        {
          approvalId: "apr-es-1",
          botId: "bot-es-1",
          runId: "run-es-1",
          actionId: "send-1",
          actionClass: "send",
          reversible: false,
          tainted: false,
          payloadSha256: sha256Hex("es-payload"),
          ttlSec: 300,
        },
        nowMs,
      );

      const runtime = new BotRunRuntime(h.db, {
        vault: { get: () => null },
        now: () => nowMs,
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      runtime.createRun({
        runId: "run-es-1",
        botId: "bot-es-1",
        domain: "custom",
        chainId: "chain-es-1",
        rootPrincipal: "owner",
      });
      runtime.transitionRun("run-es-1", "RUNNING");
      runtime.planStep({
        stepId: "step-es-1",
        runId: "run-es-1",
        kind: "tool",
        actionClass: "send",
        sideEffect: true,
      });
      runtime.startStep("step-es-1");

      const mobileEngageReq = new Request("http://127.0.0.1/estop", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ active: true, reason: "emergency" }),
      });
      setRequestMobileSession(mobileEngageReq, { id: "mob-owner-1", scope: "mobile:standard" });
      const engageRes = await h.routes.request(mobileEngageReq, undefined, REMOTE_ENV);
      expect(engageRes.status).toBe(200);
      const engaged = (await engageRes.json()) as {
        estop: boolean;
        estopEpoch: number;
        bumpedBots: number;
        voidedApprovals: number;
        estoppedRuns: number;
        updatedSteps: number;
        actorKind: string;
      };
      expect(engaged.estop).toBe(true);
      expect(engaged.estopEpoch).toBeGreaterThanOrEqual(1);
      expect(engaged.bumpedBots).toBe(1);
      expect(engaged.voidedApprovals).toBe(1);
      expect(engaged.estoppedRuns).toBe(1);
      expect(engaged.updatedSteps).toBe(1);
      expect(engaged.actorKind).toBe("mobile_owner");
      expect(h.afCalls).toHaveLength(0);

      expect(botStore.getBot("bot-es-1")?.state).toBe("estopped");
      expect(runtime.requireRun("run-es-1").state).toBe("ESTOPPED");
      expect(runtime.getStep("step-es-1")?.state).toBe("uncertain");
      expect(h.botPlatform.takeover.getState()).toBe("ESTOPPED");

      const blockedActivateRes = await h.routes.request(
        "/bot-es-1",
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ state: "active" }),
        },
        LOOPBACK_ENV,
      );
      expect(blockedActivateRes.status).toBe(409);

      const mobileClearReq = new Request("http://127.0.0.1/estop", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ active: false }),
      });
      setRequestMobileSession(mobileClearReq, { id: "mob-owner-1", scope: "mobile:standard" });
      const mobileClearRes = await h.routes.request(mobileClearReq, undefined, REMOTE_ENV);
      expect(mobileClearRes.status).toBe(403);
      expect(((await mobileClearRes.json()) as { error?: { code?: string } }).error?.code).toBe(
        "desktop_owner_required",
      );

      const desktopClearRes = await h.routes.request(
        "/estop",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ active: false }),
        },
        LOOPBACK_ENV,
      );
      expect(desktopClearRes.status).toBe(200);
      const cleared = (await desktopClearRes.json()) as {
        estop: boolean;
        pausedBots: number;
        channel: string;
      };
      expect(cleared.estop).toBe(false);
      expect(cleared.pausedBots).toBe(1);
      expect(cleared.channel).toBe("desktop");
      expect(botStore.getBot("bot-es-1")?.state).toBe("paused");

      const statusRes = await h.routes.request("/status", undefined, LOOPBACK_ENV);
      expect(statusRes.status).toBe(200);
      const statusJson = (await statusRes.json()) as { estop: boolean; estopEpoch: number };
      expect(statusJson.estop).toBe(false);
      expect(statusJson.estopEpoch).toBe(engaged.estopEpoch);
    } finally {
      h.close();
    }
  });

  it("blocks POST /api/bots during E-Stop, flushes credentialBroker grants on E-Stop, and cross-checks bot_approvals expiry on pre-registered tickets/issue", async () => {
    const h = createHarness();
    try {
      const botStore = new BotStore(h.db, { skipSchemaInit: true });
      botStore.createBot({
        botId: "bot-reg-1",
        slug: "bot-reg-1",
        displayName: "Regression Target",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-reg-1"),
        autonomyLevel: 1,
        execTier: 1,
      });

      const nowMs = Date.now();
      const expSha = sha256Hex("pre-registered-expiring-action");
      createApprovalRequestRecord(
        h.db,
        {
          approvalId: "apr-prereg-exp",
          botId: "bot-reg-1",
          runId: "run-reg-1",
          actionId: "mail.send",
          actionClass: "send",
          reversible: false,
          tainted: false,
          payloadSha256: expSha,
          ttlSec: 300,
        },
        nowMs - 400_000,
      );
      h.botPlatform.ticketStore.registerApproval({
        approvalId: "apr-prereg-exp",
        cardId: "card-prereg-exp",
        botId: "bot-reg-1",
        payloadSha256: expSha,
        policyEpoch: 1,
        riskClass: "send",
      });

      const expiredIssueRes = await h.routes.request(
        "/tickets/issue",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            approvalId: "apr-prereg-exp",
            action: "approve",
            payloadSha256: expSha,
            policyEpoch: 1,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(expiredIssueRes.status).toBe(409);
      expect(((await expiredIssueRes.json()) as { error?: { code?: string } }).error?.code).toBe(
        "approval_not_pending",
      );

      const deniedSha = sha256Hex("pre-registered-denied-action");
      createApprovalRequestRecord(
        h.db,
        {
          approvalId: "apr-prereg-denied",
          botId: "bot-reg-1",
          runId: "run-reg-2",
          actionId: "mail.send",
          actionClass: "send",
          reversible: false,
          tainted: false,
          payloadSha256: deniedSha,
          ttlSec: 300,
        },
        nowMs,
      );
      h.botPlatform.ticketStore.registerApproval({
        approvalId: "apr-prereg-denied",
        cardId: "card-prereg-denied",
        botId: "bot-reg-1",
        payloadSha256: deniedSha,
        policyEpoch: 1,
        riskClass: "send",
      });
      h.db
        .prepare(
          "UPDATE bot_approvals SET status = 'denied' WHERE approval_id = 'apr-prereg-denied'",
        )
        .run();

      const deniedIssueRes = await h.routes.request(
        "/tickets/issue",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            approvalId: "apr-prereg-denied",
            action: "approve",
            payloadSha256: deniedSha,
            policyEpoch: 1,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(deniedIssueRes.status).toBe(409);
      expect(((await deniedIssueRes.json()) as { error?: { code?: string } }).error?.code).toBe(
        "approval_not_pending",
      );

      h.botPlatform.credentialBroker.issueToken({
        botId: "bot-reg-1",
        runId: "run-reg-1",
        turnId: "turn-reg-1",
        provider: "openai",
        upstreamHost: "api.example.com",
        secretValue: "sk-test-broker-secret-value-1234",
        peerSocketId: "sock-reg-1",
      });
      expect(h.botPlatform.credentialBroker.activeGrantCount()).toBe(1);

      const engageRes = await h.routes.request(
        "/estop",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ active: true }),
        },
        LOOPBACK_ENV,
      );
      expect(engageRes.status).toBe(200);
      expect(h.botPlatform.credentialBroker.activeGrantCount()).toBe(0);

      const createDuringEstopRes = await h.routes.request(
        "/",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            slug: "blocked-during-estop",
            displayName: "Blocked Bot",
            role: "ops",
          }),
        },
        LOOPBACK_ENV,
      );
      expect(createDuringEstopRes.status).toBe(409);
      expect(
        ((await createDuringEstopRes.json()) as { error?: { code?: string } }).error?.code,
      ).toBe("E_ESTOP");
    } finally {
      h.close();
    }
  });

  it("emits typed secret-free bot.* realtime WS events across CRUD, E-Stop, packs, approvals, tickets, and deliverable signoff", async () => {
    const h = createHarness();
    try {
      const createRes = await h.routes.request(
        "/",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            botId: "bot-ws-1",
            slug: "ws-alpha",
            displayName: "WS Alpha",
            kind: "primary",
            role: "ops",
            instructionsMd: "Handle routine ops.",
          }),
        },
        LOOPBACK_ENV,
      );
      expect(createRes.status).toBe(201);

      const patchRes = await h.routes.request(
        "/bot-ws-1",
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ displayName: "WS Alpha Renamed", state: "paused" }),
        },
        LOOPBACK_ENV,
      );
      expect(patchRes.status).toBe(200);

      const resumePatchRes = await h.routes.request(
        "/bot-ws-1",
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ state: "active" }),
        },
        LOOPBACK_ENV,
      );
      expect(resumePatchRes.status).toBe(200);

      const recipeFiles = [
        {
          relPath: "pack.recipe.json",
          contentUtf8: JSON.stringify({
            schema: "agentflow.bot-recipe/2",
            name: "WS Pack Bot",
            role: "research",
            category: "research_watch",
            soulTemplate: "Watch public feeds.",
          }),
        },
      ];
      const previewRes = await h.routes.request(
        "/packs/preview",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ format: "native_recipe_v2", files: recipeFiles }),
        },
        LOOPBACK_ENV,
      );
      expect(previewRes.status).toBe(200);
      const preview = (await previewRes.json()) as { intentId: string; previewSha256: string };

      const createInstallAprRes = await h.routes.request(
        "/packs/install-approvals",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            intentId: preview.intentId,
            payloadSha256: preview.previewSha256,
            policyEpoch: 1,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(createInstallAprRes.status).toBe(201);
      const installApr = (await createInstallAprRes.json()) as {
        approval: { approvalId: string };
      };

      const approveInstallRes = await h.routes.request(
        `/packs/install-approvals/${installApr.approval.approvalId}/approve`,
        { method: "POST" },
        LOOPBACK_ENV,
      );
      expect(approveInstallRes.status).toBe(200);

      const commitRes = await h.routes.request(
        "/packs/commit",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            intentId: preview.intentId,
            previewSha256: preview.previewSha256,
            approvalId: installApr.approval.approvalId,
            policyEpoch: 1,
            files: recipeFiles,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(commitRes.status).toBe(200);

      const nowMs = Date.now();
      const signoffSha = sha256Hex("deliverable-ws-seal");
      createApprovalRequestRecord(
        h.db,
        {
          approvalId: "apr-ws-signoff",
          botId: "bot-ws-1",
          runId: "run-ws-1",
          actionId: "report.seal",
          actionClass: "deliverable_signoff",
          reversible: false,
          tainted: false,
          payloadSha256: signoffSha,
          ttlSec: 300,
        },
        nowMs,
      );
      const runRuntime = new BotRunRuntime(h.db, {
        vault: { get: () => null },
        now: () => nowMs,
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      runRuntime.createRun({
        runId: "run-ws-1",
        botId: "bot-ws-1",
        domain: "research",
        chainId: "chain-ws-1",
        rootPrincipal: "owner",
        policyEpoch: 1,
      });
      runRuntime.transitionRun("run-ws-1", "RUNNING");
      h.db
        .prepare(
          `INSERT INTO bot_deliverables (
            deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256, bytes,
            vault_ref, receipt_state, required, signoff_required, signoff_approval_id,
            sealed_sha256, sealed_at
          ) VALUES (?, ?, ?, NULL, 'bot', 'research_report', ?, 128, 'sha256:vaultref', 'SEALED', 1, 1, ?, ?, ?)`,
        )
        .run(
          "deliv-ws-1",
          "run-ws-1",
          "bot-ws-1",
          signoffSha,
          "apr-ws-signoff",
          sha256Hex("sealed-ws-1"),
          nowMs,
        );

      const issueSignoffRes = await h.routes.request(
        "/tickets/issue",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            approvalId: "apr-ws-signoff",
            action: "signoff",
            payloadSha256: signoffSha,
            policyEpoch: 1,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(issueSignoffRes.status).toBe(201);
      const issuedSignoff = (await issueSignoffRes.json()) as { ticket: unknown };
      const dispatchSignoffRes = await h.routes.request(
        "/tickets/dispatch",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ kind: "ticket", ticket: issuedSignoff.ticket }),
        },
        LOOPBACK_ENV,
      );
      expect(dispatchSignoffRes.status).toBe(200);

      const takeControlRes = await h.routes.request(
        "/tickets/dispatch",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ kind: "control", action: "take_control" }),
        },
        LOOPBACK_ENV,
      );
      expect(takeControlRes.status).toBe(200);

      const estopOnRes = await h.routes.request(
        "/estop",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ active: true, reason: "ws_test_engage" }),
        },
        LOOPBACK_ENV,
      );
      expect(estopOnRes.status).toBe(200);

      const estopOffRes = await h.routes.request(
        "/estop",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ active: false, reason: "ws_test_release" }),
        },
        LOOPBACK_ENV,
      );
      expect(estopOffRes.status).toBe(200);

      const deleteRes = await h.routes.request("/bot-ws-1", { method: "DELETE" }, LOOPBACK_ENV);
      expect(deleteRes.status).toBe(200);

      const types = h.broadcastEvents.map((e) => e.type);
      expect(types).toContain("bot.updated");
      expect(types).toContain("bot.status_changed");
      expect(types).toContain("bot.approval_created");
      expect(types).toContain("bot.approval_resolved");
      expect(types).toContain("bot.deliverable_sealed");
      expect(types).toContain("bot.estop_changed");

      const estopEvents = h.broadcastEvents.filter(
        (e): e is Extract<BotRealtimeEventType, { type: "bot.estop_changed" }> =>
          e.type === "bot.estop_changed",
      );
      expect(estopEvents.map((e) => e.payload.active)).toEqual([true, false]);

      const archivedEvent = h.broadcastEvents.find(
        (e) =>
          e.type === "bot.updated" &&
          e.payload.botId === "bot-ws-1" &&
          e.payload.action === "archived",
      );
      expect(archivedEvent).toBeDefined();

      const persisted = h.eventStore.listAfter(0, 100);
      expect(persisted.length).toBe(h.broadcastEvents.length);
      expect(JSON.stringify(h.broadcastEvents)).not.toContain("vaultref");
    } finally {
      h.close();
    }
  });

  it("wires BotRealtimeBroadcaster from createApi into both createBotsRoutes and createBotsP45Routes", async () => {
    const homeDir = makeTempDir("afdesk-api-bot-ws-");
    const paths = ensureHome(homeDir);
    const opened = openDatabase(":memory:");
    const store = new EventStore(opened.db);
    const runners = new RunnerHub({ db: opened.db, store, mcpUpstreamUrl: () => "" });
    const services = createServices({
      db: opened.db,
      store,
      paths,
      settings: new SettingsStore(paths.settings),
      runner: runners.home(),
      secrets: new MemorySecretStore(),
      projectsDir: join(homeDir, "clones"),
    });
    const botPlatform = createBotPlatformWiring({
      db: opened.client,
      homeDir,
      afInvoker: async () => ({ code: 0, stdout: "{}", stderr: "" }),
      resolveRepoPath: () => homeDir,
      runners: singleRunner(runnerPort(() => undefined)),
    });
    const hubEvents: BotRealtimeEventType[] = [];
    const api = createApi({
      services,
      botDb: opened.client,
      botPlatform,
      botRealtimeHub: {
        broadcastBotEvent: (event) => {
          hubEvents.push(BotRealtimeEvent.parse(event));
        },
      },
      runnerStatus: () => runners.status(),
      startedAt: Date.now(),
      shutdown: () => {},
      network: {
        network: new NetworkAccess({
          listener: new HttpListener(createServer()),
          store: new RemoteAccessStore(paths.remoteAccess),
        }),
        token: "test-token",
        sessionCookie: () => "session-cookie",
        tokenCookie: () => "token-cookie",
      },
    });

    try {
      const createRes = await api.request(
        "/bots",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            botId: "bot-api-ws-1",
            slug: "api-ws-bot",
            displayName: "API WS Bot",
            kind: "primary",
            role: "ops",
          }),
        },
        LOOPBACK_ENV,
      );
      expect(createRes.status).toBe(201);

      const wfRes = await api.request(
        "/bots/workflows",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            definition: {
              workflowId: "wf-api-ws-1",
              version: 1,
              botId: "bot-api-ws-1",
              steps: [
                {
                  kind: "check",
                  stepName: "ready",
                  predicate: { stateKey: "ready", op: "equals", expected: true },
                },
              ],
            },
            initialState: { ready: true },
            execute: false,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(wfRes.status).toBe(201);

      expect(hubEvents.map((e) => e.type)).toEqual(["bot.updated", "bot.workflow_updated"]);
      expect(store.listAfter(0, 20).map((e) => e.type)).toEqual([
        "bot.updated",
        "bot.workflow_updated",
      ]);
    } finally {
      opened.close();
    }
  });

  it("allows re-installing coding_coordinator after archiving the previously provisioned bot and preserves execTier 2", async () => {
    const h = createHarness();
    try {
      const pack = getBuiltinScenarioPack("coding_coordinator");
      const files = [
        {
          relPath: `${pack.packId}.recipe.json`,
          contentUtf8: JSON.stringify({
            schema: "agentflow.bot-recipe/2",
            name: pack.title,
            role: pack.summary,
            category: pack.category,
            soulTemplate: pack.instructionsMd,
          }),
        },
      ];

      const installOnce = async () => {
        const previewRes = await h.routes.request(
          "/packs/preview",
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ format: "native_recipe_v2", files }),
          },
          LOOPBACK_ENV,
        );
        expect(previewRes.status).toBe(200);
        const preview = (await previewRes.json()) as {
          intentId: string;
          previewSha256: string;
          pack: { category: string; execTier: number } | null;
        };
        expect(preview.pack?.category).toBe("coding");
        expect(preview.pack?.execTier).toBe(2);

        const aprRes = await h.routes.request(
          "/packs/install-approvals",
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              intentId: preview.intentId,
              payloadSha256: preview.previewSha256,
              policyEpoch: 1,
            }),
          },
          LOOPBACK_ENV,
        );
        expect(aprRes.status).toBe(201);
        const aprJson = (await aprRes.json()) as { approval: { approvalId: string } };

        const approveRes = await h.routes.request(
          `/packs/install-approvals/${aprJson.approval.approvalId}/approve`,
          { method: "POST" },
          LOOPBACK_ENV,
        );
        expect(approveRes.status).toBe(200);

        const commitRes = await h.routes.request(
          "/packs/commit",
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              intentId: preview.intentId,
              previewSha256: preview.previewSha256,
              approvalId: aprJson.approval.approvalId,
              policyEpoch: 1,
              files,
            }),
          },
          LOOPBACK_ENV,
        );
        expect(commitRes.status).toBe(200);
        return (await commitRes.json()) as { status: string; botId: string };
      };

      const firstCommit = await installOnce();
      expect(firstCommit.status).toBe("created");

      const firstListRes = await h.routes.request("/", undefined, LOOPBACK_ENV);
      expect(firstListRes.status).toBe(200);
      const firstList = (await firstListRes.json()) as {
        bots: Array<{ botId: string; execTier: number; role: string; state: string }>;
      };
      expect(firstList.bots).toHaveLength(1);
      expect(firstList.bots[0]?.botId).toBe(firstCommit.botId);
      expect(firstList.bots[0]?.execTier).toBe(2);
      expect(firstList.bots[0]?.role).toBe("coding");

      const deleteRes = await h.routes.request(
        `/${firstCommit.botId}`,
        { method: "DELETE" },
        LOOPBACK_ENV,
      );
      expect(deleteRes.status).toBe(200);

      const emptyListRes = await h.routes.request("/", undefined, LOOPBACK_ENV);
      const emptyList = (await emptyListRes.json()) as { bots: Array<{ botId: string }> };
      expect(emptyList.bots).toHaveLength(0);

      const secondCommit = await installOnce();
      expect(secondCommit.status).toBe("created");
      expect(secondCommit.botId).not.toBe(firstCommit.botId);

      const secondListRes = await h.routes.request("/", undefined, LOOPBACK_ENV);
      expect(secondListRes.status).toBe(200);
      const secondList = (await secondListRes.json()) as {
        bots: Array<{ botId: string; execTier: number; role: string; state: string }>;
      };
      expect(secondList.bots).toHaveLength(1);
      expect(secondList.bots[0]?.botId).toBe(secondCommit.botId);
      expect(secondList.bots[0]?.execTier).toBe(2);
      expect(secondList.bots[0]?.state).toBe("active");
    } finally {
      h.close();
    }
  });

  it("M11+M13+#127: server returns guaranteeGrade, real estopEpoch, 4-way activeStopReason, reviewReceipt, forces L0 on /packs/commit, and aborts subscriptions on routine delete/pause", async () => {
    const h = createHarness();
    try {
      const abortSpy = vi.spyOn(h.botPlatform.subscriptions, "abortRoutine");
      const statusRes = await h.routes.request("/status", undefined, LOOPBACK_ENV);
      expect(statusRes.status).toBe(200);
      const statusJson = (await statusRes.json()) as {
        guaranteeGrade: { grade: string; labelKo: string };
      };
      expect(["A", "B", "C", "D"]).toContain(statusJson.guaranteeGrade.grade);

      const createRes = await h.routes.request(
        "/",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            slug: "m13-detail-bot",
            displayName: "M13 Bot",
            role: "Verification",
            autonomyLevel: 1,
            execTier: 1,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(createRes.status).toBe(201);
      const botId = ((await createRes.json()) as { bot: { botId: string } }).bot.botId;

      h.db
        .prepare(
          `INSERT INTO bot_watch_cursors (watch_id, bot_id, routine_id, baseline_recorded, change_seq, watermark_json, consecutive_errors, watch_disabled, updated_at)
           VALUES (?, ?, ?, 0, 0, '{}', 0, 0, ?)`,
        )
        .run("w-m13", botId, `${botId}:rt-m13`, Date.now());
      h.db
        .prepare(
          "INSERT INTO trigger_routine_state (routine_id, last_precheck_sha256, consecutive_precheck_failures, state) VALUES (?, NULL, 0, 'enabled')",
        )
        .run(`${botId}:rt-m13`);

      const pauseRes = await h.routes.request(
        `/${botId}/routines/${encodeURIComponent(`${botId}:rt-m13`)}`,
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ paused: true }),
        },
        LOOPBACK_ENV,
      );
      expect(pauseRes.status).toBe(200);
      expect(abortSpy).toHaveBeenCalledWith(`${botId}:rt-m13`, "routine_paused");

      const estopRes = await h.routes.request(
        "/estop",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ active: true, reason: "test" }),
        },
        LOOPBACK_ENV,
      );
      expect(estopRes.status).toBe(200);

      const detailRes = await h.routes.request(`/${botId}`, undefined, LOOPBACK_ENV);
      expect(detailRes.status).toBe(200);
      const detailJson = (await detailRes.json()) as {
        guaranteeGrade: { grade: string };
        estopActive: boolean;
        estopEpoch: number;
        activeStopReason: { kind: string; estopEpoch?: number } | null;
      };
      expect(detailJson.estopActive).toBe(true);
      expect(detailJson.estopEpoch).toBeGreaterThanOrEqual(1);
      expect(detailJson.activeStopReason?.kind).toBe("estop");
      expect(detailJson.activeStopReason?.estopEpoch).toBe(detailJson.estopEpoch);

      await h.routes.request(
        "/estop",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ active: false, reason: "clear" }),
        },
        LOOPBACK_ENV,
      );
      const delRes = await h.routes.request(`/${botId}`, { method: "DELETE" }, LOOPBACK_ENV);
      expect(delRes.status).toBe(200);
      expect(abortSpy).toHaveBeenCalledWith(`${botId}:rt-m13`, "bot_archived");
    } finally {
      h.close();
    }
  });

  it("B11+M13: verify persists durable SEALED bot_deliverables + bot_verification_receipts BEFORE emitting bot.deliverable_sealed", async () => {
    const h = createHarness();
    try {
      let deliverableAtEmitTime: unknown = null;
      let receiptAtEmitTime: unknown = null;
      const sealedEvents: BotRealtimeEventType[] = [];
      const emitSpy = vi.fn((event: BotRealtimeEventType) => {
        if (event.type === "bot.deliverable_sealed") {
          sealedEvents.push(event);
          deliverableAtEmitTime = h.db
            .prepare(
              "SELECT receipt_state, sealed_sha256, sealed_at FROM bot_deliverables WHERE run_id = ?",
            )
            .get("run-b11-1");
          receiptAtEmitTime = h.db
            .prepare(
              "SELECT git_sha, verified_scope_json FROM bot_verification_receipts WHERE run_id = ?",
            )
            .get("run-b11-1");
        }
      });
      const spyBroadcaster = createBotRealtimeBroadcaster({
        hub: { broadcastBotEvent: emitSpy },
        store: h.eventStore,
      });
      const b11Routes = createBotsRoutes({
        db: h.db,
        botPlatform: h.botPlatform,
        broadcaster: spyBroadcaster,
        resolveActor: resolveBotRouteActor,
      });

      const botStore = new BotStore(h.db, { skipSchemaInit: true });
      const created = botStore.createBot({
        botId: "bot-verify-b11",
        slug: "verify-b11",
        displayName: "Verify B11 Bot",
        kind: "specialist",
        role: "Coding coordinator",
        soulSha256: "a".repeat(64),
        autonomyLevel: 1,
        execTier: 1,
      });
      const runtime = new BotRunRuntime(h.db, {
        vault: h.botPlatform.ports.vault,
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "test" }) },
      });
      runtime.createRun({
        runId: "run-b11-1",
        botId: created.bot.botId,
        domain: "custom",
        chainId: "chain-b11-1",
        rootPrincipal: "owner",
        taint: false,
        authorityCeiling: 1,
        policyEpoch: 1,
      });
      const headSha = "abcdef1234567890abcdef1234567890abcdef12";
      const digest = "b".repeat(64);
      const compositeSha = computeAfRunCompositeSha256({
        afRunId: "af-b11-1",
        headCommitSha: headSha,
        runDoneEventSha256: digest,
        scopeExecOutputSha256: digest,
      });
      const artifactSha = computeAfRunArtifactSha256({
        stepId: "step-b11-1",
        afRunId: "af-b11-1",
        repoId: "repo-b11",
        headCommitSha: headSha,
        runDoneEventSha256: digest,
        tamperVerdictSha256: digest,
        scopeExecOutputSha256: digest,
        compositeArtifactSha256: compositeSha,
      });
      const delegationRow = {
        delegationId: "del-b11-1",
        requestId: "req-b11-1",
        botId: created.bot.botId,
        runId: "run-b11-1",
        stepId: "step-b11-1",
        repoId: "repo-b11",
        taskSha256: digest,
        repeatFailedTaskKey: "key-b11",
        taint: 0 as const,
        afRunId: "af-b11-1",
        status: "DONE_VERIFIED" as const,
        observedAt: 1_700_000_500_000,
        runDoneEventSha256: digest,
        tamperVerdictSha256: digest,
        receipt: {
          type: "af_run" as const,
          delegationId: "del-b11-1",
          stepId: "step-b11-1",
          afRunId: "af-b11-1",
          repoId: "repo-b11",
          headCommitSha: headSha,
          runDoneEventSha256: digest,
          tamperVerdictSha256: digest,
          scopeExecOutputSha256: digest,
          compositeArtifactSha256: compositeSha,
          artifactSha256: artifactSha,
          evidence: { diffSummary: "clean diff", scopeExecOutputSha256: digest },
        },
      };
      if (!h.botPlatform.delegationManager) {
        throw new Error("Expected delegationManager on botPlatform");
      }
      const verifySpy = vi
        .spyOn(h.botPlatform.delegationManager, "verifyCompletion")
        .mockResolvedValue({
          status: "DONE_VERIFIED",
          delegation: delegationRow,
          receipt: delegationRow.receipt,
        });

      const res = await b11Routes.request(
        "/delegations/del-b11-1/verify",
        { method: "POST" },
        LOOPBACK_ENV,
      );
      expect(res.status).toBe(200);
      expect(verifySpy).toHaveBeenCalledWith("del-b11-1");
      expect(sealedEvents).toHaveLength(1);
      expect(deliverableAtEmitTime).toMatchObject({
        receipt_state: "SEALED",
        sealed_at: 1_700_000_500_000,
      });
      expect((deliverableAtEmitTime as { sealed_sha256: string }).sealed_sha256).toMatch(
        /^[0-9a-f]{64}$/,
      );
      expect(receiptAtEmitTime).toMatchObject({ git_sha: headSha });
      const runRow = h.db.prepare("SELECT state FROM bot_runs WHERE run_id = ?").get("run-b11-1") as
        | { state: string }
        | undefined;
      expect(runRow?.state).toBe("DONE");

      const repeatRes = await b11Routes.request(
        "/delegations/del-b11-1/verify",
        { method: "POST" },
        LOOPBACK_ENV,
      );
      expect(repeatRes.status).toBe(200);
      expect(sealedEvents).toHaveLength(1);
      const delivCount = h.db
        .prepare("SELECT COUNT(*) AS cnt FROM bot_deliverables WHERE run_id = ?")
        .get("run-b11-1") as { cnt: number };
      expect(delivCount.cnt).toBe(1);

      verifySpy.mockResolvedValueOnce({
        status: "DONE_VERIFIED",
        delegation: {
          ...delegationRow,
          delegationId: "del-b11-missing",
          runId: "run-b11-missing",
          stepId: "step-b11-missing",
        },
        receipt: {
          ...delegationRow.receipt,
          delegationId: "del-b11-missing",
          stepId: "step-b11-missing",
        },
      });
      const missingRes = await b11Routes.request(
        "/delegations/del-b11-missing/verify",
        { method: "POST" },
        LOOPBACK_ENV,
      );
      expect(missingRes.status).toBe(200);
      expect(sealedEvents).toHaveLength(1);

      const detailRes = await b11Routes.request(`/${created.bot.botId}`, undefined, LOOPBACK_ENV);
      expect(detailRes.status).toBe(200);
      const detailJson = (await detailRes.json()) as {
        reviewReceipt: { verifiedScope: Array<{ gitSha: string }> } | null;
      };
      expect(
        detailJson.reviewReceipt?.verifiedScope.some((s) => s.gitSha === headSha.slice(0, 12)),
      ).toBe(true);
    } finally {
      h.close();
    }
  });

  it("B14: POST /backups/restore passes authoritative liveHomeDir and refuses client liveEstopActive=false override when estop=1", async () => {
    const homeDir = makeTempDir("afdesk-b14-home-");
    ensureHome(homeDir);
    const restoreDir = makeTempDir("afdesk-b14-restore-");
    const opened = openDatabase(join(homeDir, "desk.db"));
    try {
      const app = new Hono().route(
        "/api/bots",
        createBotsP45Routes({
          db: opened.client,
          homeDir,
          resolveActor: resolveBotRouteActor,
        }),
      );
      const passphrase = "test-passphrase-strong-1234";
      const createRes = await app.request(
        "/api/bots/backups",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            passphrase,
            fileName: "b14.afbk",
            includeVault: false,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(createRes.status).toBe(201);

      opened.client
        .prepare("INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES (?, ?, ?)")
        .run("estop", "1", Date.now());
      opened.client
        .prepare("INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES (?, ?, ?)")
        .run("estop_epoch", "7", Date.now());

      const res = await app.request(
        "/api/bots/backups/restore",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            fileName: "b14.afbk",
            targetDir: restoreDir,
            passphrase,
            liveEstopActive: false,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(res.status).toBe(200);
      const body = (await res.json()) as {
        restoredFileCount: number;
        sqliteSanitization?: { sanitized: boolean; estopForced?: boolean } | null;
      };
      expect(body.restoredFileCount).toBeGreaterThanOrEqual(1);
      const restoredDb = openDatabase(join(restoreDir, "desk.db"));
      try {
        const estopRow = restoredDb.client
          .prepare("SELECT value FROM desk_flags WHERE key = 'estop'")
          .get() as { value?: string } | undefined;
        expect(estopRow?.value).toBe("1");
      } finally {
        restoredDb.close();
      }
    } finally {
      opened.close();
    }
  });

  it("B14+M17: startServer live HTTP restore succeeds with held lock proof, merges live policy epochs into restored runtime state, and external calls without proof fail closed", async () => {
    const homeDir = makeTempDir("afdesk-live-b14-home-");
    const restoreDir = makeTempDir("afdesk-live-b14-restore-");
    const externalRestoreDir = makeTempDir("afdesk-live-b14-ext-");
    const token = "e".repeat(64);
    const passphrase = "live-server-backup-passphrase-1234";
    const server = await startServer({
      port: 0,
      dataDir: homeDir,
      token,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
    });
    try {
      const botStore = new BotStore(server.database.client, { skipSchemaInit: true });
      botStore.createBot({
        botId: "bot-live-b14",
        slug: "bot-live-b14",
        displayName: "Live B14 Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-live-b14"),
        autonomyLevel: 1,
        execTier: 1,
      });
      server.database.client
        .prepare("UPDATE bots SET policy_epoch = 4 WHERE bot_id = ?")
        .run("bot-live-b14");
      writeFileSync(
        join(homeDir, "bot-runtime-state.json"),
        JSON.stringify({
          bots: [{ botId: "bot-live-b14", policyEpoch: 4 }],
          approvals: [],
          tickets: [],
          vaultUses: [],
          routines: [],
        }),
      );

      const createRes = await fetch(`${server.url}/api/bots/backups`, {
        method: "POST",
        headers: {
          authorization: `Bearer ${token}`,
          "content-type": "application/json",
        },
        body: JSON.stringify({
          passphrase,
          fileName: "live-b14.afbk",
          includeVault: false,
        }),
      });
      expect(createRes.status).toBe(201);

      server.database.client
        .prepare("UPDATE bots SET policy_epoch = 9 WHERE bot_id = ?")
        .run("bot-live-b14");
      server.database.client
        .prepare("INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES (?, ?, ?)")
        .run("estop", "1", Date.now());
      server.database.client
        .prepare("INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES (?, ?, ?)")
        .run("estop_epoch", "6", Date.now());

      const restoreRes = await fetch(`${server.url}/api/bots/backups/restore`, {
        method: "POST",
        headers: {
          authorization: `Bearer ${token}`,
          "content-type": "application/json",
        },
        body: JSON.stringify({
          fileName: "live-b14.afbk",
          targetDir: restoreDir,
          passphrase,
        }),
      });
      expect(restoreRes.status).toBe(200);
      expect(existsSync(join(homeDir, "server.json"))).toBe(true);
      expect(existsSync(join(homeDir, DESK_SERVER_LOCK_FILENAME))).toBe(true);

      const restoredDbPath = join(
        restoreDir,
        existsSync(join(restoreDir, "agentflow.db")) ? "agentflow.db" : "codeden.db",
      );
      const restoredDb = openDatabase(restoredDbPath);
      try {
        const botRow = restoredDb.client
          .prepare("SELECT policy_epoch FROM bots WHERE bot_id = ?")
          .get("bot-live-b14") as { policy_epoch: number } | undefined;
        expect(botRow?.policy_epoch).toBe(10);
        const estopRow = restoredDb.client
          .prepare("SELECT value FROM desk_flags WHERE key = 'estop'")
          .get() as { value?: string } | undefined;
        expect(estopRow?.value).toBe("1");
      } finally {
        restoredDb.close();
      }

      const restoredRuntimeState = JSON.parse(
        readFileSync(join(restoreDir, "bot-runtime-state.json"), "utf8"),
      ) as { bots?: Array<{ botId: string; policyEpoch: number }> };
      expect(restoredRuntimeState.bots?.find((b) => b.botId === "bot-live-b14")?.policyEpoch).toBe(
        10,
      );

      await expect(
        restoreEncryptedBackup({
          bundleFilePath: join(homeDir, "backups", "live-b14.afbk"),
          targetDir: externalRestoreDir,
          passphrase,
          liveHomeDir: homeDir,
        }),
      ).rejects.toThrow(/exclusive server lock/i);
    } finally {
      await server.close();
    }
  });

  it("MAJ-3+MAJ-6+MIN-1: enforces /skill:<name> pinning, fails closed on /dry-run without runner, syncs routine pause to TriggerPipeline, and scopes preview connectorSlots to targetBotId", async () => {
    const h = createHarness();
    try {
      const botStore = new BotStore(h.db, { skipSchemaInit: true });
      const created = botStore.createBot({
        botId: "bot-slash-1",
        slug: "slash-bot-1",
        displayName: "Slash Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-slash"),
        autonomyLevel: 1,
        execTier: 1,
      });
      botStore.createBot({
        botId: "bot-other-2",
        slug: "other-bot-2",
        displayName: "Other Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-other"),
        autonomyLevel: 1,
        execTier: 1,
      });

      const skillMd = `---\nname: ops-triage\ndescription: Triage production alerts\n---\nCheck logs first and summarize root cause.\n`;
      const skillDir = join(h.homeDir, "bots", created.bot.botId, "skills", "ops-triage");
      mkdirSync(skillDir, { recursive: true });
      writeFileSync(join(skillDir, "SKILL.md"), skillMd, "utf8");
      const skillSha = sha256Hex(skillMd);
      const manifest = [
        {
          relPath: "SKILL.md",
          role: "skill_md" as const,
          sha256: skillSha,
          bytes: Buffer.byteLength(skillMd, "utf8"),
          inert: false,
        },
      ];
      const treeSha = computeSkillTreeSha256(manifest);
      new SkillCatalogStore(h.db, { skipSchemaInit: true }).pinSkillMetadata({
        botId: created.bot.botId,
        skillId: "ops-triage",
        gitCommit: "a".repeat(40),
        treeSha256: treeSha,
        name: "ops-triage",
        description: "Triage production alerts",
        triggers: ["alert"],
        allowedTools: [],
        manifest,
        instructionsBytes: Buffer.byteLength(skillMd, "utf8"),
        origin: "owner",
        pinnedAt: Date.now(),
      });

      const capturedRunnerCommands: Array<Record<string, unknown>> = [];
      const connectedRunner: RunnerPort = {
        isConnected: () => true,
        runnerId: () => "rn-slash-test",
        providers: () => [
          {
            id: "claude",
            displayName: "Claude",
            models: [],
            capabilities: {
              resume: true,
              steer: true,
              interrupt: true,
              approvals: true,
              userQuestions: true,
              subagents: false,
              rollback: false,
              fork: false,
              images: false,
              planMode: false,
              reasoningEffort: true,
              mcp: true,
              skills: true,
              systemPrompt: true,
              oneShot: true,
            },
          },
        ],
        mcpProxyUrl: () => null,
        waitForConnection: async () => true,
        request: async (cmd) => {
          capturedRunnerCommands.push(cmd as unknown as Record<string, unknown>);
          return { text: "Ops triage report: latency caused by DB pool saturation." } as never;
        },
      };
      const skillRoutes = createBotsRoutes({
        db: h.db,
        homeDir: h.homeDir,
        runner: connectedRunner,
        botPlatform: h.botPlatform,
        broadcaster: createBotRealtimeBroadcaster({
          hub: { broadcastBotEvent: () => undefined },
          store: h.eventStore,
        }),
        resolveActor: resolveBotRouteActor,
      });

      const unknownSkillRes = await skillRoutes.request(
        `/${created.bot.botId}/runs`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ prompt: "/skill:missing-skill inspect" }),
        },
        LOOPBACK_ENV,
      );
      expect(unknownSkillRes.status).toBe(404);

      const invalidCmdRes = await skillRoutes.request(
        `/${created.bot.botId}/runs`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ prompt: "/pause" }),
        },
        LOOPBACK_ENV,
      );
      expect(invalidCmdRes.status).toBe(400);

      const noRunnerDryRun = await h.routes.request(
        `/${created.bot.botId}/runs`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ prompt: "/dry-run inspect alerts" }),
        },
        LOOPBACK_ENV,
      );
      expect(noRunnerDryRun.status).toBe(503);

      const dryRunRes = await skillRoutes.request(
        `/${created.bot.botId}/runs`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ prompt: "/dry-run inspect alerts" }),
        },
        LOOPBACK_ENV,
      );
      expect(dryRunRes.status).toBe(201);
      expect(capturedRunnerCommands[0]?.allowedMcpTools).toEqual([]);
      expect(String(capturedRunnerCommands[0]?.prompt ?? "")).toContain("[READ-ONLY DRY-RUN]");

      const pinnedSkillRes = await skillRoutes.request(
        `/${created.bot.botId}/runs`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ prompt: "/skill:ops-triage investigate latency spike" }),
        },
        LOOPBACK_ENV,
      );
      expect(pinnedSkillRes.status).toBe(201);
      const pinnedJson = (await pinnedSkillRes.json()) as { run: { runId: string } };
      const activation = new SkillCatalogStore(h.db, { skipSchemaInit: true }).getActivation(
        pinnedJson.run.runId,
        created.bot.botId,
        "ops-triage",
      );
      expect(activation?.treeSha256).toBe(treeSha);
      expect(String(capturedRunnerCommands[1]?.system ?? "")).toContain(
        "Check logs first and summarize root cause.",
      );

      h.db
        .prepare(
          `INSERT INTO bot_watch_cursors (watch_id, bot_id, routine_id, baseline_recorded, change_seq, watermark_json, consecutive_errors, watch_disabled, updated_at)
           VALUES (?, ?, ?, 0, 0, ?, 0, 0, ?)`,
        )
        .run(
          "w-cron-sync",
          created.bot.botId,
          "rt-cron-sync",
          JSON.stringify({ routineMeta: { cron: "*/5 * * * *" } }),
          Date.now(),
        );

      const noRunnerRoutineDryRun = await h.routes.request(
        `/${created.bot.botId}/routines/rt-cron-sync/run`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ promptText: "test dry run" }),
        },
        LOOPBACK_ENV,
      );
      expect(noRunnerRoutineDryRun.status).toBe(503);

      const pauseToggleRes = await skillRoutes.request(
        `/${created.bot.botId}/routines/rt-cron-sync`,
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ paused: true }),
        },
        LOOPBACK_ENV,
      );
      expect(pauseToggleRes.status).toBe(200);
      const rtStateRow = h.db
        .prepare("SELECT bot_id, state FROM trigger_routine_state WHERE routine_id = ?")
        .get("rt-cron-sync") as { bot_id: string | null; state: string } | undefined;
      expect(rtStateRow?.state).toBe("paused");
      expect(rtStateRow?.bot_id).toBe(created.bot.botId);

      h.db
        .prepare(
          "INSERT INTO bot_connections (bot_id, connector_id, tool_manifest_sha256, verified_read_only, vault_ref) VALUES (?, ?, ?, 1, ?)",
        )
        .run("bot-other-2", "email", "c".repeat(64), "vault:other:email");
      h.db
        .prepare("INSERT INTO bot_capabilities (bot_id, capability, scope_json) VALUES (?, ?, ?)")
        .run("bot-other-2", "email.read", "{}");

      const previewFiles = [
        {
          relPath: "pack.recipe.json",
          contentUtf8: JSON.stringify({
            schema: "agentflow.bot-recipe/2",
            name: "Scope Test",
            role: "ops",
            category: "custom",
            soulTemplate: "Handle ops.",
            connectorRequirements: [{ connectorId: "email", access: "read" }],
          }),
        },
      ];
      const unscopedPreviewRes = await skillRoutes.request(
        "/packs/preview",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            format: "native_recipe_v2",
            files: previewFiles,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(unscopedPreviewRes.status).toBe(200);
      const unscopedPreviewJson = (await unscopedPreviewRes.json()) as {
        pack?: { connectorSlots?: Array<{ slot: string }> } | null;
        findings?: Array<{ code: string; locator: string }>;
      };
      expect(unscopedPreviewJson.pack?.connectorSlots?.map((s) => s.slot)).toEqual(["email"]);
      expect(unscopedPreviewJson.findings?.some((f) => f.code === "slot_renamed")).toBe(false);

      const previewRes = await skillRoutes.request(
        "/packs/preview",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            format: "native_recipe_v2",
            botId: created.bot.botId,
            files: previewFiles,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(previewRes.status).toBe(200);
      const previewJson = (await previewRes.json()) as {
        pack?: { connectorSlots?: Array<{ slot: string }> } | null;
        findings?: Array<{ code: string; locator: string }>;
      };
      expect(previewJson.pack?.connectorSlots?.map((s) => s.slot)).toEqual(["email"]);
      expect(previewJson.findings?.some((f) => f.code === "slot_renamed")).toBe(false);

      const otherPreviewRes = await skillRoutes.request(
        "/packs/preview",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            format: "native_recipe_v2",
            botId: "bot-other-2",
            files: previewFiles,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(otherPreviewRes.status).toBe(200);
      const otherPreviewJson = (await otherPreviewRes.json()) as {
        pack?: { connectorSlots?: Array<{ slot: string }> } | null;
        findings?: Array<{ code: string; locator: string }>;
      };
      expect(otherPreviewJson.pack?.connectorSlots?.map((s) => s.slot)).toEqual(["email-2"]);
      expect(otherPreviewJson.findings?.some((f) => f.code === "slot_renamed")).toBe(true);

      const dueNowMs = Date.now();
      h.db
        .prepare(
          `INSERT INTO bot_watch_cursors (watch_id, bot_id, routine_id, baseline_recorded, change_seq, watermark_json, consecutive_errors, watch_disabled, updated_at)
           VALUES (?, ?, ?, 0, 0, ?, 0, 0, ?)`,
        )
        .run(
          "w-cron-due",
          created.bot.botId,
          "rt-cron-due",
          JSON.stringify({
            routineMeta: {
              cron: "*/5 * * * *",
              timezone: "UTC",
              nextRunAtMs: dueNowMs - 1_000,
              promptMd: "Run scheduled health summary",
            },
          }),
          dueNowMs,
        );
      h.db
        .prepare(
          "INSERT INTO trigger_routine_state (routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state) VALUES (?, ?, NULL, 0, 'enabled')",
        )
        .run("rt-cron-due", created.bot.botId);

      const pausedDispatched = await pollDueScheduledBotRoutines({
        db: h.db,
        subscriptions: h.botPlatform.subscriptions,
        triggerPipeline: h.botPlatform.triggerPipeline,
        nowMs: dueNowMs,
      });
      expect(pausedDispatched).toBe(1);
      const scheduledOcc = h.db
        .prepare("SELECT bot_id, routine_id FROM bot_occurrences WHERE routine_id = ?")
        .get("rt-cron-due") as { bot_id: string; routine_id: string } | undefined;
      expect(scheduledOcc).toEqual({
        bot_id: created.bot.botId,
        routine_id: "rt-cron-due",
      });

      h.db
        .prepare(
          "INSERT INTO trigger_routine_state (routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state) VALUES (?, NULL, NULL, 0, 'enabled')",
        )
        .run("rt-unowned-null");
      expect(isRoutineActiveForOutboxDispatch(h.db, "bot-other-2", "rt-unowned-null")).toBe(false);

      const runRuntime = new BotRunRuntime(h.db, {
        vault: h.botPlatform.ports.vault,
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "test" }) },
      });
      runRuntime.createRun({
        runId: "run-resumed-after-unship",
        botId: created.bot.botId,
        domain: "custom",
        chainId: "chain-resumed-unship",
        rootPrincipal: "owner",
        taint: false,
        authorityCeiling: 1,
        policyEpoch: 1,
      });
      runRuntime.transitionRun("run-resumed-after-unship", "RUNNING", {
        reasonCode: "owner_resumed",
      });
      h.db
        .prepare(
          `INSERT INTO bot_mcp_tasks (
             server_id, task_id, protocol_version, run_id, bot_id, step_id, tool_name, status,
             route_mode, shim_id, effective_poll_interval_ms, next_poll_at, error_json,
             created_at, updated_at, terminal_at
           ) VALUES (?, ?, '2026-07-28', ?, ?, ?, ?, 'failed', 'shim', 'mcp_tasks_polyfill', 1000, ?, ?, ?, ?, ?)`,
        )
        .run(
          "srv-hist",
          "task-hist-1",
          "run-resumed-after-unship",
          created.bot.botId,
          "step-hist-1",
          "tasks_run",
          dueNowMs,
          JSON.stringify({ code: "capability_unavailable" }),
          dueNowMs - 10_000,
          dueNowMs - 5_000,
          dueNowMs - 5_000,
        );
      h.db
        .prepare(
          `INSERT INTO bot_skill_staging (
             staging_id, bot_id, server_id, skill_uri, manifest_sha256, tree_sha256,
             files_json, status, route_mode, shim_id, run_id, approval_id, created_at, updated_at
           ) VALUES (?, ?, ?, ?, ?, ?, ?, 'rejected', 'shim', 'mcp_skills_polyfill', ?, NULL, ?, ?)`,
        )
        .run(
          "stg-hist-rejected",
          created.bot.botId,
          "srv-hist",
          "skill://hist",
          "a".repeat(64),
          "b".repeat(64),
          "{}",
          "run-resumed-after-unship",
          dueNowMs - 10_000,
          dueNowMs - 5_000,
        );
      const secondBootReconcile = reconcileUnshippedExtensions({
        db: h.db,
        registry: new ShimRegistry(),
        loadedExtensions: new Map(),
        now: () => dueNowMs,
      });
      expect(secondBootReconcile.closedTaskIds).toEqual([]);
      expect(secondBootReconcile.rejectedStagingIds).toEqual([]);
      expect(secondBootReconcile.transitionedRunIds).toEqual([]);
      expect(runRuntime.getRun("run-resumed-after-unship")?.state).toBe("RUNNING");
    } finally {
      h.close();
    }
  });

  it("routes sealed deliverables without a git SHA to unverifiedScope (no_git_sha) and mints/revokes scoped MCP tokens for oneShot", async () => {
    const h = createHarness();
    try {
      const store = new BotStore(h.db);
      const created = store.createBot({
        botId: "bot-no-git-sha",
        slug: "no-git-sha-bot",
        displayName: "No Git SHA Bot",
        kind: "specialist",
        role: "research",
        soulSha256: "b".repeat(64),
        autonomyLevel: 1,
        execTier: 1,
      });
      const nowMs = Date.now();
      const artifactSha256 = "c".repeat(64);
      const sealedSha256 = "d".repeat(64);
      h.db
        .prepare(
          `INSERT INTO bot_runs (
             run_id, bot_id, domain, chain_id, root_principal, taint,
             authority_ceiling, policy_epoch, state, token_budget, tokens_used,
             created_at, updated_at
           ) VALUES (?, ?, 'research', 'chain-nogit', 'owner', 0, 1, 1, 'RUNNING', 1000, 10, ?, ?)`,
        )
        .run("run-nogit-1", created.bot.botId, nowMs, nowMs);
      h.db
        .prepare(
          `INSERT INTO bot_deliverables (
             deliverable_id, run_id, bot_id, step_id, issuer, type,
             artifact_sha256, bytes, vault_ref, receipt_state, required,
             signoff_required, sealed_sha256, sealed_at
           ) VALUES (?, ?, ?, NULL, 'desk', 'research_report', ?, 64, ?, 'SEALED', 1, 0, ?, ?)`,
        )
        .run(
          "deliv-nogit-1",
          "run-nogit-1",
          created.bot.botId,
          artifactSha256,
          `vault:${artifactSha256}`,
          sealedSha256,
          nowMs,
        );

      const detailRes = await h.routes.request(`/${created.bot.botId}`, undefined, LOOPBACK_ENV);
      expect(detailRes.status).toBe(200);
      const detailJson = (await detailRes.json()) as {
        reviewReceipt: {
          verifiedScope: Array<{ check: string; gitSha: string; artifactSha256?: string }>;
          unverifiedScope: Array<{ check: string; reason: string; artifactSha256?: string }>;
        } | null;
      };
      expect(detailJson.reviewReceipt).not.toBeNull();
      expect(
        detailJson.reviewReceipt?.verifiedScope.some(
          (entry) =>
            entry.check === "deliverable:deliv-nogit-1" ||
            entry.gitSha === artifactSha256.slice(0, 12),
        ),
      ).toBe(false);
      expect(detailJson.reviewReceipt?.unverifiedScope).toContainEqual({
        check: "deliverable:deliv-nogit-1",
        reason: "no_git_sha",
        artifactSha256,
      });

      const mintedClaims: Array<{ role: string; sessionId: string; projectId: string | null }> = [];
      const revokedTokens: string[] = [];
      const capturedCommands: Array<Record<string, unknown>> = [];
      const fakeRunner = {
        providers: () => [
          {
            id: "claude",
            displayName: "Claude",
            capabilities: {
              resume: true,
              steer: false,
              interrupt: true,
              approvals: true,
              userQuestions: false,
              subagents: false,
              rollback: false,
              fork: false,
              images: false,
              planMode: false,
              reasoningEffort: false,
              mcp: true,
              skills: false,
              oneShot: true,
            },
            models: [{ id: "claude-sonnet", label: "Sonnet", efforts: [], isDefault: true }],
          },
        ],
        request: async (command: Record<string, unknown>) => {
          capturedCommands.push(command);
          return { text: "ok-with-mcp", model: "claude-sonnet" };
        },
        isConnected: () => true,
        runnerId: () => "home",
        mcpProxyUrl: () => "http://127.0.0.1:4555/mcp",
      };
      const executor = createRunnerBotModelExecutor(fakeRunner as never, {
        mcpTokens: {
          mint: (claims) => {
            mintedClaims.push(claims);
            return "cdm_minted_bot_oneshot_token_1234";
          },
          revoke: (token) => {
            revokedTokens.push(token);
          },
        },
      });
      expect(executor).toBeDefined();
      const out = await executor?.execute({
        bot: created.bot,
        binding: null,
        prompt: "Read docs",
        allowedMcpTools: ["docs.read"],
      });
      expect(out).toBe("ok-with-mcp");
      expect(mintedClaims).toHaveLength(1);
      expect(mintedClaims[0]?.role).toBe("agent");
      expect(mintedClaims[0]?.sessionId).toMatch(/^bot:bot-no-git-sha:/);
      expect(capturedCommands[0]?.mcpToken).toBe("cdm_minted_bot_oneshot_token_1234");
      expect(revokedTokens).toEqual(["cdm_minted_bot_oneshot_token_1234"]);

      await executor?.execute({
        bot: created.bot,
        binding: null,
        prompt: "Dry run no tools",
        allowedMcpTools: [],
      });
      expect(mintedClaims).toHaveLength(1);
      expect(capturedCommands[1]?.mcpToken).toBeUndefined();
    } finally {
      h.close();
    }
  });

  it("GET /delegation/capabilities exposes separated managed vs reviewer availability and ADR-0002 C-2 providers", async () => {
    const opened = openDatabase(":memory:");
    try {
      const macRoutes = createBotsRoutes({
        db: opened.client,
        resolveActor: resolveBotRouteActor,
        probeDelegationCapabilities: () =>
          resolveDelegationHostCapabilities({
            platform: "darwin",
            seatbeltAvailable: true,
          }),
      });

      const unauth = await macRoutes.request("/delegation/capabilities", undefined, REMOTE_ENV);
      expect(unauth.status).toBe(401);

      const macRes = await macRoutes.request("/delegation/capabilities", undefined, LOOPBACK_ENV);
      expect(macRes.status).toBe(200);
      const macBody = (await macRes.json()) as {
        managed: { supported: boolean; requiredMechanism: string; reasonCode: string };
        reviewer: { supported: boolean; mechanism: string; reasonCode: string };
        allowedCodingProviders: string[];
        defaultComposition: string;
      };
      expect(macBody.managed).toMatchObject({
        supported: false,
        requiredMechanism: "landlock",
        reasonCode: "unsupported_platform",
      });
      expect(macBody.reviewer).toMatchObject({
        supported: true,
        mechanism: "seatbelt",
        reasonCode: "supported",
      });
      expect(macBody.allowedCodingProviders).toEqual(["claude", "codex"]);
      expect(macBody.defaultComposition).toBe("core-stage1@1");

      const linuxRoutes = createBotsRoutes({
        db: opened.client,
        resolveActor: resolveBotRouteActor,
        probeDelegationCapabilities: () =>
          resolveDelegationHostCapabilities({
            platform: "linux",
            landlockAbi: 6,
            doctorContainment: "landlock",
          }),
      });
      const roReq = new Request("http://127.0.0.1/delegation/capabilities", { method: "GET" });
      setRequestMobileSession(roReq, { id: "mob-ro-cap", scope: "mobile:readonly" });
      const linuxRes = await linuxRoutes.request(roReq, undefined, REMOTE_ENV);
      expect(linuxRes.status).toBe(200);
      const linuxBody = (await linuxRes.json()) as typeof macBody;
      expect(linuxBody.managed).toMatchObject({
        supported: true,
        requiredMechanism: "landlock",
        reasonCode: "supported",
      });
      expect(linuxBody.reviewer).toMatchObject({
        supported: true,
        mechanism: "landlock",
        reasonCode: "supported",
      });
      expect(linuxBody.allowedCodingProviders).toEqual(["claude", "codex"]);

      const reservedRes = await macRoutes.request(
        "/",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            botId: "delegation",
            slug: "delegation-bot",
            displayName: "Reserved Check",
            role: "coding",
          }),
        },
        LOOPBACK_ENV,
      );
      expect(reservedRes.status).toBe(400);

      const doctorDir = makeTempDir("afdesk-doctor-abi-");
      const containmentReader = createContainmentReader(
        async () => ({
          code: 0,
          stdout: JSON.stringify({
            doctor: {
              scope: {
                grade: "A",
                containment: "landlock",
                landlock_abi: 6,
                root: doctorDir,
              },
            },
          }),
          stderr: "",
          timedOut: false,
        }),
        { fallbackCwd: doctorDir },
      );
      await containmentReader.refresh({
        isInitialized: () => true,
        getProjects: () => [{ path: doctorDir }],
      } as unknown as ProjectionDb);
      expect(containmentReader.diagnostics()).toMatchObject({
        grade: "A",
        containment: "landlock",
        landlockAbi: 6,
      });
    } finally {
      opened.close();
    }
  });

  it("executes HTTP coding delegation start -> WAITING_APPROVAL -> single ticket approve -> single af start", async () => {
    const homeDir = makeTempDir("afdesk-http-delegation-");
    const opened = openDatabase(":memory:");
    const db = opened.client;
    const afCalls: Array<{ kind: string; argv: string[] }> = [];
    try {
      const botPlatform = createBotPlatformWiring({
        db,
        homeDir,
        afInvoker: async (call) => {
          afCalls.push({ kind: call.kind, argv: [...call.argv] });
          if (call.argv[0] === "start") {
            return { code: 0, stdout: `${JSON.stringify({ run: "af-http-1" })}\n`, stderr: "" };
          }
          return {
            code: 0,
            stdout: JSON.stringify({
              project: { id: "repo-http" },
              runs: [{ run: "af-http-1", desired: "running" }],
            }),
            stderr: "",
          };
        },
        resolveRepoPath: () => homeDir,
        runners: singleRunner(runnerPort(() => undefined)),
      });
      const routes = createBotsRoutes({
        db,
        botPlatform,
        resolveActor: resolveBotRouteActor,
      });
      const botStore = new BotStore(db, { skipSchemaInit: true });
      const created = botStore.createBot({
        botId: "bot-http-del",
        slug: "bot-http-del",
        displayName: "HTTP Coding Bot",
        kind: "specialist",
        role: "coding_coordinator",
        soulSha256: sha256Hex("soul-http-del"),
        autonomyLevel: 1,
        execTier: 2,
      });
      const nowIso = new Date().toISOString();
      db.prepare(
        `INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at, archived_at)
         VALUES (?, 'local', ?, ?, ?, ?, ?, NULL)`,
      ).run("repo-http", "Repo HTTP Alias", "repo-http", homeDir, nowIso, nowIso);
      db.prepare(
        `INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at, archived_at)
         VALUES (?, 'local', ?, ?, ?, ?, ?, ?)`,
      ).run("repo-archived", "Archived Repo", "repo-archived", homeDir, nowIso, nowIso, nowIso);

      const dryRunRes = await routes.request(
        `/${created.bot.botId}/runs`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            prompt: "Fix router bug",
            dryRun: true,
            codingDelegation: {
              repoId: "repo-http",
              task: "Fix router bug",
              acceptance: "vitest passes",
              workerProvider: "codex",
            },
          }),
        },
        LOOPBACK_ENV,
      );
      expect(dryRunRes.status).toBe(400);
      expect(((await dryRunRes.json()) as { error: { code: string } }).error.code).toBe(
        "dry_run_delegation_forbidden",
      );

      const slashDryRunRes = await routes.request(
        `/${created.bot.botId}/runs`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            prompt: "/dry-run Fix router bug",
            codingDelegation: {
              repoId: "repo-http",
              task: "Fix router bug",
            },
          }),
        },
        LOOPBACK_ENV,
      );
      expect(slashDryRunRes.status).toBe(400);
      expect(((await slashDryRunRes.json()) as { error: { code: string } }).error.code).toBe(
        "dry_run_delegation_forbidden",
      );

      for (const forbiddenBody of [
        { repoId: "repo-http", allowedRepoIds: ["repo-http"], task: "x" },
        { repoId: "repo-http", runId: "forged-run", task: "x" },
        { repoId: "repo-http", stepId: "forged-step", task: "x" },
      ]) {
        const strictRes = await routes.request(
          `/${created.bot.botId}/runs`,
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ prompt: "x", codingDelegation: forbiddenBody }),
          },
          LOOPBACK_ENV,
        );
        expect(strictRes.status).toBe(400);
      }

      const archivedRepoRes = await routes.request(
        `/${created.bot.botId}/runs`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            prompt: "Touch archived",
            codingDelegation: { repoId: "repo-archived", task: "Touch archived" },
          }),
        },
        LOOPBACK_ENV,
      );
      expect(archivedRepoRes.status).toBe(409);
      expect(((await archivedRepoRes.json()) as { error: { code: string } }).error.code).toBe(
        "repo_not_allowed",
      );

      const rawTask = "  Fix router bug\n";
      const rawAcceptance = " vitest passes  ";
      const runRes = await routes.request(
        `/${created.bot.botId}/runs`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            prompt: "Fix router bug",
            codingDelegation: {
              repoId: "repo-http",
              task: rawTask,
              acceptance: rawAcceptance,
              workerProvider: "codex",
            },
          }),
        },
        LOOPBACK_ENV,
      );
      expect(runRes.status).toBe(201);
      const runJson = (await runRes.json()) as { run: { runId: string; state: string } };
      expect(runJson.run.state).toBe("WAITING_APPROVAL");
      expect(afCalls.filter((c) => c.argv[0] === "start")).toHaveLength(0);

      const approvalRow = db
        .prepare(
          "SELECT approval_id, payload_sha256, policy_epoch FROM bot_approvals WHERE run_id = ?",
        )
        .get(runJson.run.runId) as {
        approval_id: string;
        payload_sha256: string;
        policy_epoch: number;
      };
      expect(approvalRow).toBeDefined();
      const expectedRawSha = createHash("sha256")
        .update(JSON.stringify(["repo-http", rawTask, rawAcceptance]), "utf8")
        .digest("hex");
      expect(approvalRow.payload_sha256).toBe(expectedRawSha);

      const issueRes = await routes.request(
        "/tickets/issue",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            approvalId: approvalRow.approval_id,
            action: "approve",
            payloadSha256: approvalRow.payload_sha256,
            policyEpoch: approvalRow.policy_epoch,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(issueRes.status).toBe(201);
      const { ticket } = (await issueRes.json()) as { ticket: Record<string, unknown> };

      const dispatchRes = await routes.request(
        "/tickets/dispatch",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ kind: "ticket", ticket }),
        },
        LOOPBACK_ENV,
      );
      expect(dispatchRes.status).toBe(200);
      expect(afCalls.filter((c) => c.argv[0] === "start")).toHaveLength(1);

      const runAfter = db
        .prepare("SELECT state FROM bot_runs WHERE run_id = ?")
        .get(runJson.run.runId) as { state: string };
      expect(runAfter.state).toBe("WAITING_DELEGATION");
      const deletedFlag = db
        .prepare("SELECT value FROM desk_flags WHERE key = ?")
        .get(`coding_delegation_req:${runJson.run.runId}`);
      expect(deletedFlag).toBeUndefined();

      const badOriginRes = await routes.request(
        "/",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            slug: "bad-origin-bot",
            displayName: "Bad Origin",
            role: "custom",
            originTemplateId: "spoofed_non_builtin_template",
          }),
        },
        LOOPBACK_ENV,
      );
      expect(badOriginRes.status).toBe(400);
      expect(((await badOriginRes.json()) as { error: { code: string } }).error.code).toBe(
        "invalid_origin_template_id",
      );

      db.prepare(
        "INSERT INTO bot_capabilities (bot_id, capability, scope_json) VALUES (?, ?, ?)",
      ).run(
        created.bot.botId,
        "af_delegate",
        JSON.stringify({ allowed: false, repos: ["repo-http"] }),
      );
      const deniedByPolicyRes = await routes.request(
        `/${created.bot.botId}/runs`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            prompt: "Blocked by deny policy",
            codingDelegation: { repoId: "repo-http", task: "Blocked by deny policy" },
          }),
        },
        LOOPBACK_ENV,
      );
      expect(deniedByPolicyRes.status).toBe(409);
      expect(((await deniedByPolicyRes.json()) as { error: { code: string } }).error.code).toBe(
        "repo_not_allowed",
      );

      db.prepare(
        `INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at, archived_at)
         VALUES (?, 'local', ?, ?, ?, ?, ?, NULL)`,
      ).run("repo-b", "Repo B", "repo-b", homeDir, nowIso, nowIso);
      const multiRuleBot = botStore.createBot({
        botId: "bot-global-deny",
        slug: "bot-global-deny",
        displayName: "Global Deny Bot",
        kind: "specialist",
        role: "coding_coordinator",
        soulSha256: sha256Hex("soul-global-deny"),
        autonomyLevel: 1,
        execTier: 2,
      }).bot;
      db.prepare(
        "INSERT INTO bot_capabilities (bot_id, capability, scope_json) VALUES (?, ?, ?)",
      ).run(multiRuleBot.botId, "af.delegate", JSON.stringify({ deniedRepos: ["repo-http"] }));
      db.prepare(
        "INSERT INTO bot_capabilities (bot_id, capability, scope_json) VALUES (?, ?, ?)",
      ).run(multiRuleBot.botId, "af_delegate", JSON.stringify({ allowed: false }));
      const globalDenyRes = await routes.request(
        `/${multiRuleBot.botId}/runs`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            prompt: "Blocked by unscoped global deny",
            codingDelegation: { repoId: "repo-b", task: "Blocked by unscoped global deny" },
          }),
        },
        LOOPBACK_ENV,
      );
      expect(globalDenyRes.status).toBe(409);
      expect(((await globalDenyRes.json()) as { error: { code: string } }).error.code).toBe(
        "repo_not_allowed",
      );

      if (botPlatform.delegationManager) {
        const directSlashDryRun = await executeBotRunLive({
          db,
          botId: created.bot.botId,
          prompt: "/dry-run Direct slash dry run",
          actorId: "owner-1",
          codingDelegation: {
            manager: botPlatform.delegationManager,
            repoId: "repo-http",
            allowedRepoIds: ["repo-http"],
            task: "Direct slash dry run",
            acceptance: "",
          },
        });
        expect(directSlashDryRun).toMatchObject({
          ok: false,
          status: 400,
          code: "dry_run_delegation_forbidden",
        });
      }
    } finally {
      opened.close();
    }
  });

  it("keeps coding delegation payload and returns error when ticket dispatch resume fails, and rejects cross-bot runId", async () => {
    const homeDir = makeTempDir("afdesk-http-del-fail-");
    const opened = openDatabase(":memory:");
    const db = opened.client;
    try {
      const botPlatform = createBotPlatformWiring({
        db,
        homeDir,
        afInvoker: async (call) => {
          if (call.argv[0] === "start") {
            return { code: 2, stdout: "", stderr: "af: dirty_leader: uncommitted changes" };
          }
          return { code: 0, stdout: "{}", stderr: "" };
        },
        resolveRepoPath: () => homeDir,
        runners: singleRunner(runnerPort(() => undefined)),
      });
      const routes = createBotsRoutes({
        db,
        botPlatform,
        resolveActor: resolveBotRouteActor,
      });
      const botStore = new BotStore(db, { skipSchemaInit: true });
      const botA = botStore.createBot({
        botId: "bot-del-a",
        slug: "bot-del-a",
        displayName: "Del Bot A",
        kind: "specialist",
        role: "coding_coordinator",
        soulSha256: sha256Hex("soul-del-a"),
        autonomyLevel: 1,
        execTier: 2,
      }).bot;
      const botB = botStore.createBot({
        botId: "bot-del-b",
        slug: "bot-del-b",
        displayName: "Del Bot B",
        kind: "specialist",
        role: "coding_coordinator",
        soulSha256: sha256Hex("soul-del-b"),
        autonomyLevel: 1,
        execTier: 2,
      }).bot;
      const nowIso = new Date().toISOString();
      db.prepare(
        `INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at, archived_at)
         VALUES (?, 'local', ?, ?, ?, ?, ?, NULL)`,
      ).run("repo-fail", "Repo Fail", "repo-fail", homeDir, nowIso, nowIso);

      const runRes = await routes.request(
        `/${botA.botId}/runs`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            prompt: "Trigger dirty leader",
            codingDelegation: { repoId: "repo-fail", task: "Trigger dirty leader" },
          }),
        },
        LOOPBACK_ENV,
      );
      expect(runRes.status).toBe(201);
      const { run } = (await runRes.json()) as { run: { runId: string } };

      if (!botPlatform.delegationManager) {
        throw new Error("Expected botPlatform.delegationManager");
      }
      const crossBotRes = await executeBotRunLive({
        db,
        botId: botB.botId,
        prompt: "Hijack botA run",
        actorId: "owner-1",
        codingDelegation: {
          manager: botPlatform.delegationManager,
          repoId: "repo-fail",
          allowedRepoIds: ["repo-fail"],
          task: "Hijack botA run",
          acceptance: "",
          runId: run.runId,
        },
      });
      expect(crossBotRes).toMatchObject({ ok: false, status: 409, code: "run_not_owned" });

      const approvalRow = db
        .prepare(
          "SELECT approval_id, payload_sha256, policy_epoch FROM bot_approvals WHERE run_id = ?",
        )
        .get(run.runId) as {
        approval_id: string;
        payload_sha256: string;
        policy_epoch: number;
      };
      const issueRes = await routes.request(
        "/tickets/issue",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            approvalId: approvalRow.approval_id,
            action: "approve",
            payloadSha256: approvalRow.payload_sha256,
            policyEpoch: approvalRow.policy_epoch,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(issueRes.status).toBe(201);
      const { ticket } = (await issueRes.json()) as { ticket: Record<string, unknown> };

      const dispatchRes = await routes.request(
        "/tickets/dispatch",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ kind: "ticket", ticket }),
        },
        LOOPBACK_ENV,
      );
      expect(dispatchRes.status).toBe(502);
      const dispatchJson = (await dispatchRes.json()) as {
        dispatched?: boolean;
        error: { code: string };
      };
      expect(dispatchJson.dispatched).toBeUndefined();
      expect(dispatchJson.error.code).toBe("af_start_dirty_leader");
      const retainedFlag = db
        .prepare("SELECT value FROM desk_flags WHERE key = ?")
        .get(`coding_delegation_req:${run.runId}`) as { value?: string } | undefined;
      expect(retainedFlag?.value).toBeTruthy();
    } finally {
      opened.close();
    }
  });
});
