import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { StartComposer } from "@/components/orchestration/role-chat";
import { AmbientStatusFooter, AmbientTopBar } from "@/components/shell/ambient-bar";
import { resolveShellRoute } from "@/components/shell/shell-routes";
import { Sidebar } from "@/components/shell/sidebar/sidebar";
import { createMockClient } from "@/lib/api/mock";
import { SchedulesPage } from "@/routes/schedules";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useLocaleStore.getState().setLanguage("en");
});

describe("#1042 shared web shell parity (real routes and controls)", () => {
  it("resolves /schedules route and renders sidebar 일정 item + filter shortcut", async () => {
    expect(resolveShellRoute("/schedules")).toEqual({
      titleKey: "nav.schedules",
      customTitle: null,
      showMobileBottomNav: true,
      mobileTab: null,
    });
    useLocaleStore.getState().setLanguage("ko");
    renderWithClient(<Sidebar width={240} enableLiveBots={false} />, createMockClient(), {
      withRouter: true,
    });

    const schedulesIcon = await screen.findByTestId("sidebar-schedules");
    expect(schedulesIcon.closest("a")?.getAttribute("href")).toBe("/schedules");
    expect(screen.getByTestId("sidebar-tree-root").textContent).toContain("일정");
    expect(screen.getByTestId("sidebar-tree-root").textContent).toContain("운영 점검");
    expect(screen.getByTestId("sidebar-filter-input")).toBeTruthy();
  });

  it("renders SchedulesPage with real upcoming runs and project links", async () => {
    const client = createMockClient();
    const upcomingSpy = vi.spyOn(client.automations, "upcoming").mockResolvedValue([
      {
        automationId: "auto-1",
        name: "Daily check",
        projectId: "p-storefront",
        at: new Date(Date.now() + 3600_000).toISOString(),
        workKey: "task:daily-check",
        skipped: false,
      },
    ]);

    renderWithClient(<SchedulesPage />, client, { withRouter: true });
    expect(await screen.findByText("Daily check")).toBeTruthy();
    expect(upcomingSpy).toHaveBeenCalledWith(undefined, 20);
  });

  it("opens real AmbientTopBar connection popover with network and channel links", async () => {
    renderWithClient(<AmbientTopBar enableLiveEstopStatus={false} />, createMockClient(), {
      withRouter: true,
    });

    const trigger = await screen.findByTestId("ambient-connection-menu");
    fireEvent.click(trigger);

    const popover = await screen.findByTestId("ambient-connection-popover");
    const links = Array.from(popover.querySelectorAll("a")).map((a) => a.getAttribute("href"));
    expect(links).toContain("/settings/network");
    expect(links).toContain("/channels");
  });

  it("renders today usage and confirm count in AmbientStatusFooter while preserving idle state", async () => {
    const base = createMockClient();
    const idleClient = {
      ...base,
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          inbox: [],
          sessions: snap.sessions.map((s) => ({ ...s, status: "idle" as const })),
          af: snap.af ? { ...snap.af, runs: [], hold: null } : snap.af,
        };
      },
    };
    useConnectionStore.setState({ socket: "open" });
    renderWithClient(<AmbientStatusFooter enableLiveQuota={false} />, idleClient, {
      withRouter: true,
    });

    const footer = await screen.findByTestId("ambient-footer");
    expect(footer.getAttribute("data-idle")).toBe("true");
    const todayLink = screen.getByTestId("statusbar-today");
    expect(todayLink.getAttribute("href")).toBe("/reports");
    expect(todayLink.textContent).toContain("$0.00");
    const confirmLink = screen.getByTestId("statusbar-needs-you");
    expect(confirmLink.getAttribute("href")).toBe("/inbox");
    expect(confirmLink.textContent).toContain("0");
  });

  it("auto-focuses Home orchestrator StartComposer on desktop initial mount", async () => {
    renderWithClient(<StartComposer kind="orchestrator" projectId={null} />, createMockClient(), {
      withRouter: true,
    });
    const ta = await screen.findByRole("textbox");
    await waitFor(() => expect(document.activeElement).toBe(ta));
  });
});
