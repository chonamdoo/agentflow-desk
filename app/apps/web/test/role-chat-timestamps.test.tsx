import type { ItemOf, SessionSnapshot } from "@codeden/contracts";
import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { AssistantMessage, UserMessage } from "@/components/thread/messages";
import { TimelineRowView } from "@/components/thread/timeline-row";
import { messageTimestamp } from "@/lib/format";
import { applyAgentEvent, emptyTranscript, transcriptFromSnapshot } from "@/lib/transcript/reducer";
import { buildTimeline } from "@/lib/transcript/timeline";
import { renderWithClient } from "./utils";

describe("messageTimestamp formatting (#653)", () => {
  it("formats today, yesterday, same-year, and prior-year dates and handles invalid input", () => {
    const now = new Date(2026, 10, 24, 15, 30, 0).getTime();
    const todayIso = new Date(2026, 10, 24, 9, 5, 0).toISOString();
    const yesterdayIso = new Date(2026, 10, 23, 18, 45, 0).toISOString();
    const earlierIso = new Date(2026, 4, 10, 11, 20, 0).toISOString();
    const lastYearIso = new Date(2025, 0, 15, 8, 0, 0).toISOString();

    expect(messageTimestamp(todayIso, "en", now)).toBe("09:05");
    expect(messageTimestamp(yesterdayIso, "en", now)).toBe("Yesterday 18:45");
    expect(messageTimestamp(earlierIso, "en", now)).toContain("11:20");
    expect(messageTimestamp(lastYearIso, "en", now)).toContain("2025");
    expect(messageTimestamp("not-a-date", "en", now)).toBe("");
  });
});

describe("PM & Orchestrator transcript row timestamps (#653)", () => {
  it("preserves item createdAt through snapshot and live events into timeline rows", () => {
    const tsUser = "2026-11-24T09:10:00.000Z";
    const tsAssistant = "2026-11-24T09:10:15.000Z";
    const snapshot = {
      session: {
        id: "pm-1",
        rootThreadId: "th-1",
        title: "PM",
        model: null,
      },
      seq: 2,
      earlierTurns: 0,
      hasMoreTurns: false,
      threads: [
        {
          id: "th-1",
          parentThreadId: null,
          parentItemId: null,
          title: null,
          agentType: null,
        },
      ],
      turns: [
        {
          id: "t-1",
          threadId: "th-1",
          sessionId: "pm-1",
          status: "completed",
          startedAt: tsUser,
          completedAt: tsAssistant,
          error: null,
        },
      ],
      items: [
        {
          sessionId: "pm-1",
          threadId: "th-1",
          turnId: "t-1",
          position: 0,
          createdAt: tsUser,
          updatedAt: tsUser,
          item: {
            id: "u-1",
            kind: "user_message",
            status: "completed",
            input: { text: "Status?", attachments: [] },
          },
        },
        {
          sessionId: "pm-1",
          threadId: "th-1",
          turnId: "t-1",
          position: 1,
          createdAt: tsAssistant,
          updatedAt: tsAssistant,
          item: {
            id: "a-1",
            kind: "assistant_message",
            status: "completed",
            text: "All green.",
          },
        },
      ],
    } as unknown as SessionSnapshot;

    const fromSnap = transcriptFromSnapshot(snapshot);
    const snapRows = buildTimeline(fromSnap, "th-1");
    expect(snapRows.find((r) => r.type === "user")).toMatchObject({ timestamp: tsUser });
    expect(snapRows.find((r) => r.type === "assistant")).toMatchObject({ timestamp: tsAssistant });

    let live = emptyTranscript("orch-1");
    live = applyAgentEvent(
      live,
      { type: "thread.started", thread: { id: "th-2" } },
      { ts: tsUser },
    );
    live = applyAgentEvent(
      live,
      { type: "turn.started", threadId: "th-2", turnId: "t-2" },
      { ts: tsUser },
    );
    live = applyAgentEvent(
      live,
      {
        type: "item.completed",
        threadId: "th-2",
        turnId: "t-2",
        item: {
          id: "u-2",
          kind: "user_message",
          status: "completed",
          input: { text: "Ping", attachments: [] },
        },
      },
      { ts: tsUser },
    );
    const liveRows = buildTimeline(live, "th-2");
    expect(liveRows.find((r) => r.type === "user")).toMatchObject({ timestamp: tsUser });
  });

  it("renders timestamps for PM/Orchestrator rows when showTimestamps is true and hides them for agent rows", () => {
    const ts = "2026-11-24T09:10:00.000Z";
    const userItem: ItemOf<"user_message"> = {
      id: "u-1",
      kind: "user_message",
      status: "completed",
      input: { text: "Check builds", attachments: [] },
    };
    const assistantItem: ItemOf<"assistant_message"> = {
      id: "a-1",
      kind: "assistant_message",
      status: "completed",
      text: "Builds are passing.",
    };

    const { unmount } = renderWithClient(
      <>
        <TimelineRowView
          row={{ key: "u-1", type: "user", item: userItem, timestamp: ts }}
          sessionId="pm-1"
          showTimestamps
        />
        <TimelineRowView
          row={{
            key: "a-1",
            type: "assistant",
            turnId: "turn-1",
            item: assistantItem,
            streaming: false,
            timestamp: ts,
          }}
          sessionId="pm-1"
          showTimestamps
        />
      </>,
    );
    const times = screen.getAllByTestId("message-timestamp");
    expect(times).toHaveLength(2);
    expect(times[0]?.getAttribute("datetime")).toBe(ts);
    expect(times[1]?.getAttribute("datetime")).toBe(ts);
    unmount();

    renderWithClient(
      <>
        <TimelineRowView
          row={{ key: "u-1", type: "user", item: userItem, timestamp: ts }}
          sessionId="agent-1"
        />
        <TimelineRowView
          row={{
            key: "a-1",
            type: "assistant",
            turnId: "turn-1",
            item: assistantItem,
            streaming: false,
            timestamp: ts,
          }}
          sessionId="agent-1"
        />
      </>,
    );
    expect(screen.queryByTestId("message-timestamp")).toBeNull();
  });

  it("renders timestamps on wake dividers and sender messages", () => {
    const ts = "2026-11-24T09:10:00.000Z";
    renderWithClient(
      <>
        <UserMessage
          item={{
            id: "u-wake",
            kind: "user_message",
            status: "completed",
            input: {
              text: "[status]\nActive: 0\n\n[updates]\n- (completed) s1\n\nPlease review the updates above.",
              attachments: [],
            },
          }}
          timestamp={ts}
        />
        <UserMessage
          item={{
            id: "u-sender",
            kind: "user_message",
            status: "completed",
            input: {
              text: "Handle PR #12",
              from: "orchestrator",
              attachments: [],
            },
          }}
          timestamp={ts}
        />
        <AssistantMessage
          item={{
            id: "a-stream",
            kind: "assistant_message",
            status: "in_progress",
            text: "Working...",
          }}
          streaming
          timestamp={ts}
        />
      </>,
    );
    const times = screen.getAllByTestId("message-timestamp");
    expect(times).toHaveLength(2);
    expect(times.every((t) => t.getAttribute("datetime") === ts)).toBe(true);
  });
});
