import type { ItemOf, LiveSurfaceSummary, Session, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  LiveSurfaceMirrorPanel,
  LiveSurfaceSessionBody,
} from "@/components/live-surface/live-surface-mirror";
import { AgentsSheet, LiveActivityPill } from "@/components/nara";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { LiveSurfaceConnection } from "@/lib/live-surface-ws";
import { snapshotKey } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

function makeSurface(overrides: Partial<LiveSurfaceSummary> = {}): LiveSurfaceSummary {
  return {
    surfaceId: "surf-and-1",
    sessionId: "sess-1",
    kind: "android",
    state: "live",
    displayName: "Pixel 10",
    subtitle: "Android emulator",
    actions: {
      tap: true,
      swipe: true,
      unicodeText: false,
      home: true,
      back: true,
      enter: true,
    },
    controlEpoch: 1,
    controlOwner: "agent",
    controlOwnerLabel: "Agent",
    canControl: true,
    geometry: { width: 1080, height: 2400, rotationDeg: 0 },
    lastFrameAt: "2026-12-28T07:00:00Z",
    activeViewers: 1,
    generation: 1,
    ...overrides,
  };
}

function makeSubagent(overrides: Partial<ItemOf<"subagent">> = {}): ItemOf<"subagent"> {
  return {
    id: "sub-1",
    kind: "subagent",
    status: "in_progress",
    childThreadId: "th-child-1",
    agentType: "explore",
    description: "Inspect repository layout",
    ...overrides,
  };
}

function makeLiveSnapshot(surface: LiveSurfaceSummary, overrides: Record<string, unknown> = {}) {
  return {
    surfaceId: surface.surfaceId,
    kind: surface.kind,
    state: "live" as const,
    generation: 1,
    controlEpoch: 1,
    controlOwner: "agent" as const,
    controlOwnerLabel: "Agent",
    canControl: true,
    holdsLocalControlLease: false,
    actions: surface.actions,
    geometry: surface.geometry ?? null,
    frameUrl: null,
    frameHeader: null,
    lastFrameAt: null,
    reasonCode: null,
    message: null,
    lastErrorCode: null,
    lastErrorMessage: null,
    lastTextAck: null,
    connected: true,
    ...overrides,
  };
}

afterEach(() => {
  useTranscriptsStore.setState({ byId: {}, subagentStopStatus: {} });
  useConnectionStore.setState({
    socket: "closed",
    auth: "unknown",
    disconnected: false,
    viewOnly: false,
  });
});

