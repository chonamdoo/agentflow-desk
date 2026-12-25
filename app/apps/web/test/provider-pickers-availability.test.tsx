import type { Session } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { HandoffDialog } from "@/components/thread/handoff-dialog";
import { createMockClient } from "@/lib/api/mock";
import { sessions as fixtureSessions } from "@/lib/api/mock/fixtures/sessions";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

/**
 * #255: the provider pickers outside the model picker don't say which providers can run. In the
 * mock world Codex is installed but not signed in (`fixtures/ops.ts`), and every other agent
 * provider is ready.
 */

const toast = vi.hoisted(() =>
  Object.assign(vi.fn(), {
    success: vi.fn(),
    error: vi.fn(),
    warning: vi.fn(),
    loading: vi.fn(() => "loading-1"),
  }),
);
vi.mock("sonner", () => ({ toast }));

afterEach(() => act(() => useUiStore.getState().setHandoff(null)));

/** A finished Claude agent session with work to hand off. */
const claudeSession = (() => {
  const found = fixtureSessions.find(
    (s) =>
      s.role === "agent" &&
      s.provider === "claude" &&
      s.status === "completed" &&
      s.branch &&
      s.rootThreadId,
  );
  if (!found) throw new Error("no finished Claude fixture session");
  return found as Session;
})();

/** Wait until the mock's setup checks have loaded, so availability is known. */

describe("hand-off dialog and provider availability (#255)", () => {
  it("says a signed-out target can't run and doesn't hand off to it", async () => {
    const client = createMockClient();
    const handoff = vi.spyOn(client, "handoffSession");
    renderWithClient(<HandoffDialog />, client, { withRouter: true });
    act(() => useUiStore.getState().setHandoff({ sessionId: claudeSession.id, provider: "codex" }));
    const dialog = await screen.findByTestId("handoff-dialog");

    await waitFor(() => expect(within(dialog).getByText(/not signed in/i)).toBeTruthy(), {
      timeout: 2000,
    });
    // The fix is named, and the check can be run again.
    expect(within(dialog).getByText("codex login")).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: "Check again" })).toBeTruthy();
    const submit = within(dialog).getByRole("button", { name: /^Continue in new Codex/ });
    expect((submit as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(submit);
    expect(handoff).not.toHaveBeenCalled();
  });
});
