import { DatabaseSync } from "node:sqlite";
import { describe, expect, it } from "vitest";
import { z } from "zod";
import {
  P45_WORKFLOW_LIMITS,
  type WatchSpec,
  type WorkflowDefinition,
} from "../../../../packages/contracts/src/p45-workflows.js";
import { PlaybookStore } from "../../src/bots/playbooks/playbook-store.js";
import { PlaybookSynthesizer } from "../../src/bots/playbooks/playbook-synthesizer.js";
import {
  computePromptToolsDigest,
  LazyToolCatalog,
} from "../../src/bots/tool-catalog/lazy-tool-catalog.js";
import {
  computeDeterministicRunId,
  computeOccurrenceId,
  OccurrenceOutbox,
} from "../../src/bots/watches/occurrence-outbox.js";
import { WatchEvaluator } from "../../src/bots/watches/watch-evaluator.js";
import { HandoffDispatch } from "../../src/bots/workflows/handoff-dispatch.js";
import {
  capValueForHandoff,
  executeBoundedTabularQuery,
  WorkflowRunner,
} from "../../src/bots/workflows/workflow-runner.js";
import { WorkflowStore } from "../../src/bots/workflows/workflow-store.js";

function createTestDb(): DatabaseSync {
  const db = new DatabaseSync(":memory:");
  db.exec("PRAGMA foreign_keys = ON;");
  return db;
}

describe("P4.5-1B OccurrenceOutbox & Keyed WatchEvaluator", () => {
  it("computes deterministic occurrence_id & uuidv5 run_id, survives pre-cursor crash with zero duplicates, and caps retries with backoff", () => {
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

      db.exec(`
        CREATE TEMP TRIGGER test_crash_before_cursor
        BEFORE INSERT ON bot_watch_cursors
        BEGIN
          SELECT RAISE(ABORT, 'E_SIMULATED_PRE_CURSOR_CRASH');
        END;
      `);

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
          maxAttempts: 2,
          cursorUpdate: {
            watchId: "w_1",
            botId: "bot_1",
            routineId: "rt_1",
            baselineRecorded: true,
            changeSeq: 1,
            lastDigestSha256: idA,
            watermark: { k1: idA },
            consecutiveErrors: 0,
            needsYouCardId: null,
          },
        }),
      ).toThrow("E_SIMULATED_PRE_CURSOR_CRASH");

      expect(outbox.countOccurrences("bot_1")).toBe(0);
      expect(outbox.getWatchCursor("w_1")).toBeNull();

      db.exec("DROP TRIGGER temp.test_crash_before_cursor;");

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
        maxAttempts: 2,
        cursorUpdate: {
          watchId: "w_1",
          botId: "bot_1",
          routineId: "rt_1",
          baselineRecorded: true,
          changeSeq: 1,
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

      expect(
        outbox.failDelivery({
          deliveryId: claim1?.delivery.deliveryId ?? "",
          consumerId: "worker_a",
          nowMs: 2_000,
          retryable: true,
          backoffBaseMs: 1_000,
        }),
      ).toBe(true);

      expect(
        outbox.claimNextDue({
          consumerId: "worker_b",
          nowMs: 2_500,
          leaseMs: 10_000,
        }),
      ).toBeNull();

      const claimRetry = outbox.claimNextDue({
        consumerId: "worker_b",
        nowMs: 5_000,
        leaseMs: 10_000,
      });
      expect(claimRetry).not.toBeNull();
      expect(claimRetry?.occurrence.runId).toBe(runIdA);
      expect(claimRetry?.delivery.attempts).toBe(2);

      expect(
        outbox.failDelivery({
          deliveryId: claimRetry?.delivery.deliveryId ?? "",
          consumerId: "worker_b",
          nowMs: 6_000,
          retryable: true,
        }),
      ).toBe(true);
      expect(
        outbox.claimNextDue({
          consumerId: "worker_c",
          nowMs: 100_000,
          leaseMs: 10_000,
        }),
      ).toBeNull();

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

  it("runs 600 quiet ticks on shuffled 3,000-item feed with 0 LLM runs, emits bounded tainted delta on change, and raises 1 NEEDS_YOU card after 3 errors", async () => {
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
          needsYouCards.push(info.cardId);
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

      currentFeedText = JSON.stringify({ items: baseItems });
      const revertA = await evaluator.evaluateTick(spec, 50_000_100);
      expect(revertA.outcome).toBe("changed");

      currentFeedText = JSON.stringify({ items: updatedItems });
      const secondB = await evaluator.evaluateTick(spec, 50_000_200);
      expect(secondB.outcome).toBe("changed");
      if (secondB.outcome === "changed") {
        expect(secondB.deduplicated).toBe(false);
      }
      expect(outbox.countOccurrences("bot_research")).toBe(3);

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
    } finally {
      db.close();
    }
  });
});

