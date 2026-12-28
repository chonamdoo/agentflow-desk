import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  HostResourceNote,
  HostResourcesBar,
  HostServersSection,
} from "@/components/shell/host-resources";
import type { HostLocalServer, HostResourcesSnapshot } from "@/generated/contracts";
import { createMockClient } from "@/lib/api/mock";
import { formatHostPressureAlert, sortAndFilterHostServers } from "@/lib/host-resources";
import { useConnectionStore } from "@/stores/connection";
import {
  HOST_ALERT_HOUR_MS,
  useHostAlertMuteStore,
} from "@/stores/host-alert-mute";
import { useLayoutStore } from "@/stores/layout";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function makeResources(overrides: Partial<HostResourcesSnapshot> = {}): HostResourcesSnapshot {
  return {
    hostName: "MacBook Pro",
    cpuCores: 12,
    loadAvg1m: 3.1,
    cpuBusyRatio: 0.24,
    overloaded: false,
    pressureKind: null,
    memoryTotalBytes: 34_359_738_368,
    memoryUsedBytes: 19_541_101_445,
    diskTotalBytes: 994_662_584_320,
    diskFreeBytes: 212_400_000_000,
    diskLow: false,
    waitingTasksCount: 0,
    sampledAt: "2020-01-01T00:00:00Z",
    ...overrides,
  };
}

function makeServers(): HostLocalServer[] {
  return [
    { port: 3000, host: "localhost", url: "http://localhost:3000", label: "API", source: "host" },
    {
      port: 4226,
      host: "localhost",
      url: "http://localhost:4226",
      label: "sccache",
      source: "agent",
    },
    {
      port: 5174,
      host: "localhost",
      url: "http://localhost:5174",
      label: "Other Web",
      source: "project",
      projectId: "proj-other",
    },
    {
      port: 5173,
      host: "localhost",
      url: "http://localhost:5173",
      label: "Main Web",
      source: "project",
      projectId: "proj-active",
    },
    {
      port: 6006,
      host: "localhost",
      url: "http://localhost:6006",
      label: "Gallery",
      source: "project",
      projectId: "proj-active",
    },
  ];
}

function mockMatchMedia(phone: boolean) {
  Object.defineProperty(window, "innerWidth", {
    configurable: true,
    writable: true,
    value: phone ? 390 : 1440,
  });
  vi.stubGlobal(
    "matchMedia",
    vi.fn((query: string) => ({
      matches: phone && query.includes("767.98"),
      media: query,
      onchange: null,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    })),
  );
}

beforeEach(() => {
  act(() => {
    useLocaleStore.getState().setLanguage("ko");
    useConnectionStore.getState().resetHostConnection();
    useLayoutStore.setState({ rightTab: "diff", rightOpen: false, rightSheetOpen: false });
  });
  mockMatchMedia(false);
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useConnectionStore.getState().resetHostConnection();
});

