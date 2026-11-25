import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import {
  CatalogExecuteRequestSchema,
  OccurrenceSourceSchema,
  P45_CANONICAL_ACTION_CLASSES,
  P45_WORKFLOW_LIMITS,
  P45ActionClassSchema,
  RawTeachEventSchema,
  STATIC_CATALOG_META_TOOLS,
  WatchSpecSchema,
  WorkflowDefinitionSchema,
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
});
