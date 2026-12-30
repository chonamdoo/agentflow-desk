import type { InboxItem, RateLimitsResponse, Snapshot } from "@codeden/contracts";
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfInboxCard } from "@/components/af/af-inbox-card";
import { InboxEntry } from "@/components/inbox/inbox-entry";
import { AmbientStatusFooter, AmbientTopBar } from "@/components/shell/ambient-bar";
import { CommandPalette } from "@/components/shell/command-palette";
import { Logo } from "@/components/shell/logo";
import { Sidebar } from "@/components/shell/sidebar/sidebar";
import { StopAllDialog } from "@/components/shell/stop-all-dialog";
import { mockUsageApi } from "@/components/usage/mock-data";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { shellMetrics } from "@/lib/shell-metrics";
import { InboxPage } from "@/routes/inbox";
import { NewSessionPage } from "@/routes/new-session";
import { SearchPage } from "@/routes/search";
import { useConnectionStore } from "@/stores/connection";
import { resolveSidebarWidth } from "@/stores/layout";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useUiStore.setState({
    paletteOpen: false,
    shortcutsOpen: false,
    navOpen: false,
    stopAllOpen: false,
  });
  useConnectionStore.setState({ viewOnly: false, viewOnlyPeriod: 0 });
});

async function openPaletteWithSessions(count: number) {
  const client = createMockClient();
  const snapshot = await client.getSnapshot();
  const base = snapshot.sessions.find((s) => s.role === "agent");
  if (!base) throw new Error("Expected an agent session in mock snapshot");
  const titles = [
    ...Array.from({ length: count - 1 }, (_, i) => `Chunked ${1000 + i}`),
    "Zebra stripes",
  ];
  vi.spyOn(client, "getSnapshot").mockResolvedValue({
    ...snapshot,
    sessions: titles.map((title, i) => ({ ...base, id: `s-chunk-${i}`, workKey: `k-${i}`, title })),
  });
  act(() => {
    useUiStore.setState({ paletteOpen: true });
  });
  const { queryClient } = renderWithClient(<CommandPalette />, client, { withRouter: true });
  await screen.findByText(titles[0] ?? "");
  const selected = () => {
    const value = document
      .querySelector('[cmdk-item][aria-selected="true"]')
      ?.getAttribute("data-value");
    return titles.find((title) => value?.startsWith(`${title} `));
  };
  return { titles, input: screen.getByRole("combobox"), selected, queryClient };
}

