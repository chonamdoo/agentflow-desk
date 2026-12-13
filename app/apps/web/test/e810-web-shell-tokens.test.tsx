import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { AmbientStatusFooter, AmbientTopBar } from "@/components/shell/ambient-bar";
import { MobileBottomNav, MobileNavDrawer } from "@/components/shell/mobile-nav";
import { rowActive, rowBase } from "@/components/shell/sidebar/nav-row";
import { SidebarFooter } from "@/components/shell/sidebar/sidebar-footer";
import { TooltipProvider } from "@/components/ui/tooltip";
import { createMockClient } from "@/lib/api/mock";
import { SIDEBAR } from "@/stores/layout";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

const WEB_ROOT = resolve(import.meta.dirname, "..");

afterEach(() => {
  cleanup();
  useUiStore.setState({ navOpen: false });
});

describe("e810204d4 web common shell and global palette SSOT alignment", () => {
  it("defines exact e810204d4 light, dark, and mobile palette, WCAG AA fg4, @layer base focus, and shell tokens", () => {
    const css = readFileSync(resolve(WEB_ROOT, "src/index.css"), "utf8");

    for (const token of [
      "--paper: #fcfbfd;",
      "--rail: #f4f3f8;",
      "--ink: #222031;",
      "--fg4: #6f6b80;",
      "--e810-accent: #6442ba;",
      "--wash: #ebe5fd;",
      "--on-wash: #4c2e86;",
      "--action: #6745bf;",
      "--primary: #6745bf;",
      "--line: #dfdfe8;",
      "--halt-bg: #ffeae9;",
      "--halt-ink: #b93124;",
      "--paper: #1c1b22;",
      "--rail: #22212a;",
      "--s1: #282731;",
      "--soft: #353440;",
      "--ink: #f4f2fa;",
      "--e810-accent: #c5adff;",
      "--wash: #42365e;",
      "--on-wash: #e5d9ff;",
      "--action: #b69af8;",
      "--primary: #b69af8;",
      "--line: #3d3b49;",
      "--halt-bg: #482b32;",
      "--halt-ink: #ffb4b7;",
      "--paper: #f5f4fa;",
      "--paper: #1b1a21;",
      "--line: #393741;",
      "--line: #dedbe9;",
      "--t-body: 15px;",
      "letter-spacing: -0.022em;",
      "outline: 2px solid var(--ring);",
      "box-shadow: none;",
      "--mobile-nav-bg: #ffffff;",
      "--mobile-nav-border: #dedbe9;",
      "--mobile-nav-active-bg: #e2d6fc;",
      "--mobile-nav-active-fg: #4c2e86;",
      "--mobile-nav-bg: #27262f;",
      "--mobile-nav-border: #393741;",
      "--mobile-nav-active-bg: #403359;",
      "--mobile-nav-active-fg: #c9afff;",
      "border-radius: 35px;",
      "height: 54px;",
      "min-height: 44px;",
      "env(safe-area-inset-bottom)",
    ]) {
      expect(css).toContain(token);
    }

    const baseLayerBlock = css.slice(css.lastIndexOf("@layer base {"));
    expect(baseLayerBlock).toContain("html body {");
    expect(baseLayerBlock).toContain("html body::before {");
    expect(baseLayerBlock).toContain(":focus-visible {");
    expect(baseLayerBlock.indexOf(":focus-visible {")).toBeLessThan(
      baseLayerBlock.indexOf('[data-e810-shell="true"] [data-testid="app-sidebar"]'),
    );

    const appShell = readFileSync(resolve(WEB_ROOT, "src/components/shell/app-shell.tsx"), "utf8");
    expect(appShell).toContain('data-e810-shell="true"');
  });

  it("aligns sidebar default width, NavRow active wash, AmbientTopBar 56px height, AmbientStatusFooter 30px height, and compact footer settings button", async () => {
    expect(SIDEBAR.default).toBe(236);
    expect(SIDEBAR.min).toBe(220);
    expect(SIDEBAR.max).toBe(420);

    expect(rowBase).toContain("min-h-[39px]");
    expect(rowBase).toContain("pointer-coarse:min-h-11");
    expect(rowBase).toContain("rounded-[11px]");
    expect(rowBase).toContain("text-[14px]");
    expect(rowActive).toContain("bg-[var(--wash)]");
    expect(rowActive).toContain("text-[var(--on-wash)]");

    renderWithClient(
      <TooltipProvider>
        <AmbientTopBar enableLiveEstopStatus={false} />
        <AmbientStatusFooter />
        <SidebarFooter compact />
      </TooltipProvider>,
      createMockClient(),
      { withRouter: true },
    );

    const topbar = await screen.findByTestId("ambient-bar");
    expect(topbar.className).toContain("sm:h-14");
    expect(topbar.className).toContain("bg-[var(--bg)]");
    expect(topbar.className).toContain("border-[var(--line)]");
    expect(screen.getByTestId("ambient-route-title").textContent).toBeTruthy();

    const paletteTrigger = screen.getByTestId("ambient-palette-trigger");
    expect(paletteTrigger.textContent).toMatch(/Search|검색/);

    const estop = screen.getByTestId("ambient-estop-btn");
    expect(estop.className).toContain("hover:bg-[var(--halt-bg)]");
    expect(estop.className).toContain("hover:text-[var(--halt-ink)]");

    const footer = screen.getByTestId("ambient-footer");
    expect(footer.className).toContain("h-[30px]");

    const settingsLink = screen.getByRole("link", { name: /settings|설정/i });
    expect(settingsLink.className).toContain("size-8");
    expect(settingsLink.className).toContain("pointer-coarse:size-11");
    expect(settingsLink.className).toContain("rounded-[10px]");
  });

  it("renders MobileBottomNav 5-tab floating bar with real route navigation and active state updates", async () => {
    renderWithClient(
      <TooltipProvider>
        <MobileBottomNav />
      </TooltipProvider>,
      createMockClient(),
      { withRouter: true },
    );

    const nav = await screen.findByTestId("mobile-bottom-nav");
    const pill = screen.getByTestId("mobile-bottom-nav-pill");
    const tabs = pill.querySelectorAll("a");
    expect(nav.className).toContain("md:hidden");
    expect(tabs).toHaveLength(5);

    const homeTab = screen.getByTestId("mobile-tab-home");
    const inboxTab = screen.getByTestId("mobile-tab-inbox");
    const workTab = screen.getByTestId("mobile-tab-work");
    const botsTab = screen.getByTestId("mobile-tab-bots");
    const settingsTab = screen.getByTestId("mobile-tab-settings");

    expect(homeTab.getAttribute("aria-current")).toBe("page");
    expect(homeTab.getAttribute("data-active")).toBe("true");
    expect(workTab.getAttribute("href")).toBeTruthy();

    fireEvent.click(botsTab);
    await waitFor(() => {
      expect(botsTab.getAttribute("aria-current")).toBe("page");
      expect(botsTab.getAttribute("data-active")).toBe("true");
      expect(homeTab.getAttribute("data-active")).toBe("false");
    });

    fireEvent.click(inboxTab);
    await waitFor(() => {
      expect(inboxTab.getAttribute("aria-current")).toBe("page");
    });

    fireEvent.click(settingsTab);
    await waitFor(() => {
      expect(settingsTab.getAttribute("aria-current")).toBe("page");
    });
  });

  it("marks MobileNavDrawer SheetContent portal with data-e810-shell='true' so sidebar styling applies inside portal", async () => {
    renderWithClient(
      <TooltipProvider>
        <div data-testid="mobile-nav-host" />
        <MobileNavDrawer />
      </TooltipProvider>,
      createMockClient(),
      { withRouter: true },
    );

    await screen.findByTestId("mobile-nav-host");
    act(() => {
      useUiStore.setState({ navOpen: true });
    });

    const drawer = await screen.findByTestId("mobile-nav");
    expect(drawer.getAttribute("data-e810-shell")).toBe("true");
  });
});
