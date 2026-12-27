import type {
  AgentEvent,
  QueuedMessage,
  Session,
  SessionSnapshot,
  TranscriptMessage,
} from "@codeden/contracts";
import { onlineManager, QueryClient } from "@tanstack/react-query";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SessionComposer } from "@/components/composer/composer";
import { roleDraftKey, StartComposer } from "@/components/orchestration/role-chat";
import { ErrorCard } from "@/components/thread/cards/simple-cards";
import { QueuedMessages } from "@/components/thread/queued-messages";
import type { CodeDenClient } from "@/lib/api/client";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { startHostHeartbeat } from "@/lib/host-connection";
import { isClientDisconnected } from "@/lib/offline-guard";
import { applyTranscriptMessage } from "@/lib/transcript/apply-transcript";
import { coversTranscript, mergeTranscripts } from "@/lib/transcript/merge";
import {
  activeTurn,
  applyAgentEvent,
  emptyTranscript,
  threadItems,
  transcriptFromSnapshot,
} from "@/lib/transcript/reducer";
import { buildTimeline } from "@/lib/transcript/timeline";
import { NewSessionPage } from "@/routes/new-session";
import { getDraft, newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

function ProjectSwitchStartHarness() {
  const [projectId, setProjectId] = useState("p-alpha");
  return (
    <div>
      <button type="button" data-testid="switch-project" onClick={() => setProjectId("p-beta")}>
        Switch
      </button>
      <StartComposer kind="pm" projectId={projectId} />
    </div>
  );
}

function setBrowserOnline(online: boolean): void {
  Object.defineProperty(window.navigator, "onLine", {
    configurable: true,
    value: online,
  });
  onlineManager.setOnline(online);
  window.dispatchEvent(new Event(online ? "online" : "offline"));
}

function makeSession(overrides: Partial<Session> = {}): Session {
  return {
    id: "s-c03",
    projectId: "p-storefront",
    role: "pm",
    parentSessionId: null,
    startedBy: { kind: "user" },
    purpose: "PM chat",
    workKey: "pm:p-storefront",
    scope: { projectId: "p-storefront" },
    progress: null,
    title: "PM chat",
    provider: "claude",
    model: null,
    effort: null,
    autonomy: "read_only",
    status: "idle",
    cwd: "/tmp/repo",
    worktreePath: null,
    branch: null,
    baseBranch: null,
    issue: null,
    pr: null,
    resumeToken: null,
    runnerId: null,
    automationRunId: null,
    rootThreadId: "t-c03",
    createdAt: "2026-12-13T00:00:00.000Z",
    updatedAt: "2026-12-13T00:00:00.000Z",
    endedAt: null,
    archivedAt: null,
    ...overrides,
  };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  setBrowserOnline(true);
  useComposerStore.setState({ drafts: {} });
  useConnectionStore.getState().resetHostConnection();
  useConnectionStore.setState({ socket: "connecting", auth: "unknown" });
  useTranscriptsStore.setState({ byId: {} });
});