describe("P4.5-1B WorkflowRunner & Generational CAS HandoffDispatch", () => {
  it("enforces D-06 CHECK, blocks WITH RECURSIVE, enforces fail-closed taint/ceiling on code & delegate_af, and validates generational CAS handoffs", async () => {
    const db = createTestDb();
    try {
      const store = new WorkflowStore(db);
      const handoffs = new HandoffDispatch(db);
      const writtenFiles = new Map<string, string>();
      const escalationCards: string[] = [];
      const approvalRequests: string[] = [];

      const runner = new WorkflowRunner({
        store,
        handoffs,
        allowedCodeCommands: new Set(["format-report"]),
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
          isVerifiedReadOnly: (_botId, connectorId) => connectorId === "crm",
          read: ({ connectorId }) => ({
            data: { status: "ok", items: [1, 2, 3] },
            trustedOrigin: connectorId === "trusted_internal",
          }),
        },
        codeExec: {
          run: ({ command, args }) => ({
            exitCode: 0,
            stdout: `${command}:${args.join(",")}`,
          }),
        },
        onApprovalNeeded: (req) => {
          approvalRequests.push(`${req.actionClass}:${req.rule}`);
        },
        onHandoffExpired: (ev) => {
          escalationCards.push(ev.cardId);
        },
      });

      store.createRun({
        workflowRunId: "wf_check_guard",
        workflowId: "wf_1",
        definitionVersion: 1,
        definitionSha256: "b".repeat(64),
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

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c) SELECT * FROM c",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_READ_ONLY_REQUIRED");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT a.id FROM rows a, rows b, rows c ORDER BY a.id",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_SINGLE_TABLE_REQUIRED");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT zeroblob(5000000) AS blob FROM rows",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_FUNCTION_NOT_ALLOWED:zeroblob");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT printf('%.*c', 5000000, 'x') AS s FROM rows",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_FUNCTION_NOT_ALLOWED:printf");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT count(id) OVER (ORDER BY id) AS c FROM rows",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_FORBIDDEN_KEYWORD");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT string_agg(concat(id, id), '') OVER (ORDER BY id) AS s FROM rows",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_FUNCTION_NOT_ALLOWED:string_agg");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT string_agg(id, ',') AS s FROM rows",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_FUNCTION_NOT_ALLOWED:string_agg");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT id || id || id AS s FROM rows",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_CONCAT_FORBIDDEN");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: `SELECT "printf"('%.*c', 50000000, 'x') AS s FROM rows ORDER BY s`,
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_QUOTED_FUNCTION_FORBIDDEN");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT `zeroblob`(50000000) AS b FROM rows",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_UNSUPPORTED_QUOTE");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT [concat](id, id) AS s FROM rows",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_UNSUPPORTED_QUOTE");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: `SELECT id AS "a'", length(printf('%.*c', 5000000, 'x')) AS "'" FROM rows`,
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_FUNCTION_NOT_ALLOWED:printf");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: `SELECT id AS "a'", (SELECT count(*) FROM rows r2) AS "'" FROM rows`,
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_SUBQUERY_FORBIDDEN");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT id FROM rows WHERE 1) AS t, rows AS a, rows AS b WHERE (1",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_UNBALANCED_PARENS");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT id FROM rows WHERE 1) AS t, pragma_function_list AS p WHERE (1",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_UNBALANCED_PARENS");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT name FROM pragma_function_list",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_FORBIDDEN_KEYWORD");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT id FROM rows WHERE id LIKE '%a%a%a%a%a%a%a%a%a%b'",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_FORBIDDEN_KEYWORD");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT id FROM rows WHERE id IN 'pragma_compile_options'",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_IN_LIST_REQUIRED");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT id FROM rows WHERE id IN main.'pragma_module_list'",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_IN_LIST_REQUIRED");

      expect(() =>
        executeBoundedTabularQuery({
          format: "csv",
          source: bigCsv,
          sql: "SELECT id FROM rows WHERE id IN rows",
          maxRows: 50,
          maxOutputBytes: 8_192,
        }),
      ).toThrow("E_TABULAR_SQL_IN_LIST_REQUIRED");

      const inListRes = executeBoundedTabularQuery({
        format: "csv",
        source: bigCsv,
        sql: "SELECT id FROM rows WHERE id IN (1, 2) ORDER BY id ASC",
        maxRows: 50,
        maxOutputBytes: 8_192,
      });
      expect(inListRes.rows).toEqual([{ id: 1 }, { id: 2 }]);

      const csvCollisionRes = executeBoundedTabularQuery({
        format: "csv",
        source: "a-b,a_b\n10,20\n",
        sql: "SELECT a_b, a_b_2 FROM rows",
        maxRows: 10,
        maxOutputBytes: 1_024,
      });
      expect(csvCollisionRes.rows).toEqual([{ a_b: 10, a_b_2: 20 }]);

      const hyphenRes = executeBoundedTabularQuery({
        format: "json",
        source: [{ "order-id": "A1", order_id: "B2", "total-usd": 42 }],
        sql: "SELECT order_id, order_id_2, total_usd FROM rows",
        maxRows: 10,
        maxOutputBytes: 1_024,
      });
      expect(hyphenRes.rows).toEqual([{ order_id: "A1", order_id_2: "B2", total_usd: 42 }]);

      const unicodeCapped = capValueForHandoff({ text: "한글데이터🚀".repeat(5_000) }, 1_024);
      expect(unicodeCapped.truncated).toBe(true);
      expect(unicodeCapped.bytes).toBeLessThanOrEqual(1_024);
      expect(Buffer.byteLength(JSON.stringify(unicodeCapped.capped), "utf8")).toBeLessThanOrEqual(
        1_024,
      );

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
            kind: "decide_rule",
            stepName: "branch_ok",
            predicate: { stateKey: "csvValid", op: "equals", expected: true },
            thenNextIndex: 4,
            elseNextIndex: 5,
          },
          {
            kind: "code",
            stepName: "run_formatter",
            command: "format-report",
            args: ["--compact"],
            scratchSubdir: "scratch/run1",
            outputKey: "formatted",
          },
          {
            kind: "connector_read",
            stepName: "fetch_meta",
            connectorId: "crm",
            operation: "status",
            params: {},
            outputKey: "crmMeta",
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

      const taintedCodeBlocked = await runner.startRun({
        workflowRunId: "wfr_tainted_code",
        definition: {
          workflowId: "wf_tainted_code",
          version: 1,
          botId: "bot_analyst",
          steps: [
            {
              kind: "connector_read",
              stepName: "untrusted_read",
              connectorId: "crm",
              operation: "events",
              params: {},
              outputKey: "events",
            },
            {
              kind: "code",
              stepName: "should_block",
              command: "format-report",
              args: [],
              scratchSubdir: "scratch/run2",
              outputKey: "out",
            },
          ],
        },
        initialState: {},
        taint: 0,
        authorityCeiling: 3,
        policyEpoch: 1,
        nowMs: 2_400,
      });
      expect(taintedCodeBlocked.run.status).toBe("NEEDS_YOU");
      expect(taintedCodeBlocked.failureCode).toBe("E_POLICY_ASK_CEILING");
      expect(approvalRequests.length).toBeGreaterThanOrEqual(1);

      const taintedDelegateBlocked = await runner.startRun({
        workflowRunId: "wfr_tainted_delegate",
        definition: {
          workflowId: "wf_tainted_delegate",
          version: 1,
          botId: "bot_analyst",
          steps: [
            {
              kind: "delegate_af",
              stepName: "delegate_code",
              repoId: "repo_main",
              taskSummary: "Fix issue",
              inputStateKeys: [],
              deadlineMs: 60_000,
              outputKey: "afOut",
            },
          ],
        },
        initialState: {},
        taint: 1,
        authorityCeiling: 1,
        policyEpoch: 1,
        nowMs: 2_500,
      });
      expect(taintedDelegateBlocked.run.status).toBe("NEEDS_YOU");
      expect(taintedDelegateBlocked.failureCode).toBe("E_POLICY_ASK_CEILING");

      const caseInsensitiveRepoCode = await runner.startRun({
        workflowRunId: "wfr_bad_code_case",
        definition: {
          workflowId: "wf_bad_code",
          version: 1,
          botId: "bot_analyst",
          steps: [
            {
              kind: "code",
              stepName: "bad_dir",
              command: "format-report",
              args: [],
              scratchSubdir: ".Agent-Flow/runs",
              outputKey: "out",
            },
          ],
        },
        initialState: {},
        taint: 0,
        authorityCeiling: 3,
        policyEpoch: 1,
        nowMs: 2_600,
      });
      expect(caseInsensitiveRepoCode.run.status).toBe("FAILED");
      expect(caseInsensitiveRepoCode.failureCode).toBe("E_WF_CODE_IN_REPO");

      const disallowedCmd = await runner.startRun({
        workflowRunId: "wfr_bad_cmd",
        definition: {
          workflowId: "wf_bad_cmd",
          version: 1,
          botId: "bot_analyst",
          steps: [
            {
              kind: "code",
              stepName: "bad_cmd",
              command: "rm",
              args: ["-rf"],
              scratchSubdir: "scratch/x",
              outputKey: "out",
            },
          ],
        },
        initialState: {},
        taint: 0,
        authorityCeiling: 3,
        policyEpoch: 1,
        nowMs: 2_700,
      });
      expect(disallowedCmd.run.status).toBe("FAILED");
      expect(disallowedCmd.failureCode).toBe("E_WF_COMMAND_NOT_ALLOWED");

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

      const wrongDefRes = await runner.resumeAfterHandoff({
        workflowRunId: "wfr_hoff_1",
        definition: { ...handoffDef, version: 2 },
        handoffId: gen2.record.handoffId,
        generation: 2,
        rawToken: gen2.rawToken,
        output: "hijack",
        nowMs: 19_000,
      });
      expect(wrongDefRes.failureCode).toBe("E_WORKFLOW_DEFINITION_MISMATCH");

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
      expect(wrongTokenAttempt.failureCode).toBe("E_HANDOFF_INVALID_CREDENTIALS");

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

      const expRunRes = await runner.startRun({
        workflowRunId: "wfr_hoff_exp",
        definition: handoffDef,
        initialState: { metrics: { errors: 1 } },
        taint: 0,
        authorityCeiling: 3,
        policyEpoch: 1,
        nowMs: 25_000,
      });
      expect(expRunRes.run.status).toBe("WAITING_HANDOFF");
      const expiredAttempt = await runner.resumeAfterHandoff({
        workflowRunId: "wfr_hoff_exp",
        definition: handoffDef,
        handoffId: expRunRes.pendingHandoff?.handoffId ?? "",
        generation: 1,
        rawToken: expRunRes.pendingHandoff?.rawToken ?? "",
        output: "late",
        nowMs: 95_000,
      });
      expect(expiredAttempt.failureCode).toBe("E_HANDOFF_EXPIRED");
      expect(expiredAttempt.run.status).toBe("NEEDS_YOU");

      const sweepRunRes = await runner.startRun({
        workflowRunId: "wfr_hoff_sweep_exp",
        definition: handoffDef,
        initialState: { metrics: { errors: 3 } },
        taint: 0,
        authorityCeiling: 3,
        policyEpoch: 1,
        nowMs: 25_000,
      });
      expect(sweepRunRes.run.status).toBe("WAITING_HANDOFF");
      const swept = handoffs.sweepExpiredHandoffs(95_000, (ev) => {
        escalationCards.push(ev.cardId);
      });
      expect(swept).toHaveLength(1);
      expect(swept[0]?.handoffId).toBe(sweepRunRes.pendingHandoff?.handoffId);
      expect(store.getRun("wfr_hoff_sweep_exp")?.status).toBe("NEEDS_YOU");
      expect(escalationCards).toHaveLength(2);
    } finally {
      db.close();
    }
  });
});

