import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type WorkflowDefinition, WorkflowDefinitionSchema } from "@codeden/contracts/bots";
import { afterEach, describe, expect, it } from "vitest";
import { createApprovalRequestRecord } from "../../src/bots/core/bot-approvals-store";
import { BotStore } from "../../src/bots/core/bot-store";
import {
  createBotPlatformWiring,
  engageBotPlatformEstop,
} from "../../src/bots/p45-wiring/adapters";
import {
  P45RunDriver,
  type WorkflowHandoffDispatchEvent,
} from "../../src/bots/p45-wiring/run-driver";
import { createDefaultValidatorRegistry } from "../../src/bots/receipts/receipt-validators";
import { TriggerPipeline } from "../../src/bots/routines/trigger-pipeline";
import { BotRunRuntime } from "../../src/bots/runtime/run-fsm";
import {
  approveOwnerInstallApproval,
  createOwnerInstallApproval,
} from "../../src/bots/scenarios/scenario-importer";
import { OccurrenceOutbox } from "../../src/bots/watches/occurrence-outbox";
import { HandoffDispatch } from "../../src/bots/workflows/handoff-dispatch";
import {
  computeWorkflowDefinitionSha256,
  WorkflowRunner,
} from "../../src/bots/workflows/workflow-runner";
import { WorkflowStore } from "../../src/bots/workflows/workflow-store";
import { openDatabase } from "../../src/db/client";
import { createBotsRoutes } from "../../src/routes/bots";
import { runnerPort, singleRunner } from "../../src/services/runner-port";

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function sha256Hex(value: string | Buffer): string {
  return createHash("sha256").update(value).digest("hex");
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("Wave-9b Track C hardening regressions", () => {
  it("enforces approveRequestRecord + risk/payload/epoch binding on ticket dispatch and fails closed on missing pause target (HIGH #3, LOW #15)", async () => {
    const homeDir = makeTempDir("afdesk-w9b-tickets-");
    const opened = openDatabase(":memory:");
    try {
      const db = opened.client;
      const botStore = new BotStore(db, { skipSchemaInit: true });
      botStore.createBot({
        botId: "bot-w9b-1",
        slug: "bot-w9b-1",
        displayName: "Ticket Test Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-w9b-1"),
        autonomyLevel: 1,
        execTier: 1,
        bindingId: null,
      });

      const botPlatform = createBotPlatformWiring({
        db,
        homeDir,
        runners: singleRunner(runnerPort(() => undefined)),
      });

      const routes = createBotsRoutes({
        db,
        botPlatform,
        resolveActor: (c) => {
          const kind = c.req.header("x-test-actor-kind");
          if (kind === "mobile_owner") return { kind: "mobile_owner", id: "mob-owner-1" };
          return { kind: "desktop_owner", id: "local-owner-1" };
        },
      });

      const nowMs = Date.now();
      const finPayload = sha256Hex("wire-transfer-500");
      createApprovalRequestRecord(
        db,
        {
          approvalId: "appr-fin-1",
          botId: "bot-w9b-1",
          runId: "run-fin-1",
          actionId: "act-fin-1",
          actionClass: "financial",
          reversible: false,
          tainted: false,
          payloadSha256: finPayload,
          ttlSec: 300,
        },
        nowMs,
      );

      botPlatform.ticketStore.registerApproval({
        approvalId: "appr-fin-1",
        cardId: "card-fin-1",
        botId: "bot-w9b-1",
        payloadSha256: finPayload,
        policyEpoch: 1,
        riskClass: "reversible_l2",
      });
      const downgradedTicket = botPlatform.ticketStore.issueTicket({
        approvalId: "appr-fin-1",
        action: "approve",
        channel: "desktop",
        deviceBinding: "local-owner-1",
      });
      const mismatchRes = await routes.request("/tickets/dispatch", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ kind: "ticket", ticket: downgradedTicket }),
      });
      expect(mismatchRes.status).toBe(403);
      const mismatchJson = (await mismatchRes.json()) as { error?: { code?: string } };
      expect(mismatchJson.error?.code).toBe("ticket_approval_mismatch");
      const stillPending = db
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = 'appr-fin-1'")
        .get() as { status: string };
      expect(stillPending.status).toBe("pending");

      const okPayload = sha256Hex("send-report-1");
      createApprovalRequestRecord(
        db,
        {
          approvalId: "appr-send-1",
          botId: "bot-w9b-1",
          runId: "run-send-1",
          actionId: "act-send-1",
          actionClass: "send",
          reversible: false,
          tainted: false,
          payloadSha256: okPayload,
          ttlSec: 300,
        },
        nowMs,
      );
      botPlatform.ticketStore.registerApproval({
        approvalId: "appr-send-1",
        cardId: "card-send-1",
        botId: "bot-w9b-1",
        payloadSha256: okPayload,
        policyEpoch: 1,
        riskClass: "send",
      });
      const validDesktopTicket = botPlatform.ticketStore.issueTicket({
        approvalId: "appr-send-1",
        action: "approve",
        channel: "desktop",
        deviceBinding: "local-owner-1",
      });
      const okRes = await routes.request("/tickets/dispatch", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ kind: "ticket", ticket: validDesktopTicket }),
      });
      expect(okRes.status).toBe(200);
      const approvedRow = db
        .prepare("SELECT status, approved_by FROM bot_approvals WHERE approval_id = 'appr-send-1'")
        .get() as { status: string; approved_by: string };
      expect(approvedRow.status).toBe("approved");
      expect(approvedRow.approved_by).toBe("local-owner-1");

      const signoffPayload = sha256Hex("deliverable-signoff-mob");
      createApprovalRequestRecord(
        db,
        {
          approvalId: "appr-signoff-mob",
          botId: "bot-w9b-1",
          runId: "run-signoff-mob",
          actionId: "act-signoff-mob",
          actionClass: "deliverable_signoff",
          reversible: false,
          tainted: false,
          payloadSha256: signoffPayload,
          ttlSec: 300,
        },
        nowMs,
      );
      botPlatform.ticketStore.registerApproval({
        approvalId: "appr-signoff-mob",
        cardId: "card-signoff-mob",
        botId: "bot-w9b-1",
        payloadSha256: signoffPayload,
        policyEpoch: 1,
        riskClass: "signoff",
      });
      const mobSignoffTicket = botPlatform.ticketStore.issueTicket({
        approvalId: "appr-signoff-mob",
        action: "signoff",
        channel: "mobile",
        deviceBinding: "mob-owner-1",
      });
      const mobSignoffRes = await routes.request("/tickets/dispatch", {
        method: "POST",
        headers: {
          "content-type": "application/json",
          "x-test-actor-kind": "mobile_owner",
        },
        body: JSON.stringify({ kind: "ticket", ticket: mobSignoffTicket }),
      });
      expect(mobSignoffRes.status).toBe(403);
      const mobSignoffJson = (await mobSignoffRes.json()) as { error?: { code?: string } };
      expect(mobSignoffJson.error?.code).toBe("channel_requires_biometric");
      const signoffStillPending = db
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = 'appr-signoff-mob'")
        .get() as { status: string };
      expect(signoffStillPending.status).toBe("pending");

      const outbox = new OccurrenceOutbox(db);
      outbox.enqueueOccurrenceAtomic({
        botId: "bot-w9b-1",
        routineId: "routine-keep-1",
        routineRev: 1,
        source: "watch",
        externalOccurrenceKey: "seed-watch-keep",
        taint: 1,
        authorityCeiling: 1,
        payload: { seeded: true },
        nowMs,
        cursorUpdate: {
          watchId: "watch-keep-1",
          botId: "bot-w9b-1",
          routineId: "routine-keep-1",
          baselineRecorded: true,
          changeSeq: 1,
          lastDigestSha256: sha256Hex("digest-1"),
          watermark: { item1: sha256Hex("item1") },
          consecutiveErrors: 0,
          needsYouCardId: null,
        },
      });

      const pausePayload = sha256Hex("pause-nonexistent");
      botPlatform.ticketStore.registerApproval({
        approvalId: "appr-pause-missing",
        cardId: "routine-does-not-exist",
        botId: "bot-w9b-1",
        payloadSha256: pausePayload,
        policyEpoch: 1,
        riskClass: "reversible_l2",
      });
      const pauseTicket = botPlatform.ticketStore.issueTicket({
        approvalId: "appr-pause-missing",
        action: "pause_routine",
        channel: "desktop",
        deviceBinding: "local-owner-1",
      });
      const pauseRes = await routes.request("/tickets/dispatch", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ kind: "ticket", ticket: pauseTicket }),
      });
      expect(pauseRes.status).toBe(404);
      const pauseJson = (await pauseRes.json()) as { error?: { code?: string } };
      expect(pauseJson.error?.code).toBe("routine_not_found");
      const cursor = outbox.getWatchCursor("watch-keep-1");
      expect(cursor?.watchDisabled).toBe(false);
    } finally {
      opened.close();
    }
  });

  it("supports end-to-end two-phase L0 unbound pack install over HTTP install-approval routes (MEDIUM #9)", async () => {
    const opened = openDatabase(":memory:");
    try {
      const db = opened.client;
      const routes = createBotsRoutes({
        db,
        resolveActor: () => ({ kind: "desktop_owner", id: "owner-http-1" }),
      });

      const bundleFiles = [
        {
          relPath: "pack.json",
          contentBase64: Buffer.from(
            JSON.stringify({
              packId: "daily-triage",
              title: "Daily Triage Bot",
              summary: "Summarizes items cleanly",
              instructions: "Summarize unread items without external actions.",
            }),
            "utf8",
          ).toString("base64"),
        },
      ];

      const previewRes = await routes.request("/packs/preview", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ format: "grok_bot_prompt_json_v1", files: bundleFiles }),
      });
      expect(previewRes.status).toBe(200);
      const preview = (await previewRes.json()) as {
        intentId: string;
        previewSha256: string;
        hasBlockers: boolean;
      };
      expect(preview.hasBlockers).toBe(false);

      const createApprRes = await routes.request("/packs/install-approvals", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          intentId: preview.intentId,
          payloadSha256: preview.previewSha256,
          policyEpoch: 1,
        }),
      });
      expect(createApprRes.status).toBe(201);
      const created = (await createApprRes.json()) as {
        approval: { approvalId: string; status: string };
      };
      expect(created.approval.status).toBe("pending");

      const approveRes = await routes.request(
        `/packs/install-approvals/${created.approval.approvalId}/approve`,
        { method: "POST" },
      );
      expect(approveRes.status).toBe(200);

      const commitRes = await routes.request("/packs/commit", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          intentId: preview.intentId,
          previewSha256: preview.previewSha256,
          approvalId: created.approval.approvalId,
          policyEpoch: 1,
          files: bundleFiles,
        }),
      });
      expect(commitRes.status).toBe(200);
      const committed = (await commitRes.json()) as { status: string; botId: string };
      expect(committed.status).toBe("created");

      const botRow = db
        .prepare("SELECT autonomy_level, binding_id FROM bots WHERE bot_id = ?")
        .get(committed.botId) as { autonomy_level: number; binding_id: string | null };
      expect(botRow.autonomy_level).toBe(0);
      expect(botRow.binding_id).toBeNull();
    } finally {
      opened.close();
    }
  });

  it("claims PENDING workflow_runs atomically on drainOnce without PK collisions on repeat drains (MEDIUM #5)", async () => {
    const opened = openDatabase(":memory:");
    try {
      const db = opened.client;
      const botStore = new BotStore(db, { skipSchemaInit: true });
      botStore.createBot({
        botId: "bot-wf-1",
        slug: "bot-wf-1",
        displayName: "Workflow Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-wf"),
        autonomyLevel: 1,
        execTier: 1,
        bindingId: null,
      });

      const def: WorkflowDefinition = {
        workflowId: "wf-w9b-1",
        version: 1,
        botId: "bot-wf-1",
        steps: [
          {
            kind: "check",
            stepName: "has_seed",
            predicate: { stateKey: "seed", op: "non_empty" },
            outputKey: "seedOk",
          },
        ],
      };

      const workflowRunner = new WorkflowRunner({
        store: new WorkflowStore(db),
        handoffs: new HandoffDispatch(db),
        policy: { decide: () => ({ kind: "allow", rule: "test_allow" }) },
        files: {
          readFile: () => "",
          writeFile: () => undefined,
        },
        connectors: { read: async () => ({ data: null }) },
        codeExec: {
          run: async () => ({ exitCode: 1, stdout: "", stderr: "unused", timedOut: false }),
        },
        allowedCodeCommands: new Set(),
      });

      const nowMs = Date.now();
      const stateJson = JSON.stringify({ seed: "ready" });
      db.prepare(
        `INSERT INTO workflow_runs (
          workflow_run_id, workflow_id, definition_version, definition_sha256,
          bot_id, status, step_count, completed_steps, current_step_index,
          state_seq, state_json, state_sha256, taint, authority_ceiling,
          policy_epoch, created_at, updated_at
        ) VALUES (?, ?, 1, ?, ?, 'PENDING', 1, 0, 0, 0, ?, ?, 0, 1, 1, ?, ?)`,
      ).run(
        "wfrun-pending-1",
        def.workflowId,
        sha256Hex(JSON.stringify(def)),
        "bot-wf-1",
        stateJson,
        sha256Hex(stateJson),
        nowMs,
        nowMs,
      );

      const driver = new P45RunDriver({
        db,
        workflowRunner,
        resolveWorkflowDefinition: (id) => (id === def.workflowId ? def : null),
      });

      const first = await driver.drainOnce();
      expect(first.progressedWorkflows).toBe(1);
      const second = await driver.drainOnce();
      expect(second.progressedWorkflows).toBe(0);

      const origRow = db
        .prepare(
          "SELECT status, completed_steps, state_seq FROM workflow_runs WHERE workflow_run_id = 'wfrun-pending-1'",
        )
        .get() as { status: string; completed_steps: number; state_seq: number };
      expect(origRow.status).toBe("SUCCEEDED");
      expect(origRow.completed_steps).toBe(1);
      expect(origRow.state_seq).toBeGreaterThanOrEqual(1);

      db.prepare(
        `INSERT INTO workflow_runs (
          workflow_run_id, workflow_id, definition_version, definition_sha256,
          bot_id, status, step_count, completed_steps, current_step_index,
          state_seq, state_json, state_sha256, taint, authority_ceiling,
          policy_epoch, created_at, updated_at
        ) VALUES (?, ?, 1, ?, ?, 'PENDING', 1, 0, 0, 0, ?, ?, 0, 1, 1, ?, ?)`,
      ).run(
        "wfrun-stale:exec",
        def.workflowId,
        sha256Hex(JSON.stringify(def)),
        "bot-wf-1",
        stateJson,
        sha256Hex(stateJson),
        nowMs,
        nowMs,
      );

      const third = await driver.drainOnce();
      expect(third.progressedWorkflows).toBe(0);
      const chainedRow = db
        .prepare(
          "SELECT 1 AS hit FROM workflow_runs WHERE workflow_run_id = 'wfrun-stale:exec:exec'",
        )
        .get();
      expect(chainedRow).toBeUndefined();
    } finally {
      opened.close();
    }
  });

  it("preserves strict CsvSpecSchema/PdfSpecSchema and all P4.5-3A PDF findings (MEDIUM #10) and honors routineRev + outbox deduplication (LOW #14)", async () => {
    const registry = createDefaultValidatorRegistry();
    const csvBytes = Buffer.from("a,b\n1,2\n", "utf8");
    expect(() =>
      registry.validate({
        type: "csv",
        artifactSha256: sha256Hex(csvBytes),
        vaultRef: "v://csv-strict",
        bytes: csvBytes,
        spec: { unknownExtraKey: true },
      }),
    ).toThrow(/unrecognized_keys|unknownExtraKey/);

    const pdf17 = Buffer.from(
      "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R >> endobj\n%%EOF\n",
      "latin1",
    );
    const pdf17Res = registry.validate({
      type: "pdf",
      artifactSha256: sha256Hex(pdf17),
      vaultRef: "v://pdf-17",
      bytes: pdf17,
    });
    expect(pdf17Res.pass).toBe(false);
    expect(pdf17Res.findings.some((f) => f.code === "pdf_invalid_header")).toBe(true);

    const seenRevs: number[] = [];
    let queuedCalls = 0;
    let calls = 0;
    const pipeline = new TriggerPipeline({
      outbox: {
        enqueueOccurrenceAtomic(input) {
          seenRevs.push(input.routineRev);
          calls += 1;
          return {
            occurrenceId: `occ-${calls}`,
            runId: "00000000-0000-5000-8000-000000000001",
            deduplicated: calls > 1,
            deliveryId: `del-${calls}`,
          };
        },
      },
      onRunQueued: () => {
        queuedCalls += 1;
      },
    });
    pipeline.registerRoutine({
      routineId: "routine-rev-test",
      botId: "bot-rev-1",
      routineRev: 7,
      instruction: "Check status",
      authorityCeiling: 1,
      state: "enabled",
    });

    const first = await pipeline.ingest({
      triggerId: "trig-1",
      routineId: "routine-rev-test",
      source: "schedule",
      dedupKey: "k-1",
    });
    expect(first.accepted).toBe(true);
    expect(seenRevs).toEqual([7]);
    expect(queuedCalls).toBe(1);

    const second = await pipeline.ingest({
      triggerId: "trig-2",
      routineId: "routine-rev-test",
      source: "schedule",
      dedupKey: "k-2",
    });
    expect(second.accepted).toBe(false);
    if (!second.accepted) {
      expect(second.code).toBe("deduped");
    }
    expect(seenRevs).toEqual([7, 7]);
    expect(queuedCalls).toBe(1);
  });

  it("executes complete CONTRACTS §26.3 estop transition on ticket dispatch and blocks BotRunRuntime.startStep fail-closed (PR #126 Finding #2)", async () => {
    const homeDir = makeTempDir("afdesk-pr126-estop-");
    const opened = openDatabase(":memory:");
    try {
      const db = opened.client;
      const botStore = new BotStore(db, { skipSchemaInit: true });
      botStore.createBot({
        botId: "bot-estop-active",
        slug: "bot-estop-active",
        displayName: "Active Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-active"),
        autonomyLevel: 1,
        execTier: 1,
        bindingId: null,
      });
      botStore.createBot({
        botId: "bot-estop-archived",
        slug: "bot-estop-archived",
        displayName: "Archived Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-archived"),
        autonomyLevel: 0,
        execTier: 1,
        bindingId: null,
      });
      db.prepare("UPDATE bots SET state = 'archived' WHERE bot_id = 'bot-estop-archived'").run();

      const nowMs = Date.now();
      createApprovalRequestRecord(
        db,
        {
          approvalId: "appr-before-estop",
          botId: "bot-estop-active",
          runId: "run-estop-1",
          actionId: "act-estop-1",
          actionClass: "send",
          reversible: false,
          tainted: false,
          payloadSha256: sha256Hex("send-before-estop"),
          ttlSec: 300,
        },
        nowMs,
      );
      const botPlatform = createBotPlatformWiring({
        db,
        homeDir,
        runners: singleRunner(runnerPort(() => undefined)),
      });
      const routes = createBotsRoutes({
        db,
        botPlatform,
        resolveActor: () => ({ kind: "desktop_owner", id: "owner-estop-1" }),
      });

      const previewRes = await routes.request("/packs/preview", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          format: "grok_bot_prompt_json_v1",
          files: [
            {
              relPath: "pack.json",
              contentBase64: Buffer.from(
                JSON.stringify({
                  packId: "estop-pack",
                  title: "Estop Pack Bot",
                  summary: "Pack pending install during estop",
                  instructions: "Read only.",
                }),
                "utf8",
              ).toString("base64"),
            },
          ],
        }),
      });
      expect(previewRes.status).toBe(200);
      const preview = (await previewRes.json()) as { intentId: string; previewSha256: string };
      const installAppr = createOwnerInstallApproval(db, {
        ownerId: "owner-estop-1",
        intentId: preview.intentId,
        payloadSha256: preview.previewSha256,
        nowMs,
      });
      approveOwnerInstallApproval(db, {
        approvalId: installAppr.approvalId,
        ownerId: "owner-estop-1",
        approvedBy: "owner-estop-1",
        channel: "desktop",
        nowMs,
      });

      const runtime = new BotRunRuntime(db, {
        vault: { get: () => null },
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      runtime.createRun({
        runId: "run-estop-active",
        botId: "bot-estop-active",
        domain: "custom",
        chainId: "chain-estop-1",
        rootPrincipal: "owner",
      });
      runtime.transitionRun("run-estop-active", "RUNNING");
      runtime.planStep({
        stepId: "step-se-exec",
        runId: "run-estop-active",
        kind: "tool",
        actionClass: "send",
        sideEffect: true,
      });
      runtime.startStep("step-se-exec");
      runtime.planStep({
        stepId: "step-ro-exec",
        runId: "run-estop-active",
        kind: "tool",
        actionClass: "read_local",
        sideEffect: false,
      });
      runtime.startStep("step-ro-exec");
      runtime.planStep({
        stepId: "step-planned-later",
        runId: "run-estop-active",
        kind: "tool",
        actionClass: "read_local",
        sideEffect: false,
      });

      runtime.createRun({
        runId: "run-already-failed",
        botId: "bot-estop-active",
        domain: "custom",
        chainId: "chain-estop-2",
        rootPrincipal: "owner",
      });
      runtime.transitionRun("run-already-failed", "FAILED");

      botPlatform.ticketStore.registerApproval({
        approvalId: "appr-estop-engage",
        cardId: "estop:global",
        botId: "bot-estop-active",
        payloadSha256: sha256Hex("estop-now"),
        policyEpoch: 1,
        riskClass: "estop_engage",
      });
      const estopTicket = botPlatform.ticketStore.issueTicket({
        approvalId: "appr-estop-engage",
        action: "approve",
        channel: "desktop",
        deviceBinding: "owner-estop-1",
      });

      const res = await routes.request("/tickets/dispatch", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ kind: "ticket", ticket: estopTicket }),
      });
      expect(res.status).toBe(200);

      const estopFlag = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as {
        value: string;
      };
      const estopEpoch = db
        .prepare("SELECT value FROM desk_flags WHERE key = 'estop_epoch'")
        .get() as { value: string };
      expect(estopFlag.value).toBe("1");
      expect(Number(estopEpoch.value)).toBeGreaterThanOrEqual(1);

      const activeBot = db
        .prepare("SELECT policy_epoch FROM bots WHERE bot_id = 'bot-estop-active'")
        .get() as { policy_epoch: number };
      const archivedBot = db
        .prepare("SELECT policy_epoch FROM bots WHERE bot_id = 'bot-estop-archived'")
        .get() as { policy_epoch: number };
      expect(activeBot.policy_epoch).toBe(2);
      expect(archivedBot.policy_epoch).toBe(1);

      const voidedAppr = db
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = 'appr-before-estop'")
        .get() as { status: string };
      const voidedInstall = db
        .prepare("SELECT status FROM owner_install_approvals WHERE approval_id = ?")
        .get(installAppr.approvalId) as { status: string };
      expect(voidedAppr.status).toBe("void");
      expect(voidedInstall.status).toBe("void");

      const runActive = db
        .prepare("SELECT state, finished_at FROM bot_runs WHERE run_id = 'run-estop-active'")
        .get() as { state: string; finished_at: number | null };
      const runTerminal = db
        .prepare("SELECT state FROM bot_runs WHERE run_id = 'run-already-failed'")
        .get() as { state: string };
      expect(runActive.state).toBe("ESTOPPED");
      expect(runActive.finished_at).not.toBeNull();
      expect(runTerminal.state).toBe("FAILED");

      const seStep = db
        .prepare("SELECT state FROM bot_run_steps WHERE step_id = 'step-se-exec'")
        .get() as { state: string };
      const roStep = db
        .prepare("SELECT state FROM bot_run_steps WHERE step_id = 'step-ro-exec'")
        .get() as { state: string };
      expect(seStep.state).toBe("uncertain");
      expect(roStep.state).toBe("failed");
      expect(botPlatform.takeover.getState()).toBe("ESTOPPED");

      runtime.createRun({
        runId: "run-during-estop",
        botId: "bot-estop-active",
        domain: "custom",
        chainId: "chain-estop-3",
        rootPrincipal: "owner",
        policyEpoch: 2,
      });
      runtime.transitionRun("run-during-estop", "RUNNING");
      runtime.planStep({
        stepId: "step-blocked-by-estop",
        runId: "run-during-estop",
        kind: "tool",
        actionClass: "read_local",
        sideEffect: false,
      });
      expect(() => runtime.startStep("step-blocked-by-estop")).toThrow(/emergency stop/i);
    } finally {
      opened.close();
    }
  });

  it("delivers pendingHandoff.rawToken to production handoffConsumer and syncs parent workflow_runs on start and resumeAfterHandoff (PR #126 Findings #3 & #4)", async () => {
    const homeDir = makeTempDir("afdesk-pr126-handoff-");
    const opened = openDatabase(":memory:");
    try {
      const db = opened.client;
      const botStore = new BotStore(db, { skipSchemaInit: true });
      botStore.createBot({
        botId: "bot-hoff-1",
        slug: "bot-hoff-1",
        displayName: "Handoff Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-hoff"),
        autonomyLevel: 2,
        execTier: 1,
        bindingId: null,
        capabilities: [{ capability: "read_remote", scopeJson: JSON.stringify({}) }],
      });

      const wfDef: WorkflowDefinition = WorkflowDefinitionSchema.parse({
        workflowId: "wf-handoff-roundtrip",
        version: 1,
        botId: "bot-hoff-1",
        steps: [
          {
            kind: "check",
            stepName: "has_input",
            predicate: { stateKey: "prompt", op: "non_empty" },
            outputKey: "inputReady",
          },
          {
            kind: "ai",
            stepName: "draft_answer",
            goalPrompt: "Summarize prompt cleanly",
            inputStateKeys: ["prompt"],
            outputKey: "aiSummary",
            deadlineMs: 60_000,
          },
        ],
      });

      const wfDir = join(homeDir, "bots", "bot-hoff-1", "workflows");
      mkdirSync(wfDir, { recursive: true });
      writeFileSync(join(wfDir, "wf-handoff-roundtrip.json"), JSON.stringify(wfDef), "utf8");

      const nowMs = Date.now();
      const initState = JSON.stringify({ prompt: "hello world" });
      db.prepare(
        `INSERT INTO workflow_runs (
          workflow_run_id, workflow_id, definition_version, definition_sha256,
          bot_id, status, step_count, completed_steps, current_step_index,
          state_seq, state_json, state_sha256, taint, authority_ceiling,
          policy_epoch, created_at, updated_at
        ) VALUES (?, ?, 1, ?, ?, 'PENDING', 2, 0, 0, 0, ?, ?, 0, 2, 1, ?, ?)`,
      ).run(
        "wfrun-hoff-parent-1",
        wfDef.workflowId,
        computeWorkflowDefinitionSha256(wfDef),
        "bot-hoff-1",
        initState,
        sha256Hex(initState),
        nowMs,
        nowMs,
      );

      const botPlatform = createBotPlatformWiring({
        db,
        homeDir,
        runners: singleRunner(runnerPort(() => undefined)),
      });

      const deliveredEvents: WorkflowHandoffDispatchEvent[] = [];
      const driver = new P45RunDriver({
        db,
        workflowRunner: botPlatform.workflowRunner,
        resolveWorkflowDefinition: botPlatform.resolveWorkflowDefinition,
        onHandoffDispatched: (event) => {
          deliveredEvents.push(event);
          botPlatform.handoffConsumer.onHandoffDispatched(event);
        },
      });

      const drain = await driver.drainOnce();
      expect(drain.progressedWorkflows).toBe(1);
      expect(deliveredEvents).toHaveLength(1);
      const dispatched = deliveredEvents[0];
      expect(dispatched?.rawToken).toMatch(/^af_hoff_[0-9a-f]+$/);
      expect(dispatched?.parentWorkflowRunId).toBe("wfrun-hoff-parent-1");
      expect(dispatched?.workflowRunId).toBe("wfrun-hoff-parent-1:exec");

      const parentWaiting = db
        .prepare(
          "SELECT status, completed_steps, current_step_index FROM workflow_runs WHERE workflow_run_id = 'wfrun-hoff-parent-1'",
        )
        .get() as { status: string; completed_steps: number; current_step_index: number };
      expect(parentWaiting.status).toBe("WAITING_HANDOFF");
      expect(parentWaiting.completed_steps).toBe(1);
      expect(parentWaiting.current_step_index).toBe(1);

      const pendingList = botPlatform.handoffConsumer.listPendingHandoffs();
      expect(pendingList).toHaveLength(1);
      expect("rawToken" in (pendingList[0] as Record<string, unknown>)).toBe(false);

      const resumed = await botPlatform.handoffConsumer.completeHandoff({
        handoffId: dispatched?.handoffId ?? "",
        output: { summary: "verified-42" },
        nowMs: nowMs + 1_000,
      });
      expect(resumed.run.status).toBe("SUCCEEDED");
      expect(botPlatform.handoffConsumer.listPendingHandoffs()).toHaveLength(0);

      const parentDone = db
        .prepare(
          "SELECT status, completed_steps, state_json FROM workflow_runs WHERE workflow_run_id = 'wfrun-hoff-parent-1'",
        )
        .get() as { status: string; completed_steps: number; state_json: string };
      expect(parentDone.status).toBe("SUCCEEDED");
      expect(parentDone.completed_steps).toBe(2);
      expect(JSON.parse(parentDone.state_json)).toMatchObject({
        prompt: "hello world",
        inputReady: true,
        aiSummary: { summary: "verified-42" },
      });
    } finally {
      opened.close();
    }
  });

  it("persists desk_flags estop + real estopEpoch with delegationManager wired, makes 0 af abort calls, and guards handoffConsumer during estop (Opus R10 MEDIUM + LOWs)", async () => {
    const homeDir = makeTempDir("afdesk-r10-deleg-estop-");
    const opened = openDatabase(":memory:");
    try {
      const db = opened.client;
      const botStore = new BotStore(db, { skipSchemaInit: true });
      botStore.createBot({
        botId: "bot-r10-1",
        slug: "bot-r10-1",
        displayName: "Delegation Estop Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-r10"),
        autonomyLevel: 2,
        execTier: 1,
        bindingId: null,
      });

      const invokedCalls: unknown[] = [];
      const botPlatform = createBotPlatformWiring({
        db,
        homeDir,
        runners: singleRunner(runnerPort(() => undefined)),
        afInvoker: async (call) => {
          invokedCalls.push(call);
          return { code: 0, stdout: "", stderr: "" };
        },
        resolveRepoPath: () => homeDir,
      });
      expect(botPlatform.delegationManager).not.toBeNull();

      botPlatform.handoffConsumer.onHandoffDispatched({
        handoffId: "hoff-before-estop",
        workflowRunId: "wfrun-1:exec",
        parentWorkflowRunId: "wfrun-1",
        stepIndex: 0,
        generation: 1,
        kind: "ai",
        rawToken: "af_hoff_00112233445566778899aabbccddeeff0011223344556677",
      });
      expect(botPlatform.handoffConsumer.listPendingHandoffs()).toHaveLength(1);

      const estopRes = engageBotPlatformEstop({
        db,
        botPlatform,
        nowMs: Date.now(),
      });
      expect(estopRes.estopEpoch).toBe(1);
      expect(invokedCalls).toHaveLength(0);

      const estopFlag = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as {
        value: string;
      };
      const estopEpochRow = db
        .prepare("SELECT value FROM desk_flags WHERE key = 'estop_epoch'")
        .get() as { value: string };
      expect(estopFlag.value).toBe("1");
      expect(estopEpochRow.value).toBe("1");

      expect(botPlatform.handoffConsumer.listPendingHandoffs()).toHaveLength(0);
      botPlatform.handoffConsumer.onHandoffDispatched({
        handoffId: "hoff-during-estop",
        workflowRunId: "wfrun-2:exec",
        stepIndex: 0,
        generation: 1,
        kind: "ai",
        rawToken: "af_hoff_ffeeddccbbaa99887766554433221100ffeeddccbbaa9988",
      });
      expect(botPlatform.handoffConsumer.listPendingHandoffs()).toHaveLength(0);
      await expect(
        botPlatform.handoffConsumer.completeHandoff({
          handoffId: "hoff-during-estop",
          output: { ok: true },
        }),
      ).rejects.toThrow("E_ESTOP_ACTIVE");

      const runtime = new BotRunRuntime(db, {
        vault: { get: () => null },
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      runtime.createRun({
        runId: "run-r10-blocked",
        botId: "bot-r10-1",
        domain: "custom",
        chainId: "chain-r10-1",
        rootPrincipal: "owner",
        policyEpoch: 2,
      });
      runtime.transitionRun("run-r10-blocked", "RUNNING");
      runtime.planStep({
        stepId: "step-r10-blocked",
        runId: "run-r10-blocked",
        kind: "tool",
        actionClass: "read_local",
        sideEffect: false,
      });
      expect(() => runtime.startStep("step-r10-blocked")).toThrow(/emergency stop/i);
    } finally {
      opened.close();
    }
  });
});