describe("LiveActivityPill and unified scroll-to-bottom dock", () => {
  it("renders nothing when idle at bottom or when hidden", () => {
    const client = createMockClient();
    const view = renderWithClient(
      <LiveActivityPill
        devicesCount={0}
        activeAgentsCount={0}
        totalAgentsCount={0}
        onOpenDevices={() => {}}
        onOpenAgents={() => {}}
        onScrollToBottom={() => {}}
      />,
      client,
    );
    expect(screen.queryByTestId("live-activity-dock")).toBeNull();
    expect(screen.queryByTestId("live-activity-pill")).toBeNull();
    expect(screen.queryByTestId("scroll-to-bottom-button")).toBeNull();

    view.rerender(
      <LiveActivityPill
        hidden
        devicesCount={1}
        activeDeviceName="Pixel 10"
        activeAgentsCount={2}
        totalAgentsCount={3}
        showScrollToBottom
        onScrollToBottom={() => {}}
        onOpenDevices={() => {}}
        onOpenAgents={() => {}}
      />,
    );
    expect(screen.queryByTestId("live-activity-dock")).toBeNull();
  });

  it("renders devices-only state with aria-haspopup and collapsed scroll button", () => {
    const onOpenDevices = vi.fn();
    const client = createMockClient();
    const view = renderWithClient(
      <LiveActivityPill
        devicesCount={1}
        activeDeviceName="Pixel 10"
        activeDeviceKind="android"
        activeDeviceState="live"
        activeAgentsCount={0}
        totalAgentsCount={0}
        onOpenDevices={onOpenDevices}
        onScrollToBottom={() => {}}
      />,
      client,
    );

    const dock = screen.getByTestId("live-activity-dock");
    expect(dock.getAttribute("data-activity-mode")).toBe("devices");
    expect(dock.getAttribute("data-scroll-visible")).toBe("false");
    const pill = screen.getByTestId("live-activity-pill");
    expect(pill.getAttribute("data-mode")).toBe("devices");
    const chip = screen.getByTestId("live-surface-chip");
    expect(chip.getAttribute("aria-haspopup")).toBe("dialog");
    expect(chip.textContent).toContain("Pixel 10");
    expect(screen.queryByTestId("subagent-wait-strip")).toBeNull();
    const scrollBtn = screen.getByTestId("scroll-to-bottom-button") as HTMLButtonElement;
    expect(scrollBtn.disabled).toBe(true);
    expect(scrollBtn.tabIndex).toBe(-1);
    expect(scrollBtn.getAttribute("aria-hidden")).toBe("true");
    fireEvent.click(chip);
    expect(onOpenDevices).toHaveBeenCalledTimes(1);

    view.rerender(
      <LiveActivityPill
        devicesCount={2}
        activeDeviceName="Pixel 10"
        activeDeviceKind="android"
        activeDeviceState="live"
        activeAgentsCount={0}
        totalAgentsCount={0}
        onOpenDevices={onOpenDevices}
      />,
    );
    expect(screen.getByTestId("live-surface-chip").textContent).toContain("기기 2대 열림");
  });

  it("renders agents-only state with active/total count and opens AgentsSheet callback", () => {
    const onOpenAgents = vi.fn();
    renderWithClient(
      <LiveActivityPill
        devicesCount={0}
        activeAgentsCount={2}
        totalAgentsCount={4}
        onOpenAgents={onOpenAgents}
      />,
      createMockClient(),
    );

    const pill = screen.getByTestId("live-activity-pill");
    expect(pill.getAttribute("data-mode")).toBe("agents");
    expect(screen.queryByTestId("live-surface-chip")).toBeNull();
    const agentsBtn = screen.getByTestId("subagent-wait-strip");
    expect(agentsBtn.textContent).toContain("2/4 실행 중");
    fireEvent.click(agentsBtn);
    expect(onOpenAgents).toHaveBeenCalledTimes(1);
  });

  it("renders combined capsule with divider and slides scroll-to-bottom button in when scrolled up", () => {
    const onOpenDevices = vi.fn();
    const onOpenAgents = vi.fn();
    const onScrollToBottom = vi.fn();
    const view = renderWithClient(
      <LiveActivityPill
        devicesCount={2}
        activeDeviceName="Pixel 10"
        activeDeviceKind="android"
        activeDeviceState="live"
        activeAgentsCount={3}
        totalAgentsCount={5}
        showScrollToBottom
        onScrollToBottom={onScrollToBottom}
        onOpenDevices={onOpenDevices}
        onOpenAgents={onOpenAgents}
      />,
      createMockClient(),
    );

    const dock = screen.getByTestId("live-activity-dock");
    expect(dock.getAttribute("data-activity-mode")).toBe("both");
    expect(dock.getAttribute("data-scroll-visible")).toBe("true");
    const pill = screen.getByTestId("live-activity-pill");
    expect(pill.getAttribute("data-mode")).toBe("both");
    const deviceBtn = screen.getByTestId("live-surface-chip");
    const agentsBtn = screen.getByTestId("subagent-wait-strip");
    expect(deviceBtn.textContent).toContain("2");
    expect(agentsBtn.textContent).toContain("3/5");
    expect(agentsBtn.textContent).not.toContain("실행 중");

    const scrollBtn = screen.getByTestId("scroll-to-bottom-button") as HTMLButtonElement;
    expect(scrollBtn.disabled).toBe(false);
    expect(scrollBtn.tabIndex).toBe(0);
    expect(scrollBtn.getAttribute("aria-label")).toBe("맨 아래로 이동");
    fireEvent.click(scrollBtn);
    expect(onScrollToBottom).toHaveBeenCalledTimes(1);

    fireEvent.click(deviceBtn);
    expect(onOpenDevices).toHaveBeenCalledTimes(1);
    fireEvent.click(agentsBtn);
    expect(onOpenAgents).toHaveBeenCalledTimes(1);

    view.rerender(
      <LiveActivityPill
        devicesCount={0}
        activeAgentsCount={0}
        totalAgentsCount={0}
        showScrollToBottom
        onScrollToBottom={onScrollToBottom}
        onOpenDevices={onOpenDevices}
        onOpenAgents={onOpenAgents}
      />,
    );
    expect(screen.getByTestId("live-activity-dock").getAttribute("data-activity-mode")).toBe(
      "none",
    );
    expect(screen.queryByTestId("live-activity-pill")).toBeNull();
    expect(screen.getByTestId("scroll-to-bottom-button")).toBeTruthy();
  });
});

