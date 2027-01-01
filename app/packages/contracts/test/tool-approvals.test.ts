import { expect, it } from "vitest";
import {
  DecideSessionToolApprovalRequestSchema,
  SessionToolApprovalRecordSchema,
  SessionToolApprovalsListResponseSchema,
} from "../src/tool-approvals";

it("keeps live target fields optional on reads and out of decision requests", () => {
  const oldRow = {
    approvalId: "approval-1",
    sessionId: "session-1",
    turnId: "turn-1",
    provider: "claude",
    requestId: "request-1",
    toolName: "Edit",
    toolInput: { file_path: "README.md" },
    riskLevel: "medium",
    mobileApprovable: true,
    actionHash: "a".repeat(64),
    status: "pending",
    createdAt: "2026-12-15T12:00:00Z",
    expiresAt: "2026-12-15T12:02:00Z",
  };
  const liveRow = {
    ...oldRow,
    projectId: "p".repeat(201),
    executionCwd: "/tmp/work",
    targetCell: { status: "read", cellType: "code", source: "print(1)" },
  };
  const parse = (row: typeof oldRow) =>
    SessionToolApprovalsListResponseSchema.parse({ approvals: [row] }).approvals[0];
  expect(parse(oldRow)).toEqual(oldRow);
  expect(parse(liveRow)).toEqual(liveRow);
  const previousReader = SessionToolApprovalRecordSchema.omit({
    projectId: true,
    executionCwd: true,
    targetCell: true,
  });
  expect(previousReader.parse(liveRow)).toEqual(oldRow);
  const decision = { decision: "deny", actionHash: oldRow.actionHash };
  expect(
    DecideSessionToolApprovalRequestSchema.parse({
      ...decision,
      projectId: "other",
      executionCwd: "/other",
      targetCell: liveRow.targetCell,
    }),
  ).toEqual(decision);
});