describe("P4.5-1B PlaybookSynthesizer & PlaybookStore", () => {
  it("enforces NULL-safe D-06 SQLite CHECK on owner_approved, scrubs all PII/secrets with zero raw example leakage, and enforces dry-run lifecycle", async () => {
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
            ariaName: "Customer Name",
            testId: "name-input",
            url: "https://erp.example.com/users/alice@corp.co/invoices/987654",
            fieldName: "customer_name",
            value: "John Private Resident 123 Main St",
          },
          {
            timestampMs: 150,
            surface: "browser",
            action: "type",
            role: "textbox",
            ariaName: "Customer Name",
            testId: "name-input",
            url: "https://erp.example.com/users/alice@corp.co/invoices/987654",
            fieldName: "customer_name",
            value: "Jane Private Address 999 Oak Ave",
            expectedPostcondition: "name_field_populated",
          },
          {
            timestampMs: 200,
            surface: "browser",
            action: "type",
            role: "textbox",
            ariaName: "Vault Passcode",
            testId: "secret-input",
            url: "https://erp.example.com/users/alice@corp.co/invoices/987654",
            fieldName: "vault_passcode",
            value: "sk-live-secret1234567890abcdef",
          },
          {
            timestampMs: 300,
            surface: "browser",
            action: "scroll",
            role: "region",
            testId: "table-body",
            url: "https://erp.example.com/users/alice@corp.co/invoices/987654",
          },
          {
            timestampMs: 350,
            surface: "browser",
            action: "scroll",
            role: "region",
            testId: "table-body",
            url: "https://erp.example.com/users/alice@corp.co/invoices/987654",
          },
          {
            timestampMs: 400,
            surface: "browser",
            action: "click",
            role: "button",
            ariaName: "Export CSV",
            testId: "export-btn",
            url: "https://erp.example.com/users/alice@corp.co/invoices/987654",
            value: "should-never-be-stored-on-click",
            expectedPostcondition: "download_started",
          },
        ],
      });

      const serialized = JSON.stringify(synthesized.record);
      expect(synthesized.coalescedEventCount).toBe(2);
      expect(synthesized.record.steps).toHaveLength(4);
      expect(synthesized.record.steps[0]?.target.role).toBe("textbox");
      expect(synthesized.record.steps[0]?.target.testId).toBe("name-input");
      expect(synthesized.record.steps[0]?.target.urlPattern).toBe(
        "https://erp.example.com/users/[REDACTED_EMAIL_PII]/invoices/:num",
      );
      expect(synthesized.record.parameters).toHaveLength(1);
      expect(synthesized.record.parameters[0]?.redactedExample).toBe("<string>");
      expect(serialized).not.toContain("sk-live-secret1234567890abcdef");
      expect(serialized).not.toContain("Jane Private Address");
      expect(serialized).not.toContain("alice@corp.co");
      expect(serialized).not.toContain("987654");
      expect(serialized).not.toContain("should-never-be-stored-on-click");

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

      const failedDryRun = await synth.runDryRun({
        playbookId: "pb_invoice",
        params: { customer_name: "Test Corp" },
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

      const passedDryRun = await synth.runDryRun({
        playbookId: "pb_invoice",
        params: { customer_name: "Test Corp" },
        executor: {
          executeStep: () => ({ matchedPostcondition: true, observed: "ok" }),
        },
        nowMs: 3_000,
      });
      expect(passedDryRun.passed).toBe(true);
      expect(passedDryRun.record.status).toBe("dry_run_passed");

      const approved = store.approveRevision({
        playbookId: "pb_invoice",
        botId: "bot_fin",
        revision: 1,
        approvalId: "appr_owner_1",
        nowMs: 4_000,
      });
      expect(approved.status).toBe("owner_approved");

      expect(() =>
        store.saveDraft({
          playbookId: "pb_invoice",
          botId: "bot_other",
          name: "Hijack",
          parameters: approved.parameters,
          steps: approved.steps,
          nowMs: 4_500,
        }),
      ).toThrow("E_PLAYBOOK_BOT_MISMATCH");

      const opaqueSynth = synth.synthesizeAndSaveDraft({
        playbookId: "pb_opaque",
        botId: "bot_fin",
        name: "Opaque URL Redact",
        nowMs: 4_600,
        rawEvents: [
          {
            timestampMs: 10,
            surface: "file",
            action: "click",
            role: "button",
            url: "file:///Users/jkim/Documents/tax-2025.pdf",
          },
          {
            timestampMs: 20,
            surface: "browser",
            action: "click",
            role: "button",
            url: "data:text/plain,acct=12345678 John Kim",
          },
        ],
      });
      expect(opaqueSynth.record.steps[0]?.target.urlPattern).toBe("invalid-url://redacted");
      expect(opaqueSynth.record.steps[1]?.target.urlPattern).toBe("invalid-url://redacted");
      expect(JSON.stringify(opaqueSynth.record)).not.toContain("jkim");
      expect(JSON.stringify(opaqueSynth.record)).not.toContain("John Kim");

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
    } finally {
      db.close();
    }
  });
});

