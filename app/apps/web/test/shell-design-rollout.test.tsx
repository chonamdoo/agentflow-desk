import type { InboxItem } from "@codeden/contracts";
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { InboxEntry } from "@/components/inbox/inbox-entry";
import { AmbientTopBar } from "@/components/shell/ambient-bar";
import { CommandPalette } from "@/components/shell/command-palette";
import { Logo } from "@/components/shell/logo";
import { createMockClient } from "@/lib/api/mock";
import { HomePage } from "@/routes/home";
import { NewSessionPage } from "@/routes/new-session";
import { SearchPage } from "@/routes/search";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useUiStore.setState({ paletteOpen: false, shortcutsOpen: false, navOpen: false });
});

describe("D2 Web Shell, Ambient Bar, Palette, Inbox, Search & New Session", () => {
  it("renders the official A-monogram Logo with standard, optical small, and tile variants", () => {
    const standard = renderWithClient(<Logo className="size-6" />);
    const svg = standard.container.querySelector("svg");
    expect(svg?.getAttribute("viewBox")).toBe("0 0 1024 1024");
    expect(svg?.querySelector("path")?.getAttribute("stroke-width")).toBeNull();
    standard.unmount();

    const small = renderWithClient(<Logo className="size-4" small />);
    expect(small.container.querySelector("path")?.getAttribute("stroke-width")).toBe("36");
    small.unmount();

    const tiled = renderWithClient(<Logo className="size-12" tile />);
    expect(tiled.container.querySelector("span")?.className).toContain("bg-[#0b0d12]");
  });

  it("renders AmbientTopBar needs-you pill, opens palette, and enforces 2-step E-Stop release", async () => {
    const estopCalls: Array<{ active: boolean; reason?: string }> = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url.endsWith("/api/bots/estop")) {
          const body = JSON.parse(String(init?.body ?? "{}")) as {
            active: boolean;
            reason?: string;
          };
          estopCalls.push(body);
          return Response.json({ estop: body.active, estopEpoch: estopCalls.length });
        }
        return Response.json({ estop: false, runDriverRunning: true, classBEnabled: false });
      }),
    );

    renderWithClient(<AmbientTopBar enableLiveEstopStatus={false} />, createMockClient(), {
      withRouter: true,
    });

    expect(await screen.findByTestId("ambient-needs-you")).toBeTruthy();

    fireEvent.click(screen.getByTestId("ambient-palette-trigger"));
    expect(useUiStore.getState().paletteOpen).toBe(true);

    fireEvent.click(screen.getByTestId("ambient-estop-btn"));
    const dialog = await screen.findByTestId("ambient-estop-dialog");
    fireEvent.click(within(dialog).getByTestId("ambient-estop-confirm"));

    await waitFor(() => expect(estopCalls).toHaveLength(1));
    expect(estopCalls[0]?.active).toBe(true);
    expect(await screen.findByTestId("ambient-estop-latched")).toBeTruthy();

    fireEvent.click(screen.getByTestId("ambient-estop-btn"));
    const releaseDialog = await screen.findByTestId("ambient-estop-dialog");
    const step2 = within(releaseDialog).getByTestId("ambient-estop-step2") as HTMLButtonElement;
    expect(step2.disabled).toBe(true);

    fireEvent.click(within(releaseDialog).getByTestId("ambient-estop-step1"));
    expect(step2.disabled).toBe(false);

    fireEvent.click(step2);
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
    expect(screen.getByText("Channels")).toBeTruthy();
    expect(screen.getByText("Global E-Stop")).toBeTruthy();
  });

  it("renders HomePage read-only orchestrator badge and suggestion cards", async () => {
    const base = createMockClient();
    const client = {
      ...base,
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          sessions: snap.sessions.filter((s) => s.role !== "orchestrator"),
          roleSessions: { orchestrator: null, pms: snap.roleSessions?.pms ?? {} },
        };
      },
    };
    renderWithClient(<HomePage />, client, { withRouter: true });
    expect(await screen.findByTestId("orchestrator-readonly-badge")).toBeTruthy();
    expect(screen.getByText("What should we build?")).toBeTruthy();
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
  });

  it("renders SearchPage empty states and elevated results list", async () => {
    const emptyView = renderWithClient(<SearchPage q="" filters={{}} />, createMockClient(), {
      withRouter: true,
    });
    expect(await screen.findByText("Search every transcript")).toBeTruthy();
    emptyView.unmount();

    const shortView = renderWithClient(<SearchPage q="ab" filters={{}} />, createMockClient(), {
      withRouter: true,
    });
    expect(await screen.findByText("Keep typing")).toBeTruthy();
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
    expect(preflight.textContent).toContain("New worktree");
  });
});
