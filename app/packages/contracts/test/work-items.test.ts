import { describe, expect, it } from "vitest";
import {
  EventEnvelope,
  SessionWorkItemHistoryResponse,
  SessionWorkItemMutationResponse,
  SessionWorkItemsListResponse,
} from "../src";

const sampleItem = {
  id: "wi-1",
  sessionId: "sess-1",
  projectId: "proj-1",
  originTurnSeq: 1,
  title: "Ship work items contract",
  assignee: "web-worker",
  dependsOn: ["wi-0"],
  verbatimConstraint: "Run verification",
  status: "open" as const,
  evidenceRef: null,
  revision: 1,
  createdAt: "2026-12-14T19:00:00Z",
  updatedAt: "2026-12-14T19:00:00Z",
};

describe("Session work items contracts", () => {
  it("parses list, mutation, and history responses", () => {
    const list = SessionWorkItemsListResponse.parse({
      sessionId: "sess-1",
      workItems: [sampleItem],
      completionAuthority: "run.done",
      isRunDoneTruth: false,
    });
    expect(list.workItems).toHaveLength(1);
    expect(list.isRunDoneTruth).toBe(false);

    const mutated = SessionWorkItemMutationResponse.parse({
      sessionId: "sess-1",
      workItem: sampleItem,
      workItems: [sampleItem],
      seq: 12,
      deduplicated: false,
      completionAuthority: "run.done",
      isRunDoneTruth: false,
    });
    expect(mutated.seq).toBe(12);

    const history = SessionWorkItemHistoryResponse.parse({
      sessionId: "sess-1",
      history: [
        {
          id: 1,
          sessionId: "sess-1",
          workItemId: "wi-1",
          revision: 1,
          action: "created",
          actor: "user",
          fromStatus: null,
          toStatus: "open",
          title: sampleItem.title,
          assignee: sampleItem.assignee,
          dependsOn: sampleItem.dependsOn,
          verbatimConstraint: sampleItem.verbatimConstraint,
          evidenceRef: null,
          idempotencyKey: null,
          createdAt: sampleItem.createdAt,
        },
      ],
      completionAuthority: "run.done",
      isRunDoneTruth: false,
    });
    expect(history.history).toHaveLength(1);
  });

  it("parses session.work_items.updated through EventEnvelope", () => {
    const env = EventEnvelope.parse({
      seq: 42,
      sessionId: "sess-1",
      type: "session.work_items.updated",
      ts: "2026-12-14T19:01:00Z",
      payload: {
        sessionId: "sess-1",
        workItem: sampleItem,
        action: "created",
      },
    });
    expect(env.type).toBe("session.work_items.updated");
    if (env.type === "session.work_items.updated") {
      expect(env.payload.workItem.id).toBe("wi-1");
      expect(env.payload.action).toBe("created");
    }
  });
});