describe("P4.5-1B LazyToolCatalog (KV-Cache Invariance, Group Fairness & Pre-Exec Re-Validation)", () => {
  it("keeps {systemPrompt, tools} SHA-256 invariant across 20 turns, enforces group fairness, server security context, and live grant/Zod/Policy gates", async () => {
    const grantedTools = new Set<string>();
    let serverTaint: 0 | 1 = 0;
    const serverCeiling = 3;
    let serverEpoch = 1;

    const catalog = new LazyToolCatalog({
      grants: {
        isToolGranted: (_botId, toolName) => grantedTools.has(toolName),
      },
      securityContext: {
        getRunSecurityContext: () => ({
          taint: serverTaint,
          authorityCeiling: serverCeiling,
          policyEpoch: serverEpoch,
        }),
      },
      policy: {
        decide: () => ({ kind: "allow", rule: "ok" }),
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

    expect(() =>
      catalog.registerTool({
        toolName: "github.item_sync_1",
        group: "github",
        description: "duplicate",
        actionClass: "read_local",
        reversible: true,
        inputZodSchema: z.strictObject({}),
        inputJsonSchema: {},
        execute: () => ({}),
      }),
    ).toThrow("E_TOOL_ALREADY_REGISTERED");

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
    expect(unloadedExec.status === "refused" && unloadedExec.code).toBe("E_TOOL_NOT_LOADED");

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

    serverTaint = 1;
    const spoofedUntaintedExec = await catalog.execute({
      runId: "run_kv_2",
      botId: "bot_1",
      toolName: "github.item_sync_2",
      args: { itemId: "a2", count: 1 },
      taint: 0,
      policyEpoch: 1,
    });
    expect(spoofedUntaintedExec.status === "refused" && spoofedUntaintedExec.code).toBe(
      "E_APPROVAL_REQUIRED",
    );

    serverEpoch = 2;
    const staleEpochExec = await catalog.execute({
      runId: "run_kv_2",
      botId: "bot_1",
      toolName: "github.item_sync_1",
      args: { itemId: "a1", count: 2 },
      taint: 0,
      policyEpoch: 1,
    });
    expect(staleEpochExec.status === "refused" && staleEpochExec.code).toBe(
      "E_SECURITY_CONTEXT_MISMATCH",
    );

    grantedTools.delete("github.item_sync_1");
    const revokedExec = await catalog.execute({
      runId: "run_kv_2",
      botId: "bot_1",
      toolName: "github.item_sync_1",
      args: { itemId: "a1", count: 2 },
      taint: 0,
      policyEpoch: 2,
    });
    expect(revokedExec.status === "refused" && revokedExec.code).toBe("E_TOOL_GRANT_REVOKED");

    catalog.clearRun("run_kv_2");
    expect(catalog.getLoadedToolNames("run_kv_2")).toEqual([]);
  });
});
