import type { Session } from "@codeden/contracts";
import { fireEvent, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ThreadHeader } from "@/components/thread/thread-header";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { useLiveSurfaceStore } from "@/stores/live-surface";
import { renderWithClient } from "./utils";

const toast = vi.hoisted(() =>
  Object.assign(vi.fn(), {
    success: vi.fn(),
    error: vi.fn(),
    warning: vi.fn(),
    loading: vi.fn(),
  }),
);
vi.mock("sonner", () => ({ toast }));

const agent = (status: Session["status"]): Session =>
  makeSession({
    id: "s-checkout",
    projectId: "p-storefront",
    role: "agent",
    status,
    provider: "claude",
    model: "opus",
    purpose: "Fix flaky checkout e2e test",
    workKey: "issue:142",
  });

async function menuItems(session: Session): Promise<string[]> {
  renderWithClient(<ThreadHeader session={session} running={false} />, createMockClient(), {
    withRouter: true,
  });
  const trigger = await screen.findByRole("button", { name: "More" });
  fireEvent.keyDown(trigger, { key: "Enter" });
  const items = await screen.findAllByRole("menuitem");
  return items.map((item) => item.textContent?.trim() ?? "");
}

describe("thread header ⋯ menu (#116)", () => {
  it.each(["completed", "idle", "failed", "interrupted", "stopped"] as const)(
    "offers no Stop session on a %s session",
    async (status) => {
      const labels = await menuItems(agent(status));
      expect(labels.some((l) => /Archive session/.test(l))).toBe(true);
      expect(labels.some((l) => /Stop session/.test(l))).toBe(false);
    },
  );

  it.each(["running", "waiting"] as const)(
    "offers Stop session while the session is %s",
    async (status) => {
      const labels = await menuItems(agent(status));
      expect(labels.some((l) => /Stop session/.test(l))).toBe(true);
    },
  );

  it("keeps More menu clickable and keyboard-accessible while disabling only thread toggle during expanded desktop mirror", async () => {
    const session = agent("running");
    const prevWidth = window.innerWidth;
    Object.defineProperty(window, "innerWidth", { value: 1440, configurable: true });
    useLiveSurfaceStore.setState({
      open: true,
      expanded: true,
      sessionId: session.id,
      surfaceId: "surf-1",
    });
    try {
      renderWithClient(<ThreadHeader session={session} running={true} />, createMockClient(), {
        withRouter: true,
      });
      const more = await screen.findByRole("button", { name: "More" });
      expect((more as HTMLButtonElement).disabled).toBe(false);
      expect(more.closest("[inert]")).toBeNull();
      const threadToggle = screen.getByRole("button", { name: /Toggle details panel|panel/i });
      expect((threadToggle as HTMLButtonElement).disabled).toBe(true);
      fireEvent.keyDown(more, { key: "Enter" });
      const items = await screen.findAllByRole("menuitem");
      expect(items.length).toBeGreaterThan(0);
    } finally {
      Object.defineProperty(window, "innerWidth", { value: prevWidth, configurable: true });
      useLiveSurfaceStore.setState({
        open: false,
        expanded: false,
        sessionId: null,
        surfaceId: null,
      });
    }
  });
});