describe("C03 #822 offline send guard and zero phantom auto-send on reconnect", () => {
  it("preserves draft and fires zero requests offline in SessionComposer, fires zero auto-sends on reconnect, and sends exactly once on explicit retry", async () => {
    const base = createMockClient();
    const orchSend = vi.fn<CodeDenClient["orchestration"]["send"]>(async () => ({
      sessionId: "s-c03",
      status: "sent",
    }));
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, send: orchSend },
    };
    const errorToast = vi.spyOn(toast, "error");
    const session = makeSession({ id: "s-c03", role: "pm" });

    renderWithClient(<SessionComposer session={session} running={false} />, client);

    const textarea = screen.getByLabelText("Message") as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: "offline draft must survive" } });
    expect(textarea.value).toBe("offline draft must survive");

    act(() => setBrowserOnline(false));

    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    fireEvent.keyDown(textarea, { key: "Enter", keyCode: 13 });

    expect(orchSend).toHaveBeenCalledTimes(0);
    expect(getDraft(useComposerStore.getState(), session.id).text).toBe(
      "offline draft must survive",
    );
    expect(textarea.value).toBe("offline draft must survive");
    expect(errorToast).toHaveBeenCalled();

    act(() => setBrowserOnline(true));
    await new Promise((r) => setTimeout(r, 80));

    expect(orchSend).toHaveBeenCalledTimes(0);
    expect(getDraft(useComposerStore.getState(), session.id).text).toBe(
      "offline draft must survive",
    );

    const sendButton = screen.getByRole("button", { name: "Send" });
    fireEvent.click(sendButton);
    fireEvent.click(sendButton);

    await waitFor(() => expect(orchSend).toHaveBeenCalledTimes(1));
    expect(orchSend).toHaveBeenCalledWith(
      "pm",
      "p-storefront",
      { text: "offline draft must survive", attachments: [] },
      "queue",
      { clientMessageId: expect.any(String) },
    );
    await waitFor(() => expect(getDraft(useComposerStore.getState(), session.id).text).toBe(""));
  });

  it("blocks offline send in StartComposer without clearing draft and prevents phantom auto-send on reconnect", async () => {
    const base = createMockClient();
    const orchSend = vi.fn<CodeDenClient["orchestration"]["send"]>(async () => ({
      sessionId: "s-pm-new",
      status: "sent",
    }));
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, send: orchSend },
    };

    renderWithClient(<StartComposer kind="pm" projectId="p-storefront" />, client);

    const key = roleDraftKey("pm", "p-storefront");
    const textarea = screen.getByLabelText("Message") as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: "first pm message offline" } });

    act(() => setBrowserOnline(false));
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    expect(orchSend).toHaveBeenCalledTimes(0);
    expect(getDraft(useComposerStore.getState(), key).text).toBe("first pm message offline");

    act(() => setBrowserOnline(true));
    await new Promise((r) => setTimeout(r, 80));
    expect(orchSend).toHaveBeenCalledTimes(0);

    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(orchSend).toHaveBeenCalledTimes(1));
  });

  it("blocks offline POST /api/sessions in NewSessionPage without losing draft or auto-starting on reconnect", async () => {
    const base = createMockClient();
    const startSession = vi.fn<CodeDenClient["startSession"]>(async () => ({
      status: "started",
      sessionId: "s-started-c03",
    }));
    const client: CodeDenClient = {
      ...base,
      startSession,
    };

    renderWithClient(<NewSessionPage projectId="p-storefront" />, client, { withRouter: true });

    const textarea = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    const draftKey = newSessionDraftKey("p-storefront");
    fireEvent.change(textarea, { target: { value: "new session offline draft" } });

    act(() => setBrowserOnline(false));
    fireEvent.keyDown(textarea, { key: "Enter", keyCode: 13 });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    expect(startSession).toHaveBeenCalledTimes(0);
    expect(getDraft(useComposerStore.getState(), draftKey).text).toBe("new session offline draft");

    act(() => setBrowserOnline(true));
    await new Promise((r) => setTimeout(r, 80));

    expect(startSession).toHaveBeenCalledTimes(0);
    expect(getDraft(useComposerStore.getState(), draftKey).text).toBe("new session offline draft");

    const sendButton = screen.getByRole("button", { name: "Send" });
    fireEvent.click(sendButton);
    fireEvent.click(sendButton);

    await waitFor(() => expect(startSession).toHaveBeenCalledTimes(1));
  });

  it("restores draft on online 403/network failure without auto-retrying", async () => {
    const base = createMockClient();
    const sendMessage = vi
      .fn<CodeDenClient["sendMessage"]>()
      .mockRejectedValueOnce(new ApiRequestError(403, "readonly", "Read-only session"))
      .mockResolvedValueOnce(undefined);
    const client: CodeDenClient = { ...base, sendMessage };
    const session = makeSession({ id: "s-agent-403", role: "agent" });

    renderWithClient(<SessionComposer session={session} running={false} />, client);

    const textarea = screen.getByLabelText("Message") as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: "retry after readonly" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(getDraft(useComposerStore.getState(), session.id).text).toBe("retry after readonly"),
    );

    await new Promise((r) => setTimeout(r, 80));
    expect(sendMessage).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(2));
  });

  it("blocks offline interrupt, ErrorCard retry, and QueuedMessages mutations without phantom replay on reconnect", async () => {
    const base = createMockClient();
    const interrupt = vi.fn(async () => {});
    const sendMessage = vi.fn(async () => {});
    const remove = vi.fn(async () => {});
    const sendNow = vi.fn(async () => ({ status: "steered" as const }));
    const queuedItem: QueuedMessage = {
      id: "q-1",
      sessionId: "s-q-c03",
      input: { text: "queued once", attachments: [] },
      from: "user",
      createdAt: "2026-12-13T00:00:00.000Z",
    };
    const client: CodeDenClient = {
      ...base,
      interrupt,
      sendMessage,
      queue: {
        ...base.queue,
        list: async () => [queuedItem],
        remove,
        sendNow,
      },
    };
    const session = makeSession({ id: "s-q-c03", role: "agent", provider: "claude" });

    renderWithClient(
      <>
        <SessionComposer session={session} running={true} />
        <QueuedMessages session={session} running={true} />
        <ErrorCard
          sessionId={session.id}
          item={{
            id: "err-1",
            kind: "error",
            status: "failed",
            error: { code: "network", message: "Stream dropped", retryable: true },
          }}
        />
      </>,
      client,
    );

    const deleteBtn = await screen.findByRole("button", { name: /^(Cancel|취소)$/ });
    const sendNowBtn = await screen.findByRole("button", { name: /^(Send now|지금 보내기)$/ });
    const stopBtn = screen.getByRole("button", { name: "답변 멈추기" });
    const retryBtn = screen.getByRole("button", { name: /^(Retry|다시 시도)$/ });

    act(() => setBrowserOnline(false));
    fireEvent.click(stopBtn);
    fireEvent.click(deleteBtn);
    fireEvent.click(sendNowBtn);
    fireEvent.click(retryBtn);

    expect(interrupt).toHaveBeenCalledTimes(0);
    expect(remove).toHaveBeenCalledTimes(0);
    expect(sendNow).toHaveBeenCalledTimes(0);
    expect(sendMessage).toHaveBeenCalledTimes(0);

    act(() => setBrowserOnline(true));
    await new Promise((r) => setTimeout(r, 80));

    expect(interrupt).toHaveBeenCalledTimes(0);
    expect(remove).toHaveBeenCalledTimes(0);
    expect(sendNow).toHaveBeenCalledTimes(0);
    expect(sendMessage).toHaveBeenCalledTimes(0);

    fireEvent.click(stopBtn);
    fireEvent.click(stopBtn);
    await waitFor(() => expect(interrupt).toHaveBeenCalledTimes(1));

    fireEvent.click(retryBtn);
    fireEvent.click(retryBtn);
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(1));
  });
});

