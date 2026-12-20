import type { Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { PersonalDraftEditor } from "@/components/settings/personal-draft-editor";
import { ResponseStyleSettingsSection } from "@/components/settings/response-style";
import { ClientProvider } from "@/lib/api";
import { type ConnectionState, RealtimeSocket } from "@/lib/api/realtime-socket";
import { resetPersonalAssistAuthority } from "@/lib/personal-assist-authority";
import { createDraftStore, openDraftState, reduceDraft } from "@/lib/personal-draft-state";
import { startRealtime } from "@/lib/realtime";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { liveClient } from "./support/realtime";

const owner = { accountId: "mine", deviceId: "browser" };
const requestId = "reply-1";
const draftInput = "Confirm Thursday at 2";
const draftBody = "목요일 오후 2시에 뵙겠습니다";
const styledBody = "좋아요, 목요일 오후 2시에 뵐게요!";
const example = { accountId: "mine", exampleId: "saved-1", text: "Thanks!", createdAtMs: 45 };

let stopRealtime: (() => void) | undefined;

beforeEach(() => {
  vi.stubGlobal("BroadcastChannel", undefined);
  resetPersonalAssistAuthority();
  useConnectionStore.setState({ auth: "ok", disconnected: false, checkingDrafts: false });
  useLocaleStore.getState().setLanguage("en");
});

afterEach(() => {
  stopRealtime?.();
  stopRealtime = undefined;
  resetPersonalAssistAuthority();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  act(() => useConnectionStore.setState(useConnectionStore.getInitialState()));
});

function withReplyStyleCapability(snapshot: Snapshot, available: boolean): Snapshot {
  return {
    ...snapshot,
    capabilities: {
      schema: 1,
      items: {
        ...(snapshot.capabilities?.items ?? {}),
        "personal_assist.reply_style": available
          ? { state: "available" }
          : { state: "unavailable", reason: "disabled" },
      },
    },
  };
}

function noticeFrame(
  type: "personal_assist.capability_changed" | "personal_assist.access_revoked",
) {
  return {
    type: "events" as const,
    events: [
      {
        seq: 0,
        type,
        payload: {},
        sessionId: null,
        ts: 1766000000000,
      },
    ],
  };
}

async function setupRealtimeUi({
  initialAvailable = true,
  applyStyle = () => Response.json({ requestId, styledDraft: styledBody }),
  createDraft = () => Response.json({ requestId, draft: draftBody }),
}: {
  initialAvailable?: boolean;
  applyStyle?: () => Response | Promise<Response>;
  createDraft?: () => Response | Promise<Response>;
} = {}) {
  const { snapshot: baseSnapshot, client, push } = await liveClient();
  const connectionListeners = new Set<(state: ConnectionState) => void>();
  client.onConnectionChange = (listener) => {
    connectionListeners.add(listener);
    listener("open");
    return () => {
      connectionListeners.delete(listener);
    };
  };
  const emitConnection = (state: ConnectionState) => {
    for (const listener of [...connectionListeners]) listener(state);
  };

  let snapshotImpl: () => Promise<Snapshot> = async () =>
    withReplyStyleCapability(baseSnapshot, initialAvailable);
  const getSnapshotSpy = vi.fn(() => snapshotImpl());
  client.getSnapshot = getSnapshotSpy;

  const handlers = {
    context: (): Response | Promise<Response> => Response.json(owner),
    style: (): Response | Promise<Response> =>
      Response.json({ accountId: owner.accountId, styleActive: true, examples: [example] }),
    addExample: (): Response | Promise<Response> => Response.json({ example }, { status: 201 }),
    createDraft,
    applyStyle,
  };

  const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (url, init) => {
    const path = String(url);
    if (path.endsWith("/personal-assist/context")) return handlers.context();
    if (path.includes("/personal-assist/style?")) return handlers.style();
    if (path.endsWith("/personal-assist/style/examples") && init?.method === "POST")
      return handlers.addExample();
    if (path.endsWith("/personal-assist/drafts")) return handlers.createDraft();
    if (path.endsWith(`/personal-assist/drafts/${requestId}/apply-style`))
      return handlers.applyStyle();
    throw new Error(`Unexpected fetch: ${path}`);
  });

  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  stopRealtime = startRealtime(client, queryClient);

  const view = render(
    <QueryClientProvider client={queryClient}>
      <ClientProvider client={client}>
        <ResponseStyleSettingsSection />
      </ClientProvider>
    </QueryClientProvider>,
  );

  const personalCalls = () =>
    fetchSpy.mock.calls.filter(([url]) => String(url).includes("/api/personal-assist/"));

  return {
    ...view,
    baseSnapshot,
    client,
    queryClient,
    push,
    emitConnection,
    handlers,
    fetchSpy,
    personalCalls,
    getSnapshotSpy,
    setSnapshotImpl(next: () => Promise<Snapshot>) {
      snapshotImpl = next;
    },
  };
}

