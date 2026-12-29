import type { Session } from "@codeden/contracts";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CompactionStatusBar, LiveActivityPill } from "@/components/nara";
import { ScrollToEndPill } from "@/components/ui/scroll-to-end-pill";
import { createMockClient } from "@/lib/api/mock";
import { useCompactSession } from "@/lib/compact-session";
import { snapshotKey } from "@/lib/queries";
import { observeScrollEnd } from "@/lib/scroll-to-end";
import {
  isCompactionRetryAllowed,
  resolveEffectiveCompactionStatus,
  useCompactionStatusStore,
} from "@/stores/compaction-status";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

function CompactHarness({ session }: { session: Session }) {
  const action = useCompactSession(session);
  return (
    <button type="button" data-testid="trigger-compact" onClick={() => action.compact()}>
      compact
    </button>
  );
}

afterEach(() => {
  useCompactionStatusStore.getState().resetAll();
  useTranscriptsStore.getState().clearAll();
});

describe("compaction status store and bar", () => {
  it("tracks per-session requests and ignores stale request completions", () => {
    const store = useCompactionStatusStore.getState();
    const seq1 = store.begin("sess-a");
    const seq2 = store.begin("sess-a");
    const seqB = store.begin("sess-b");

    store.fail("sess-a", seq1, "stale error");
    expect(useCompactionStatusStore.getState().bySession["sess-a"]?.phase).toBe("busy");

    store.succeed("sess-a", seq2);
    expect(useCompactionStatusStore.getState().bySession["sess-a"]?.phase).toBe("done");
    expect(useCompactionStatusStore.getState().bySession["sess-b"]?.phase).toBe("busy");

    store.fail("sess-b", seqB, "network error");
    expect(useCompactionStatusStore.getState().bySession["sess-b"]).toMatchObject({
      phase: "failed",
      error: "network error",
    });
  });

  it("gates retry strictly while offline, view-only, unsupported, or blocked", () => {
    expect(
      isCompactionRetryAllowed({
        phase: "failed",
        offline: false,
        viewOnly: false,
        blockedReason: null,
        supported: true,
      }),
    ).toBe(true);
    expect(
      isCompactionRetryAllowed({
        phase: "failed",
        offline: true,
        viewOnly: false,
        blockedReason: null,
        supported: true,
      }),
    ).toBe(false);
    expect(
      isCompactionRetryAllowed({
        phase: "interrupted",
        offline: false,
        viewOnly: true,
        blockedReason: null,
        supported: true,
      }),
    ).toBe(false);
    expect(
      isCompactionRetryAllowed({
        phase: "failed",
        offline: false,
        viewOnly: false,
        blockedReason: "busy",
        supported: true,
      }),
    ).toBe(false);
    expect(
      isCompactionRetryAllowed({
        phase: "done",
        offline: false,
        viewOnly: false,
        blockedReason: null,
        supported: true,
      }),
    ).toBe(false);
  });

  it("resolves effective status from active compact turn in transcript", () => {
    const status = resolveEffectiveCompactionStatus(
      undefined,
      {
        sessionId: "sess-1",
        seq: 1,
        rootThreadId: "th-1",
        threads: {
          "th-1": {
            id: "th-1",
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            itemIds: [],
            turnIds: ["turn-compact-1"],
          },
        },
        turns: {
          "turn-compact-1": {
            id: "turn-compact-1",
            threadId: "th-1",
            status: "running",
            startedAt: "2026-12-29T00:00:00Z",
            completedAt: null,
            error: null,
            kind: "compact",
          },
        },
        items: {},
        usage: null,
        title: null,
        model: null,
        earlierTurns: 0,
        limitResume: null,
      },
      "th-1",
    );
    expect(status.phase).toBe("busy");
  });

  it("renders explain toggle for busy/done and disables retry when offline", () => {
    const onRetry = vi.fn();
    const { rerender } = render(<CompactionStatusBar phase="busy" />);
    expect(screen.getByTestId("compaction-status-bar").getAttribute("data-phase")).toBe("busy");
    expect(screen.queryByTestId("compaction-status-explain")).toBeNull();
    fireEvent.click(screen.getByTestId("compaction-status-explain-toggle"));
    expect(screen.getByTestId("compaction-status-explain")).toBeTruthy();

    rerender(
      <CompactionStatusBar
        phase="failed"
        error="timeout"
        canRetry={false}
        retryBlockedReason="오프라인"
        onRetry={onRetry}
      />,
    );
    const retry = screen.getByTestId("compaction-status-retry") as HTMLButtonElement;
    expect(retry.disabled).toBe(true);
    fireEvent.click(retry);
    expect(onRetry).not.toHaveBeenCalled();

    rerender(<CompactionStatusBar phase="failed" error="timeout" canRetry onRetry={onRetry} />);
    fireEvent.click(screen.getByTestId("compaction-status-retry"));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });

  it("shows new reply label on scroll-to-bottom controls", () => {
    const client = createMockClient();
    const onScroll = vi.fn();
    renderWithClient(
      <LiveActivityPill
        devicesCount={0}
        activeAgentsCount={0}
        totalAgentsCount={0}
        showScrollToBottom
        hasNewResponse
        onScrollToBottom={onScroll}
      />,
      client,
    );
    const btn = screen.getByTestId("scroll-to-bottom-button");
    expect(btn.getAttribute("data-has-new")).toBe("true");
    expect(btn.getAttribute("aria-label")).toContain("새 응답");

    renderWithClient(
      <ScrollToEndPill visible hasNewResponse testId="transcript-latest-btn" onSelect={onScroll} />,
      client,
    );
    expect(screen.getByTestId("transcript-latest-btn").getAttribute("data-has-new")).toBe("true");
  });

  it("clears done status on a newer turn, marks busy as interrupted offline, and records refusal", () => {
    const store = useCompactionStatusStore.getState();
    const seq = store.begin("sess-c");
    expect(
      resolveEffectiveCompactionStatus(
        useCompactionStatusStore.getState().bySession["sess-c"],
        undefined,
        null,
        true,
      ).phase,
    ).toBe("interrupted");

    store.succeed("sess-c", seq, "turn-1");
    const baseTranscript = {
      sessionId: "sess-c",
      seq: 2,
      rootThreadId: "th-1",
      threads: {
        "th-1": {
          id: "th-1",
          parentThreadId: null,
          parentItemId: null,
          title: null,
          agentType: null,
          itemIds: [],
          turnIds: ["turn-1", "turn-2"],
        },
      },
      turns: {},
      items: {},
      usage: null,
      title: null,
      model: null,
      earlierTurns: 0,
      limitResume: null,
    };
    expect(
      resolveEffectiveCompactionStatus(
        useCompactionStatusStore.getState().bySession["sess-c"],
        baseTranscript,
        "th-1",
      ).phase,
    ).toBe("idle");

    expect(
      resolveEffectiveCompactionStatus(
        useCompactionStatusStore.getState().bySession["sess-c"],
        {
          ...baseTranscript,
          turns: {
            "turn-2": {
              id: "turn-2",
              threadId: "th-1",
              status: "running",
              startedAt: "2026-12-29T00:00:00Z",
              completedAt: null,
              error: null,
              kind: "compact",
            },
          },
        },
        "th-1",
      ).phase,
    ).toBe("busy");

    store.recordRefusal("sess-offline", "offline");
    expect(useCompactionStatusStore.getState().bySession["sess-offline"]).toMatchObject({
      phase: "failed",
      error: "offline",
    });
  });

  it("reveals scroll-to-end between 48px and 160px when a new response arrived", () => {
    const scroller = document.createElement("div");
    const content = document.createElement("div");
    Object.defineProperty(scroller, "clientHeight", { value: 400, configurable: true });
    let distance = 100;
    let hasNew = false;
    const changes: boolean[] = [];
    const stop = observeScrollEnd({
      scroller,
      content,
      distanceToEnd: () => distance,
      isFollowing: () => false,
      hasNewResponse: () => hasNew,
      onChange: (next) => changes.push(next),
    });

    scroller.dispatchEvent(new Event("scroll"));
    expect(changes).toEqual([]);

    hasNew = true;
    scroller.dispatchEvent(new Event("scroll"));
    expect(changes).toEqual([true]);

    distance = 48;
    scroller.dispatchEvent(new Event("scroll"));
    expect(changes).toEqual([true, false]);
    stop();
  });

  it("anchors compaction at request start so in-flight replies and transcript eviction clear stale done notices", async () => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    const sessionA = snapshot.sessions.find((s) => s.role === "agent" && s.resumeToken);
    if (!sessionA) throw new Error("Missing resumable agent session");
    const compactProvider = snapshot.runner.providers.find((p) => p.id === sessionA.provider);
    if (!compactProvider) throw new Error("Missing provider for session A");
    const seededSnapshot = {
      ...snapshot,
      runner: {
        ...snapshot.runner,
        providers: snapshot.runner.providers.map((p) =>
          p.id === sessionA.provider
            ? { ...p, capabilities: { ...p.capabilities, compact: true } }
            : p,
        ),
      },
    };
    const baseSnap = await client.getSessionSnapshot(sessionA.id);
    const threadId = baseSnap.session.rootThreadId ?? `th-${sessionA.id}`;
    const snapWithTurn = (seq: number, turnIds: string[]) => ({
      ...baseSnap,
      seq,
      session: { ...baseSnap.session, rootThreadId: threadId, status: "idle" as const },
      threads: [
        {
          id: threadId,
          sessionId: sessionA.id,
          parentThreadId: null,
          parentItemId: null,
          title: null,
          agentType: null,
          createdAt: "2026-12-29T00:00:00Z",
        },
      ],
      turns: turnIds.map((id, idx) => ({
        id,
        sessionId: sessionA.id,
        threadId,
        status: "completed" as const,
        startedAt: `2026-12-29T00:0${idx}:00Z`,
        completedAt: `2026-12-29T00:0${idx}:10Z`,
        error: null,
      })),
      items: [],
    });

    useTranscriptsStore.getState().load(snapWithTurn(1, ["turn-1"]), { replace: true });

    let resolveFirst!: (val: { status: "idle" }) => void;
    const compactSpy = vi.spyOn(client, "compactSession").mockImplementationOnce(
      () =>
        new Promise<{ status: "idle" }>((resolve) => {
          resolveFirst = resolve;
        }),
    );

    const { queryClient } = renderWithClient(
      <CompactHarness session={{ ...sessionA, rootThreadId: threadId, status: "idle" }} />,
      client,
    );
    queryClient.setQueryData(snapshotKey, seededSnapshot);

    fireEvent.click(screen.getByTestId("trigger-compact"));
    await waitFor(() => expect(compactSpy).toHaveBeenCalledTimes(1));
    expect(useCompactionStatusStore.getState().bySession[sessionA.id]).toMatchObject({
      phase: "busy",
      anchorTurnId: "turn-1",
    });

    useTranscriptsStore.getState().load(snapWithTurn(2, ["turn-1", "turn-2"]), { replace: true });
    await act(async () => {
      resolveFirst({ status: "idle" });
    });
    await waitFor(() =>
      expect(useCompactionStatusStore.getState().bySession[sessionA.id]?.phase).toBe("done"),
    );
    expect(useCompactionStatusStore.getState().bySession[sessionA.id]?.anchorTurnId).toBe("turn-1");
    expect(
      resolveEffectiveCompactionStatus(
        useCompactionStatusStore.getState().bySession[sessionA.id],
        useTranscriptsStore.getState().byId[sessionA.id],
        threadId,
      ).phase,
    ).toBe("idle");

    let resolveSecond!: (val: { status: "idle" }) => void;
    compactSpy.mockImplementationOnce(
      () =>
        new Promise<{ status: "idle" }>((resolve) => {
          resolveSecond = resolve;
        }),
    );
    fireEvent.click(screen.getByTestId("trigger-compact"));
    await waitFor(() => expect(compactSpy).toHaveBeenCalledTimes(2));
    useTranscriptsStore.getState().removeSession(sessionA.id);
    await act(async () => {
      resolveSecond({ status: "idle" });
    });
    await waitFor(() =>
      expect(useCompactionStatusStore.getState().bySession[sessionA.id]?.phase).toBe("done"),
    );
    expect(useCompactionStatusStore.getState().bySession[sessionA.id]?.anchorTurnId).toBe("turn-2");

    useTranscriptsStore
      .getState()
      .load(snapWithTurn(3, ["turn-1", "turn-2", "turn-3"]), { replace: true });
    expect(
      resolveEffectiveCompactionStatus(
        useCompactionStatusStore.getState().bySession[sessionA.id],
        useTranscriptsStore.getState().byId[sessionA.id],
        threadId,
      ).phase,
    ).toBe("idle");

    const store = useCompactionStatusStore.getState();
    const keepSeq = store.begin(sessionA.id, null, "turn-3");
    store.succeed(sessionA.id, keepSeq, "turn-3");
    const otherSessionId = "unrelated-sess-b";
    useTranscriptsStore.getState().load(
      {
        ...snapWithTurn(4, ["turn-b1"]),
        session: { ...baseSnap.session, id: otherSessionId, rootThreadId: `th-${otherSessionId}` },
        threads: [
          {
            id: `th-${otherSessionId}`,
            sessionId: otherSessionId,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: "2026-12-29T00:04:00Z",
          },
        ],
        turns: [
          {
            id: "turn-b1",
            sessionId: otherSessionId,
            threadId: `th-${otherSessionId}`,
            status: "completed",
            startedAt: "2026-12-29T00:04:00Z",
            completedAt: "2026-12-29T00:04:10Z",
            error: null,
          },
        ],
      },
      { replace: true },
    );
    expect(
      resolveEffectiveCompactionStatus(
        useCompactionStatusStore.getState().bySession[sessionA.id],
        useTranscriptsStore.getState().byId[sessionA.id],
        threadId,
      ).phase,
    ).toBe("done");

    const failSeq = store.begin(sessionA.id, "keep auth", "turn-3");
    store.fail(sessionA.id, failSeq, "temporary 503");
    useTranscriptsStore
      .getState()
      .load(snapWithTurn(5, ["turn-1", "turn-2", "turn-3", "turn-4"]), { replace: true });
    expect(
      resolveEffectiveCompactionStatus(
        useCompactionStatusStore.getState().bySession[sessionA.id],
        useTranscriptsStore.getState().byId[sessionA.id],
        threadId,
      ),
    ).toMatchObject({ phase: "failed", error: "temporary 503", focus: "keep auth" });
  });
});
