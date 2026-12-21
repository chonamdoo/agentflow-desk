import type {
  EventEnvelope,
  SessionToolApprovalRecord,
  Snapshot,
  UiServerMessage,
} from "@codeden/contracts";
import { focusManager, QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, render, screen, waitFor } from "@testing-library/react";
import { type ReactElement, StrictMode } from "react";
import { Toaster, toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useAttention } from "@/components/shell/use-attention";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { toolApprovalInboxId } from "@/lib/attention/blocking";
import { chime } from "@/lib/attention/chime";
import { platform } from "@/lib/platform";
import { startRealtime } from "@/lib/realtime";
import { type DraftScope, useConnectionStore } from "@/stores/connection";
import { snapshot } from "./attention-fixtures";
import { renderWithClient } from "./utils";

const APPROVAL_TS = "2026-11-08T10:00:00.000Z";
const APPROVAL_EXPIRES_TS = "2026-11-08T10:05:00.000Z";
const VALID_ACTION_HASH = "a".repeat(64);
const BADGED_FAVICON_URL = "data:image/png;base64,QkFER0U=";
const APP_QUERY_STALE_TIME_MS = 10_000;

const INITIAL_CONNECTION_STATE = {
  socket: "connecting" as const,
  auth: "unknown" as const,
  seq: 0,
  runner: null,
  runners: [],
  disconnected: false,
  disconnectedAt: null,
  lastHealthyAt: null,
  missedHeartbeats: 0,
  hostMode: "normal" as const,
  hostCanResume: false,
  headlessHost: false,
  hostInstanceId: null,
  draftScope: null,
  checkingDrafts: false,
  accountScope: null,
  viewOnly: false,
  viewOnlyPeriod: 0,
  connectionPeriod: 0,
};

class FakeImage {
  onload: (() => void) | null = null;
  onerror: (() => void) | null = null;

  set src(value: string) {
    if (value) {
      queueMicrotask(() => this.onload?.());
    }
  }
}

interface DeferredResponse {
  readonly promise: Promise<Response>;
  readonly settled: Promise<void>;
  resolveJson(body: unknown): void;
}

function createDeferredResponse(signal?: AbortSignal | null): DeferredResponse {
  let resolveFetch: ((res: Response) => void) | null = null;
  let markSettled: (() => void) | null = null;
  let settledDone = false;
  let resolved = false;
  const finishSettled = () => {
    if (settledDone) return;
    settledDone = true;
    markSettled?.();
  };
  const settled = new Promise<void>((resolve) => {
    markSettled = resolve;
  });
  const promise = new Promise<Response>((resolve, reject) => {
    if (signal?.aborted) {
      finishSettled();
      reject(signal.reason ?? new DOMException("Aborted", "AbortError"));
      return;
    }
    const onAbort = () => {
      finishSettled();
      reject(signal?.reason ?? new DOMException("Aborted", "AbortError"));
    };
    signal?.addEventListener("abort", onAbort, { once: true });
    resolveFetch = (res) => {
      signal?.removeEventListener("abort", onAbort);
      resolve(res);
    };
  });
  return {
    promise,
    settled,
    resolveJson(body: unknown) {
      if (resolved) return;
      resolved = true;
      if (signal?.aborted) {
        finishSettled();
        return;
      }
      const response = Response.json(body);
      const readText = response.text.bind(response);
      response.text = async () => {
        const text = await readText();
        finishSettled();
        return text;
      };
      resolveFetch?.(response);
    },
  };
}

function requestUrl(input: RequestInfo | URL): string {
  if (typeof input === "string") return input;
  if (input instanceof URL) return input.toString();
  return input.url;
}

function createPendingApprovalsTransport() {
  const requestsByScope = new Map<string, DeferredResponse[]>();
  const resolvedBodyByScope = new Map<string, SessionToolApprovalRecord[]>();
  const allRequests: Array<{ scope: string; deferred: DeferredResponse }> = [];

  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = requestUrl(input);
    const method = (init?.method ?? "GET").toUpperCase();
    if (method !== "GET" || !url.endsWith("/api/tool-approvals?status=pending")) {
      throw new Error(`Unexpected fetch request: ${method} ${url}`);
    }
    const state = useConnectionStore.getState();
    const scope = state.draftScope?.accountScope ?? state.accountScope ?? "";
    const deferred = createDeferredResponse(init?.signal);
    const list = requestsByScope.get(scope) ?? [];
    list.push(deferred);
    requestsByScope.set(scope, list);
    allRequests.push({ scope, deferred });
    const immediate = resolvedBodyByScope.get(scope);
    if (immediate !== undefined) {
      deferred.resolveJson({ approvals: immediate });
    }
    return deferred.promise;
  });

  vi.stubGlobal("fetch", fetchMock);

  return {
    allRequests,
    requestsFor(scope: string): DeferredResponse[] {
      return requestsByScope.get(scope) ?? [];
    },
    resolveScope(scope: string, approvals: SessionToolApprovalRecord[]) {
      resolvedBodyByScope.set(scope, approvals);
      for (const req of requestsByScope.get(scope) ?? []) {
        req.resolveJson({ approvals });
      }
    },
    holdScope(scope: string) {
      resolvedBodyByScope.delete(scope);
    },
  };
}

