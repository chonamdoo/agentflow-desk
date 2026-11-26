import type { DesktopRemoteDisconnect } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AppShell } from "@/components/shell/app-shell";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { platform } from "@/lib/platform";

afterEach(() => {
  vi.restoreAllMocks();
});

describe("CD-8 remote disconnect propagation in AppShell", () => {
  it("renders disconnect banner and marks UI surfaces inert/disabled on disconnect event", async () => {
    let listener: ((info: DesktopRemoteDisconnect | null) => void) | undefined;
    vi.spyOn(platform, "remoteDisconnect").mockResolvedValue(null);
    vi.spyOn(platform, "onRemoteDisconnect").mockImplementation((cb) => {
      listener = cb;
      return () => {
        listener = undefined;
      };
    });

    const root = createRootRoute({ component: AppShell });
    const home = createRoute({
      getParentRoute: () => root,
      path: "/",
      component: () => <button type="button">Send</button>,
    });
    const router = createRouter({
      routeTree: root.addChildren([home]),
      history: createMemoryHistory({ initialEntries: ["/"] }),
    });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });

    render(
      <ClientProvider client={createMockClient()}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    await screen.findByRole("button", { name: "Send" });
    expect(screen.queryByTestId("remote-disconnect-banner")).toBeNull();

    const disconnect: DesktopRemoteDisconnect = {
      reason: "ssh_exit",
      exitCode: 255,
      signal: null,
      lastSeenAt: "2026-11-27T08:05:00.000Z",
      bannerText: "연결 끊김 — 08:05:00 기준",
    };
    act(() => listener?.(disconnect));

    const banner = await screen.findByTestId("remote-disconnect-banner");
    expect(banner.textContent).toContain("연결 끊김 — 08:05:00 기준");
    const surface = screen.getByTestId("remote-disconnected-surface");
    expect(surface.getAttribute("aria-disabled")).toBe("true");
    expect(surface.hasAttribute("inert")).toBe(true);

    act(() => listener?.(null));
    expect(screen.queryByTestId("remote-disconnect-banner")).toBeNull();
    expect(screen.queryByTestId("remote-disconnected-surface")).toBeNull();
  });
});
