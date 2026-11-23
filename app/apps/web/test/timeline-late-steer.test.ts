import { describe, expect, it } from "vitest";
import { applyAgentEvent, emptyTranscript } from "../src/lib/transcript/reducer";
import { buildTimeline } from "../src/lib/transcript/timeline";

describe("timeline late-read steer answer preservation (#40265)", () => {
  it("renders pre-steer completed answer and post-steer answer as distinct non-streaming assistant rows", () => {
    let state = emptyTranscript("s-late-steer");
    const t = "thread-root";
    const turn = "turn-1";

    state = applyAgentEvent(state, { type: "thread.started", thread: { id: t } });
    state = applyAgentEvent(state, { type: "turn.started", threadId: t, turnId: turn });
    state = applyAgentEvent(state, {
      type: "item.completed",
      threadId: t,
      turnId: turn,
      item: {
        id: "user-1",
        kind: "user_message",
        status: "completed",
        input: { text: "Write full report", attachments: [] },
      },
    });
    state = applyAgentEvent(state, {
      type: "item.started",
      threadId: t,
      turnId: turn,
      item: { id: "msg_1:0", kind: "assistant_message", status: "in_progress", text: "" },
    });
    state = applyAgentEvent(state, {
      type: "item.completed",
      threadId: t,
      turnId: turn,
      item: {
        id: "msg_1:0",
        kind: "assistant_message",
        status: "completed",
        text: "Long primary answer before steer",
      },
    });
    state = applyAgentEvent(state, {
      type: "item.completed",
      threadId: t,
      turnId: turn,
      item: {
        id: "user-steer",
        kind: "user_message",
        status: "completed",
        input: { text: "Also add appendix", attachments: [] },
      },
    });
    state = applyAgentEvent(state, {
      type: "item.completed",
      threadId: t,
      turnId: turn,
      item: {
        id: "tool-1",
        kind: "tool_call",
        status: "completed",
        toolName: "Read",
        toolKind: "file_read",
        path: "appendix.md",
        title: "Read appendix.md",
      },
    });
    state = applyAgentEvent(state, {
      type: "item.completed",
      threadId: t,
      turnId: turn,
      item: {
        id: "msg_2:0",
        kind: "assistant_message",
        status: "completed",
        text: "Follow-up appendix answer",
      },
    });
    state = applyAgentEvent(state, {
      type: "turn.completed",
      threadId: t,
      turnId: turn,
      stopReason: "end_turn",
    });

    const rows = buildTimeline(state, t);
    const assistantRows = rows.filter((r) => r.type === "assistant");
    expect(assistantRows).toHaveLength(2);
    expect(assistantRows[0]).toMatchObject({
      type: "assistant",
      streaming: false,
      item: { id: "msg_1:0", text: "Long primary answer before steer" },
    });
    expect(assistantRows[1]).toMatchObject({
      type: "assistant",
      streaming: false,
      item: { id: "msg_2:0", text: "Follow-up appendix answer" },
    });
    expect(rows.some((r) => r.type === "work")).toBe(true);
  });
});