function createRealtimeFixture(initialSnap: Snapshot) {
  let pushMessage: ((msg: UiServerMessage) => void) | null = null;
  let markSubscribed: (() => void) | null = null;
  const subscribedReady = new Promise<void>((resolve) => {
    markSubscribed = resolve;
  });
  const client = {
    kind: "mock",
    getSnapshot: async () => initialSnap,
    subscribe: (_fromSeq: number, onMessage: (msg: UiServerMessage) => void) => {
      pushMessage = onMessage;
      markSubscribed?.();
      return () => {
        pushMessage = null;
      };
    },
    onConnectionChange: () => () => {},
  } as unknown as CodeDenClient;
  return {
    client,
    subscribedReady,
    push(msg: UiServerMessage) {
      if (!pushMessage) {
        throw new Error("realtime listener not subscribed");
      }
      pushMessage(msg);
    },
  };
}

function toolApprovalRecord(
  approvalId: string,
  over: Partial<SessionToolApprovalRecord> = {},
): SessionToolApprovalRecord {
  return {
    approvalId,
    sessionId: "s-acct-a",
    turnId: "turn-1",
    provider: "claude",
    requestId: `req-${approvalId}`,
    toolName: "Bash",
    toolInput: { command: "echo check" },
    riskLevel: "high",
    mobileApprovable: true,
    actionHash: VALID_ACTION_HASH,
    status: "pending",
    createdAt: APPROVAL_TS,
    expiresAt: APPROVAL_EXPIRES_TS,
    ...over,
  };
}

function approvalRequested(seq: number, rec: SessionToolApprovalRecord): EventEnvelope {
  return {
    seq,
    sessionId: rec.sessionId,
    ts: APPROVAL_TS,
    type: "session.tool_approval.requested",
    payload: {
      approvalId: rec.approvalId,
      sessionId: rec.sessionId,
      turnId: rec.turnId,
      provider: rec.provider,
      requestId: rec.requestId,
      toolName: rec.toolName,
      toolInput: rec.toolInput,
      riskLevel: rec.riskLevel,
      mobileApprovable: rec.mobileApprovable,
      actionHash: rec.actionHash,
      status: rec.status,
      createdAt: rec.createdAt,
      expiresAt: rec.expiresAt,
    },
  };
}

async function flushMicrotasks(): Promise<void> {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
}

function faviconLink(): HTMLLinkElement {
  const el = document.querySelector<HTMLLinkElement>('link[rel="icon"]');
  if (!el) {
    throw new Error("expected favicon link element");
  }
  return el;
}

function expectTitleCount(count: number): void {
  if (count === 0) {
    expect(document.title.startsWith("(")).toBe(false);
    return;
  }
  expect(document.title).toMatch(new RegExp(`^\\(${count}\\)(?:\\s|$)`));
}

function draftScopeFor(accountScope: string): DraftScope {
  return {
    origin: "http://localhost:4317",
    hostEnvironmentId: "env-1",
    accountScope,
    deviceId: null,
  };
}

type PendingApprovalsTransport = ReturnType<typeof createPendingApprovalsTransport>;
type RealtimeFixture = ReturnType<typeof createRealtimeFixture>;

interface AccountSwitchScenario {
  readonly prefix: string;
  readonly liveToolName: string;
  readonly initialConnection: Partial<ReturnType<typeof useConnectionStore.getState>>;
  transitionToB(ctx: {
    readonly transport: PendingApprovalsTransport;
    readonly realtime: RealtimeFixture;
    expectClearedCues(): Promise<void>;
    expectChimeCalls(count: number): void;
  }): Promise<void> | void;
  verifyAfterSwitch?(): void;
}

