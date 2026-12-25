import { describe, expect, it } from "vitest";
import {
  CatalogExecuteRequestSchema,
  RawTeachEventSchema,
  WorkflowDefinitionSchema,
} from "../src/p45-workflows.js";

describe("p45-1b contracts", () => {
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
