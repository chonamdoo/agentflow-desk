import type { SessionSnapshot } from "@codeden/contracts";
import { beforeEach, describe, expect, it } from "vitest";
import { MockWorld } from "@/lib/api/mock/world";
import { DEFAULT_MAX_RETAINED_SESSIONS, useTranscriptsStore } from "@/stores/transcripts";

const baseSnapshot = new MockWorld().sessionSnapshot("s-checkout");

function makeSnapshot(sessionId: string, idx: number): SessionSnapshot {
  const ts = new Date(Date.UTC(2026, 11, 1, 0, idx, 0)).toISOString();
  const threadId = `thread-${sessionId}`;
  const turnId = `turn-${sessionId}-1`;
  return {
    ...baseSnapshot,
    seq: 4,
    session: {
      ...baseSnapshot.session,
      id: sessionId,
      projectId: "proj-soak",
      title: `Soak session ${idx}`,
      purpose: `Soak purpose ${idx}`,
      rootThreadId: threadId,
      createdAt: ts,
      updatedAt: ts,
    },
    threads: [
      {
        id: threadId,
        sessionId,
        parentThreadId: null,
        parentItemId: null,
        title: null,
        agentType: null,
        createdAt: ts,
      },
    ],
    turns: [
      {
        id: turnId,
        sessionId,
        threadId,
        status: "completed",
        startedAt: ts,
        completedAt: ts,
        error: null,
      },
    ],
    items: [
      {
        sessionId,
        threadId,
        turnId,
        position: 0,
        createdAt: ts,
        updatedAt: ts,
        item: {
          id: `u-${sessionId}-1`,
          kind: "user_message",
          status: "completed",
          input: { text: `soak prompt ${idx}`, attachments: [] },
        },
      },
      {
        sessionId,
        threadId,
        turnId,
        position: 1,
        createdAt: ts,
        updatedAt: ts,
        item: {
          id: `a-${sessionId}-1`,
          kind: "assistant_message",
          status: "completed",
          text: `soak reply ${idx}`,
        },
      },
    ],
  };
}

describe("w7c-1f useTranscriptsStore bounded LRU memory soak", () => {
  beforeEach(() => {
    useTranscriptsStore.setState({
      byId: {},
      lruOrder: [],
      activeSessionId: null,
      pinnedIds: {},
      maxSessions: DEFAULT_MAX_RETAINED_SESSIONS,
      evictedCount: 0,
    });
  });

  it("caps byId across 150 session cycles while preserving active and pinned sessions", () => {
    const store = useTranscriptsStore.getState();
    store.load(makeSnapshot("s-pinned", 0));
    store.pinSession("s-pinned");
    store.load(makeSnapshot("s-active", 1));
    store.setActiveSession("s-active");

    let peakRetained = 0;
    for (let i = 2; i < 152; i += 1) {
      const sid = `s-cycle-${i}`;
      useTranscriptsStore.getState().load(makeSnapshot(sid, i));
      const state = useTranscriptsStore.getState();
      const retained = Object.keys(state.byId).length;
      if (retained > peakRetained) peakRetained = retained;
      expect(retained).toBeLessThanOrEqual(DEFAULT_MAX_RETAINED_SESSIONS);
      expect(state.byId["s-pinned"]).toBeDefined();
      expect(state.byId["s-active"]).toBeDefined();
      expect(state.byId[sid]).toBeDefined();
    }

    const finalState = useTranscriptsStore.getState();
    expect(peakRetained).toBe(DEFAULT_MAX_RETAINED_SESSIONS);
    expect(finalState.evictedCount).toBe(152 - DEFAULT_MAX_RETAINED_SESSIONS);
    expect(finalState.lruOrder.length).toBe(DEFAULT_MAX_RETAINED_SESSIONS);

    finalState.unpinSession("s-pinned");
    useTranscriptsStore.getState().load(makeSnapshot("s-after-unpin", 999));
    expect(Object.keys(useTranscriptsStore.getState().byId).length).toBeLessThanOrEqual(
      DEFAULT_MAX_RETAINED_SESSIONS,
    );
    expect(useTranscriptsStore.getState().byId["s-active"]).toBeDefined();
    expect(useTranscriptsStore.getState().byId["s-after-unpin"]).toBeDefined();
  });

  it("re-touches MRU on applyTranscript and allows clean rehydration after LRU eviction", () => {
    useTranscriptsStore.getState().setMaxSessions(3);
    useTranscriptsStore.getState().load(makeSnapshot("s1", 1));
    useTranscriptsStore.getState().load(makeSnapshot("s2", 2));
    useTranscriptsStore.getState().load(makeSnapshot("s3", 3));

    const s1Snap = makeSnapshot("s1", 1);
    useTranscriptsStore.getState().applyTranscript({
      type: "transcript",
      sessionId: "s1",
      seq: 5,
      threads: s1Snap.threads,
      turns: s1Snap.turns,
      items: [
        {
          sessionId: "s1",
          threadId: "thread-s1",
          turnId: "turn-s1-1",
          position: 2,
          createdAt: "2026-12-01T00:05:00.000Z",
          updatedAt: "2026-12-01T00:05:00.000Z",
          item: {
            id: "a-s1-2",
            kind: "assistant_message",
            status: "completed",
            text: "live append",
          },
        },
      ],
    });

    useTranscriptsStore.getState().load(makeSnapshot("s4", 4));

    const byId = useTranscriptsStore.getState().byId;
    expect(Object.keys(byId).sort()).toEqual(["s1", "s3", "s4"]);
    expect(byId.s2).toBeUndefined();

    useTranscriptsStore.getState().load(makeSnapshot("s2", 2));
    expect(useTranscriptsStore.getState().byId.s2).toBeDefined();
    expect(Object.keys(useTranscriptsStore.getState().byId).length).toBe(3);
  });
});