async function runAccountSwitchScenario(scenario: AccountSwitchScenario): Promise<void> {
  const setBadgeSpy = vi.spyOn(platform, "setBadge");
  const notifySpy = vi.spyOn(platform, "notify");
  const chimeSpy = vi.spyOn(chime, "play");
  const transport = createPendingApprovalsTransport();
  const realtime = createRealtimeFixture(snapshot(10, []));
  const expectClearedCues = async () => {
    await waitFor(() => expect(screen.queryByTestId("attention-toast")).toBeNull());
    expect(setBadgeSpy).toHaveBeenLastCalledWith(0);
    expectTitleCount(0);
    expect(faviconLink().dataset.attention).toBeUndefined();
  };
  const expectChimeCalls = (count: number) => {
    expect(chimeSpy).toHaveBeenCalledTimes(count);
  };

  const seedApprovalA = toolApprovalRecord(`apr-${scenario.prefix}-a-seed`, {
    sessionId: `s-${scenario.prefix}-a-1`,
  });
  const liveApprovalA = toolApprovalRecord(`apr-${scenario.prefix}-a-live`, {
    sessionId: `s-${scenario.prefix}-a-2`,
    toolName: scenario.liveToolName,
  });
  const staleApprovalA = toolApprovalRecord(`apr-${scenario.prefix}-a-stale`, {
    sessionId: `s-${scenario.prefix}-a-3`,
  });
  const pendingApprovalB = toolApprovalRecord(`apr-${scenario.prefix}-b-pending`, {
    sessionId: `s-${scenario.prefix}-b-1`,
  });

  transport.resolveScope("acct-a", [seedApprovalA]);
  useConnectionStore.setState({
    ...INITIAL_CONNECTION_STATE,
    socket: "connecting",
    auth: "ok",
    hostInstanceId: "host-1",
    ...scenario.initialConnection,
  });

  const { queryClient, unmount } = renderWithClient(<AttentionHarness />, realtime.client, {
    withRouter: true,
  });
  const stopRealtime = startRealtime(realtime.client, queryClient);

  try {
    await screen.findByTestId("attention-mounted");
    await realtime.subscribedReady;
    await waitFor(() => expect(transport.requestsFor("acct-a")).toHaveLength(1));
    await waitFor(() => expect(setBadgeSpy).toHaveBeenLastCalledWith(1));
    await waitFor(() => expect(faviconLink().dataset.attention).toBe("waiting"));
    expectTitleCount(1);
    expect(screen.queryByTestId("attention-toast")).toBeNull();
    expect(chimeSpy).not.toHaveBeenCalled();

    transport.holdScope("acct-a");
    act(() => {
      realtime.push({
        type: "events",
        events: [approvalRequested(11, liveApprovalA)],
      });
    });

    const toastEl = await screen.findByTestId("attention-toast");
    expect(toastEl.dataset.itemId).toBe(toolApprovalInboxId(liveApprovalA.approvalId));
    await waitFor(() => expect(transport.requestsFor("acct-a")).toHaveLength(2));
    expect(setBadgeSpy).toHaveBeenLastCalledWith(2);
    expectTitleCount(2);
    expect(faviconLink().dataset.attention).toBe("waiting");
    expect(chimeSpy).toHaveBeenCalledTimes(1);

    const slowAcctAFetch = transport.requestsFor("acct-a")[1];
    if (!slowAcctAFetch) {
      throw new Error("expected slow acct-a fetch");
    }

    await scenario.transitionToB({
      transport,
      realtime,
      expectClearedCues,
      expectChimeCalls,
    });

    await expectClearedCues();
    await waitFor(() => expect(transport.requestsFor("acct-b")[0]).toBeDefined());

    const firstAcctBFetch = transport.requestsFor("acct-b")[0];
    if (!firstAcctBFetch) {
      throw new Error("expected first acct-b fetch");
    }

    await act(async () => {
      slowAcctAFetch.resolveJson({
        approvals: [seedApprovalA, liveApprovalA, staleApprovalA],
      });
      await slowAcctAFetch.settled;
      await flushMicrotasks();
    });

    expect(setBadgeSpy).toHaveBeenLastCalledWith(0);
    expectTitleCount(0);
    expect(faviconLink().dataset.attention).toBeUndefined();
    expect(screen.queryByTestId("attention-toast")).toBeNull();
    expect(chimeSpy).toHaveBeenCalledTimes(1);
    expect(transport.requestsFor("acct-b")).toHaveLength(1);

    await act(async () => {
      firstAcctBFetch.resolveJson({ approvals: [pendingApprovalB] });
      await firstAcctBFetch.settled;
      await flushMicrotasks();
    });

    expect(transport.requestsFor("acct-b")).toHaveLength(1);
    await waitFor(() => expect(setBadgeSpy).toHaveBeenLastCalledWith(1));
    await waitFor(() => expect(faviconLink().dataset.attention).toBe("waiting"));
    expectTitleCount(1);
    expect(screen.queryByTestId("attention-toast")).toBeNull();
    expect(chimeSpy).toHaveBeenCalledTimes(1);
    expect(notifySpy).not.toHaveBeenCalled();
    scenario.verifyAfterSwitch?.();
  } finally {
    stopRealtime();
    unmount();
    queryClient.clear();
  }
}

