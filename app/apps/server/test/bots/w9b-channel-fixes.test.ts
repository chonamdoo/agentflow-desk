import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { WorkflowDefinition } from "@codeden/contracts/bots";
import { afterEach, describe, expect, it } from "vitest";
import { createApprovalRequestRecord } from "../../src/bots/core/bot-approvals-store";
import { BotStore } from "../../src/bots/core/bot-store";
import { createBotPlatformWiring } from "../../src/bots/p45-wiring/adapters";
import { P45RunDriver } from "../../src/bots/p45-wiring/run-driver";
import { createDefaultValidatorRegistry } from "../../src/bots/receipts/receipt-validators";
import { TriggerPipeline } from "../../src/bots/routines/trigger-pipeline";
import { OccurrenceOutbox } from "../../src/bots/watches/occurrence-outbox";
import { HandoffDispatch } from "../../src/bots/workflows/handoff-dispatch";
import { WorkflowRunner } from "../../src/bots/workflows/workflow-runner";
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
        .prepare("SELECT status FROM workflow_runs WHERE workflow_run_id = 'wfrun-pending-1'")
        .get() as { status: string };
      expect(origRow.status).toBe("RUNNING");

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
});
