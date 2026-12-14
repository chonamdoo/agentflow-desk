import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { PageHeader } from "@/routes/page-header";
import { SettingsPage } from "@/routes/settings";

async function renderAt(initialEntries: string[], initialIndex?: number) {
  const root = createRootRoute({ component: () => <Outlet /> });
  const homeRoute = createRoute({
    getParentRoute: () => root,
    path: "/",
    component: () => <div data-testid="home-route">Home</div>,
  });
  const inboxRoute = createRoute({
    getParentRoute: () => root,
    path: "/inbox",
    component: () => <div data-testid="inbox-route">Inbox</div>,
  });
  const settingsRoute = createRoute({
    getParentRoute: () => root,
    path: "/settings/$section",
    component: function SettingsRoute() {
      const { section } = settingsRoute.useParams();
      return <SettingsPage section={section} />;
    },
  });
  const router = createRouter({
    routeTree: root.addChildren([homeRoute, inboxRoute, settingsRoute]),
    history: createMemoryHistory({
      initialEntries,
      initialIndex: initialIndex ?? initialEntries.length - 1,
    }),
  });
  render(
    <ClientProvider client={createMockClient()}>
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <RouterProvider router={router} />
      </QueryClientProvider>
    </ClientProvider>,
  );
  return router;
}

describe("PageHeader and SettingsPage back navigation", () => {
  it("renders optional Back button in PageHeader only when onBack is provided", () => {
    const onBack = vi.fn();
    const { rerender } = render(<PageHeader title="General" />);
    expect(screen.queryByRole("button", { name: "Back" })).toBeNull();

    rerender(<PageHeader title="General" onBack={onBack} />);
    const backButton = screen.getByRole("button", { name: "Back" });
    expect(backButton.getAttribute("title")).toBe("Back");
    fireEvent.click(backButton);
    expect(onBack).toHaveBeenCalledTimes(1);
  });

  it("navigates back through router history from SettingsPage when prior history exists", async () => {
    const router = await renderAt(["/inbox"]);
    await screen.findByTestId("inbox-route");
    await router.navigate({ to: "/settings/$section", params: { section: "about" } });
    const backButton = await screen.findByTestId("settings-exit-btn");
    expect(backButton.textContent).toContain("Back to work");
    fireEvent.click(backButton);
    await waitFor(() => expect(screen.getByTestId("inbox-route")).toBeTruthy());
  });

  it("falls back to home route when SettingsPage is opened directly without history", async () => {
    await renderAt(["/settings/about"]);
    const backButton = await screen.findByTestId("settings-exit-btn");
    fireEvent.click(backButton);
    await waitFor(() => expect(screen.getByTestId("home-route")).toBeTruthy());
  });
});