async function openActiveDraftWithPendingApply() {
  const pendingApply = Promise.withResolvers<Response>();
  const ctx = await setupRealtimeUi({ applyStyle: () => pendingApply.promise });
  const styleField = await screen.findByRole("textbox", {
    name: "Write a sample reply without private information",
  });
  fireEvent.change(styleField, { target: { value: "unsaved example input" } });
  fireEvent.click(await screen.findByRole("button", { name: "Start a reply draft" }));
  fireEvent.change(screen.getByRole("textbox", { name: "Describe the reply you need" }), {
    target: { value: draftInput },
  });
  fireEvent.click(screen.getByRole("button", { name: "Create draft" }));
  await screen.findByRole("textbox", { name: "Personal reply draft" });
  fireEvent.click(screen.getByRole("button", { name: "Apply once" }));
  await waitFor(() =>
    expect(ctx.fetchSpy.mock.calls.some(([url]) => String(url).endsWith("/apply-style"))).toBe(
      true,
    ),
  );
  return { ...ctx, pendingApply };
}

function expectNoPersonalUi() {
  expect(screen.queryByRole("textbox", { name: "Personal reply draft" })).toBeNull();
  expect(screen.queryByRole("textbox", { name: "Describe the reply you need" })).toBeNull();
  expect(
    screen.queryByRole("textbox", { name: "Write a sample reply without private information" }),
  ).toBeNull();
  expect(screen.queryByText(example.text)).toBeNull();
  expect(screen.queryByDisplayValue("unsaved example input")).toBeNull();
  expect(screen.queryByText("Write a personal reply")).toBeNull();
  expect(screen.queryByRole("button", { name: "Start a reply draft" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Check examples again" })).toBeNull();
}

it("discards immediately on personal_assist.capability_changed before snapshot refetch, drops late response, and stays blocked when unavailable", async () => {
  const ctx = await openActiveDraftWithPendingApply();
  const applyCall = ctx.fetchSpy.mock.calls.find(([url]) => String(url).endsWith("/apply-style"));
  const heldRefetch = Promise.withResolvers<Snapshot>();
  ctx.setSnapshotImpl(() => heldRefetch.promise);
  const snapshotsBefore = ctx.getSnapshotSpy.mock.calls.length;

  act(() => {
    ctx.push(noticeFrame("personal_assist.capability_changed"));
  });

  expectNoPersonalUi();
  expect(applyCall?.[1]?.signal?.aborted).toBe(true);
  expect(ctx.getSnapshotSpy.mock.calls.length).toBe(snapshotsBefore + 1);

  await act(async () => {
    ctx.pendingApply.resolve(Response.json({ requestId, styledDraft: styledBody }));
  });
  expectNoPersonalUi();

  const callsAfterDiscard = ctx.personalCalls().length;
  await act(async () => {
    heldRefetch.resolve(withReplyStyleCapability(ctx.baseSnapshot, false));
  });
  expectNoPersonalUi();
  expect(ctx.personalCalls().length).toBe(callsAfterDiscard);
});

it("stays blocked and discarded when snapshot refetch fails after personal_assist.capability_changed", async () => {
  const ctx = await openActiveDraftWithPendingApply();
  const heldRefetch = Promise.withResolvers<Snapshot>();
  ctx.setSnapshotImpl(() => heldRefetch.promise);

  act(() => {
    ctx.push(noticeFrame("personal_assist.capability_changed"));
  });
  expectNoPersonalUi();

  const callsAfterDiscard = ctx.personalCalls().length;
  await act(async () => {
    heldRefetch.reject(new Error("snapshot unavailable"));
  });
  expectNoPersonalUi();
  expect(ctx.personalCalls().length).toBe(callsAfterDiscard);
});

it("renders new UI after personal_assist.capability_changed only when snapshot confirms available and context re-verifies", async () => {
  const ctx = await openActiveDraftWithPendingApply();
  const heldRefetch = Promise.withResolvers<Snapshot>();
  const heldContext = Promise.withResolvers<Response>();
  ctx.setSnapshotImpl(() => heldRefetch.promise);
  ctx.handlers.context = () => heldContext.promise;

  act(() => {
    ctx.push(noticeFrame("personal_assist.capability_changed"));
  });
  expectNoPersonalUi();

  await act(async () => {
    ctx.pendingApply.resolve(Response.json({ requestId, styledDraft: styledBody }));
  });
  await act(async () => {
    heldRefetch.resolve(withReplyStyleCapability(ctx.baseSnapshot, true));
  });

  expectNoPersonalUi();
  const contextCalls = () =>
    ctx.fetchSpy.mock.calls.filter(([url]) => String(url).endsWith("/personal-assist/context"));
  const beforeContextCount = contextCalls().length;
  await waitFor(() => expect(contextCalls().length).toBeGreaterThanOrEqual(beforeContextCount));

  ctx.handlers.context = () => Response.json(owner);
  await act(async () => {
    heldContext.resolve(Response.json(owner));
  });

  const restoredStyleField = await screen.findByRole("textbox", {
    name: "Write a sample reply without private information",
  });
  expect(restoredStyleField).toHaveProperty("value", "");
  expect(await screen.findByRole("button", { name: "Start a reply draft" })).toBeTruthy();
  expect(screen.queryByRole("textbox", { name: "Personal reply draft" })).toBeNull();
});

it("ignores stale pre-event snapshot that resolves after personal_assist.capability_changed", async () => {
  const ctx = await openActiveDraftWithPendingApply();
  const staleProjection = Promise.withResolvers<Snapshot>();
  const postEventRefetch = Promise.withResolvers<Snapshot>();
  let calls = 0;
  ctx.setSnapshotImpl(() => {
    calls += 1;
    return calls === 1 ? staleProjection.promise : postEventRefetch.promise;
  });

  act(() => {
    ctx.push({ type: "resync", reason: "projection_updated", seq: ctx.baseSnapshot.seq });
  });
  await waitFor(() => expect(calls).toBe(1));

  act(() => {
    ctx.push(noticeFrame("personal_assist.capability_changed"));
  });
  expectNoPersonalUi();
  await waitFor(() => expect(calls).toBe(2));

  await act(async () => {
    staleProjection.resolve(withReplyStyleCapability(ctx.baseSnapshot, true));
  });
  expectNoPersonalUi();

  await act(async () => {
    postEventRefetch.resolve(withReplyStyleCapability(ctx.baseSnapshot, false));
  });
  expectNoPersonalUi();
});

it("discards immediately on personal_assist.access_revoked and stays blocked when context returns 403", async () => {
  const ctx = await openActiveDraftWithPendingApply();
  ctx.handlers.context = () => Response.json({}, { status: 403 });
  const heldRefetch = Promise.withResolvers<Snapshot>();
  ctx.setSnapshotImpl(() => heldRefetch.promise);

  act(() => {
    ctx.push(noticeFrame("personal_assist.access_revoked"));
  });
  expectNoPersonalUi();

  await act(async () => {
    ctx.pendingApply.resolve(Response.json({ requestId, styledDraft: styledBody }));
  });
  expectNoPersonalUi();

  await act(async () => {
    heldRefetch.resolve(withReplyStyleCapability(ctx.baseSnapshot, true));
  });
  await waitFor(() =>
    expect(
      ctx.fetchSpy.mock.calls.some(([url]) => String(url).endsWith("/personal-assist/context")),
    ).toBe(true),
  );
  await act(async () => {});
  expectNoPersonalUi();
});

it("discards immediately and refetches snapshot on HTTP 503 from /api/personal-assist/**", async () => {
  const ctx = await setupRealtimeUi({
    createDraft: () =>
      Response.json(
        {
          error: {
            code: "capability_unavailable",
            capability: "personal_assist.reply_style",
            reason: "disabled",
          },
        },
        { status: 503 },
      ),
  });
  await screen.findByRole("textbox", { name: "Write a sample reply without private information" });
  fireEvent.click(await screen.findByRole("button", { name: "Start a reply draft" }));
  fireEvent.change(screen.getByRole("textbox", { name: "Describe the reply you need" }), {
    target: { value: draftInput },
  });

  const heldRefetch = Promise.withResolvers<Snapshot>();
  ctx.setSnapshotImpl(() => heldRefetch.promise);
  const snapshotsBefore = ctx.getSnapshotSpy.mock.calls.length;

  fireEvent.click(screen.getByRole("button", { name: "Create draft" }));

  await waitFor(() => expect(ctx.getSnapshotSpy.mock.calls.length).toBe(snapshotsBefore + 1));
  expectNoPersonalUi();

  const callsBeforeSettle = ctx.personalCalls().length;
  await act(async () => {
    heldRefetch.resolve(withReplyStyleCapability(ctx.baseSnapshot, false));
  });
  expectNoPersonalUi();
  expect(ctx.personalCalls().length).toBe(callsBeforeSettle);
});

it("discards on WS disconnect and keeps blocked across reconnect until snapshot confirms available and context re-verifies", async () => {
  const ctx = await openActiveDraftWithPendingApply();
  const heldReconnectSnapshot = Promise.withResolvers<Snapshot>();
  ctx.setSnapshotImpl(() => heldReconnectSnapshot.promise);

  act(() => {
    ctx.emitConnection("closed");
  });
  expectNoPersonalUi();

  const snapshotsBefore = ctx.getSnapshotSpy.mock.calls.length;
  act(() => {
    ctx.emitConnection("open");
  });
  expect(ctx.getSnapshotSpy.mock.calls.length).toBe(snapshotsBefore + 1);
  expectNoPersonalUi();

  await act(async () => {
    heldReconnectSnapshot.resolve(withReplyStyleCapability(ctx.baseSnapshot, false));
  });
  expectNoPersonalUi();
});

it("discards immediately on auth failure", async () => {
  const ctx = await openActiveDraftWithPendingApply();
  const applyCall = ctx.fetchSpy.mock.calls.find(([url]) => String(url).endsWith("/apply-style"));

  act(() => {
    useConnectionStore.getState().setAuth("unauthorized");
  });
  expectNoPersonalUi();
  expect(applyCall?.[1]?.signal?.aborted).toBe(true);

  await act(async () => {
    ctx.pendingApply.resolve(Response.json({ requestId, styledDraft: styledBody }));
  });
  expectNoPersonalUi();
});

it("discards immediately on account switch and drops late response", async () => {
  const ctx = await openActiveDraftWithPendingApply();
  const applyCall = ctx.fetchSpy.mock.calls.find(([url]) => String(url).endsWith("/apply-style"));
  const nextContext = Promise.withResolvers<Response>();
  ctx.handlers.context = () => nextContext.promise;

  act(() => {
    useConnectionStore.getState().setAccountScope("account-2");
  });
  expectNoPersonalUi();
  expect(applyCall?.[1]?.signal?.aborted).toBe(true);

  await act(async () => {
    ctx.pendingApply.resolve(Response.json({ requestId, styledDraft: styledBody }));
  });
  expectNoPersonalUi();

  await act(async () => {
    nextContext.resolve(Response.json({}, { status: 403 }));
  });
  expectNoPersonalUi();
});

it("permanently ends standalone PersonalDraftEditor across capability_changed even when capability returns available", async () => {
  const { snapshot: baseSnapshot, client, push } = await liveClient();
  client.getSnapshot = async () => withReplyStyleCapability(baseSnapshot, true);
  vi.spyOn(globalThis, "fetch").mockImplementation(async (url) => {
    if (String(url).endsWith("/personal-assist/context")) return Response.json(owner);
    if (String(url).includes("/personal-assist/style?"))
      return Response.json({ accountId: owner.accountId, styleActive: false, examples: [] });
    return Response.json({ requestId, styledDraft: styledBody });
  });

  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  stopRealtime = startRealtime(client, queryClient);

  render(
    <QueryClientProvider client={queryClient}>
      <ClientProvider client={client}>
        <PersonalDraftEditor draft={{ requestId, draft: draftBody }} owner={owner} />
      </ClientProvider>
    </QueryClientProvider>,
  );

  await screen.findByRole("textbox", { name: "Personal reply draft" });

  await act(async () => {
    push(noticeFrame("personal_assist.capability_changed"));
  });

  expect(screen.queryByRole("textbox", { name: "Personal reply draft" })).toBeNull();
  expect(screen.getByRole("status").textContent).toContain("cleared");
});

it("erases closed draft state and clears listeners on end", () => {
  const initial = openDraftState({ requestId, draft: draftBody }, owner);
  const edited = reduceDraft(initial, { type: "edit", at: initial.version, body: "local edit" });
  expect(edited.phase).toBe("closed");

  const store = createDraftStore(edited);
  const listener = vi.fn();
  store.subscribe(listener);
  store.dispatch({ type: "end" });
  expect(listener).toHaveBeenCalledTimes(1);
  expect(store.read()).toMatchObject({ body: "", original: null, run: null, phase: "ended" });

  store.dispatch({ type: "edit", at: store.read().version, body: "late" });
  expect(listener).toHaveBeenCalledTimes(1);
  expect(store.read().body).toBe("");
});

it("delivers verbatim personal_assist WS events through RealtimeSocket without advancing subscribe seq", () => {
  const sent: string[] = [];
  const socketRef: {
    current: {
      readyState: number;
      onopen?: () => void;
      onmessage?: (event: { data: string }) => void;
      onclose?: (event: { code: number; reason: string }) => void;
      send: (data: string) => void;
      close: () => void;
    } | null;
  } = { current: null };

  class FakeWebSocket {
    static readonly OPEN = 1;
    readyState = 1;
    onopen?: () => void;
    onmessage?: (event: { data: string }) => void;
    onclose?: (event: { code: number; reason: string }) => void;
    constructor() {
      socketRef.current = this;
    }
    send(data: string) {
      sent.push(data);
    }
    close() {
      this.readyState = 3;
    }
  }

  vi.stubGlobal("WebSocket", FakeWebSocket);
  const socket = new RealtimeSocket("ws://127.0.0.1/ws");
  const received: unknown[] = [];
  const unsubscribe = socket.subscribe(5, (msg) => received.push(msg));
  try {
    socketRef.current?.onopen?.();
    socketRef.current?.onmessage?.({
      data: JSON.stringify({
        type: "events",
        events: [
          {
            seq: 0,
            type: "personal_assist.capability_changed",
            payload: {},
            sessionId: null,
            ts: 1766000000000,
          },
          {
            seq: 99,
            type: "personal_assist.access_revoked",
            payload: {},
            sessionId: null,
            ts: 1766000000001,
          },
        ],
      }),
    });
    expect(received).toHaveLength(1);
    expect(received[0]).toMatchObject({
      type: "events",
      events: [
        { seq: 0, type: "personal_assist.capability_changed", payload: {}, sessionId: null },
        { seq: 99, type: "personal_assist.access_revoked", payload: {}, sessionId: null },
      ],
    });
    socketRef.current?.onopen?.();
    expect(JSON.parse(sent.at(-1) ?? "{}")).toMatchObject({ type: "subscribe", fromSeq: 5 });
  } finally {
    unsubscribe();
  }
});

it.each([401, 403])(
  "discards saved examples, unsaved input, and aborts sibling example requests on HTTP %i from draft apply without looping",
  async (status) => {
    const pendingAdd = Promise.withResolvers<Response>();
    const ctx = await setupRealtimeUi({
      applyStyle: () => Response.json({ error: { code: "owner_required" } }, { status }),
    });
    ctx.handlers.addExample = () => pendingAdd.promise;

    const styleField = await screen.findByRole("textbox", {
      name: "Write a sample reply without private information",
    });
    fireEvent.change(styleField, { target: { value: "unsaved example input" } });
    fireEvent.click(await screen.findByRole("button", { name: "Start a reply draft" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Describe the reply you need" }), {
      target: { value: draftInput },
    });
    fireEvent.click(screen.getByRole("button", { name: "Create draft" }));
    await screen.findByRole("textbox", { name: "Personal reply draft" });

    fireEvent.click(screen.getByRole("button", { name: "Save example" }));
    await waitFor(() =>
      expect(ctx.fetchSpy.mock.calls.some(([url]) => String(url).endsWith("/style/examples"))).toBe(
        true,
      ),
    );
    const siblingAddCall = ctx.fetchSpy.mock.calls.find(([url]) =>
      String(url).endsWith("/style/examples"),
    );

    ctx.handlers.context = () => Response.json({}, { status });
    const contextCallsBefore = ctx.fetchSpy.mock.calls.filter(([url]) =>
      String(url).endsWith("/personal-assist/context"),
    ).length;

    fireEvent.click(screen.getByRole("button", { name: "Apply once" }));

    await waitFor(() => expectNoPersonalUi());
    expect(siblingAddCall?.[1]?.signal?.aborted).toBe(true);

    await act(async () => {
      pendingAdd.resolve(Response.json({ example }, { status: 201 }));
      await new Promise((resolve) => setTimeout(resolve, 30));
    });
    expectNoPersonalUi();
    const contextCallsAfter = ctx.fetchSpy.mock.calls.filter(([url]) =>
      String(url).endsWith("/personal-assist/context"),
    ).length;
    expect(contextCallsAfter - contextCallsBefore).toBeLessThanOrEqual(1);
  },
);

it("bounds snapshot and context requests without looping when snapshot stays available while context returns HTTP 503", async () => {
  const ctx = await setupRealtimeUi({ initialAvailable: true });
  await screen.findByRole("textbox", {
    name: "Write a sample reply without private information",
  });

  ctx.handlers.context = () =>
    Response.json(
      {
        error: {
          code: "capability_unavailable",
          capability: "personal_assist.reply_style",
          reason: "disabled",
        },
      },
      { status: 503 },
    );

  const snapshotsBefore = ctx.getSnapshotSpy.mock.calls.length;
  const contextsBefore = ctx.fetchSpy.mock.calls.filter(([url]) =>
    String(url).endsWith("/personal-assist/context"),
  ).length;

  act(() => {
    ctx.push(noticeFrame("personal_assist.capability_changed"));
  });

  await waitFor(() =>
    expect(
      ctx.fetchSpy.mock.calls.filter(([url]) => String(url).endsWith("/personal-assist/context"))
        .length,
    ).toBe(contextsBefore + 1),
  );
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 50));
  });

  expectNoPersonalUi();
  expect(ctx.getSnapshotSpy.mock.calls.length).toBe(snapshotsBefore + 1);
  expect(
    ctx.fetchSpy.mock.calls.filter(([url]) => String(url).endsWith("/personal-assist/context"))
      .length,
  ).toBe(contextsBefore + 1);

  ctx.handlers.context = () => Response.json(owner);
  act(() => {
    ctx.push(noticeFrame("personal_assist.capability_changed"));
  });
  await screen.findByRole("textbox", {
    name: "Write a sample reply without private information",
  });
});

