import { DatabaseSync } from "node:sqlite";
import { describe, expect, it } from "vitest";
import { z } from "zod";
import {
  P45_WORKFLOW_LIMITS,
  type WatchSpec,
  type WorkflowDefinition,
} from "../../../../packages/contracts/src/p45-workflows.js";
import { PlaybookStore } from "../../src/bots/playbooks/playbook-store.js";
import {
  PlaybookSynthesizer,
  setPlaybookGuardOverrideForVitest,
} from "../../src/bots/playbooks/playbook-synthesizer.js";
import {
  computePromptToolsDigest,
  LazyToolCatalog,
  setCatalogGuardOverrideForVitest,
} from "../../src/bots/tool-catalog/lazy-tool-catalog.js";
import {
  computeDeterministicRunId,
  computeOccurrenceId,
  OccurrenceOutbox,
  setOutboxTestFaultForVitest,
} from "../../src/bots/watches/occurrence-outbox.js";
import {
  setWatchGuardOverrideForVitest,
  WatchEvaluator,
} from "../../src/bots/watches/watch-evaluator.js";
import { HandoffDispatch } from "../../src/bots/workflows/handoff-dispatch.js";
import {
  executeBoundedTabularQuery,
  setWorkflowGuardOverrideForVitest,
  WorkflowRunner,
} from "../../src/bots/workflows/workflow-runner.js";
import { WorkflowStore } from "../../src/bots/workflows/workflow-store.js";

function createTestDb(): DatabaseSync {
  const db = new DatabaseSync(":memory:");
  db.exec("PRAGMA foreign_keys = ON;");
  return db;
}

