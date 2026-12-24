import { describe, expect, it } from "vitest";
import { WorkflowRunRecordSchema, WorkflowRunStatusSchema } from "../src/p45-workflows";

const SHA256 = "a".repeat(64);

const BASE_RUN = {
  workflowRunId: "wfr_1",
  workflowId: "wf_1",
  definitionVersion: 1,
  definitionSha256: SHA256,
  botId: "bot_1",
  status: "RUNNING",
  stepCount: 2,
  completedSteps: 0,
  currentStepIndex: 0,
  stateSeq: 1,
  stateJson: "{}",
  stateSha256: SHA256,
  taint: 0,
  authorityCeiling: 2,
  policyEpoch: 1,
  createdAt: 1_700_000_000_000,
  updatedAt: 1_700_000_001_000,
} as const;

describe("WorkflowDelegationProgressSchema & WorkflowRunRecordSchema (#2338)", () => {
  it("rejects DELEGATED as a top-level workflow run status", () => {
    expect(WorkflowRunStatusSchema.safeParse("DELEGATED").success).toBe(false);
    expect(
      WorkflowRunRecordSchema.safeParse({
        ...BASE_RUN,
        status: "DELEGATED",
      }).success,
    ).toBe(false);
  });
});