it("bounds snapshot and context requests without looping on initial load when snapshot is available and context returns HTTP 503", async () => {
  const ctx = await setupRealtimeUi({ initialAvailable: true });
  ctx.handlers.context = () =>
    Response.json(
      {
        error: {
          code: "capability_unavailable",
          capability: "personal_assist.reply_style",
          reason: "disabled",
        },
      },
      { status: 503 },
    );

  await waitFor(() =>
    expect(
      ctx.fetchSpy.mock.calls.filter(([url]) => String(url).endsWith("/personal-assist/context"))
        .length,
    ).toBeGreaterThanOrEqual(1),
  );
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 60));
  });

  expectNoPersonalUi();
  expect(ctx.getSnapshotSpy.mock.calls.length).toBeLessThanOrEqual(2);
  expect(
    ctx.fetchSpy.mock.calls.filter(([url]) => String(url).endsWith("/personal-assist/context"))
      .length,
  ).toBeLessThanOrEqual(2);
});

it("triggers a final revalidation when personal_assist.capability_changed overlaps server_restarted", async () => {
  const ctx = await openActiveDraftWithPendingApply();
  const restartSnapshot = Promise.withResolvers<Snapshot>();
  const postRestartSnapshot = Promise.withResolvers<Snapshot>();
  let snapshotCalls = 0;
  ctx.setSnapshotImpl(() => {
    snapshotCalls += 1;
    return snapshotCalls === 1 ? restartSnapshot.promise : postRestartSnapshot.promise;
  });

  act(() => {
    ctx.push({ type: "resync", reason: "server_restarted", seq: 1 });
  });
  await waitFor(() => expect(snapshotCalls).toBe(1));
  expectNoPersonalUi();

  act(() => {
    ctx.push(noticeFrame("personal_assist.capability_changed"));
  });
  expect(snapshotCalls).toBe(1);

  await act(async () => {
    restartSnapshot.resolve(withReplyStyleCapability(ctx.baseSnapshot, true));
  });
  await waitFor(() => expect(snapshotCalls).toBe(2));
  expectNoPersonalUi();

  await act(async () => {
    postRestartSnapshot.resolve(withReplyStyleCapability(ctx.baseSnapshot, true));
  });
  await screen.findByRole("textbox", {
    name: "Write a sample reply without private information",
  });
});