describe("D2 Web Shell, Ambient Bar, Palette, Inbox, Search & New Session", () => {
  it("fits the default sidebar to the window without overwriting a resized width", () => {
    expect(resolveSidebarWidth(null, 1024)).toBe(shellMetrics.sidebar.minWidth);
    expect(resolveSidebarWidth(null, 1500)).toBe(1500 * shellMetrics.sidebar.viewportShare);
    expect(resolveSidebarWidth(null, 1800)).toBe(shellMetrics.sidebar.maxWidth);
    expect(resolveSidebarWidth(300, 1440)).toBe(300);
  });

  it("keeps the common logo at full size in the shell, rail, and sidebar tile", () => {
    const view = renderWithClient(
      <>
        <Logo className="size-6" />
        <Logo className="size-4" small />
        <Logo className="size-12" tile />
      </>,
    );
    const logos = view.container.querySelectorAll('[data-slot="brand-mark"]');
    expect(logos).toHaveLength(3);
    for (const [index, size] of ["size-6", "size-4", "size-12"].entries()) {
      expect(logos[index]?.classList.contains(size)).toBe(true);
      const img = logos[index]?.querySelector('img[data-slot="brand-logo"]');
      expect(img?.getAttribute("src")).toBe("/favicon.svg");
      expect(img?.getAttribute("aria-hidden")).toBe("true");
    }
  });

  it("renders AmbientTopBar needs-you pill, opens palette, and enforces 2-step E-Stop release", async () => {
    const estopCalls: Array<{ active: boolean; reason?: string }> = [];
    let stopped = false;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url.endsWith("/api/bots/estop")) {
          const body = JSON.parse(String(init?.body ?? "{}")) as {
            active: boolean;
            reason?: string;
          };
          estopCalls.push(body);
          stopped = body.active;
          return Response.json({ estop: body.active, estopEpoch: estopCalls.length });
        }
        return Response.json({ estop: stopped, runDriverRunning: true, classBEnabled: false });
      }),
    );

    renderWithClient(
      <>
        <AmbientTopBar enableLiveEstopStatus={false} />
        <StopAllDialog live={false} />
      </>,
      createMockClient(),
      {
        withRouter: true,
      },
    );

    expect(await screen.findByTestId("ambient-needs-you")).toBeTruthy();

    fireEvent.click(screen.getByTestId("ambient-palette-trigger"));
    expect(useUiStore.getState().paletteOpen).toBe(true);

    expect(screen.queryByTestId("ambient-estop-btn")).toBeNull();
    fireEvent.click(screen.getByTestId("ambient-actions"));
    fireEvent.click(await screen.findByTestId("ambient-estop-btn"));
    const dialog = await screen.findByTestId("ambient-estop-dialog");
    fireEvent.click(within(dialog).getByTestId("ambient-estop-confirm"));

    await waitFor(() => expect(estopCalls).toHaveLength(1));
    expect(estopCalls[0]?.active).toBe(true);
    expect(await screen.findByTestId("ambient-estop-latched")).toBeTruthy();

    expect(screen.queryByTestId("ambient-estop-btn")).toBeNull();
    fireEvent.click(screen.getByTestId("ambient-actions"));
    fireEvent.click(await screen.findByTestId("ambient-estop-btn"));
    const releaseDialog = await screen.findByTestId("ambient-estop-dialog");
    expect(within(releaseDialog).queryByTestId("ambient-estop-step2")).toBeNull();

    fireEvent.click(within(releaseDialog).getByTestId("ambient-estop-step1"));
    fireEvent.click(within(releaseDialog).getByTestId("ambient-estop-step2"));
    await waitFor(() => expect(estopCalls).toHaveLength(2));
    expect(estopCalls[1]?.active).toBe(false);
    await waitFor(() => expect(screen.queryByTestId("ambient-estop-latched")).toBeNull());
  });

  it("shows the oldest waiting inbox item first in CommandPalette and keeps Bots & Channels links", async () => {
    act(() => {
      useUiStore.setState({ paletteOpen: true });
    });
    renderWithClient(<CommandPalette />, createMockClient(), { withRouter: true });

    const nextWaiting = await screen.findByTestId("palette-next-waiting");
    expect(nextWaiting.textContent).toContain("Next item needing your attention");
    expect(screen.getByText("Bots")).toBeTruthy();
    expect(screen.getByText("Connections & channels")).toBeTruthy();
    expect(screen.getByText("Global E-Stop")).toBeTruthy();
  });

  it("skips snapshot subscription and row computation while CommandPalette is closed and shows latest rows on open", async () => {
    const client = createMockClient();
    const baseSnap = await client.getSnapshot();
    const baseSession = baseSnap.sessions.find((s) => s.role === "agent");
    if (!baseSession) {
      throw new Error("Expected an agent session in mock snapshot");
    }
    const getSnapshotSpy = vi.spyOn(client, "getSnapshot");
    const makeWaitingItem = (id: string, title: string, createdAt: string): InboxItem => ({
      id,
      kind: "message",
      status: "open",
      priority: "normal",
      notify: "needs_you",
      title,
      body: null,
      projectId: null,
      sessionId: null,
      threadId: null,
      itemId: null,
      requestId: null,
      issue: null,
      pr: null,
      automationRunId: null,
      createdAt,
      updatedAt: createdAt,
      resolvedAt: null,
      resolution: null,
    });
    const makeSnapshot = (seq: number, sessionTitle: string, oldestTitle: string) => ({
      ...baseSnap,
      seq,
      inbox: [
        makeWaitingItem(`ib-newer-${seq}`, `Newer waiting ${seq}`, "2026-01-02T00:00:00.000Z"),
        makeWaitingItem(`ib-oldest-${seq}`, oldestTitle, "2026-01-01T00:00:00.000Z"),
      ],
      sessions: [
        ...baseSnap.sessions,
        {
          ...baseSession,
          id: `s-latest-${seq}`,
          title: sessionTitle,
          archivedAt: null,
        },
      ],
    });

    const { queryClient } = renderWithClient(<CommandPalette />, client, { withRouter: true });
    await act(async () => {
      await Promise.resolve();
    });
    expect(getSnapshotSpy).not.toHaveBeenCalled();

    const dateParseSpy = vi.spyOn(Date, "parse");
    act(() => {
      queryClient.setQueryData(
        snapshotKey,
        makeSnapshot(baseSnap.seq + 1, "Intermediate session 1", "Intermediate waiting 1"),
      );
    });
    act(() => {
      queryClient.setQueryData(
        snapshotKey,
        makeSnapshot(baseSnap.seq + 2, "Intermediate session 2", "Intermediate waiting 2"),
      );
    });
    act(() => {
      queryClient.setQueryData(
        snapshotKey,
        makeSnapshot(
          baseSnap.seq + 3,
          "Latest session after updates",
          "Oldest waiting after updates",
        ),
      );
    });

    expect(dateParseSpy).not.toHaveBeenCalled();
    expect(getSnapshotSpy).not.toHaveBeenCalled();
    expect(screen.queryByText("Latest session after updates")).toBeNull();

    act(() => {
      useUiStore.setState({ paletteOpen: true });
    });

    const nextWaiting = await screen.findByTestId("palette-next-waiting");
    expect(nextWaiting.textContent).toContain("Oldest waiting after updates");
    expect(screen.getByText("Latest session after updates")).toBeTruthy();
    expect(dateParseSpy).toHaveBeenCalled();
    expect(getSnapshotSpy).not.toHaveBeenCalled();
  });

  it("walks every session in CommandPalette by keyboard past the first chunk", async () => {
    const { titles, input, selected } = await openPaletteWithSessions(120);
    const seen: string[] = [];
    for (let i = 0; i < 200; i++) {
      const title = selected();
      if (title) seen.push(title);
      fireEvent.keyDown(input, { key: "ArrowDown" });
    }
    expect([...new Set(seen)]).toEqual(titles);
  });

  it("finds a session beyond the first chunk and reaches the last one upward from the end", async () => {
    const { titles, input, selected } = await openPaletteWithSessions(120);
    const last = titles.at(-1);
    expect(screen.queryByText(last ?? "")).toBeNull();
    fireEvent.change(input, { target: { value: "Zebra" } });
    expect(selected()).toBe(last);
    fireEvent.change(input, { target: { value: "" } });
    fireEvent.keyDown(input, { key: "End" });
    expect(selected()).toBeUndefined();
    for (let i = 0; i < 60 && !selected(); i++) fireEvent.keyDown(input, { key: "ArrowUp" });
    expect(selected()).toBe(last);
  });

  it("keeps the selected session when a refetch inserts sessions above it", async () => {
    const { titles, input, selected, queryClient } = await openPaletteWithSessions(60);
    for (let i = 0; i < 80 && selected() !== titles[48]; i++) {
      fireEvent.keyDown(input, { key: "ArrowDown" });
    }
    act(() => {
      queryClient.setQueryData<Snapshot>(snapshotKey, (old) => {
        const base = old?.sessions[0];
        if (!old || !base) return old;
        const arrived = [1, 2].map((n) => ({ ...base, id: `s-new-${n}`, title: `Arrived ${n}` }));
        return { ...old, sessions: [...arrived, ...old.sessions] };
      });
    });
    await screen.findByText("Arrived 1");
    expect(selected()).toBe(titles[48]);
    fireEvent.keyDown(input, { key: "Enter" });
    expect(useUiStore.getState().paletteOpen).toBe(false);
  });

  it("opens StopAllDialog from CommandPalette, keeps failures unlatched, and reflects already-stopped state", async () => {
    const estopCalls: Array<{ active: boolean; reason?: string }> = [];
    const stoppedAt = Date.parse("2026-12-25T02:00:00Z");
    let stopped = false;
    let failStatus: number | null = 403;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url.endsWith("/api/bots/estop")) {
          const body = JSON.parse(String(init?.body ?? "{}")) as {
            active: boolean;
            reason?: string;
          };
          estopCalls.push(body);
          if (failStatus !== null) {
            return Response.json(
              { error: { code: "readonly_forbidden", message: "forbidden" } },
              { status: failStatus },
            );
          }
          stopped = body.active;
          return Response.json({
            ok: true,
            estop: stopped,
            active: stopped,
            estopEpoch: estopCalls.length,
            updatedAt: stoppedAt,
            seq: estopCalls.length,
          });
        }
        if (url.endsWith("/api/bots/status")) {
          return Response.json({
            ok: true,
            estop: stopped,
            updatedAt: stopped ? stoppedAt : 0,
            botCount: 0,
          });
        }
        return Response.json({ bots: [] });
      }),
    );

    renderWithClient(
      <>
        <AmbientTopBar enableLiveEstopStatus={false} />
        <CommandPalette />
        <StopAllDialog live />
      </>,
      createMockClient(),
      { withRouter: true },
    );

    act(() => {
      useUiStore.setState({ paletteOpen: true });
    });
    fireEvent.click(await screen.findByTestId("palette-global-estop"));
    expect(useUiStore.getState().paletteOpen).toBe(false);

    const dialog = await screen.findByTestId("ambient-estop-dialog");
    fireEvent.click(within(dialog).getByTestId("ambient-estop-confirm"));
    expect((await within(dialog).findByRole("alert")).textContent).toContain(
      "보기만 권한에서는 변경할 수 없습니다.",
    );
    expect(stopped).toBe(false);
    expect(screen.queryByTestId("ambient-estop-latched")).toBeNull();

    failStatus = null;
    fireEvent.click(within(dialog).getByTestId("ambient-estop-confirm"));
    await waitFor(() => expect(screen.queryByTestId("ambient-estop-dialog")).toBeNull());
    expect(stopped).toBe(true);
    expect(await screen.findByTestId("ambient-estop-latched")).toBeTruthy();

    act(() => {
      useUiStore.setState({ paletteOpen: true });
    });
    fireEvent.click(await screen.findByTestId("palette-global-estop"));
    const halted = await screen.findByTestId("ambient-estop-dialog");
    expect(await within(halted).findByTestId("ambient-estop-step1")).toBeTruthy();
    await waitFor(() => {
      expect(halted.textContent).toContain("Global E-Stop is on");
      expect(halted.textContent).toContain("Stopped ");
    });
    expect(estopCalls).toEqual([
      { active: true, reason: "shell_ambient_estop_engage" },
      { active: true, reason: "shell_ambient_estop_engage" },
    ]);
  });

  it("renders InboxEntry provenance and unverified agent prose treatment for message items", async () => {
    const now = new Date().toISOString();
    const msg: InboxItem = {
      id: "msg-1",
      kind: "message",
      status: "open",
      priority: "normal",
      notify: "needs_you",
      title: "PM daily summary",
      body: "Completed 3 tasks and opened PR #44.",
      projectId: null,
      sessionId: null,
      threadId: null,
      itemId: null,
      requestId: null,
      issue: null,
      pr: null,
      automationRunId: null,
      createdAt: now,
      updatedAt: now,
      resolvedAt: null,
      resolution: null,
    };
    renderWithClient(<InboxEntry item={msg} />, createMockClient(), { withRouter: true });
    expect(await screen.findByText("PM daily summary")).toBeTruthy();
    expect(screen.getByText("Agent report · unverified")).toBeTruthy();
    expect(screen.getByText("notice")).toBeTruthy();
    cleanup();

    const budgetAlert: InboxItem = {
      ...msg,
      id: "budget:b-day:2026-12-23:exceeded@10",
      title: "12월 23일 예산을 다 썼어요 · 전체 프로젝트 · $30.00 / $10.00",
      body: "예산을 알려 드리기만 해요. 실행은 멈추지 않아요.",
    };
    renderWithClient(<InboxEntry item={budgetAlert} />, createMockClient(), { withRouter: true });
    expect(await screen.findByText(budgetAlert.title)).toBeTruthy();
    expect(screen.getByText("예산을 알려 드리기만 해요. 실행은 멈추지 않아요.")).toBeTruthy();
    expect(screen.queryByText("Agent report · unverified")).toBeNull();
    expect(screen.getByRole("button", { name: "Dismiss" })).toBeTruthy();
  });

  it("renders SearchPage empty state, dispatches short 2-char queries without length blocking, and renders elevated results list", async () => {
    const emptyView = renderWithClient(<SearchPage q="" filters={{}} />, createMockClient(), {
      withRouter: true,
    });
    expect(await screen.findByTestId("search-recent-list")).toBeTruthy();
    emptyView.unmount();

    const shortClient = createMockClient();
    const searchSpy = vi.spyOn(shortClient, "searchTranscripts");
    const shortView = renderWithClient(<SearchPage q="ab" filters={{}} />, shortClient, {
      withRouter: true,
    });
    await waitFor(() => {
      expect(searchSpy).toHaveBeenCalledWith(expect.objectContaining({ q: "ab" }));
    });
    const firstResult = await searchSpy.mock.results[0]?.value;
    if ((firstResult?.hits.length ?? 0) > 0) {
      expect(await screen.findByTestId("search-results-list")).toBeTruthy();
    } else {
      expect(await screen.findByText(/No matches/i)).toBeTruthy();
    }
    expect(screen.queryByText("Keep typing")).toBeNull();
    shortView.unmount();

    renderWithClient(<SearchPage q="request-id guard" filters={{}} />, createMockClient(), {
      withRouter: true,
    });
    expect(await screen.findByTestId("search-results-list")).toBeTruthy();
  });

  it("renders NewSessionPage pre-flight configuration summary chips", async () => {
    renderWithClient(<NewSessionPage projectId="p-storefront" />, createMockClient(), {
      withRouter: true,
    });
    const preflight = await screen.findByTestId("new-session-preflight");
    expect(preflight.textContent).toContain("Project folder");
  });

  it("renders AmbientStatusFooter quota remaining % with warn/out states and dimmed stop when idle", async () => {
    const base = createMockClient();
    const now = new Date().toISOString();
    const limitsPayload: RateLimitsResponse = {
      windows: [
        {
          provider: "claude",
          windowId: "5h",
          label: "5h",
          status: "warning",
          usedPercent: 86,
          usedPercentAt: now,
          resetsAt: null,
          observedAt: now,
          stale: false,
        },
        {
          provider: "codex",
          windowId: "5h",
          label: "5h",
          status: "limited",
          usedPercent: 100,
          usedPercentAt: now,
          resetsAt: null,
          observedAt: now,
          stale: false,
        },
      ],
      warnPercent: 80,
      billing: {},
    };
    vi.spyOn(mockUsageApi, "limits").mockResolvedValue(limitsPayload);
    const client = {
      ...base,
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          sessions: snap.sessions.map((s) =>
            s.status === "running" || s.status === "starting"
              ? { ...s, status: "idle" as const }
              : s,
          ),
        };
      },
    };

    renderWithClient(<AmbientStatusFooter enableLiveQuota />, client, { withRouter: true });

    const claudeMeter = await screen.findByTestId("statusbar-quota-claude");
    expect(claudeMeter.textContent).toContain("14%");
    expect(claudeMeter.hasAttribute("data-warn")).toBe(true);

    const codexMeter = await screen.findByTestId("statusbar-quota-codex");
    expect(codexMeter.textContent).toContain("0%");
    expect(codexMeter.hasAttribute("data-out")).toBe(true);

    fireEvent.click(screen.getByTestId("statusbar-quota-mode"));
    expect(claudeMeter.textContent).toContain("86%");

    const stopBtn = await screen.findByTestId("statusbar-stop-trigger");
    expect(stopBtn.getAttribute("data-idle")).toBe("true");
    fireEvent.click(stopBtn);
    expect(await screen.findByTestId("statusbar-stop-empty")).toBeTruthy();
  });

  it("renders flat ADR-0005 Sidebar (Confirm, Projects, Bots) without a Home entry with Search & Settings footer and relocates global stop", async () => {
    renderWithClient(<Sidebar width={260} />, createMockClient(), { withRouter: true });

    expect(await screen.findByTestId("sidebar-inbox")).toBeTruthy();
    expect(screen.queryByRole("link", { name: /^(Home|홈)$/ })).toBeNull();
    const mark = screen.getByTestId("app-sidebar").querySelector('[data-slot="brand-logo"]');
    expect(mark?.getAttribute("width")).toBe(String(shellMetrics.sidebar.logo));
    expect(mark?.getAttribute("height")).toBe(String(shellMetrics.sidebar.logo));
    expect(screen.getByTestId("sidebar-inbox")).toBeTruthy();
    expect(screen.getByTestId("sidebar-projects")).toBeTruthy();
    expect(screen.getByTestId("sidebar-bots-section")).toBeTruthy();
    expect(screen.getByTestId("sidebar-search-btn")).toBeTruthy();
    expect(screen.getByTestId("sidebar-settings-link")).toBeTruthy();
    expect(screen.queryByTestId("sidebar-channels")).toBeNull();
    expect(screen.queryByTestId("sidebar-toggle-orchestrator")).toBeNull();
    expect(screen.queryByTestId("af-global-hold-button")).toBeNull();
    expect(screen.queryByTestId("statusbar-stop-trigger")).toBeNull();
    expect(screen.queryByTestId("sidebar-status-filter")).toBeNull();
    expect(screen.getByTestId("sidebar-tools-btn")).toBeTruthy();
    expect(screen.getByTestId("sidebar-usage-btn")).toBeTruthy();
  });

  it("renders Inbox 3-pane inspector, 9 kinds breakdown, and strict authority vs bot-prose separation", async () => {
    const now = new Date().toISOString();
    const afItem: InboxItem = {
      id: "af:act-1",
      kind: "approval",
      status: "open",
      priority: "high",
      notify: "needs_you",
      title: "Approve migration script",
      body: "Bot proposed running prisma migrate deploy.",
      projectId: null,
      sessionId: null,
      threadId: null,
      itemId: null,
      requestId: null,
      issue: null,
      pr: null,
      automationRunId: null,
      createdAt: now,
      updatedAt: now,
      resolvedAt: null,
      resolution: {
        af: {
          op: "act",
          body: { action_key: "act-1", run_id: "run-9" },
          action: { op: "approve", label: "Approve" },
        },
      },
    };
    const afView = renderWithClient(<AfInboxCard item={afItem} />, createMockClient(), {
      withRouter: true,
    });
    expect((await afView.findByTestId("af-readonly-badge")).textContent).toContain("검증됨");
    expect(afView.container.querySelector('[data-authority="verified"]')).toBeTruthy();
    expect(afView.container.querySelector('[data-authority="untrusted-bot-text"]')).toBeTruthy();
    afView.unmount();

    renderWithClient(<InboxPage />, createMockClient(), { withRouter: true });
    expect(screen.queryByTestId("inbox-inspector")).toBeNull();
    const firstEntry = (await screen.findAllByRole("article"))[0];
    expect(firstEntry).toBeTruthy();
    fireEvent.mouseDown(firstEntry!);
    const inspector = await screen.findByTestId("inbox-inspector");
    expect(within(inspector).getByTestId("inbox-inspector-af-badge")).toBeTruthy();
    const breakdown = within(inspector).getByTestId("inbox-kind-breakdown");
    expect(breakdown.querySelectorAll("[data-inbox-kind]")).toHaveLength(9);
  });

  it("renders SearchPage borderless hit rows and interactive match-location word chips", async () => {
    renderWithClient(<SearchPage q="request-id guard" filters={{}} />, createMockClient(), {
      withRouter: true,
    });
    const list = await screen.findByTestId("search-results-list");
    expect(list.className).not.toContain("lst");
    expect(list.querySelector("a")).toBeTruthy();

    const chips = await screen.findByTestId("search-location-chips");
    const chipButtons = within(chips).getAllByRole("button");
    expect(chipButtons.length).toBeGreaterThanOrEqual(2);
    const firstLocationChip = chipButtons[1];
    if (firstLocationChip) {
      fireEvent.click(firstLocationChip);
      expect(firstLocationChip.getAttribute("aria-pressed")).toBe("true");
    }
  });
});
