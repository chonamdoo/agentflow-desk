import { describe, expect, it } from "vitest";
import {
  WorkflowDelegationProgressSchema,
  WorkflowRunRecordSchema,
  WorkflowRunStatusSchema,
} from "../src/p45-workflows";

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
  it("parses legacy WorkflowRunRecord payloads without delegation or verifiedStepIndexes", () => {
    const parsed = WorkflowRunRecordSchema.parse(BASE_RUN);
    expect(parsed.status).toBe("RUNNING");
    expect(parsed.delegation).toBeUndefined();
    expect(parsed.verifiedStepIndexes).toBeUndefined();
  });

  it("parses new WorkflowRunRecord payloads with delegation progress and verifiedStepIndexes", () => {
    const parsed = WorkflowRunRecordSchema.parse({
      ...BASE_RUN,
      delegation: {
        stepIndex: 0,
        generation: 1,
        delegationStatus: "RUNNING",
        afRunId: "af_run_123",
        verificationPending: true,
        reason: "awaiting_seal",
      },
      verifiedStepIndexes: [0],
    });
    expect(parsed.delegation).toEqual({
      stepIndex: 0,
      generation: 1,
      delegationStatus: "RUNNING",
      afRunId: "af_run_123",
      verificationPending: true,
      reason: "awaiting_seal",
    });
    expect(parsed.verifiedStepIndexes).toEqual([0]);
  });

  it("accepts all 7 delegationStatus values and optional afRunId/reason", () => {
    const statuses = [
      "PENDING",
      "SUBMITTED",
      "RUNNING",
      "NEEDS_YOU",
      "DONE_VERIFIED",
      "FAILED",
      "CANCELLED",
    ] as const;
    for (const delegationStatus of statuses) {
      const parsed = WorkflowDelegationProgressSchema.parse({
        stepIndex: 0,
        generation: 1,
        delegationStatus,
        verificationPending: false,
      });
      expect(parsed.delegationStatus).toBe(delegationStatus);
      expect(parsed.afRunId).toBeUndefined();
      expect(parsed.reason).toBeUndefined();
    }
  });

  it("rejects DELEGATED as a top-level workflow run status", () => {
    expect(WorkflowRunStatusSchema.safeParse("DELEGATED").success).toBe(false);
    expect(
      WorkflowRunRecordSchema.safeParse({
        ...BASE_RUN,
        status: "DELEGATED",
      }).success,
    ).toBe(false);
  });

  it("rejects negative stepIndex, generation 0, invalid delegationStatus, unknown keys, and invalid verifiedStepIndexes", () => {
    expect(
      WorkflowDelegationProgressSchema.safeParse({
        stepIndex: -1,
        generation: 1,
        delegationStatus: "PENDING",
        verificationPending: false,
      }).success,
    ).toBe(false);

    expect(
      WorkflowDelegationProgressSchema.safeParse({
        stepIndex: 0,
        generation: 0,
        delegationStatus: "PENDING",
        verificationPending: false,
      }).success,
    ).toBe(false);

    expect(
      WorkflowDelegationProgressSchema.safeParse({
        stepIndex: 0,
        generation: 1,
        delegationStatus: "DELEGATED",
        verificationPending: false,
      }).success,
    ).toBe(false);

    expect(
      WorkflowDelegationProgressSchema.safeParse({
        stepIndex: 0,
        generation: 1,
        delegationStatus: "PENDING",
        afRunId: "",
        verificationPending: false,
      }).success,
    ).toBe(false);

    expect(
      WorkflowDelegationProgressSchema.safeParse({
        stepIndex: 0,
        generation: 1,
        delegationStatus: "FAILED",
        verificationPending: false,
        reason: "x".repeat(257),
      }).success,
    ).toBe(false);

    expect(
      WorkflowDelegationProgressSchema.safeParse({
        stepIndex: 0,
        generation: 1,
        delegationStatus: "PENDING",
        verificationPending: false,
        extraField: true,
      }).success,
    ).toBe(false);

    expect(
      WorkflowRunRecordSchema.safeParse({
        ...BASE_RUN,
        verifiedStepIndexes: [-1],
      }).success,
    ).toBe(false);

    expect(
      WorkflowRunRecordSchema.safeParse({
        ...BASE_RUN,
        verifiedStepIndexes: [0.5],
      }).success,
    ).toBe(false);
  });
});