describe("P4.5-1B OccurrenceOutbox & Keyed WatchEvaluator", () => {
  it("computes deterministic occurrence_id & uuidv5 run_id and survives pre-cursor crash with zero duplicates", () => {
    const db = createTestDb();
    try {
      const outbox = new OccurrenceOutbox(db);
      const idA = computeOccurrenceId({
        botId: "bot_1",
        routineId: "rt_1",
        routineRev: 3,
        source: "watch",
        externalOccurrenceKey: "delta-abc",
      });
      const idB = computeOccurrenceId({
        botId: "bot_1",
        routineId: "rt_1",
        routineRev: 3,
        source: "watch",
        externalOccurrenceKey: "delta-abc",
      });
      expect(idA).toBe(idB);
      expect(idA).toMatch(/^[0-9a-f]{64}$/);

      const runIdA = computeDeterministicRunId(idA);
      const runIdB = computeDeterministicRunId(idB);
      expect(runIdA).toBe(runIdB);
      expect(runIdA).toMatch(
        /^[0-9a-f]{8}-[0-9a-f]{4}-5[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/,
      );

      setOutboxTestFaultForVitest(outbox, { crashBeforeCommit: true });
      expect(() =>
        outbox.enqueueOccurrenceAtomic({
          botId: "bot_1",
          routineId: "rt_1",
          routineRev: 3,
          source: "watch",
          externalOccurrenceKey: "delta-abc",
          taint: 1,
          authorityCeiling: 1,
          payload: { items: ["k1"] },
          nowMs: 1_000,
          cursorUpdate: {
            watchId: "w_1",
            botId: "bot_1",
            routineId: "rt_1",
            baselineRecorded: true,
            lastDigestSha256: idA,
            watermark: { k1: idA },
            consecutiveErrors: 0,
            needsYouCardId: null,
          },
        }),
      ).toThrow("E_SIMULATED_PRE_CURSOR_CRASH");

      expect(outbox.countOccurrences("bot_1")).toBe(0);
      expect(outbox.getWatchCursor("w_1")).toBeNull();

      const firstCommit = outbox.enqueueOccurrenceAtomic({
        botId: "bot_1",
        routineId: "rt_1",
        routineRev: 3,
        source: "watch",
        externalOccurrenceKey: "delta-abc",
        taint: 1,
        authorityCeiling: 1,
        payload: { items: ["k1"] },
        nowMs: 1_050,
        cursorUpdate: {
          watchId: "w_1",
          botId: "bot_1",
          routineId: "rt_1",
          baselineRecorded: true,
          lastDigestSha256: idA,
          watermark: { k1: idA },
          consecutiveErrors: 0,
          needsYouCardId: null,
        },
      });
      expect(firstCommit.deduplicated).toBe(false);
      expect(firstCommit.runId).toBe(runIdA);

      const retryDuplicate = outbox.enqueueOccurrenceAtomic({
        botId: "bot_1",
        routineId: "rt_1",
        routineRev: 3,
        source: "watch",
        externalOccurrenceKey: "delta-abc",
        taint: 1,
        authorityCeiling: 1,
        payload: { items: ["k1"] },
        nowMs: 1_100,
      });
      expect(retryDuplicate.deduplicated).toBe(true);
      expect(retryDuplicate.runId).toBe(runIdA);
      expect(outbox.countOccurrences("bot_1")).toBe(1);

      const claim1 = outbox.claimNextDue({
        consumerId: "worker_a",
        nowMs: 1_200,
        leaseMs: 10_000,
      });
      const claim2 = outbox.claimNextDue({
        consumerId: "worker_b",
        nowMs: 1_250,
        leaseMs: 10_000,
      });
      expect(claim1).not.toBeNull();
      expect(claim2).toBeNull();
      expect(claim1?.occurrence.runId).toBe(runIdA);
      expect(claim1?.delivery.attempts).toBe(1);

      const claimAfterCrashLeaseExpiry = outbox.claimNextDue({
        consumerId: "worker_b",
        nowMs: 12_000,
        leaseMs: 10_000,
      });
      expect(claimAfterCrashLeaseExpiry).not.toBeNull();
      expect(claimAfterCrashLeaseExpiry?.occurrence.runId).toBe(runIdA);
      expect(claimAfterCrashLeaseExpiry?.delivery.attempts).toBe(2);

      expect(
        outbox.completeDelivery({
          deliveryId: claim1?.delivery.deliveryId ?? "",
          consumerId: "worker_a",
          nowMs: 12_500,
        }),
      ).toBe(false);
      expect(
        outbox.completeDelivery({
          deliveryId: claimAfterCrashLeaseExpiry?.delivery.deliveryId ?? "",
          consumerId: "worker_b",
          nowMs: 12_500,
        }),
      ).toBe(true);

      expect(() =>
        db
          .prepare(
            `INSERT INTO bot_occurrences (
              occurrence_id, bot_id, routine_id, routine_rev, source, external_key,
              taint, authority_ceiling, run_id, state, payload_json, created_at, updated_at
            ) VALUES (?, 'bot_1', 'rt_1', 1, 'watch', 'bad', 0, 3, '11111111-1111-5111-8111-111111111111', 'pending', '{}', 1, 1)`,
          )
          .run("a".repeat(64)),
      ).toThrow();
    } finally {
      db.close();
    }
  });

  it("runs 600 quiet ticks on a shuffled 3,000-item feed with 0 LLM runs, emits bounded tainted delta on real change, and raises 1 NEEDS_YOU card after 3 errors", async () => {
    const db = createTestDb();
    try {
      const outbox = new OccurrenceOutbox(db);
      const baseItems = Array.from({ length: 3_000 }, (_, i) => ({
        id: `item_${String(i).padStart(4, "0")}`,
        title: `Entry ${i}`,
        price: 100 + (i % 50),
      }));

      let currentFeedText = JSON.stringify({
        generatedAt: "2026-11-25T00:00:00Z",
        items: baseItems,
      });
      let shouldFailFetch = false;
      const needsYouCards: string[] = [];

      const evaluator = new WatchEvaluator({
        outbox,
        fetcher: {
          fetchText: () => {
            if (shouldFailFetch) {
              throw new Error("network_timeout");
            }
            return currentFeedText;
          },
        },
        onCreateNeedsYouCard: (info) => {
          const cardId = `card_${info.watchId}_${info.consecutiveErrors}`;
          needsYouCards.push(cardId);
          return cardId;
        },
      });

      const spec: WatchSpec = {
        watchId: "watch_feed_3k",
        botId: "bot_research",
        routineId: "rt_feed",
        routineRev: 1,
        sourceUrl: "https://feed.example.com/items.json",
        jsonPointer: "/items",
        itemKeyPointer: "/id",
        maxDepth: 64,
        maxWatermarkItems: 4_096,
        maxDeltaBytes: 16_384,
        authorityCeiling: 1,
      };

      const baseline = await evaluator.evaluateTick(spec, 1_000);
      expect(baseline.outcome).toBe("baseline_recorded");
      if (baseline.outcome === "baseline_recorded") {
        expect(baseline.tickResult).toBe("quiet_skip");
        expect(baseline.llmRunsTriggered).toBe(0);
        expect(baseline.itemCount).toBe(3_000);
      }

      const rotated = [...baseItems];
      for (let tick = 1; tick <= 600; tick += 1) {
        const shift = (tick * 7) % rotated.length;
        const shuffled = [...rotated.slice(shift), ...rotated.slice(0, shift)];
        currentFeedText = JSON.stringify({
          generatedAt: `2026-11-25T00:${String(tick % 60).padStart(2, "0")}:00Z`,
          items: shuffled,
        });
        const res = await evaluator.evaluateTick(spec, 1_000 + tick * 60_000);
        expect(res.outcome).toBe("quiet_skip");
      }
      expect(outbox.countOccurrences("bot_research")).toBe(0);

      const updatedItems = [
        ...baseItems.slice(0, 2_999),
        { id: "item_2999", title: "Entry 2999 UPDATED", price: 999 },
        { id: "item_3000", title: "Brand New Item", price: 250 },
      ];
      currentFeedText = JSON.stringify({ items: updatedItems });

      const changed = await evaluator.evaluateTick(spec, 50_000_000);
      expect(changed.outcome).toBe("changed");
      if (changed.outcome === "changed") {
        expect(changed.source).toBe("watch");
        expect(changed.taint).toBe(1);
        expect(changed.authorityCeiling).toBeLessThanOrEqual(1);
        expect(changed.addedCount).toBe(1);
        expect(changed.updatedCount).toBe(1);
        expect(changed.deltaBytes).toBeLessThanOrEqual(P45_WORKFLOW_LIMITS.maxWatchDeltaBytes);
      }
      expect(outbox.countOccurrences("bot_research")).toBe(1);

      let deepObj: unknown = { leaf: "ok" };
      for (let d = 0; d < 75; d += 1) {
        deepObj = { nested: deepObj };
      }
      currentFeedText = JSON.stringify(deepObj);
      const depthRes = await evaluator.evaluateTick(spec, 50_001_000);
      expect(depthRes.outcome).toBe("error");
      if (depthRes.outcome === "error") {
        expect(depthRes.code).toBe("E_WATCH_DEPTH_EXCEEDED");
        expect(depthRes.consecutiveErrors).toBe(1);
        expect(depthRes.needsYouCardCreated).toBe(false);
      }

      shouldFailFetch = true;
      const err2 = await evaluator.evaluateTick(spec, 50_002_000);
      const err3 = await evaluator.evaluateTick(spec, 50_003_000);
      const err4 = await evaluator.evaluateTick(spec, 50_004_000);

      expect(err2.outcome === "error" && err2.needsYouCardCreated).toBe(false);
      expect(err3.outcome === "error" && err3.needsYouCardCreated).toBe(true);
      expect(err4.outcome === "error" && err4.needsYouCardCreated).toBe(false);
      expect(needsYouCards).toHaveLength(1);

      setWatchGuardOverrideForVitest(evaluator, { disableBaselineQuietSkip: true });
      shouldFailFetch = false;
      currentFeedText = JSON.stringify({ items: [{ id: "g1", v: 1 }] });
      const guardOffRes = await evaluator.evaluateTick(
        { ...spec, watchId: "watch_guard_off" },
        50_005_000,
      );
      expect(guardOffRes.outcome).toBe("changed");
      setWatchGuardOverrideForVitest(evaluator, null);
    } finally {
      db.close();
    }
  });
});

describe("P4.5-1B WorkflowRunner & Generational CAS HandoffDispatch", () => {
  it("enforces D-06 SQLite CHECK on SUCCEEDED, executes zero-LLM pipeline with tabular caps, and validates generational CAS handoffs", async () => {
    const db = createTestDb();
    try {
      const store = new WorkflowStore(db);
      const handoffs = new HandoffDispatch(db);
      const writtenFiles = new Map<string, string>();
      const escalationCards: string[] = [];

      const runner = new WorkflowRunner({
        store,
        handoffs,
        policy: {
          decide: () => ({ kind: "allow", rule: "test_allow" }),
        },
        files: {
          readFile: (_botId, relPath) => writtenFiles.get(relPath) ?? "",
          writeFile: (_botId, relPath, content) => {
            writtenFiles.set(relPath, content);
          },
        },
        connectors: {
          read: () => ({
            data: { status: "ok", items: [1, 2, 3] },
            untrusted: true,
          }),
        },
        codeExec: {
          run: ({ command, args }) => ({
            exitCode: 0,
            stdout: `${command}:${args.join(",")}`,
          }),
        },
      });

      store.createRun({
        workflowRunId: "wf_check_guard",
        workflowId: "wf_1",
        botId: "bot_1",
        stepCount: 2,
        initialState: {},
        taint: 0,
        authorityCeiling: 3,
        policyEpoch: 1,
        nowMs: 1_000,
      });

      expect(() =>
        db
          .prepare(
            "UPDATE workflow_runs SET status = 'SUCCEEDED' WHERE workflow_run_id = 'wf_check_guard'",
          )
          .run(),
      ).toThrow();

      const csvLines = ["id,category,amount"];
      for (let i = 1; i <= 500; i += 1) {
        csvLines.push(`${i},${i % 2 === 0 ? "ops" : "sales"},${i * 10}`);
      }
      const bigCsv = csvLines.join("\n");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "DROP TABLE rows",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_READ_ONLY_REQUIRED");

      const zeroLlmDef: WorkflowDefinition = {
        workflowId: "wf_zero_llm",
        version: 1,
        botId: "bot_analyst",
        steps: [
          {
            kind: "check",
            stepName: "has_csv",
            predicate: { stateKey: "rawCsv", op: "non_empty" },
            outputKey: "csvValid",
          },
          {
            kind: "tabular_query",
            stepName: "top_ops",
            inputFormat: "csv",
            sourceStateKey: "rawCsv",
            sql: "SELECT id, amount FROM rows WHERE category = 'ops' ORDER BY amount DESC",
            maxRows: 50,
            maxOutputBytes: 8_192,
            outputKey: "opsTop",
          },
          {
            kind: "file",
            stepName: "write_summary",
            relPath: "scratch/summary.json",
            mode: "write",
            contentFromStateKey: "opsTop",
            outputKey: "fileWrite",
          },
          {
            kind: "connector_read",
            stepName: "fetch_meta",
            connectorId: "crm",
            operation: "status",
            params: {},
            verifiedReadOnly: true,
            outputKey: "crmMeta",
          },
          {
            kind: "decide_rule",
            stepName: "branch_ok",
            predicate: { stateKey: "csvValid", op: "equals", expected: true },
            thenNextIndex: 5,
            elseNextIndex: 6,
          },
          {
            kind: "code",
            stepName: "run_formatter",
            command: "format-report",
            args: ["--compact"],
            scratchSubdir: "scratch/run1",
            outputKey: "formatted",
          },
        ],
      };

      const zeroLlmResult = await runner.startRun({
        workflowRunId: "wfr_zero_llm",
        definition: zeroLlmDef,
        initialState: { rawCsv: bigCsv },
        taint: 0,
        authorityCeiling: 3,
        policyEpoch: 1,
        nowMs: 2_000,
      });

      expect(zeroLlmResult.run.status).toBe("SUCCEEDED");
      expect(zeroLlmResult.totalLlmCalls).toBe(0);
      expect(zeroLlmResult.run.taint).toBe(1);
      expect(zeroLlmResult.run.authorityCeiling).toBeLessThanOrEqual(1);
      const finalState = JSON.parse(zeroLlmResult.run.stateJson) as {
        opsTop: { rowCount: number; truncated: boolean; outputBytes: number };
      };
      expect(finalState.opsTop.rowCount).toBeLessThanOrEqual(50);
      expect(finalState.opsTop.truncated).toBe(true);
      expect(finalState.opsTop.outputBytes).toBeLessThanOrEqual(
        P45_WORKFLOW_LIMITS.handedInputMaxBytes,
      );

      setWorkflowGuardOverrideForVitest(runner, { disableTabularCaps: true });
      const tabularStep = zeroLlmDef.steps[1];
      if (!tabularStep) {
        throw new Error("expected tabular step");
      }
      const uncapped = await runner.startRun({
        workflowRunId: "wfr_guard_off",
        definition: {
          workflowId: "wf_tab",
          version: 1,
          botId: "bot_analyst",
          steps: [tabularStep],
        },
        initialState: { rawCsv: bigCsv },
        taint: 0,
        authorityCeiling: 3,
        policyEpoch: 1,
        nowMs: 2_500,
      });
      const uncappedState = JSON.parse(uncapped.run.stateJson) as {
        opsTop: { rowCount: number };
      };
      expect(uncappedState.opsTop.rowCount).toBe(250);
      setWorkflowGuardOverrideForVitest(runner, null);

      const repoCodeDef: WorkflowDefinition = {
        workflowId: "wf_bad_code",
        version: 1,
        botId: "bot_analyst",
        steps: [
          {
            kind: "code",
            stepName: "bad_dir",
            command: "echo",
            args: [],
            scratchSubdir: ".agent-flow/runs",
            outputKey: "out",
          },
        ],
      };
      const badCodeRes = await runner.startRun({
        workflowRunId: "wfr_bad_code",
        definition: repoCodeDef,
        initialState: {},
        taint: 0,
        authorityCeiling: 3,
        policyEpoch: 1,
        nowMs: 2_600,
      });
      expect(badCodeRes.run.status).toBe("FAILED");
      expect(badCodeRes.failureCode).toBe("E_WF_CODE_IN_REPO");

      const handoffDef: WorkflowDefinition = {
        workflowId: "wf_handoff",
        version: 1,
        botId: "bot_ops",
        steps: [
          {
            kind: "ai",
            stepName: "draft_summary",
            goalPrompt: "Summarize ops metrics",
            inputStateKeys: ["metrics"],
            deadlineMs: 60_000,
            outputKey: "summary",
          },
          {
            kind: "check",
            stepName: "check_summary",
            predicate: { stateKey: "summary", op: "non_empty" },
          },
        ],
      };

      const waitingRes = await runner.startRun({
        workflowRunId: "wfr_hoff_1",
        definition: handoffDef,
        initialState: { metrics: { errors: 2 } },
        taint: 0,
        authorityCeiling: 3,
        policyEpoch: 1,
        nowMs: 10_000,
      });
      expect(waitingRes.run.status).toBe("WAITING_HANDOFF");
      const gen1 = waitingRes.pendingHandoff;
      expect(gen1?.generation).toBe(1);

      const gen2 = handoffs.issueHandoff({
        workflowRunId: "wfr_hoff_1",
        stepIndex: 0,
        kind: "ai",
        goal: { retry: true },
        deadlineAt: 70_000,
        nowMs: 15_000,
        dispatchImmediately: true,
      });
      expect(gen2.record.generation).toBe(2);

      const staleAttempt = await runner.resumeAfterHandoff({
        workflowRunId: "wfr_hoff_1",
        definition: handoffDef,
        handoffId: gen1?.handoffId ?? "",
        generation: 1,
        rawToken: gen1?.rawToken ?? "",
        output: "stale",
        nowMs: 20_000,
      });
      expect(staleAttempt.run.status).toBe("WAITING_HANDOFF");
      expect(staleAttempt.failureCode).toBe("E_HANDOFF_INVALID_STATE");

      const wrongTokenAttempt = await runner.resumeAfterHandoff({
        workflowRunId: "wfr_hoff_1",
        definition: handoffDef,
        handoffId: gen2.record.handoffId,
        generation: 2,
        rawToken: "af_hoff_wrong",
        output: "tampered",
        nowMs: 20_000,
      });
      expect(wrongTokenAttempt.failureCode).toBe("E_HANDOFF_INVALID_TOKEN");

      const validResume = await runner.resumeAfterHandoff({
        workflowRunId: "wfr_hoff_1",
        definition: handoffDef,
        handoffId: gen2.record.handoffId,
        generation: 2,
        rawToken: gen2.rawToken,
        output: "Ops healthy: 2 minor warnings",
        nowMs: 21_000,
      });
      expect(validResume.run.status).toBe("SUCCEEDED");
      expect(validResume.totalLlmCalls).toBe(1);

      const replayAttempt = handoffs.consumeHandoff({
        handoffId: gen2.record.handoffId,
        generation: 2,
        rawToken: gen2.rawToken,
        result: "replay",
        nowMs: 22_000,
      });
      expect(replayAttempt.ok).toBe(false);

      const expIssued = handoffs.issueHandoff({
        workflowRunId: "wfr_hoff_1",
        stepIndex: 1,
        kind: "review",
        goal: { check: true },
        deadlineAt: 30_000,
        nowMs: 25_000,
        dispatchImmediately: true,
      });
      const swept = handoffs.sweepExpiredHandoffs(31_000, (ev) => {
        const id = `esc_${ev.handoffId}`;
        escalationCards.push(id);
        return id;
      });
      expect(swept).toHaveLength(1);
      expect(swept[0]?.handoffId).toBe(expIssued.record.handoffId);
      expect(escalationCards).toHaveLength(1);
    } finally {
      db.close();
    }
  });
});

describe("P4.5-1B PlaybookSynthesizer & PlaybookStore", () => {
  it("enforces D-06 SQLite CHECK on owner_approved, scrubs secrets/PII, preserves structural selectors, and enforces dry-run lifecycle", async () => {
    const db = createTestDb();
    try {
      const store = new PlaybookStore(db);
      const synth = new PlaybookSynthesizer(store);

      const synthesized = synth.synthesizeAndSaveDraft({
        playbookId: "pb_invoice",
        botId: "bot_fin",
        name: "Export Invoice CSV",
        nowMs: 1_000,
        rawEvents: [
          {
            timestampMs: 100,
            surface: "browser",
            action: "type",
            role: "textbox",
            ariaName: "Customer Email",
            testId: "email-input",
            url: "https://erp.example.com/invoices/550e8400-e29b-41d4-a716-446655440000",
            fieldName: "customer_email",
            value: "alice@company.co",
          },
          {
            timestampMs: 150,
            surface: "browser",
            action: "type",
            role: "textbox",
            ariaName: "Customer Email",
            testId: "email-input",
            url: "https://erp.example.com/invoices/550e8400-e29b-41d4-a716-446655440000",
            fieldName: "customer_email",
            value: "billing@partner.org",
            expectedPostcondition: "email_field_populated",
          },
          {
            timestampMs: 200,
            surface: "browser",
            action: "type",
            role: "textbox",
            ariaName: "API Password",
            testId: "secret-input",
            url: "https://erp.example.com/invoices/550e8400-e29b-41d4-a716-446655440000",
            fieldName: "api_password",
            sensitiveField: true,
            value: "sk-live-secret1234567890abcdef",
          },
          {
            timestampMs: 300,
            surface: "browser",
            action: "scroll",
            role: "region",
            testId: "table-body",
            url: "https://erp.example.com/invoices/550e8400-e29b-41d4-a716-446655440000",
          },
          {
            timestampMs: 350,
            surface: "browser",
            action: "scroll",
            role: "region",
            testId: "table-body",
            url: "https://erp.example.com/invoices/550e8400-e29b-41d4-a716-446655440000",
          },
          {
            timestampMs: 400,
            surface: "browser",
            action: "click",
            role: "button",
            ariaName: "Export CSV",
            testId: "export-btn",
            url: "https://erp.example.com/invoices/550e8400-e29b-41d4-a716-446655440000",
            expectedPostcondition: "download_started",
          },
        ],
      });

      expect(synthesized.coalescedEventCount).toBe(2);
      expect(synthesized.record.steps).toHaveLength(4);
      expect(synthesized.record.steps[0]?.target.role).toBe("textbox");
      expect(synthesized.record.steps[0]?.target.testId).toBe("email-input");
      expect(synthesized.record.steps[0]?.target.urlPattern).toBe(
        "https://erp.example.com/invoices/:id",
      );
      expect(synthesized.record.parameters).toHaveLength(1);
      expect(synthesized.record.parameters[0]?.name).toBe("customer_email");
      expect(JSON.stringify(synthesized.record)).not.toContain("sk-live-secret1234567890abcdef");
      expect(JSON.stringify(synthesized.record)).not.toContain("billing@partner.org");
      expect(synthesized.scrubbedCategories).toContain("sensitive_field");
      expect(synthesized.scrubbedCategories).toContain("email_pii");

      expect(() =>
        db
          .prepare(
            "UPDATE bot_playbooks SET status = 'owner_approved', approval_id = 'appr_1' WHERE playbook_id = 'pb_invoice'",
          )
          .run(),
      ).toThrow();

      expect(() =>
        db
          .prepare(
            "UPDATE bot_playbooks SET status = 'owner_approved', last_dry_run_status = 'passed', dry_run_revision = NULL, approval_id = 'appr_1' WHERE playbook_id = 'pb_invoice'",
          )
          .run(),
      ).toThrow();

      expect(() =>
        db
          .prepare(
            "UPDATE bot_playbooks SET status = 'owner_approved', last_dry_run_status = 'passed', dry_run_revision = 1, approval_id = NULL WHERE playbook_id = 'pb_invoice'",
          )
          .run(),
      ).toThrow();

      expect(() =>
        store.approveRevision({
          playbookId: "pb_invoice",
          revision: 1,
          approvalId: "appr_1",
          nowMs: 1_500,
        }),
      ).toThrow("E_PLAYBOOK_DRY_RUN_REQUIRED");

      const failedDryRun = await synth.runDryRun({
        playbookId: "pb_invoice",
        params: { customer_email: "ok@example.com" },
        executor: {
          executeStep: (step) => ({
            matchedPostcondition: step.stepIndex !== 3,
            observed: step.stepIndex === 3 ? "button_missing" : "ok",
          }),
        },
        nowMs: 2_000,
      });
      expect(failedDryRun.passed).toBe(false);
      expect(failedDryRun.record.status).toBe("needs_reteach");
      expect(failedDryRun.failedStepIndex).toBe(3);

      const passedDryRun = await synth.runDryRun({
        playbookId: "pb_invoice",
        params: { customer_email: "ok@example.com" },
        executor: {
          executeStep: () => ({ matchedPostcondition: true, observed: "ok" }),
        },
        nowMs: 3_000,
      });
      expect(passedDryRun.passed).toBe(true);
      expect(passedDryRun.record.status).toBe("dry_run_passed");

      const approved = store.approveRevision({
        playbookId: "pb_invoice",
        revision: 1,
        approvalId: "appr_owner_1",
        nowMs: 4_000,
      });
      expect(approved.status).toBe("owner_approved");
      expect(approved.approvalId).toBe("appr_owner_1");

      const supervised = store.markSupervisedFirstRunCompleted("pb_invoice", 5_000);
      expect(supervised.supervisedFirstRunCompleted).toBe(true);

      const rev2 = store.saveDraft({
        playbookId: "pb_invoice",
        botId: "bot_fin",
        name: "Export Invoice CSV v2",
        parameters: approved.parameters,
        steps: approved.steps,
        nowMs: 6_000,
      });
      expect(rev2.revision).toBe(2);
      expect(rev2.status).toBe("draft");
      expect(rev2.approvalId).toBeNull();

      setPlaybookGuardOverrideForVitest(synth, { disableSecretScrub: true });
      const guardOff = synth.synthesizeAndSaveDraft({
        playbookId: "pb_guard_off",
        botId: "bot_fin",
        name: "Unsafe",
        nowMs: 7_000,
        rawEvents: [
          {
            timestampMs: 1,
            surface: "browser",
            action: "type",
            role: "textbox",
            url: "https://erp.example.com/login",
            sensitiveField: true,
            value: "sk-live-secret1234567890abcdef",
          },
        ],
      });
      expect(JSON.stringify(guardOff.record)).toContain("sk-live-secret1234567890abcdef");
      setPlaybookGuardOverrideForVitest(synth, null);
    } finally {
      db.close();
    }
  });
});

describe("P4.5-1B LazyToolCatalog (KV-Cache Invariance, Group Fairness & Pre-Exec Re-Validation)", () => {
  it("keeps {systemPrompt, tools} SHA-256 invariant across 20 turns of catalog_load, enforces group fairness and live grant/Zod/Policy gates", async () => {
    const grantedTools = new Set<string>();
    const policyBlocks = new Set<string>();

    const catalog = new LazyToolCatalog({
      grants: {
        isToolGranted: (_botId, toolName) => grantedTools.has(toolName),
      },
      policy: {
        decide: (input) => {
          if (policyBlocks.has(input.toolName)) {
            return { kind: "deny", rule: "policy_explicit_deny" };
          }
          if (input.taint === 1 && input.actionClass === "write_external") {
            return { kind: "ask", rule: "tainted_write_requires_approval" };
          }
          return { kind: "allow", rule: "ok" };
        },
      },
    });

    const groups = [
      "github",
      "slack",
      "notion",
      "linear",
      "calendar",
      "stripe",
      "drive",
      "jira",
      "hubspot",
      "zendesk",
    ];
    for (const group of groups) {
      for (let i = 1; i <= 8; i += 1) {
        const toolName = `${group}.item_sync_${i}`;
        grantedTools.add(toolName);
        catalog.registerTool({
          toolName,
          group,
          description: `Sync item ${i} in ${group} workspace`,
          actionClass: i % 2 === 0 ? "write_external" : "read_remote_verified",
          reversible: true,
          inputZodSchema: z.strictObject({
            itemId: z.string().min(1),
            count: z.number().int().min(1).max(100),
          }),
          inputJsonSchema: {
            type: "object",
            required: ["itemId", "count"],
            properties: {
              itemId: { type: "string" },
              count: { type: "integer" },
            },
          },
          execute: (args) => ({ ok: true, toolName, args }),
        });
      }
    }

    expect(catalog.isLazyModeActive()).toBe(true);
    const systemPrompt = "You are a disciplined bot. Use catalog meta-tools.";
    const baselineDigest = computePromptToolsDigest(systemPrompt, catalog.getStaticMetaTools());

    const genericSearch = catalog.search({ query: "sync item", topK: 12, maxPerGroup: 4 });
    expect(genericSearch.hits).toHaveLength(12);
    const groupCounts = new Map<string, number>();
    for (const hit of genericSearch.hits) {
      groupCounts.set(hit.group, (groupCounts.get(hit.group) ?? 0) + 1);
    }
    for (const count of groupCounts.values()) {
      expect(count).toBeLessThanOrEqual(4);
    }

    const explicitGroupSearch = catalog.search({ query: "github sync", topK: 12, maxPerGroup: 4 });
    const githubHits = explicitGroupSearch.hits.filter((h) => h.group === "github");
    expect(githubHits).toHaveLength(8);

    for (let turn = 0; turn < 20; turn += 1) {
      const group = groups[turn % groups.length] ?? "github";
      const idx = (turn % 8) + 1;
      const loadRes = catalog.load({
        runId: "run_kv_1",
        toolNames: [`${group}.item_sync_${idx}`],
      });
      expect(loadRes.loaded.length).toBeGreaterThanOrEqual(1);
      const turnDigest = computePromptToolsDigest(systemPrompt, catalog.getStaticMetaTools());
      expect(turnDigest).toBe(baselineDigest);
    }

    const unloadedExec = await catalog.execute({
      runId: "run_kv_2",
      botId: "bot_1",
      toolName: "github.item_sync_1",
      args: { itemId: "a1", count: 2 },
      taint: 0,
      policyEpoch: 1,
    });
    expect(unloadedExec.status).toBe("refused");
    if (unloadedExec.status === "refused") {
      expect(unloadedExec.code).toBe("E_TOOL_NOT_LOADED");
    }

    catalog.load({
      runId: "run_kv_2",
      toolNames: ["github.item_sync_1", "github.item_sync_2"],
    });

    const okExec = await catalog.execute({
      runId: "run_kv_2",
      botId: "bot_1",
      toolName: "github.item_sync_1",
      args: { itemId: "a1", count: 2 },
      taint: 0,
      policyEpoch: 1,
    });
    expect(okExec.status).toBe("executed");

    const invalidArgsExec = await catalog.execute({
      runId: "run_kv_2",
      botId: "bot_1",
      toolName: "github.item_sync_1",
      args: { itemId: "", count: 999 },
      taint: 0,
      policyEpoch: 1,
    });
    expect(invalidArgsExec.status === "refused" && invalidArgsExec.code).toBe(
      "E_TOOL_ARGS_INVALID",
    );

    const taintedAskExec = await catalog.execute({
      runId: "run_kv_2",
      botId: "bot_1",
      toolName: "github.item_sync_2",
      args: { itemId: "a2", count: 1 },
      taint: 1,
      policyEpoch: 1,
    });
    expect(taintedAskExec.status === "refused" && taintedAskExec.code).toBe("E_APPROVAL_REQUIRED");

    grantedTools.delete("github.item_sync_1");
    const revokedExec = await catalog.execute({
      runId: "run_kv_2",
      botId: "bot_1",
      toolName: "github.item_sync_1",
      args: { itemId: "a1", count: 2 },
      taint: 0,
      policyEpoch: 1,
    });
    expect(revokedExec.status === "refused" && revokedExec.code).toBe("E_TOOL_GRANT_REVOKED");

    setCatalogGuardOverrideForVitest(catalog, { disableGrantRecheck: true });
    const guardOffExec = await catalog.execute({
      runId: "run_kv_2",
      botId: "bot_1",
      toolName: "github.item_sync_1",
      args: { itemId: "a1", count: 2 },
      taint: 0,
      policyEpoch: 1,
    });
    expect(guardOffExec.status).toBe("executed");
    setCatalogGuardOverrideForVitest(catalog, null);
  });
});