describe("C03 #822 disconnected stream cancel and late chunk / completion guards", () => {
  it("prevents delayed chunks, late item completions, and late turn.completed from reviving an interrupted turn", () => {
    const threadId = "t-root";
    const turnId = "u-cancel";
    const events: AgentEvent[] = [
      { type: "thread.started", thread: { id: threadId } },
      { type: "turn.started", threadId, turnId },
      {
        type: "item.started",
        threadId,
        turnId,
        item: { id: "a1", kind: "assistant_message", status: "in_progress", text: "First " },
      },
      {
        type: "item.delta",
        threadId,
        turnId,
        itemId: "a1",
        delta: { type: "text", text: "chunk" },
      },
      { type: "turn.interrupted", threadId, turnId, reason: "user" },
      {
        type: "item.delta",
        threadId,
        turnId,
        itemId: "a1",
        delta: { type: "text", text: " LATE_ZOMBIE_DELTA" },
      },
      {
        type: "item.updated",
        threadId,
        turnId,
        item: {
          id: "a1",
          kind: "assistant_message",
          status: "in_progress",
          text: "First chunk REVIVED",
        },
      },
      {
        type: "item.completed",
        threadId,
        turnId,
        item: {
          id: "a1",
          kind: "assistant_message",
          status: "completed",
          text: "First chunk LATE_COMPLETE",
        },
      },
      {
        type: "item.started",
        threadId,
        turnId,
        item: {
          id: "a2-zombie",
          kind: "assistant_message",
          status: "in_progress",
          text: "ghost",
        },
      },
      { type: "turn.completed", threadId, turnId },
      { type: "turn.started", threadId, turnId },
    ];

    const state = events.reduce(
      (acc, ev, idx) =>
        applyAgentEvent(acc, ev, {
          seq: idx + 1,
          ts: `2026-12-13T00:00:${String(idx).padStart(2, "0")}.000Z`,
        }),
      emptyTranscript("s-cancel"),
    );

    expect(state.turns[turnId]?.status).toBe("interrupted");
    expect(activeTurn(state, threadId)).toBeNull();
    expect(state.items["a2-zombie"]).toBeUndefined();
    expect(state.items.a1?.item).toMatchObject({
      kind: "assistant_message",
      status: "cancelled",
      text: "First chunk",
    });

    const rows = buildTimeline(state, threadId);
    expect(rows.some((r) => r.type === "working")).toBe(false);
    const assistant = rows.find((r) => r.type === "assistant");
    expect(assistant?.type === "assistant" && assistant.streaming).toBe(false);
    expect(rows.at(-1)).toMatchObject({
      type: "turn-end",
      turn: { id: turnId, status: "interrupted" },
    });
  });

  it("drops previous-turn late chunks interleaved while a retry turn is streaming", () => {
    const threadId = "t-root";
    const events: AgentEvent[] = [
      { type: "thread.started", thread: { id: threadId } },
      { type: "turn.started", threadId, turnId: "u1" },
      {
        type: "item.started",
        threadId,
        turnId: "u1",
        item: { id: "a1", kind: "assistant_message", status: "in_progress", text: "old-1" },
      },
      { type: "turn.interrupted", threadId, turnId: "u1", reason: "user" },
      { type: "turn.started", threadId, turnId: "u2" },
      {
        type: "item.started",
        threadId,
        turnId: "u2",
        item: { id: "a2", kind: "assistant_message", status: "in_progress", text: "retry-" },
      },
      {
        type: "item.delta",
        threadId,
        turnId: "u1",
        itemId: "a1",
        delta: { type: "text", text: "-stale" },
      },
      {
        type: "item.delta",
        threadId,
        turnId: "u1",
        itemId: "a2",
        delta: { type: "text", text: "-cross-turn" },
      },
      {
        type: "item.delta",
        threadId,
        turnId: "u2",
        itemId: "a2",
        delta: { type: "text", text: "ok" },
      },
      {
        type: "item.completed",
        threadId,
        turnId: "u2",
        item: { id: "a2", kind: "assistant_message", status: "completed", text: "retry-ok" },
      },
      { type: "turn.completed", threadId, turnId: "u2" },
    ];

    const state = events.reduce(
      (acc, ev, idx) =>
        applyAgentEvent(acc, ev, {
          seq: idx + 1,
          ts: `2026-12-13T00:01:${String(idx).padStart(2, "0")}.000Z`,
        }),
      emptyTranscript("s-interleave"),
    );

    expect(state.turns.u1?.status).toBe("interrupted");
    expect(state.turns.u2?.status).toBe("completed");
    expect(threadItems(state, threadId).map((e) => e.item)).toMatchObject([
      { id: "a1", status: "cancelled", text: "old-1" },
      { id: "a2", status: "completed", text: "retry-ok" },
    ]);
  });

  it("ignores stale transcript messages and reconciles same-seq terminal transitions on reconnect snapshot", () => {
    const session = makeSession({ id: "s-snap", rootThreadId: "t1" });
    const baseTurn: SessionSnapshot["turns"][number] = {
      id: "u1",
      threadId: "t1",
      sessionId: session.id,
      status: "running",
      startedAt: "2026-12-13T00:00:01.000Z",
      completedAt: null,
      error: null,
    };
    const baseItem: SessionSnapshot["items"][number] = {
      sessionId: session.id,
      threadId: "t1",
      turnId: "u1",
      position: 1,
      item: { id: "a1", kind: "assistant_message", status: "in_progress", text: "partial" },
      createdAt: "2026-12-13T00:00:01.000Z",
      updatedAt: "2026-12-13T00:00:01.000Z",
    };
    const baseSnap: SessionSnapshot = {
      seq: 10,
      session,
      threads: [
        {
          id: "t1",
          sessionId: session.id,
          parentThreadId: null,
          parentItemId: null,
          title: null,
          agentType: null,
          createdAt: "2026-12-13T00:00:00.000Z",
        },
      ],
      turns: [baseTurn],
      items: [baseItem],
      earlierTurns: 0,
    };

    const runningState = transcriptFromSnapshot(baseSnap);
    const interruptedSnap: SessionSnapshot = {
      ...baseSnap,
      seq: 10,
      turns: [
        {
          ...baseTurn,
          status: "interrupted",
          completedAt: "2026-12-13T00:00:05.000Z",
        },
      ],
      items: [
        {
          ...baseItem,
          item: { id: "a1", kind: "assistant_message", status: "cancelled", text: "partial" },
        },
      ],
    };

    const interruptedState = transcriptFromSnapshot(interruptedSnap);
    expect(coversTranscript(runningState, interruptedState)).toBe(false);

    const merged = mergeTranscripts(runningState, interruptedState);
    expect(merged.turns.u1?.status).toBe("interrupted");
    expect(merged.items.a1?.item.status).toBe("cancelled");

    const staleRunningMsg: TranscriptMessage = {
      type: "transcript",
      sessionId: session.id,
      seq: 9,
      threads: [],
      turns: [baseTurn],
      items: [baseItem],
    };
    const afterStale = applyTranscriptMessage(merged, staleRunningMsg);
    expect(afterStale.turns.u1?.status).toBe("interrupted");
    expect(afterStale.items.a1?.item.status).toBe("cancelled");
  });

  it("immediately probes health and clears disconnected on socket open and window online after prolonged offline misses, and cleans up listener on stop", async () => {
    const base = createMockClient();
    const listeners = new Set<(state: "connecting" | "open" | "closed") => void>();
    let healthy = false;
    const getHealth = vi.fn(async () => {
      if (!healthy) throw new Error("offline");
      return base.getHealth();
    });
    const client: CodeDenClient = {
      ...base,
      getHealth,
      onConnectionChange: (listener) => {
        listeners.add(listener);
        listener("open");
        return () => listeners.delete(listener);
      },
    };
    const emitSocket = (state: "connecting" | "open" | "closed") => {
      for (const listener of listeners) listener(state);
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const stop = startHostHeartbeat(client, queryClient, {
      intervalMs: 60_000,
      timeoutMs: 1_000,
      missThreshold: 2,
    });

    try {
      useConnectionStore.getState().recordHeartbeatMiss(1_000, 2);
      useConnectionStore.getState().recordHeartbeatMiss(2_000, 2);
      expect(useConnectionStore.getState().disconnected).toBe(true);
      expect(isClientDisconnected()).toBe(true);

      healthy = true;
      emitSocket("closed");
      emitSocket("open");
      await waitFor(() => expect(useConnectionStore.getState().disconnected).toBe(false));
      expect(isClientDisconnected()).toBe(false);

      healthy = false;
      useConnectionStore.getState().recordHeartbeatMiss(3_000, 2);
      useConnectionStore.getState().recordHeartbeatMiss(4_000, 2);
      expect(useConnectionStore.getState().disconnected).toBe(true);

      healthy = true;
      window.dispatchEvent(new Event("online"));
      await waitFor(() => expect(useConnectionStore.getState().disconnected).toBe(false));
      expect(isClientDisconnected()).toBe(false);
    } finally {
      stop();
    }

    const callsAfterStop = getHealth.mock.calls.length;
    useConnectionStore.getState().recordHeartbeatMiss(5_000, 2);
    useConnectionStore.getState().recordHeartbeatMiss(6_000, 2);
    window.dispatchEvent(new Event("online"));
    await new Promise((r) => setTimeout(r, 30));
    expect(getHealth.mock.calls.length).toBe(callsAfterStop);
  });

  it("relaxes the heartbeat to 30s only while the socket is open and the tab is hidden, and probes at once on return", async () => {
    const beat = hiddenTabHeartbeat(false);
    try {
      expect(await beat.probesDuring(beat.idle, 5_000)).toBe(1);
      expect(await beat.probesDuring(beat.visible(false), 25_000)).toBe(0);
      expect(await beat.probesDuring(beat.idle, 5_000)).toBe(1);
      expect(await beat.probesDuring(beat.socket("closed"), 0)).toBe(1);
      expect(await beat.probesDuring(beat.idle, 5_000)).toBe(1);
      expect(await beat.probesDuring(beat.socket("open"), 25_000)).toBe(0);
      expect(await beat.probesDuring(beat.visible(true), 0)).toBe(1);
      expect(await beat.probesDuring(beat.idle, 5_000)).toBe(1);
    } finally {
      beat.stop();
    }
  });

  it("returns to the 5s heartbeat as soon as a hidden tab with an open socket is marked disconnected, and relaxes again right after recovery", async () => {
    const beat = hiddenTabHeartbeat(true);
    try {
      beat.setHealthy(false);
      expect(await beat.probesDuring(beat.idle, 30_000)).toBe(1);
      expect(useConnectionStore.getState().disconnected).toBe(false);
      expect(await beat.probesDuring(beat.idle, 30_000)).toBe(1);
      expect(useConnectionStore.getState().disconnected).toBe(true);
      expect(await beat.probesDuring(beat.idle, 5_000)).toBe(1);
      beat.setHealthy(true);
      expect(await beat.probesDuring(beat.idle, 5_000)).toBe(1);
      expect(useConnectionStore.getState().disconnected).toBe(false);
      expect(await beat.probesDuring(beat.idle, 25_000)).toBe(0);
      expect(await beat.probesDuring(beat.idle, 5_000)).toBe(1);
    } finally {
      beat.stop();
    }
  });

  it("probes at once when a disconnected hidden tab comes back to the foreground", async () => {
    const beat = hiddenTabHeartbeat(true);
    try {
      beat.setHealthy(false);
      await beat.probesDuring(beat.idle, 60_000);
      expect(useConnectionStore.getState().disconnected).toBe(true);
      expect(await beat.probesDuring(beat.idle, 1_000)).toBe(0);
      beat.setHealthy(true);
      expect(await beat.probesDuring(beat.visible(true), 0)).toBe(1);
      expect(useConnectionStore.getState().disconnected).toBe(false);
      expect(await beat.probesDuring(beat.idle, 5_000)).toBe(1);
    } finally {
      beat.stop();
    }
  });

  it("restores StartComposer failed draft only to its originating project draft key after switching project", async () => {
    const deferred = Promise.withResolvers<{ sessionId: string; status: "sent" }>();
    const base = createMockClient();
    const orchSend = vi.fn<CodeDenClient["orchestration"]["send"]>(() => deferred.promise);
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, send: orchSend },
    };

    renderWithClient(<ProjectSwitchStartHarness />, client);

    const textarea = screen.getByLabelText("Message") as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: "alpha draft" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => expect(orchSend).toHaveBeenCalledTimes(1));
    expect(getDraft(useComposerStore.getState(), roleDraftKey("pm", "p-alpha")).text).toBe("");

    fireEvent.click(screen.getByTestId("switch-project"));
    fireEvent.change(screen.getByLabelText("Message"), { target: { value: "beta draft" } });

    await act(async () => {
      deferred.reject(new ApiRequestError(500, "internal", "boom"));
      await deferred.promise.catch(() => undefined);
    });

    await waitFor(() =>
      expect(getDraft(useComposerStore.getState(), roleDraftKey("pm", "p-alpha")).text).toBe(
        "alpha draft",
      ),
    );
    expect(getDraft(useComposerStore.getState(), roleDraftKey("pm", "p-beta")).text).toBe(
      "beta draft",
    );
  });
});