describe("AgentsSheet", () => {
  it("wires real useSubagentStop to client.stopSubagent, resets detail state on session switch, restores focus, and closes on Escape", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const sessionA: Session = {
      ...(baseSnap.sessions[0] as Session),
      id: "sess-real-stop",
      archivedAt: null,
      autonomy: "supervised",
    };
    const sessionB: Session = {
      ...sessionA,
      id: "sess-other",
    };
    const stopSpy = vi.fn(async () => ({
      itemId: "sub-run",
      controlId: "ctrl-run-1",
      status: "requested" as const,
    }));
    const client = {
      ...baseClient,
      stopSubagent: stopSpy,
      getSnapshot: async (): Promise<Snapshot> => ({
        ...baseSnap,
        sessions: [sessionA, sessionB, ...baseSnap.sessions],
      }),
    };
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    queryClient.setQueryData(snapshotKey, {
      ...baseSnap,
      sessions: [sessionA, sessionB, ...baseSnap.sessions],
    });
    useConnectionStore.setState({
      socket: "open",
      auth: "ok",
      disconnected: false,
      viewOnly: false,
    });

    const onClose = vi.fn();
    const onSelectSubagent = vi.fn();
    const runningItem = makeSubagent({
      id: "sub-run",
      description: "Build mobile bundle",
      childThreadId: "th-run",
      status: "in_progress",
      controllable: true,
      controlId: "ctrl-run-1",
    });
    const doneItem = makeSubagent({
      id: "sub-done",
      description: "Lint diff passed",
      childThreadId: "th-done",
      status: "completed",
      stats: { durationMs: 42_000 },
    });
    useTranscriptsStore.setState({
      byId: {
        [sessionA.id]: {
          sessionId: sessionA.id,
          rootThreadId: "th-root",
          threads: { "th-root": { id: "th-root", itemIds: ["sub-run", "sub-done"], turnIds: [] } },
          turns: {},
          items: {
            "sub-run": {
              item: runningItem,
              threadId: "th-root",
              turnId: "t-1",
              position: 0,
              createdAt: "2026-12-28T07:00:00Z",
            },
            "sub-done": {
              item: doneItem,
              threadId: "th-root",
              turnId: "t-1",
              position: 1,
              createdAt: "2026-12-28T07:00:00Z",
            },
          },
          lastSeq: 1,
        } as unknown as ReturnType<typeof useTranscriptsStore.getState>["byId"][string],
      },
      subagentStopStatus: {},
    });

    const { rerender } = render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <AgentsSheet
            open
            sessionId={sessionA.id}
            subagents={[runningItem, doneItem]}
            providerLabel="demo-agent"
            onSelectSubagent={onSelectSubagent}
            onClose={onClose}
          />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect(screen.getByRole("dialog", { name: "에이전트 · 1개 실행 중" })).toBeTruthy();
    expect(screen.getAllByTestId("agents-sheet-row")).toHaveLength(2);
    expect(screen.getAllByTestId("agents-sheet-stop")).toHaveLength(1);

    fireEvent.click(screen.getByTestId("agents-sheet-stop"));
    await waitFor(() => {
      expect(stopSpy).toHaveBeenCalledWith(sessionA.id, {
        itemId: "sub-run",
        controlId: "ctrl-run-1",
      });
    });

    const rowTrigger = screen.getByText("Build mobile bundle").closest("button") as HTMLButtonElement;
    fireEvent.click(rowTrigger);
    expect(screen.getByTestId("agents-sheet-detail")).toBeTruthy();
    fireEvent.click(screen.getByTestId("agents-sheet-back"));
    expect(screen.queryByTestId("agents-sheet-detail")).toBeNull();
    await waitFor(() => {
      expect(document.activeElement).toBe(
        screen.getByText("Build mobile bundle").closest("button"),
      );
    });

    fireEvent.click(screen.getByText("Build mobile bundle"));
    expect(screen.getByTestId("agents-sheet-detail")).toBeTruthy();

    rerender(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <AgentsSheet
            open
            sessionId={sessionB.id}
            subagents={[runningItem, doneItem]}
            providerLabel="demo-agent"
            onSelectSubagent={onSelectSubagent}
            onClose={onClose}
          />
        </ClientProvider>
      </QueryClientProvider>,
    );
    expect(screen.queryByTestId("agents-sheet-detail")).toBeNull();

    fireEvent.click(screen.getByText("Build mobile bundle"));
    fireEvent.click(screen.getByTestId("agents-sheet-open-thread"));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onSelectSubagent).toHaveBeenCalledWith("th-run");

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("omits stop button for running subagents without control capability", () => {
    renderWithClient(
      <AgentsSheet
        open
        sessionId="sess-1"
        subagents={[
          makeSubagent({ id: "sub-nocontrol" }),
          makeSubagent({ id: "sub-lost", status: "cancelled", unconfirmed: true }),
          makeSubagent({ id: "sub-stopped", status: "cancelled" }),
        ]}
        onClose={() => {}}
      />,
      createMockClient(),
    );
    const [, lost, stopped] = screen.getAllByTestId("agents-sheet-row");
    expect(lost?.textContent).toContain("확인할 수 없음");
    expect(stopped?.textContent).not.toContain("확인할 수 없음");
    expect(screen.queryByTestId("agents-sheet-stop")).toBeNull();
  });
});

