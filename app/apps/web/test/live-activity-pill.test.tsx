import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { ItemOf, LiveSurfaceSummary } from "@codeden/contracts";
import { fireEvent, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { LiveSurfaceMirrorDialog } from "@/components/live-surface/live-surface-mirror";
import { AgentsSheet, LiveActivityPill } from "@/components/nara";
import { createMockClient } from "@/lib/api/mock";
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

describe("LiveActivityPill", () => {
  it("renders nothing when neither devices nor running agents exist or when hidden", () => {
    const client = createMockClient();
    const view = renderWithClient(
      <LiveActivityPill
        devicesCount={0}
        activeAgentsCount={0}
        totalAgentsCount={0}
        onOpenDevices={() => {}}
        onOpenAgents={() => {}}
      />,
      client,
    );
    expect(screen.queryByTestId("live-activity-pill")).toBeNull();

    view.rerender(
      <LiveActivityPill
        hidden
        devicesCount={1}
        activeDeviceName="Pixel 10"
        activeAgentsCount={2}
        totalAgentsCount={3}
        onOpenDevices={() => {}}
        onOpenAgents={() => {}}
      />,
    );
    expect(screen.queryByTestId("live-activity-pill")).toBeNull();
  });

  it("renders devices-only state for single and multiple devices", () => {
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
      />,
      client,
    );

    const pill = screen.getByTestId("live-activity-pill");
    expect(pill.getAttribute("data-mode")).toBe("devices");
    const chip = screen.getByTestId("live-surface-chip");
    expect(chip.textContent).toContain("Pixel 10");
    expect(screen.queryByTestId("subagent-wait-strip")).toBeNull();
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
    expect(screen.getByTestId("live-surface-chip").textContent).toContain("기기 2대");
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

  it("renders combined capsule with divider for concurrent devices and agents", () => {
    const onOpenDevices = vi.fn();
    const onOpenAgents = vi.fn();
    renderWithClient(
      <LiveActivityPill
        devicesCount={2}
        activeDeviceName="Pixel 10"
        activeDeviceKind="android"
        activeDeviceState="live"
        activeAgentsCount={3}
        totalAgentsCount={5}
        onOpenDevices={onOpenDevices}
        onOpenAgents={onOpenAgents}
      />,
      createMockClient(),
    );

    const pill = screen.getByTestId("live-activity-pill");
    expect(pill.getAttribute("data-mode")).toBe("both");
    const deviceBtn = screen.getByTestId("live-surface-chip");
    const agentsBtn = screen.getByTestId("subagent-wait-strip");
    expect(deviceBtn.textContent).toContain("2");
    expect(agentsBtn.textContent).toContain("3/5");
    expect(agentsBtn.textContent).not.toContain("실행 중");

    fireEvent.click(deviceBtn);
    expect(onOpenDevices).toHaveBeenCalledTimes(1);
    fireEvent.click(agentsBtn);
    expect(onOpenAgents).toHaveBeenCalledTimes(1);
  });

  it("defines html[data-keyboard-open] hiding rule inside @layer utilities in index.css", () => {
    const cssPath = resolve(import.meta.dirname, "../src/index.css");
    const css = readFileSync(cssPath, "utf8");
    const layerIdx = css.indexOf("@layer utilities");
    expect(layerIdx).toBeGreaterThan(-1);
    const utilitiesSlice = css.slice(layerIdx);
    expect(utilitiesSlice).toContain('html[data-keyboard-open="true"] [data-testid="live-activity-pill"]');
    expect(utilitiesSlice).toContain("display: none");
  });
});

describe("AgentsSheet", () => {
  it("lists running and completed agents, navigates to detail view, stops active row, and closes on Escape", () => {
    const onClose = vi.fn();
    const onSelectSubagent = vi.fn();
    const onStopSubagent = vi.fn();
    const runningItem = makeSubagent({
      id: "sub-run",
      description: "Build mobile bundle",
      childThreadId: "th-run",
      status: "in_progress",
    });
    const doneItem = makeSubagent({
      id: "sub-done",
      description: "Lint diff passed",
      childThreadId: "th-done",
      status: "completed",
      stats: { durationMs: 42_000 },
    });

    renderWithClient(
      <AgentsSheet
        open
        sessionId="sess-1"
        subagents={[runningItem, doneItem]}
        providerLabel="demo-agent"
        onSelectSubagent={onSelectSubagent}
        onStopSubagent={onStopSubagent}
        onClose={onClose}
      />,
      createMockClient(),
    );

    expect(screen.getByRole("dialog", { name: "에이전트 · 1개 실행 중" })).toBeTruthy();
    expect(screen.getAllByTestId("agents-sheet-row")).toHaveLength(2);
    expect(screen.getAllByTestId("agents-sheet-stop")).toHaveLength(1);

    fireEvent.click(screen.getByTestId("agents-sheet-stop"));
    expect(onStopSubagent).toHaveBeenCalledWith(runningItem);

    fireEvent.click(screen.getByText("Build mobile bundle"));
    expect(screen.getByTestId("agents-sheet-detail")).toBeTruthy();
    fireEvent.click(screen.getByTestId("agents-sheet-back"));
    expect(screen.queryByTestId("agents-sheet-detail")).toBeNull();

    fireEvent.click(screen.getByText("Build mobile bundle"));
    fireEvent.click(screen.getByTestId("agents-sheet-open-thread"));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onSelectSubagent).toHaveBeenCalledWith("th-run");

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("omits stop button for running subagents without control capability or override handler", () => {
    renderWithClient(
      <AgentsSheet
        open
        sessionId="sess-1"
        subagents={[makeSubagent({ id: "sub-nocontrol" })]}
        onClose={() => {}}
      />,
      createMockClient(),
    );
    expect(screen.getAllByTestId("agents-sheet-row")).toHaveLength(1);
    expect(screen.queryByTestId("agents-sheet-stop")).toBeNull();
  });
});

describe("LiveSurfaceMirrorDialog minimal bar and options popover", () => {
  it("opens options popover, switches to device list, rotates, reloads, powers off, and dismisses with Escape and outside click", () => {
    const android = makeSurface();
    const ios = makeSurface({
      surfaceId: "surf-ios-2",
      kind: "ios",
      displayName: "iPhone 17",
    });
    const onClose = vi.fn();
    const onReconnect = vi.fn();
    const onPowerOff = vi.fn();
    const onSelectSurface = vi.fn();

    renderWithClient(
      <LiveSurfaceMirrorDialog
        open
        surfaces={[android, ios]}
        activeSurface={android}
        snapshot={{
          surfaceId: android.surfaceId,
          kind: "android",
          state: "live",
          generation: 1,
          controlEpoch: 1,
          controlOwner: "agent",
          controlOwnerLabel: "Agent",
          canControl: true,
          holdsLocalControlLease: false,
          actions: android.actions,
          geometry: android.geometry ?? null,
          frameUrl: null,
          frameHeader: null,
          lastFrameAt: null,
          reasonCode: null,
          message: null,
          lastErrorCode: null,
          lastErrorMessage: null,
          lastTextAck: null,
          connected: true,
        }}
        readOnly={false}
        onClose={onClose}
        onSelectSurface={onSelectSurface}
        onClaimControl={() => {}}
        onReleaseControl={() => {}}
        onTap={() => {}}
        onSwipe={() => {}}
        onScroll={() => {}}
        onKey={() => {}}
        onSendText={() => null}
        onReconnect={onReconnect}
        onPowerOff={onPowerOff}
      />,
      createMockClient(),
    );

    const dialog = screen.getByTestId("live-surface-dialog");
    expect(dialog.className).toContain("overflow-visible");
    expect(screen.getByTestId("live-surface-mirror-bar")).toBeTruthy();
    expect(screen.getByTestId("live-surface-device-name").textContent).toBe("Pixel 10");

    fireEvent.click(screen.getByTestId("live-surface-more"));
    const menu = screen.getByTestId("live-surface-options-menu");
    expect(menu.getAttribute("data-mode")).toBe("more");
    expect(screen.getByTestId("live-surface-reload")).toBeTruthy();
    expect((screen.getByTestId("live-surface-recents") as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId("live-surface-rotate")).toBeTruthy();
    expect(screen.getByTestId("live-surface-power-off")).toBeTruthy();
    expect(screen.getByTestId("live-surface-switch-trigger")).toBeTruthy();

    fireEvent.click(screen.getByTestId("live-surface-switch-trigger"));
    expect(screen.getByTestId("live-surface-options-menu").getAttribute("data-mode")).toBe("switch");
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.getByTestId("live-surface-options-menu").getAttribute("data-mode")).toBe("more");
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.pointerDown(screen.getByTestId("live-surface-canvas"));
    expect(screen.queryByTestId("live-surface-options-menu")).toBeNull();

    fireEvent.click(screen.getByTestId("live-surface-more"));
    fireEvent.click(screen.getByTestId("live-surface-rotate"));
    expect(screen.getByTestId("live-surface-canvas").getAttribute("data-rotated")).toBe("true");
    expect(screen.queryByTestId("live-surface-options-menu")).toBeNull();

    fireEvent.click(screen.getByTestId("live-surface-more"));
    fireEvent.click(screen.getByTestId("live-surface-reload"));
    expect(onReconnect).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId("live-surface-more"));
    fireEvent.click(screen.getByTestId("live-surface-power-off"));
    expect(onPowerOff).toHaveBeenCalledTimes(1);
    expect(onClose).not.toHaveBeenCalled();
  });
});