describe("host resources formatting and WS state transitions (§57)", () => {
  it("formats cpu, memory, disk pressure alerts with null omission, English pluralization, and no raw fields", () => {
    const cpu = formatHostPressureAlert(
      makeResources({
        hostName: "맥북",
        cpuBusyRatio: 0.94,
        overloaded: true,
        pressureKind: "cpu",
        waitingTasksCount: 2,
        diskLow: true,
        diskFreeBytes: 4_200_000_000,
      }),
      "ko",
    );
    expect(cpu?.title).toBe("맥북이 바빠요");
    expect(cpu?.reason).toBe("작업 2개가 빈 CPU를 기다리고 있어요");
    expect(cpu?.metrics).toBe("CPU 94% · 대기 2 · 남은 공간 4.2 GB");

    const cpuOneEn = formatHostPressureAlert(
      makeResources({
        hostName: "Mac",
        cpuBusyRatio: 0.91,
        overloaded: true,
        pressureKind: "cpu",
        waitingTasksCount: 1,
      }),
      "en",
    );
    expect(cpuOneEn?.reason).toBe("1 task waiting for CPU");

    const cpuTwoEn = formatHostPressureAlert(
      makeResources({
        hostName: "Mac",
        cpuBusyRatio: 0.91,
        overloaded: true,
        pressureKind: "cpu",
        waitingTasksCount: 2,
      }),
      "en",
    );
    expect(cpuTwoEn?.reason).toBe("2 tasks waiting for CPU");

    const memNull = formatHostPressureAlert(
      makeResources({
        pressureKind: "memory",
        memoryUsedBytes: null,
        memoryTotalBytes: null,
      }),
      "ko",
    );
    expect(memNull?.title).toBe("메모리가 거의 다 찼어요");
    expect(memNull?.metrics).toBe("");

    const diskCompact = formatHostPressureAlert(
      makeResources({
        pressureKind: "disk",
        diskLow: true,
        diskFreeBytes: 4_000_000_000,
      }),
      "ko",
      { compact: true },
    );
    expect(diskCompact?.title).toBe("저장 공간이 부족해요");
    expect(diskCompact?.metrics).toBe("남은 공간 4 GB");
    expect(diskCompact?.reason).toBeUndefined();
  });

  it("preserves servers when WS payload omits servers and clears only on explicit empty array", () => {
    const servers = makeServers();
    useConnectionStore.getState().setHostStatus({
      mode: "normal",
      headlessHost: false,
      canResume: false,
      instanceId: "inst-1",
      hostResources: makeResources(),
      servers,
    });
    expect(useConnectionStore.getState().hostServers).toHaveLength(5);

    useConnectionStore.getState().setHostResources({
      hostResources: makeResources({ overloaded: true, pressureKind: "cpu", cpuBusyRatio: 0.92 }),
    });
    expect(useConnectionStore.getState().hostServers).toHaveLength(5);
    expect(useConnectionStore.getState().hostResources?.pressureKind).toBe("cpu");

    useConnectionStore.getState().setHostResources({
      hostResources: makeResources(),
      servers: [],
    });
    expect(useConnectionStore.getState().hostServers).toEqual([]);
  });

  it("keeps alert visible while connected despite old sampledAt and hides it when disconnected", () => {
    useConnectionStore.getState().setHostResources({
      hostResources: makeResources({
        overloaded: true,
        pressureKind: "cpu",
        cpuBusyRatio: 0.9,
        sampledAt: "2020-01-01T00:00:00Z",
      }),
    });

    const view = renderWithClient(
      <HostResourceNote resources={useConnectionStore.getState().hostResources} variant="stack" />,
      createMockClient(),
    );
    expect(screen.getByTestId("host-resource-alert")).toBeTruthy();
    expect(view.container.textContent).not.toContain("2020-01-01");
    expect(view.container.textContent).not.toContain("loadAvg");

    act(() => useConnectionStore.getState().markDisconnected(Date.now()));
    expect(screen.queryByTestId("host-resource-alert")).toBeNull();
  });

  it("clears host resources and servers when auth becomes unauthorized", () => {
    useConnectionStore.getState().setHostStatus({
      mode: "normal",
      headlessHost: false,
      canResume: false,
      instanceId: "inst-1",
      hostResources: makeResources({ pressureKind: "disk", diskLow: true }),
      servers: makeServers(),
    });
    useConnectionStore.getState().setAuth("unauthorized");
    expect(useConnectionStore.getState().hostResources).toBeNull();
    expect(useConnectionStore.getState().hostServers).toEqual([]);
    expect(useConnectionStore.getState().hostServersLoaded).toBe(false);
  });
});