it("recovers after context 403 on Settings re-entry without WS notice or reconnect, while staying loop-free on screen", async () => {
  const ctx = await setupRealtimeUi({ initialAvailable: true });
  ctx.handlers.context = () => Response.json({}, { status: 403 });

  await waitFor(() =>
    expect(
      ctx.fetchSpy.mock.calls.filter(([url]) => String(url).endsWith("/personal-assist/context"))
        .length,
    ).toBe(1),
  );
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 50));
  });
  expectNoPersonalUi();
  expect(
    ctx.fetchSpy.mock.calls.filter(([url]) => String(url).endsWith("/personal-assist/context"))
      .length,
  ).toBe(1);

  ctx.handlers.context = () => Response.json(owner);
  ctx.rerender(
    <QueryClientProvider client={ctx.queryClient}>
      <ClientProvider client={ctx.client}>
        <div />
      </ClientProvider>
    </QueryClientProvider>,
  );
  ctx.rerender(
    <QueryClientProvider client={ctx.queryClient}>
      <ClientProvider client={ctx.client}>
        <ResponseStyleSettingsSection />
      </ClientProvider>
    </QueryClientProvider>,
  );

  await screen.findByRole("textbox", {
    name: "Write a sample reply without private information",
  });
});

it("recovers after context 403 on tab visibility return without WS notice or reconnect, but stays blocked while disconnected or after 503", async () => {
  const ctx = await setupRealtimeUi({ initialAvailable: true });
  ctx.handlers.context = () => Response.json({}, { status: 403 });

  await waitFor(() =>
    expect(
      ctx.fetchSpy.mock.calls.filter(([url]) => String(url).endsWith("/personal-assist/context"))
        .length,
    ).toBe(1),
  );
  expectNoPersonalUi();

  ctx.handlers.context = () => Response.json(owner);
  const hiddenSpy = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  act(() => {
    document.dispatchEvent(new Event("visibilitychange"));
  });
  hiddenSpy.mockReturnValue(false);
  act(() => {
    document.dispatchEvent(new Event("visibilitychange"));
  });

  await screen.findByRole("textbox", {
    name: "Write a sample reply without private information",
  });

  act(() => {
    ctx.emitConnection("closed");
  });
  expectNoPersonalUi();
  const contextCountWhileDisconnected = ctx.fetchSpy.mock.calls.filter(([url]) =>
    String(url).endsWith("/personal-assist/context"),
  ).length;
  hiddenSpy.mockReturnValue(true);
  act(() => {
    document.dispatchEvent(new Event("visibilitychange"));
  });
  hiddenSpy.mockReturnValue(false);
  act(() => {
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 40));
  });
  expectNoPersonalUi();
  expect(
    ctx.fetchSpy.mock.calls.filter(([url]) => String(url).endsWith("/personal-assist/context"))
      .length,
  ).toBe(contextCountWhileDisconnected);

  ctx.handlers.context = () => Response.json({}, { status: 503 });
  act(() => {
    ctx.emitConnection("open");
  });
  await waitFor(() =>
    expect(
      ctx.fetchSpy.mock.calls.filter(([url]) => String(url).endsWith("/personal-assist/context"))
        .length,
    ).toBe(contextCountWhileDisconnected + 1),
  );
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 40));
  });
  expectNoPersonalUi();
  const contextCountAfter503 = ctx.fetchSpy.mock.calls.filter(([url]) =>
    String(url).endsWith("/personal-assist/context"),
  ).length;

  ctx.handlers.context = () => Response.json(owner);
  hiddenSpy.mockReturnValue(true);
  act(() => {
    document.dispatchEvent(new Event("visibilitychange"));
  });
  hiddenSpy.mockReturnValue(false);
  act(() => {
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 40));
  });
  expectNoPersonalUi();
  expect(
    ctx.fetchSpy.mock.calls.filter(([url]) => String(url).endsWith("/personal-assist/context"))
      .length,
  ).toBe(contextCountAfter503);
});