describe("LiveSurfaceMirrorPanel minimal bar and options popover", () => {
  it("clips inner shell, dismisses popover without leaking pointer events, handles Escape per opener, restores mobile back key, clears pending text on reconnect, and recovers from power-off error", async () => {
    const android = makeSurface({ controlOwner: "user" });
    const ios = makeSurface({
      surfaceId: "surf-ios-2",
      kind: "ios",
      displayName: "iPhone 17",
    });
    const onClose = vi.fn();
    const onReconnect = vi.fn();
    const onKey = vi.fn();
    const onTap = vi.fn();
    const onSwipe = vi.fn();
    const onPowerOff = vi
      .fn<() => Promise<void>>()
      .mockRejectedValueOnce(new Error("종료 요청 실패"))
      .mockResolvedValueOnce(undefined);
    const onSelectSurface = vi.fn();

    renderWithClient(
      <LiveSurfaceMirrorPanel
        mode="docked"
        surfaces={[android, ios]}
        activeSurface={android}
        snapshot={makeLiveSnapshot(android, {
          controlOwner: "user",
          holdsLocalControlLease: true,
        })}
        readOnly={false}
        onClose={onClose}
        onSelectSurface={onSelectSurface}
        onClaimControl={() => {}}
        onReleaseControl={() => {}}
        onTap={onTap}
        onSwipe={onSwipe}
        onScroll={() => {}}
        onKey={onKey}
        onSendText={() => null}
        onReconnect={onReconnect}
        onPowerOff={onPowerOff}
      />,
      createMockClient(),
    );

    const panel = screen.getByTestId("live-surface-panel");
    expect(panel.getAttribute("data-mode")).toBe("docked");
    expect(screen.getByTestId("live-surface-shell")).toBeTruthy();
    expect(screen.getByTestId("live-surface-mirror-bar")).toBeTruthy();
    expect(screen.getByTestId("live-surface-device-name").textContent).toBe("Pixel 10");

    fireEvent.click(screen.getByTestId("live-surface-switcher"));
    expect(screen.getByTestId("live-surface-options-menu").getAttribute("data-mode")).toBe("switch");
    fireEvent.keyDown(panel, { key: "Escape" });
    expect(screen.queryByTestId("live-surface-options-menu")).toBeNull();
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("live-surface-key-back"));
    expect(onKey).toHaveBeenCalledWith("back");

    fireEvent.click(screen.getByTestId("live-surface-more"));
    const menu = screen.getByTestId("live-surface-options-menu");
    expect(menu.getAttribute("data-mode")).toBe("more");
    expect(screen.getByTestId("live-surface-reload")).toBeTruthy();
    expect(screen.getByTestId("live-surface-recents")).toBeTruthy();
    expect(screen.getByTestId("live-surface-rotate")).toBeTruthy();
    expect(screen.getByTestId("live-surface-power-off").textContent).toContain("실행 화면 종료");
    expect(screen.getByTestId("live-surface-switch-trigger")).toBeTruthy();

    fireEvent.click(screen.getByTestId("live-surface-switch-trigger"));
    expect(screen.getByTestId("live-surface-options-menu").getAttribute("data-mode")).toBe("switch");
    fireEvent.keyDown(panel, { key: "Escape" });
    expect(screen.getByTestId("live-surface-options-menu").getAttribute("data-mode")).toBe("more");
    expect(onClose).not.toHaveBeenCalled();

    const canvas = screen.getByTestId("live-surface-canvas");
    vi.spyOn(canvas, "getBoundingClientRect").mockReturnValue({
      left: 0,
      top: 0,
      right: 100,
      bottom: 200,
      width: 100,
      height: 200,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });
    fireEvent.pointerDown(canvas, { clientX: 50, clientY: 100 });
    fireEvent.pointerUp(canvas, { clientX: 50, clientY: 100 });
    expect(screen.queryByTestId("live-surface-options-menu")).toBeNull();
    expect(onTap).not.toHaveBeenCalled();
    expect(onSwipe).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("live-surface-more"));
    fireEvent.click(screen.getByTestId("live-surface-rotate"));
    expect(canvas.getAttribute("data-rotated")).toBe("true");
    expect(screen.queryByTestId("live-surface-options-menu")).toBeNull();

    vi.spyOn(canvas, "getBoundingClientRect").mockReturnValue({
      left: 0,
      top: 0,
      right: 240,
      bottom: 108,
      width: 240,
      height: 108,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });
    fireEvent.pointerDown(canvas, { clientX: 60, clientY: 27 });
    fireEvent.pointerUp(canvas, { clientX: 60, clientY: 27 });
    expect(onTap).toHaveBeenCalledTimes(1);
    const rotatedTap = onTap.mock.calls[0]?.[0] as { x: number; y: number };
    expect(rotatedTap.x).toBeCloseTo(0.25, 4);
    expect(rotatedTap.y).toBeCloseTo(0.75, 4);

    fireEvent.pointerDown(canvas, { clientX: 60, clientY: 27 });
    fireEvent.pointerUp(canvas, { clientX: 180, clientY: 81 });
    expect(onSwipe).toHaveBeenCalledTimes(1);
    const [swipeStart, swipeEnd] = onSwipe.mock.calls[0] as [
      { x: number; y: number },
      { x: number; y: number },
    ];
    expect(swipeStart.x).toBeCloseTo(0.25, 4);
    expect(swipeStart.y).toBeCloseTo(0.75, 4);
    expect(swipeEnd.x).toBeCloseTo(0.75, 4);
    expect(swipeEnd.y).toBeCloseTo(0.25, 4);

    fireEvent.click(screen.getByTestId("live-surface-more"));
    fireEvent.click(screen.getByTestId("live-surface-reload"));
    expect(onReconnect).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId("live-surface-more"));
    fireEvent.click(screen.getByTestId("live-surface-power-off"));
    expect(screen.getByTestId("live-surface-power-off-confirm")).toBeTruthy();
    expect(onPowerOff).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("live-surface-power-off-cancel"));
    expect(screen.queryByTestId("live-surface-power-off-confirm")).toBeNull();
    expect(onPowerOff).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("live-surface-more"));
    fireEvent.click(screen.getByTestId("live-surface-power-off"));
    fireEvent.click(screen.getByTestId("live-surface-power-off-confirm-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("live-surface-error-notice").textContent).toContain("종료 요청 실패");
    });

    fireEvent.click(screen.getByTestId("live-surface-more"));
    expect((screen.getByTestId("live-surface-power-off") as HTMLButtonElement).disabled).toBe(
      false,
    );
    fireEvent.click(screen.getByTestId("live-surface-power-off"));
    fireEvent.click(screen.getByTestId("live-surface-power-off-confirm-btn"));
    await waitFor(() => {
      expect(onPowerOff).toHaveBeenCalledTimes(2);
    });
    expect(onClose).not.toHaveBeenCalled();
  });

  it("does not reopen a closed dialog when power-off resolves after closing mid-request", async () => {
    const android = makeSurface({ surfaceId: "surf-a", displayName: "Pixel 10" });
    const ios = makeSurface({ surfaceId: "surf-b", kind: "ios", displayName: "iPhone 17" });
    let resolveDelete: (() => void) | undefined;
    const onPowerOffSurface = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveDelete = resolve;
        }),
    );
    const createConnection = () =>
      new LiveSurfaceConnection({
        issueTicket: vi.fn(async () => ({
          surfaceId: android.surfaceId,
          ticket: "lst_race",
          wsPath: "/ws/live-surface",
          expiresAt: "2026-12-28T08:00:00Z",
          ttlSecs: 30,
          ticketScope: "live_surface" as const,
          canControl: true,
        })),
        createSocket: () => ({
          binaryType: "blob",
          readyState: 1,
          onopen: null,
          onmessage: null,
          onerror: null,
          onclose: null,
          send: () => {},
          close: () => {},
        }),
        wsOrigin: "http://127.0.0.1:4318",
      });

    renderWithClient(
      <LiveSurfaceSessionBody
        surfaces={[android, ios]}
        viewOnly={false}
        onRefreshSurfaces={() => {}}
        onTerminalSurface={() => {}}
        onPowerOffSurface={onPowerOffSurface}
        createConnection={createConnection}
      />,
      createMockClient(),
    );

    fireEvent.click(screen.getByTestId("live-surface-chip"));
    expect(screen.getByTestId("live-surface-panel")).toBeTruthy();

    fireEvent.click(screen.getByTestId("live-surface-more"));
    fireEvent.click(screen.getByTestId("live-surface-power-off"));
    fireEvent.click(screen.getByTestId("live-surface-power-off-confirm-btn"));
    expect(onPowerOffSurface).toHaveBeenCalledWith("surf-a");

    fireEvent.click(screen.getByTestId("live-surface-close"));
    expect(screen.queryByTestId("live-surface-panel")).toBeNull();

    await act(async () => {
      resolveDelete?.();
      await Promise.resolve();
    });

    expect(screen.queryByTestId("live-surface-panel")).toBeNull();
  });

  it("ignores stale power-off resolution after switching A -> B -> A and closes instead of reopening gone devices", async () => {
    const surfaceA = makeSurface({ surfaceId: "surf-a", displayName: "Pixel A" });
    const surfaceB = makeSurface({ surfaceId: "surf-b", kind: "ios", displayName: "iPhone B" });
    const connections: Array<{ id: number; close: ReturnType<typeof vi.fn> }> = [];
    let resolveDelete: (() => void) | undefined;
    const onPowerOffSurface = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveDelete = resolve;
        }),
    );
    const createConnection = () => {
      const id = connections.length + 1;
      const closeSpy = vi.fn();
      const conn = new LiveSurfaceConnection({
        issueTicket: vi.fn(async (surfaceId: string) => ({
          surfaceId,
          ticket: `lst_${id}`,
          wsPath: "/ws/live-surface",
          expiresAt: "2026-12-28T08:00:00Z",
          ttlSecs: 30,
          ticketScope: "live_surface" as const,
          canControl: true,
        })),
        createSocket: () => ({
          binaryType: "blob",
          readyState: 1,
          onopen: null,
          onmessage: null,
          onerror: null,
          onclose: null,
          send: () => {},
          close: () => {},
        }),
        wsOrigin: "http://127.0.0.1:4318",
      });
      const origClose = conn.close.bind(conn);
      conn.close = () => {
        closeSpy();
        origClose();
      };
      connections.push({ id, close: closeSpy });
      return conn;
    };

    const view = render(
      <LiveSurfaceSessionBody
        surfaces={[surfaceA, surfaceB]}
        viewOnly={false}
        onRefreshSurfaces={() => {}}
        onTerminalSurface={() => {}}
        onPowerOffSurface={onPowerOffSurface}
        createConnection={createConnection}
      />,
    );

    fireEvent.click(screen.getByTestId("live-surface-chip"));
    fireEvent.click(screen.getByTestId("live-surface-more"));
    fireEvent.click(screen.getByTestId("live-surface-power-off"));
    fireEvent.click(screen.getByTestId("live-surface-power-off-confirm-btn"));
    expect(onPowerOffSurface).toHaveBeenCalledWith("surf-a");

    fireEvent.click(screen.getByTestId("live-surface-more"));
    fireEvent.click(screen.getByTestId("live-surface-switch-trigger"));
    fireEvent.click(screen.getByTestId("live-surface-switch-item-surf-b"));
    expect(screen.getByTestId("live-surface-device-name").textContent).toBe("iPhone B");

    fireEvent.click(screen.getByTestId("live-surface-more"));
    fireEvent.click(screen.getByTestId("live-surface-switch-trigger"));
    fireEvent.click(screen.getByTestId("live-surface-switch-item-surf-a"));
    expect(screen.getByTestId("live-surface-device-name").textContent).toBe("Pixel A");
    expect(connections).toHaveLength(3);
    const connA2Close = connections[2]!.close;

    await act(async () => {
      resolveDelete?.();
      await Promise.resolve();
    });

    expect(screen.getByTestId("live-surface-device-name").textContent).toBe("Pixel A");
    expect(connA2Close).not.toHaveBeenCalled();

    let resolveDelete2: (() => void) | undefined;
    const onPowerOffGone = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveDelete2 = resolve;
        }),
    );
    view.rerender(
      <LiveSurfaceSessionBody
        surfaces={[surfaceA, surfaceB]}
        viewOnly={false}
        onRefreshSurfaces={() => {}}
        onTerminalSurface={() => {}}
        onPowerOffSurface={onPowerOffGone}
        createConnection={createConnection}
      />,
    );
    fireEvent.click(screen.getByTestId("live-surface-more"));
    fireEvent.click(screen.getByTestId("live-surface-power-off"));
    fireEvent.click(screen.getByTestId("live-surface-power-off-confirm-btn"));
    view.rerender(
      <LiveSurfaceSessionBody
        surfaces={[surfaceA]}
        viewOnly={false}
        onRefreshSurfaces={() => {}}
        onTerminalSurface={() => {}}
        onPowerOffSurface={onPowerOffGone}
        createConnection={createConnection}
      />,
    );
    await act(async () => {
      resolveDelete2?.();
      await Promise.resolve();
    });
    expect(screen.queryByTestId("live-surface-panel")).toBeNull();
  });
});