describe("hiding a busy-computer alert on this device", () => {
  const show = (over: Partial<HostResourcesSnapshot>) =>
    act(() =>
      useConnectionStore.getState().setHostResources({ hostResources: makeResources(over) }),
    );
  const cpu = { overloaded: true, pressureKind: "cpu" } as const;
  const memory = { pressureKind: "memory" } as const;
  const shownKind = () =>
    screen.queryByTestId("host-resource-alert")?.parentElement?.dataset.pressureKind ?? null;
  const openMuteChoices = () => {
    fireEvent.click(screen.getByTestId("host-resource-bar-view"));
    fireEvent.click(screen.getByTestId("host-alert-more"));
  };
  const advance = (ms: number) => act(() => vi.advanceTimersByTime(ms));

  beforeEach(() => {
    vi.useFakeTimers();
    act(() => useHostAlertMuteStore.setState({ mute: null }));
    show(cpu);
    renderWithClient(
      <HostResourcesBar
        rightOverviewVisible={false}
        inlineDockOpen={false}
        sessionId={null}
        hasWorkbench={false}
      />,
      createMockClient(),
    );
  });
  afterEach(() => vi.useRealTimers());

  it("stays hidden through short dips and returns only after three calm minutes", () => {
    openMuteChoices();
    fireEvent.click(screen.getByTestId("host-alert-mute-clear"));
    expect(shownKind()).toBeNull();
    show({});
    advance(179_999);
    show(cpu);
    expect(shownKind()).toBeNull();
    show({});
    advance(180_000);
    show(cpu);
    expect(shownKind()).toBe("cpu");
  });

  it("returns after an hour, and at once when the kind of pressure changes", () => {
    openMuteChoices();
    fireEvent.click(screen.getByTestId("host-alert-mute-hour"));
    advance(HOST_ALERT_HOUR_MS - 1);
    expect(shownKind()).toBeNull();
    advance(2_000);
    expect(shownKind()).toBe("cpu");

    fireEvent.click(screen.getByTestId("host-alert-more"));
    fireEvent.click(screen.getByTestId("host-alert-mute-hour"));
    expect(shownKind()).toBeNull();
    show(memory);
    expect(shownKind()).toBe("memory");
    show(cpu);
    expect(shownKind()).toBe("cpu");
  });

  it("never hides low disk space and clears prior cpu mutes immediately on disk transition", async () => {
    openMuteChoices();
    fireEvent.click(screen.getByTestId("host-alert-mute-hour"));
    expect(shownKind()).toBeNull();
    show({ ...cpu, diskLow: true });
    expect(shownKind()).toBe("disk");
    expect(screen.queryByTestId("host-alert-more")).toBeNull();

    show({ pressureKind: "disk", diskLow: true });
    expect(shownKind()).toBe("disk");
    expect(useHostAlertMuteStore.getState().mute).toBeNull();
    show(cpu);
    expect(shownKind()).toBe("cpu");

    fireEvent.click(screen.getByTestId("host-alert-more"));
    fireEvent.click(screen.getByTestId("host-alert-mute-clear"));
    expect(shownKind()).toBeNull();
    show({ pressureKind: "disk", diskLow: true });
    expect(shownKind()).toBe("disk");
    expect(useHostAlertMuteStore.getState().mute).toBeNull();
    show(cpu);
    expect(shownKind()).toBe("cpu");

    localStorage.setItem(
      "agentflow.host-alert-mute",
      JSON.stringify({
        state: { mute: { mode: "until-clear", kind: "disk", calmSince: null } },
        version: 0,
      }),
    );
    await act(async () => useHostAlertMuteStore.persist.rehydrate());
    expect(useHostAlertMuteStore.getState().mute).toBeNull();
    show({ pressureKind: "disk", diskLow: true });
    expect(shownKind()).toBe("disk");
  });
});