it("triggers a final revalidation when a duplicate server_restarted overlaps recoverRestart", async () => {
  const ctx = await openActiveDraftWithPendingApply();
  const restartSnapshot = Promise.withResolvers<Snapshot>();
  const postRestartSnapshot = Promise.withResolvers<Snapshot>();
  let snapshotCalls = 0;
  ctx.setSnapshotImpl(() => {
    snapshotCalls += 1;
    return snapshotCalls === 1 ? restartSnapshot.promise : postRestartSnapshot.promise;
  });

  act(() => {
    ctx.push({ type: "resync", reason: "server_restarted", seq: 1 });
  });
  await waitFor(() => expect(snapshotCalls).toBe(1));
  expectNoPersonalUi();

  act(() => {
    ctx.push({ type: "resync", reason: "server_restarted", seq: 1 });
  });
  expect(snapshotCalls).toBe(1);

  await act(async () => {
    restartSnapshot.resolve(withReplyStyleCapability(ctx.baseSnapshot, true));
  });
  await waitFor(() => expect(snapshotCalls).toBe(2));
  expectNoPersonalUi();

  await act(async () => {
    postRestartSnapshot.resolve(withReplyStyleCapability(ctx.baseSnapshot, true));
  });
  await screen.findByRole("textbox", {
    name: "Write a sample reply without private information",
  });
});
