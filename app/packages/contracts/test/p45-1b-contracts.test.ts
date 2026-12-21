import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import {
  CatalogExecuteRequestSchema,
  OccurrenceSourceSchema,
  P45_CANONICAL_ACTION_CLASSES,
  P45_WORKFLOW_LIMITS,
  P45ActionClassSchema,
  type PredicateOperator,
  RawTeachEventSchema,
  STATIC_CATALOG_META_TOOLS,
  WatchSpecSchema,
  WORKFLOW_PREDICATE_ERROR_CODES,
  WorkflowDefinitionSchema,
  WorkflowPredicateErrorCodeSchema,
  WorkflowPredicateSchema,
  WorkflowStepSpecSchema,
} from "../src/p45-workflows.js";

describe("p45-1b contracts", () => {
  it("stays 100% browser-safe with zero node:* imports", () => {
    const filePath = resolve(import.meta.dirname, "../src/p45-workflows.ts");
    const source = readFileSync(filePath, "utf8");
    expect(source).not.toMatch(/from\s+["']node:/);
    expect(source).not.toMatch(/require\(["']node:/);
  });

  it("enforces exact 12 canonical CONTRACTS.md §26 ActionClass literals", () => {
    expect(P45_CANONICAL_ACTION_CLASSES).toHaveLength(12);
    for (const cls of P45_CANONICAL_ACTION_CLASSES) {
      expect(P45ActionClassSchema.parse(cls)).toBe(cls);
    }
    expect(P45ActionClassSchema.safeParse("draft_create").success).toBe(false);
    expect(P45ActionClassSchema.safeParse("other").success).toBe(false);
    expect(P45ActionClassSchema.safeParse("af_coding").success).toBe(false);
  });

  it("includes watch source and enforces watch, tabular, and deep-frozen static meta-tool bounds", () => {
    expect(OccurrenceSourceSchema.parse("watch")).toBe("watch");
    expect(P45_WORKFLOW_LIMITS.maxWatchJsonDepth).toBe(64);
    expect(P45_WORKFLOW_LIMITS.maxWatchWatermarkItems).toBe(4_096);
    expect(P45_WORKFLOW_LIMITS.maxWatchDeltaBytes).toBe(16_384);
    expect(P45_WORKFLOW_LIMITS.maxTabularRows).toBe(50);
    expect(P45_WORKFLOW_LIMITS.handedInputMaxBytes).toBe(8_192);

    expect(
      WatchSpecSchema.safeParse({
        watchId: "w1",
        botId: "bot_1",
        routineId: "rt_1",
        routineRev: 1,
        sourceUrl: "https://example.com/feed.json",
        maxDepth: 65,
      }).success,
    ).toBe(false);

    expect(
      WatchSpecSchema.safeParse({
        watchId: "w1",
        botId: "bot_1",
        routineId: "rt_1",
        routineRev: 1,
        sourceUrl: "https://example.com/feed.json",
        authorityCeiling: 2,
      }).success,
    ).toBe(false);

    expect(STATIC_CATALOG_META_TOOLS.map((t) => t.name)).toEqual([
      "catalog_search",
      "catalog_load",
      "catalog_execute",
    ]);
    expect(Object.isFrozen(STATIC_CATALOG_META_TOOLS)).toBe(true);
    expect(Object.isFrozen(STATIC_CATALOG_META_TOOLS[0]?.inputSchema)).toBe(true);
    expect(Object.isFrozen(STATIC_CATALOG_META_TOOLS[0]?.inputSchema.properties)).toBe(true);
  });

  it("validates workflow definitions, blocks out-of-bounds or check-skipping decide_rule jumps, and validates teach/catalog schemas", () => {
    const validWorkflow = WorkflowDefinitionSchema.safeParse({
      workflowId: "wf_1",
      version: 1,
      botId: "bot_1",
      steps: [
        {
          kind: "tabular_query",
          stepName: "filter_rows",
          inputFormat: "csv",
          sourceStateKey: "rawCsv",
          sql: "SELECT id, amount FROM rows ORDER BY amount DESC",
          maxRows: 50,
          maxOutputBytes: 8_192,
          outputKey: "topRows",
        },
      ],
    });
    expect(validWorkflow.success).toBe(true);

    expect(
      WorkflowDefinitionSchema.safeParse({
        workflowId: "wf_oob",
        version: 1,
        botId: "bot_1",
        steps: [
          {
            kind: "decide_rule",
            stepName: "bad_jump",
            predicate: { stateKey: "ok", op: "exists" },
            thenNextIndex: 99,
            elseNextIndex: 1,
          },
        ],
      }).success,
    ).toBe(false);

    expect(
      WorkflowDefinitionSchema.safeParse({
        workflowId: "wf_skip_check",
        version: 1,
        botId: "bot_1",
        steps: [
          {
            kind: "decide_rule",
            stepName: "skip_guard",
            predicate: { stateKey: "ok", op: "exists" },
            thenNextIndex: 2,
            elseNextIndex: 1,
          },
          {
            kind: "check",
            stepName: "must_run",
            predicate: { stateKey: "ok", op: "equals", expected: true },
          },
        ],
      }).success,
    ).toBe(false);

    expect(
      RawTeachEventSchema.safeParse({
        timestampMs: 1_000,
        surface: "browser",
        action: "type",
        role: "textbox",
        ariaName: "Search",
        url: "https://app.example.com/orders",
        value: "order-101",
      }).success,
    ).toBe(true);

    expect(
      CatalogExecuteRequestSchema.safeParse({
        runId: "run_1",
        botId: "bot_1",
        toolName: "crm.list",
        args: { limit: 10 },
        taint: 1,
        policyEpoch: 2,
      }).success,
    ).toBe(true);
  });

  it("enforces the exact 128-case WorkflowPredicateSchema authoring matrix (18 valid, 110 rejected)", () => {
    const ops: readonly PredicateOperator[] = [
      "equals",
      "not_equals",
      "gt",
      "gte",
      "lt",
      "lte",
      "exists",
      "non_empty",
    ];
    const expectedVariants: ReadonlyArray<{
      readonly label: string;
      readonly present: boolean;
      readonly value?: unknown;
    }> = [
      { label: "absent", present: false },
      { label: "null", present: true, value: null },
      { label: "number", present: true, value: 0 },
      { label: "non_finite", present: true, value: Number.NaN },
      { label: "string", present: true, value: "x" },
      { label: "bool", present: true, value: false },
      { label: "array", present: true, value: [] },
      { label: "object", present: true, value: {} },
    ];

    let total = 0;
    let validCount = 0;
    let rejectedCount = 0;

    for (const op of ops) {
      for (const variant of expectedVariants) {
        for (const withTypoKey of [false, true]) {
          total += 1;
          const payload: Record<string, unknown> = { stateKey: "k", op };
          if (variant.present) {
            payload.expected = variant.value;
          }
          if (withTypoKey) {
            payload.expecetd = 1;
          }

          const shouldPass =
            !withTypoKey &&
            (op === "equals" || op === "not_equals"
              ? variant.present && variant.label !== "non_finite"
              : op === "gt" || op === "gte" || op === "lt" || op === "lte"
                ? variant.label === "number"
                : !variant.present);

          const res = WorkflowPredicateSchema.safeParse(payload);
          expect(res.success).toBe(shouldPass);
          if (res.success) {
            validCount += 1;
          } else {
            rejectedCount += 1;
          }
        }
      }
    }

    expect(total).toBe(128);
    expect(validCount).toBe(18);
    expect(rejectedCount).toBe(110);
  });

  it("preserves explicit null and rejects missing, undefined, typo, non-finite, and invalid stateKey predicates", () => {
    for (const op of ["equals", "not_equals"] as const) {
      const parsed = WorkflowPredicateSchema.parse({
        stateKey: "k",
        op,
        expected: null,
      });
      expect(Object.hasOwn(parsed, "expected")).toBe(true);
      expect(parsed).toEqual({ stateKey: "k", op, expected: null });

      expect(WorkflowPredicateSchema.safeParse({ stateKey: "k", op }).success).toBe(false);
      expect(
        WorkflowPredicateSchema.safeParse({ stateKey: "k", op, expected: undefined }).success,
      ).toBe(false);
      expect(
        WorkflowPredicateSchema.safeParse({
          stateKey: "k",
          op,
          expected: null,
          expecetd: null,
        }).success,
      ).toBe(false);
      expect(
        WorkflowPredicateSchema.safeParse({
          stateKey: "k",
          op,
          expecetd: null,
        }).success,
      ).toBe(false);
    }

    for (const op of ["gt", "gte", "lt", "lte"] as const) {
      expect(WorkflowPredicateSchema.safeParse({ stateKey: "k", op, expected: -1.5 }).success).toBe(
        true,
      );
      for (const bad of [
        null,
        undefined,
        "0",
        false,
        [],
        {},
        Number.NaN,
        Number.POSITIVE_INFINITY,
        Number.NEGATIVE_INFINITY,
      ]) {
        expect(
          WorkflowPredicateSchema.safeParse({ stateKey: "k", op, expected: bad }).success,
        ).toBe(false);
      }
      expect(WorkflowPredicateSchema.safeParse({ stateKey: "k", op }).success).toBe(false);
    }

    for (const op of ["exists", "non_empty"] as const) {
      const parsed = WorkflowPredicateSchema.parse({ stateKey: "k", op });
      expect(Object.hasOwn(parsed, "expected")).toBe(false);
      for (const forbidden of [null, undefined, false, 0, "", [], {}]) {
        expect(
          WorkflowPredicateSchema.safeParse({ stateKey: "k", op, expected: forbidden }).success,
        ).toBe(false);
      }
    }

    for (const badKey of ["", "   ", "a".repeat(129)]) {
      expect(
        WorkflowPredicateSchema.safeParse({
          stateKey: badKey,
          op: "exists",
        }).success,
      ).toBe(false);
    }
    expect(
      WorkflowPredicateSchema.safeParse({
        stateKey: "a".repeat(128),
        op: "exists",
      }).success,
    ).toBe(true);
  });

  it("round-trips JSON values, propagates predicate checks through step/definition schemas, and exports error codes", () => {
    for (const value of [null, false, 0, "", [], {}, [1, "a"], { nested: null }] as const) {
      const parsed = WorkflowPredicateSchema.parse({
        stateKey: "v",
        op: "equals",
        expected: value,
      });
      const roundTripped = WorkflowPredicateSchema.parse(JSON.parse(JSON.stringify(parsed)));
      expect(Object.hasOwn(roundTripped, "expected")).toBe(true);
      expect(roundTripped).toEqual(parsed);
    }

    expect(
      WorkflowStepSpecSchema.safeParse({
        kind: "check",
        stepName: "bad_check",
        predicate: { stateKey: "k", op: "not_equals" },
      }).success,
    ).toBe(false);

    expect(
      WorkflowStepSpecSchema.safeParse({
        kind: "decide_rule",
        stepName: "bad_decide",
        predicate: { stateKey: "k", op: "gte", expected: "0" },
        thenNextIndex: 1,
        elseNextIndex: 1,
      }).success,
    ).toBe(false);

    expect(
      WorkflowDefinitionSchema.safeParse({
        workflowId: "wf_bad_pred",
        version: 1,
        botId: "bot_1",
        steps: [
          {
            kind: "check",
            stepName: "c1",
            predicate: { stateKey: "k", op: "exists", expected: null },
          },
        ],
      }).success,
    ).toBe(false);

    expect(WORKFLOW_PREDICATE_ERROR_CODES).toEqual([
      "E_WORKFLOW_PREDICATE_INVALID",
      "E_WORKFLOW_PREDICATE_STATE_MISSING",
      "E_WORKFLOW_PREDICATE_STATE_NOT_NUMBER",
    ]);
    for (const code of WORKFLOW_PREDICATE_ERROR_CODES) {
      expect(WorkflowPredicateErrorCodeSchema.parse(code)).toBe(code);
    }
  });
});
