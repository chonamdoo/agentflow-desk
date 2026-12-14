import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { MobileNavDrawer } from "@/components/shell/mobile-nav";
import { SidebarFooter } from "@/components/shell/sidebar/sidebar-footer";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { useThemeStore } from "@/stores/theme";
import { useUiStore } from "@/stores/ui";

function renderDrawer() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const rootRoute = createRootRoute({
    component: () => (
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={createMockClient()}>
          <TooltipProvider>
            <MobileNavDrawer />
          </TooltipProvider>
        </ClientProvider>
      </QueryClientProvider>
    ),
  });
  const router = createRouter({
    routeTree: rootRoute,
    history: createMemoryHistory({ initialEntries: ["/"] }),
  });
  return render(<RouterProvider router={router} />);
}

describe("MobileNavDrawer Escape dismissal with SidebarFooter actions", () => {
  beforeEach(() => {
    useThemeStore.setState({ preference: "dark" });
    useUiStore.setState({ navOpen: false });
  });

  afterEach(() => {
    cleanup();
    useUiStore.setState({ navOpen: false });
  });

  it("closes mobile-nav on a single Escape press after focusing and clicking the theme toggle inside the drawer", async () => {
    renderDrawer();
    await waitFor(() => {
      expect(useUiStore.getState().navOpen).toBe(false);
    });

    act(() => {
      useUiStore.getState().setNavOpen(true);
    });
    const drawer = await screen.findByTestId("mobile-nav");
    expect(drawer.getAttribute("data-state")).toBe("open");

    const themeBtn = screen.getByRole("button", { name: /라이트 테마|Light theme/i });
    fireEvent.click(themeBtn);
    fireEvent.focus(themeBtn);
    expect(useThemeStore.getState().preference).toBe("light");
    expect(document.querySelector('[data-slot="tooltip-content"]')).toBeNull();

    fireEvent.keyDown(document, { key: "Escape", code: "Escape" });

    await waitFor(() => {
      expect(useUiStore.getState().navOpen).toBe(false);
      expect(screen.queryByTestId("mobile-nav")).toBeNull();
    });
  });

  it("keeps desktop SidebarFooter tooltip available when mounted outside MobileNavDrawer", async () => {
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={createMockClient()}>
          <TooltipProvider>
            <SidebarFooter />
          </TooltipProvider>
        </ClientProvider>
      </QueryClientProvider>,
    );
    const themeBtn = screen.getByRole("button", { name: /라이트 테마|Light theme/i });
    fireEvent.focus(themeBtn);
    await waitFor(() => {
      expect(document.querySelector('[data-slot="tooltip-content"]')).toBeTruthy();
    });
  });
});