describe("host servers sorting, pagination, copy, routing, and sheet stability", () => {
  it("sorts current project > other project > agent > host and filters mobile to project only", () => {
    const sorted = sortAndFilterHostServers(makeServers(), { currentProjectId: "proj-active" });
    expect(sorted.map((s) => s.port)).toEqual([5173, 6006, 5174, 4226, 3000]);

    const mobile = sortAndFilterHostServers(makeServers(), {
      currentProjectId: "proj-active",
      mobileOnly: true,
    });
    expect(mobile.every((s) => s.source === "project")).toBe(true);
    expect(mobile.map((s) => s.port)).toEqual([5173, 6006, 5174]);
  });

  it("renders 없음 for 0 servers, paginates 5 servers, routes only current project in-app (single open call), and copies URL on desktop", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    const openSpy = vi.spyOn(window, "open").mockReturnValue(null);
    const client = createMockClient();
    const browserOpenSpy = vi.spyOn(client.browser, "open");
    const browserNavigateSpy = vi.spyOn(client.browser, "navigate");

    const emptyView = renderWithClient(
      <HostServersSection
        servers={[]}
        sessionId="s-1"
        currentProjectId="proj-active"
        hasWorkbench
      />,
      client,
    );
    expect(emptyView.container.textContent).toContain("없음");
    expect(screen.queryByTestId("host-servers-toggle")).toBeNull();
    emptyView.unmount();

    renderWithClient(
      <HostServersSection
        servers={makeServers()}
        sessionId="s-1"
        currentProjectId="proj-active"
        hasWorkbench
      />,
      client,
    );

    expect(screen.getAllByTestId("host-server-row")).toHaveLength(3);
    const moreBtn = screen.getByTestId("host-servers-more");
    expect(moreBtn.textContent).toContain("더 보기 (2)");
    fireEvent.click(moreBtn);
    const rows = screen.getAllByTestId("host-server-row");
    expect(rows).toHaveLength(5);
    expect(screen.getByTestId("host-servers-more").textContent).toContain("접기");

    const currentProjectRow = rows[0];
    const otherProjectRow = rows[2];
    const agentRow = rows[3];
    expect(currentProjectRow).toBeTruthy();
    expect(otherProjectRow).toBeTruthy();
    expect(agentRow).toBeTruthy();
    if (!currentProjectRow || !otherProjectRow || !agentRow) return;

    fireEvent.click(currentProjectRow);
    await waitFor(() => {
      expect(browserOpenSpy).toHaveBeenCalledTimes(1);
      expect(browserOpenSpy).toHaveBeenCalledWith("s-1", "http://localhost:5173");
      expect(browserNavigateSpy).not.toHaveBeenCalled();
      expect(useLayoutStore.getState().rightTab).toBe("browser");
    });

    fireEvent.click(otherProjectRow);
    expect(openSpy).toHaveBeenCalledWith("http://localhost:5174", "_blank", "noopener,noreferrer");

    fireEvent.click(agentRow);
    expect(openSpy).toHaveBeenCalledWith("http://localhost:4226", "_blank", "noopener,noreferrer");

    const firstCopy = screen.getAllByTestId("host-server-copy")[0];
    expect(firstCopy).toBeTruthy();
    if (!firstCopy) return;
    fireEvent.click(firstCopy);
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledWith("http://localhost:5173");
    });

    fireEvent.click(screen.getByTestId("host-servers-more"));
    expect(screen.getAllByTestId("host-server-row")).toHaveLength(3);
  });

  it("keeps sheet open only until user closes it across pressure toggles and blocks mobile localhost window.open without session", () => {
    mockMatchMedia(true);
    const openSpy = vi.spyOn(window, "open").mockReturnValue(null);
    useConnectionStore.getState().setHostStatus({
      mode: "normal",
      headlessHost: false,
      canResume: false,
      instanceId: "inst-1",
      hostResources: makeResources({ pressureKind: "memory", memoryUsedBytes: 31_000_000_000 }),
      servers: makeServers(),
    });

    renderWithClient(
      <HostResourcesBar
        rightOverviewVisible={false}
        inlineDockOpen={false}
        sessionId={null}
        currentProjectId={undefined}
        hasWorkbench={false}
      />,
      createMockClient(),
    );

    fireEvent.click(screen.getByTestId("host-resource-bar-view"));
    expect(screen.getByTestId("host-resources-sheet")).toBeTruthy();
    expect(screen.queryByTestId("host-server-copy")).toBeNull();
    fireEvent.click(screen.getByTestId("host-servers-toggle"));
    const rows = screen.getAllByTestId("host-server-row");
    expect(rows).toHaveLength(3);
    expect(rows[0]?.tagName).toBe("DIV");
    expect(openSpy).not.toHaveBeenCalled();

    act(() => {
      useConnectionStore.getState().setHostResources({
        hostResources: makeResources(),
      });
    });
    expect(screen.getByTestId("host-resources-sheet")).toBeTruthy();
    expect(screen.queryByTestId("host-resource-alert")).toBeNull();

    act(() => {
      useConnectionStore.getState().setHostResources({
        hostResources: makeResources({ pressureKind: "disk", diskLow: true }),
      });
    });
    expect(screen.getByTestId("host-resources-sheet")).toBeTruthy();
    expect(screen.getByTestId("host-resource-alert")).toBeTruthy();

    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByTestId("host-resources-sheet")).toBeNull();

    act(() => {
      useConnectionStore.getState().setHostResources({
        hostResources: makeResources(),
      });
    });
    act(() => {
      useConnectionStore.getState().setHostResources({
        hostResources: makeResources({ pressureKind: "cpu", overloaded: true }),
      });
    });
    expect(screen.queryByTestId("host-resources-sheet")).toBeNull();
  });
});