function AttentionHarness() {
  useAttention();
  return (
    <>
      <div data-testid="attention-mounted" />
      <Toaster />
    </>
  );
}

function AppQueryAttentionHarness({ onSiblingFetch }: { onSiblingFetch: () => void }) {
  useAttention();
  useQuery({
    queryKey: ["attention-sibling-stale-isolation"],
    queryFn: async () => {
      onSiblingFetch();
      return "ok";
    },
  });
  return (
    <>
      <div data-testid="attention-mounted" />
      <Toaster />
    </>
  );
}

function renderWithAppQueryClient(ui: ReactElement, client: CodeDenClient) {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: {
        staleTime: APP_QUERY_STALE_TIME_MS,
        refetchOnWindowFocus: false,
        retry: false,
      },
      mutations: {
        networkMode: "always",
        retry: false,
      },
    },
  });
  const result = render(
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider>
          <RouterProvider
            router={createRouter({
              routeTree: createRootRoute({ component: () => ui }),
              history: createMemoryHistory({ initialEntries: ["/"] }),
            })}
          />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
  return { ...result, queryClient };
}

describe("useAttention account scope and auth transitions", () => {
  let initialTitle = "";
  let hadTitleElement = false;
  let insertedFavicon: HTMLLinkElement | null = null;
  let savedFavicon: {
    el: HTMLLinkElement;
    href: string | null;
    type: string | null;
    attention: string | undefined;
  } | null = null;

  beforeEach(() => {
    hadTitleElement = document.head.querySelector("title") !== null;
    initialTitle = document.title;
    useConnectionStore.setState(INITIAL_CONNECTION_STATE);
    const existingIcon = document.head.querySelector<HTMLLinkElement>('link[rel~="icon"]');
    if (existingIcon) {
      savedFavicon = {
        el: existingIcon,
        href: existingIcon.getAttribute("href"),
        type: existingIcon.getAttribute("type"),
        attention: existingIcon.dataset.attention,
      };
      existingIcon.setAttribute("href", "/favicon.svg");
      existingIcon.setAttribute("type", "image/svg+xml");
      delete existingIcon.dataset.attention;
    } else {
      const icon = document.createElement("link");
      icon.rel = "icon";
      icon.type = "image/svg+xml";
      icon.href = "/favicon.svg";
      document.head.appendChild(icon);
      insertedFavicon = icon;
    }
    vi.stubGlobal("Image", FakeImage);
    const ctx2d = {
      clearRect: vi.fn(),
      drawImage: vi.fn(),
      beginPath: vi.fn(),
      arc: vi.fn(),
      fill: vi.fn(),
      fillStyle: "",
    };
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(
      () => ctx2d as unknown as CanvasRenderingContext2D,
    );
    vi.spyOn(HTMLCanvasElement.prototype, "toDataURL").mockReturnValue(BADGED_FAVICON_URL);
  });

  afterEach(() => {
    act(() => toast.dismiss());
    focusManager.setFocused(undefined);
    useConnectionStore.setState(INITIAL_CONNECTION_STATE);
    if (insertedFavicon) {
      insertedFavicon.remove();
      insertedFavicon = null;
    } else if (savedFavicon) {
      if (savedFavicon.href === null) savedFavicon.el.removeAttribute("href");
      else savedFavicon.el.setAttribute("href", savedFavicon.href);
      if (savedFavicon.type === null) savedFavicon.el.removeAttribute("type");
      else savedFavicon.el.setAttribute("type", savedFavicon.type);
      if (savedFavicon.attention === undefined) delete savedFavicon.el.dataset.attention;
      else savedFavicon.el.dataset.attention = savedFavicon.attention;
      savedFavicon = null;
    }
    document.title = initialTitle;
    if (!hadTitleElement) {
      document.head.querySelector("title")?.remove();
    }
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("switches authorized account scope without dropping the first pending fetch", async () => {
    await runAccountSwitchScenario({
      prefix: "legacy",
      liveToolName: "Write",
      initialConnection: {
        accountScope: "acct-a",
      },
      transitionToB() {
        act(() => {
          useConnectionStore.getState().setAccountScope("acct-b");
        });
      },
    });
  });

  it("switches verified draftScope.accountScope across checkingDrafts cleanly", async () => {
    await runAccountSwitchScenario({
      prefix: "draft",
      liveToolName: "Write",
      initialConnection: {
        accountScope: null,
        draftScope: draftScopeFor("acct-a"),
        checkingDrafts: false,
      },
      async transitionToB({ expectClearedCues }) {
        await act(async () => {
          useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
          await flushMicrotasks();
        });
        await expectClearedCues();
        expect(useConnectionStore.getState().accountScope).toBeNull();
        expect(useConnectionStore.getState().auth).toBe("ok");

        act(() => {
          useConnectionStore.setState({
            draftScope: draftScopeFor("acct-b"),
            hostInstanceId: "host-1",
            checkingDrafts: false,
          });
        });
      },
      verifyAfterSwitch() {
        expect(useConnectionStore.getState().accountScope).toBeNull();
        expect(useConnectionStore.getState().auth).toBe("ok");
      },
    });
  });

  it("clears cues while unauthorized and silently seeds on re-authentication", async () => {
    const unauthorizedApproval = toolApprovalRecord("apr-unauth-live", { sessionId: "s-unauth" });
    await runAccountSwitchScenario({
      prefix: "auth",
      liveToolName: "Edit",
      initialConnection: {
        accountScope: "acct-a",
      },
      async transitionToB({ transport, realtime, expectClearedCues, expectChimeCalls }) {
        const requestCountBeforeUnauth = transport.allRequests.length;
        act(() => {
          useConnectionStore.getState().setAuth("unauthorized");
        });

        await expectClearedCues();

        await act(async () => {
          realtime.push({
            type: "events",
            events: [approvalRequested(12, unauthorizedApproval)],
          });
          await flushMicrotasks();
        });

        await expectClearedCues();
        expectChimeCalls(1);
        expect(transport.allRequests).toHaveLength(requestCountBeforeUnauth);

        act(() => {
          useConnectionStore.setState({ auth: "ok", accountScope: "acct-b" });
        });
      },
    });
  });

  it("refetches pending approvals on focusManager false-to-true transition without duplicate cues", async () => {
    const setBadgeSpy = vi.spyOn(platform, "setBadge");
    const notifySpy = vi.spyOn(platform, "notify");
    const chimeSpy = vi.spyOn(chime, "play");
    const transport = createPendingApprovalsTransport();
    const realtime = createRealtimeFixture(snapshot(10, []));

    const seedApproval = toolApprovalRecord("apr-focus-seed", { sessionId: "s-focus-1" });
    const missedApproval = toolApprovalRecord("apr-focus-missed", {
      sessionId: "s-focus-2",
      toolName: "Write",
    });

    transport.resolveScope("acct-a", [seedApproval]);
    useConnectionStore.setState({
      ...INITIAL_CONNECTION_STATE,
      socket: "connecting",
      auth: "ok",
      accountScope: "acct-a",
      hostInstanceId: "host-1",
    });

    const { queryClient, unmount } = renderWithClient(<AttentionHarness />, realtime.client, {
      withRouter: true,
    });
    const stopRealtime = startRealtime(realtime.client, queryClient);

    try {
      await screen.findByTestId("attention-mounted");
      await realtime.subscribedReady;
      await waitFor(() => expect(transport.allRequests).toHaveLength(1));
      await waitFor(() => expect(setBadgeSpy).toHaveBeenLastCalledWith(1));
      await waitFor(() => expect(faviconLink().dataset.attention).toBe("waiting"));
      expectTitleCount(1);
      expect(screen.queryByTestId("attention-toast")).toBeNull();
      expect(chimeSpy).not.toHaveBeenCalled();

      transport.holdScope("acct-a");
      act(() => {
        focusManager.setFocused(false);
        focusManager.setFocused(true);
      });

      await waitFor(() => expect(transport.allRequests).toHaveLength(2));
      expect(transport.requestsFor("acct-a")).toHaveLength(2);

      await act(async () => {
        transport.resolveScope("acct-a", [seedApproval, missedApproval]);
        await transport.requestsFor("acct-a")[1]?.settled;
        await flushMicrotasks();
      });

      const toastEl = await screen.findByTestId("attention-toast");
      expect(toastEl.dataset.itemId).toBe(toolApprovalInboxId(missedApproval.approvalId));
      expect(screen.getAllByTestId("attention-toast")).toHaveLength(1);
      await waitFor(() => expect(setBadgeSpy).toHaveBeenLastCalledWith(2));
      expectTitleCount(2);
      expect(faviconLink().dataset.attention).toBe("waiting");
      expect(chimeSpy).toHaveBeenCalledTimes(1);
      expect(notifySpy).not.toHaveBeenCalled();

      transport.holdScope("acct-a");
      act(() => {
        focusManager.setFocused(false);
        focusManager.setFocused(true);
      });

      await waitFor(() => expect(transport.allRequests).toHaveLength(3));
      expect(transport.requestsFor("acct-a")).toHaveLength(3);

      await act(async () => {
        transport.resolveScope("acct-a", [seedApproval, missedApproval]);
        await transport.requestsFor("acct-a")[2]?.settled;
        await flushMicrotasks();
      });

      expect(screen.getAllByTestId("attention-toast")).toHaveLength(1);
      expect(screen.getByTestId("attention-toast").dataset.itemId).toBe(
        toolApprovalInboxId(missedApproval.approvalId),
      );
      expect(setBadgeSpy).toHaveBeenLastCalledWith(2);
      expectTitleCount(2);
      expect(faviconLink().dataset.attention).toBe("waiting");
      expect(chimeSpy).toHaveBeenCalledTimes(1);
      expect(notifySpy).not.toHaveBeenCalled();
    } finally {
      stopRealtime();
      unmount();
      queryClient.clear();
    }
  });

  it("seeds initial verified scope under StrictMode with one fetch and one live cue", async () => {
    const setBadgeSpy = vi.spyOn(platform, "setBadge");
    const notifySpy = vi.spyOn(platform, "notify");
    const chimeSpy = vi.spyOn(chime, "play");
    const transport = createPendingApprovalsTransport();
    const realtime = createRealtimeFixture(snapshot(10, []));

    const seedApproval = toolApprovalRecord("apr-strict-seed", { sessionId: "s-strict-1" });
    const liveApproval = toolApprovalRecord("apr-strict-live", {
      sessionId: "s-strict-2",
      toolName: "Write",
    });

    useConnectionStore.setState({
      ...INITIAL_CONNECTION_STATE,
      socket: "connecting",
      auth: "ok",
      accountScope: null,
      draftScope: draftScopeFor("acct-a"),
      checkingDrafts: false,
      hostInstanceId: "host-1",
    });

    const { queryClient, unmount } = renderWithClient(
      <StrictMode>
        <AttentionHarness />
      </StrictMode>,
      realtime.client,
      { withRouter: true },
    );
    const stopRealtime = startRealtime(realtime.client, queryClient);

    try {
      await screen.findByTestId("attention-mounted");
      await realtime.subscribedReady;
      await waitFor(() => expect(transport.requestsFor("acct-a")).toHaveLength(1));
      expect(transport.allRequests).toHaveLength(1);

      const firstFetch = transport.requestsFor("acct-a")[0];
      if (!firstFetch) {
        throw new Error("expected initial acct-a fetch");
      }

      await act(async () => {
        firstFetch.resolveJson({ approvals: [seedApproval] });
        await firstFetch.settled;
        await flushMicrotasks();
      });

      expect(transport.allRequests).toHaveLength(1);
      expect(transport.requestsFor("acct-a")).toHaveLength(1);
      await waitFor(() => expect(setBadgeSpy).toHaveBeenLastCalledWith(1));
      await waitFor(() => expect(faviconLink().dataset.attention).toBe("waiting"));
      expectTitleCount(1);
      expect(screen.queryByTestId("attention-toast")).toBeNull();
      expect(chimeSpy).not.toHaveBeenCalled();
      expect(notifySpy).not.toHaveBeenCalled();

      act(() => {
        realtime.push({
          type: "events",
          events: [approvalRequested(11, liveApproval)],
        });
      });

      const toastEl = await screen.findByTestId("attention-toast");
      expect(toastEl.dataset.itemId).toBe(toolApprovalInboxId(liveApproval.approvalId));
      expect(screen.getAllByTestId("attention-toast")).toHaveLength(1);
      await waitFor(() => expect(transport.requestsFor("acct-a")).toHaveLength(2));
      expect(transport.allRequests).toHaveLength(2);
      expect(setBadgeSpy).toHaveBeenLastCalledWith(2);
      expectTitleCount(2);
      expect(faviconLink().dataset.attention).toBe("waiting");
      expect(chimeSpy).toHaveBeenCalledTimes(1);
      expect(notifySpy).not.toHaveBeenCalled();

      const secondFetch = transport.requestsFor("acct-a")[1];
      if (!secondFetch) {
        throw new Error("expected live refresh acct-a fetch");
      }

      await act(async () => {
        secondFetch.resolveJson({ approvals: [seedApproval, liveApproval] });
        await secondFetch.settled;
        await flushMicrotasks();
      });

      expect(transport.allRequests).toHaveLength(2);
      expect(transport.requestsFor("acct-a")).toHaveLength(2);
      expect(screen.getAllByTestId("attention-toast")).toHaveLength(1);
      expect(screen.getByTestId("attention-toast").dataset.itemId).toBe(
        toolApprovalInboxId(liveApproval.approvalId),
      );
      expect(setBadgeSpy).toHaveBeenLastCalledWith(2);
      expectTitleCount(2);
      expect(faviconLink().dataset.attention).toBe("waiting");
      expect(chimeSpy).toHaveBeenCalledTimes(1);
      expect(notifySpy).not.toHaveBeenCalled();
    } finally {
      stopRealtime();
      unmount();
      queryClient.clear();
    }
  });

  it("reconciles pending approvals on visible return both before and after app staleTime while preserving isolation", async () => {
    let now = 1_700_000_000_000;
    vi.spyOn(Date, "now").mockImplementation(() => now);
    let tabVisible = true;
    vi.spyOn(platform, "isFocused").mockImplementation(() => tabVisible);
    const setTabVisible = (visible: boolean) => {
      tabVisible = visible;
      document.dispatchEvent(new Event("visibilitychange"));
      focusManager.setFocused(visible);
    };

    const setBadgeSpy = vi.spyOn(platform, "setBadge");
    const notifySpy = vi.spyOn(platform, "notify");
    const chimeSpy = vi.spyOn(chime, "play");
    const siblingFetch = vi.fn();
    const transport = createPendingApprovalsTransport();
    const realtime = createRealtimeFixture(snapshot(10, []));

    const otherSessionPending = toolApprovalRecord("apr-stale-other-session", {
      sessionId: "s-other",
    });
    const lostResolveLive = toolApprovalRecord("apr-stale-lost-resolve", {
      sessionId: "s-primary",
      toolName: "Bash",
    });
    const freshUnseenQuick = toolApprovalRecord("apr-stale-unseen-quick", {
      sessionId: "s-primary",
      toolName: "Write",
    });
    const freshUnseenAfterStale = toolApprovalRecord("apr-stale-unseen-after", {
      sessionId: "s-third",
      toolName: "Edit",
    });

    transport.resolveScope("acct-a", [otherSessionPending]);
    useConnectionStore.setState({
      ...INITIAL_CONNECTION_STATE,
      socket: "connecting",
      auth: "ok",
      accountScope: "acct-a",
      hostInstanceId: "host-1",
    });

    const { queryClient, unmount } = renderWithAppQueryClient(
      <AppQueryAttentionHarness onSiblingFetch={siblingFetch} />,
      realtime.client,
    );
    const stopRealtime = startRealtime(realtime.client, queryClient);

    try {
      await screen.findByTestId("attention-mounted");
      await realtime.subscribedReady;
      await waitFor(() => expect(transport.requestsFor("acct-a")).toHaveLength(1));
      await waitFor(() => expect(siblingFetch).toHaveBeenCalledTimes(1));
      await waitFor(() => expect(setBadgeSpy).toHaveBeenLastCalledWith(1));
      await waitFor(() => expect(faviconLink().dataset.attention).toBe("waiting"));
      expectTitleCount(1);
      expect(screen.queryByTestId("attention-toast")).toBeNull();
      expect(chimeSpy).not.toHaveBeenCalled();

      transport.resolveScope("acct-a", [otherSessionPending, lostResolveLive]);
      act(() => {
        realtime.push({
          type: "events",
          events: [approvalRequested(11, lostResolveLive)],
        });
      });

      const initialToast = await screen.findByTestId("attention-toast");
      expect(initialToast.dataset.itemId).toBe(toolApprovalInboxId(lostResolveLive.approvalId));
      await waitFor(() => expect(transport.requestsFor("acct-a")).toHaveLength(2));
      await act(async () => {
        await transport.requestsFor("acct-a")[1]?.settled;
        await flushMicrotasks();
      });
      expect(setBadgeSpy).toHaveBeenLastCalledWith(2);
      expectTitleCount(2);
      expect(faviconLink().dataset.attention).toBe("waiting");
      expect(chimeSpy).toHaveBeenCalledTimes(1);

      transport.holdScope("acct-a");
      act(() => {
        setTabVisible(false);
      });
      now += 600;
      act(() => {
        setTabVisible(true);
      });

      await waitFor(() => expect(transport.requestsFor("acct-a")).toHaveLength(3));
      expect(siblingFetch).toHaveBeenCalledTimes(1);

      await act(async () => {
        transport.resolveScope("acct-a", [otherSessionPending]);
        await transport.requestsFor("acct-a")[2]?.settled;
        await flushMicrotasks();
      });

      await waitFor(() => expect(screen.queryByTestId("attention-toast")).toBeNull());
      expect(setBadgeSpy).toHaveBeenLastCalledWith(1);
      expectTitleCount(1);
      expect(faviconLink().dataset.attention).toBe("waiting");
      expect(chimeSpy).toHaveBeenCalledTimes(1);

      transport.holdScope("acct-a");
      act(() => {
        setTabVisible(false);
      });
      now += 3_500;
      act(() => {
        setTabVisible(true);
      });

      await waitFor(() => expect(transport.requestsFor("acct-a")).toHaveLength(4));
      expect(siblingFetch).toHaveBeenCalledTimes(1);

      await act(async () => {
        transport.resolveScope("acct-a", [otherSessionPending, freshUnseenQuick]);
        await transport.requestsFor("acct-a")[3]?.settled;
        await flushMicrotasks();
      });

      const quickUnseenToast = await screen.findByTestId("attention-toast");
      expect(quickUnseenToast.dataset.itemId).toBe(
        toolApprovalInboxId(freshUnseenQuick.approvalId),
      );
      expect(screen.getAllByTestId("attention-toast")).toHaveLength(1);
      await waitFor(() => expect(setBadgeSpy).toHaveBeenLastCalledWith(2));
      expectTitleCount(2);
      expect(faviconLink().dataset.attention).toBe("waiting");
      expect(chimeSpy).toHaveBeenCalledTimes(2);

      transport.holdScope("acct-a");
      act(() => {
        setTabVisible(false);
      });
      now += 4_000;
      act(() => {
        setTabVisible(true);
      });

      await waitFor(() => expect(transport.requestsFor("acct-a")).toHaveLength(5));
      expect(siblingFetch).toHaveBeenCalledTimes(1);

      await act(async () => {
        transport.resolveScope("acct-a", [otherSessionPending, freshUnseenQuick]);
        await transport.requestsFor("acct-a")[4]?.settled;
        await flushMicrotasks();
      });

      expect(screen.getAllByTestId("attention-toast")).toHaveLength(1);
      expect(screen.getByTestId("attention-toast").dataset.itemId).toBe(
        toolApprovalInboxId(freshUnseenQuick.approvalId),
      );
      expect(setBadgeSpy).toHaveBeenLastCalledWith(2);
      expectTitleCount(2);
      expect(faviconLink().dataset.attention).toBe("waiting");
      expect(chimeSpy).toHaveBeenCalledTimes(2);

      transport.holdScope("acct-a");
      act(() => {
        setTabVisible(false);
      });
      now += APP_QUERY_STALE_TIME_MS + 1_000;
      act(() => {
        setTabVisible(true);
      });

      await waitFor(() => expect(transport.requestsFor("acct-a")).toHaveLength(6));
      expect(siblingFetch).toHaveBeenCalledTimes(1);

      await act(async () => {
        transport.resolveScope("acct-a", [otherSessionPending, freshUnseenAfterStale]);
        await transport.requestsFor("acct-a")[5]?.settled;
        await flushMicrotasks();
      });

      await waitFor(() =>
        expect(screen.getByTestId("attention-toast").dataset.itemId).toBe(
          toolApprovalInboxId(freshUnseenAfterStale.approvalId),
        ),
      );
      expect(screen.getAllByTestId("attention-toast")).toHaveLength(1);
      expect(setBadgeSpy).toHaveBeenLastCalledWith(2);
      expectTitleCount(2);
      expect(faviconLink().dataset.attention).toBe("waiting");
      expect(chimeSpy).toHaveBeenCalledTimes(3);

      transport.holdScope("acct-a");
      act(() => {
        setTabVisible(false);
      });
      now += APP_QUERY_STALE_TIME_MS + 1_000;
      act(() => {
        setTabVisible(true);
      });

      await waitFor(() => expect(transport.requestsFor("acct-a")).toHaveLength(7));
      expect(siblingFetch).toHaveBeenCalledTimes(1);

      await act(async () => {
        transport.resolveScope("acct-a", []);
        await transport.requestsFor("acct-a")[6]?.settled;
        await flushMicrotasks();
      });

      await waitFor(() => expect(screen.queryByTestId("attention-toast")).toBeNull());
      expect(setBadgeSpy).toHaveBeenLastCalledWith(0);
      expectTitleCount(0);
      expect(faviconLink().dataset.attention).toBeUndefined();
      expect(chimeSpy).toHaveBeenCalledTimes(3);
      expect(notifySpy).not.toHaveBeenCalled();
    } finally {
      stopRealtime();
      unmount();
      queryClient.clear();
    }
  });
});