function hiddenTabHeartbeat(startHidden: boolean) {
  vi.useFakeTimers();
  useConnectionStore.getState().resetHostConnection();
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(startHidden);
  const base = createMockClient();
  const listeners = new Set<(state: "connecting" | "open" | "closed") => void>();
  let healthy = true;
  const getHealth = vi.fn(async () => {
    if (!healthy) throw new Error("offline");
    return base.getHealth();
  });
  const client: CodeDenClient = {
    ...base,
    getHealth,
    onConnectionChange: (listener) => {
      listeners.add(listener);
      listener("open");
      return () => listeners.delete(listener);
    },
  };
  const stopHeartbeat = startHostHeartbeat(client, new QueryClient());
  return {
    idle: () => undefined,
    setHealthy: (next: boolean) => {
      healthy = next;
    },
    socket: (state: "open" | "closed") => () => {
      for (const listener of listeners) listener(state);
    },
    visible: (shown: boolean) => () => {
      hidden.mockReturnValue(!shown);
      document.dispatchEvent(new Event("visibilitychange"));
    },
    probesDuring: async (run: () => void, ms: number) => {
      const before = getHealth.mock.calls.length;
      run();
      await vi.advanceTimersByTimeAsync(ms);
      await vi.advanceTimersByTimeAsync(0);
      return getHealth.mock.calls.length - before;
    },
    stop: () => {
      stopHeartbeat();
      hidden.mockRestore();
      vi.useRealTimers();
    },
  };
}
