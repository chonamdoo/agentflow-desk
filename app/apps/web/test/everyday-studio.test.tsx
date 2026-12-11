import type { Session } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { SessionComposer } from "@/components/composer/composer";
import { EverydayPromoteMenu } from "@/components/thread/promote-everyday";
import { createMockClient } from "@/lib/api/mock";
import { sessions as fixtureSessions } from "@/lib/api/mock/fixtures/sessions";
import { canReview, forkSupported } from "@/lib/session-availability";
import { hasRightPanel } from "@/lib/session-workspace";
import { ThinkPage } from "@/routes/think";
import { renderWithClient } from "./utils";

const toast = vi.hoisted(() =>
  Object.assign(vi.fn(), {
    success: vi.fn(),
    error: vi.fn(),
    warning: vi.fn(),
    loading: vi.fn(() => "loading-1"),
  }),
);
vi.mock("sonner", () => ({ toast }));

function makeEverydaySession(): Session {
  const base = fixtureSessions[0];
  if (!base) throw new Error("missing fixture session");
  return {
    ...base,
    id: "s-everyday-1",
    projectId: null,
    role: "agent",
    sessionMode: "ideation",
    lens: "devils_advocate",
    worktreePath: null,
    branch: null,
    baseBranch: null,
    cwd: "/tmp/codeden/everyday-workspace",
    title: "Pricing Brainstorm",
    purpose: "Stress test pricing tiers",
  };
}

describe("Everyday / Think Studio UI", () => {
  it("dispatches startSession with projectId null, sessionMode ideation, and selected lens chip", async () => {
    const client = createMockClient();
    const startSpy = vi
      .spyOn(client, "startSession")
      .mockResolvedValue({ status: "started", sessionId: "s-everyday-new" });

    renderWithClient(<ThinkPage />, client, { withRouter: true });

    expect(await screen.findByText("Scratch workspace separate from your projects")).toBeTruthy();
    const lensChip = await screen.findByTestId("everyday-lens-devils_advocate");
    fireEvent.click(lensChip);
    expect(lensChip.getAttribute("aria-pressed")).toBe("true");

    const textarea = screen.getByTestId("everyday-prompt-input");
    fireEvent.change(textarea, { target: { value: "Challenge our Q3 launch plan" } });

    const startBtn = screen.getByTestId("everyday-start-button");
    fireEvent.click(startBtn);

    await waitFor(() => {
      expect(startSpy).toHaveBeenCalledWith({
        projectId: null,
        role: "agent",
        sessionMode: "ideation",
        lens: "devils_advocate",
        input: { text: "Challenge our Q3 launch plan" },
      });
    });
  });

  it.each([
    ["supervised", "Scratch workspace"],
    ["read_only", "Scratch workspace · Read-only"],
  ] as const)("labels the scratch workspace for %s autonomy", async (autonomy, label) => {
    const session = { ...makeEverydaySession(), autonomy };
    renderWithClient(<SessionComposer session={session} running={false} />);
    expect((await screen.findByTestId("execution-location-bar")).textContent).toBe(label);
  });

  it("hides git/workbench panels and actions for everyday sessions and renders Promote controls", async () => {
    const everyday = makeEverydaySession();
    const client = createMockClient();
    const promoteSpy = vi.spyOn(client, "promoteSession");

    expect(hasRightPanel(everyday)).toBe(false);
    expect(forkSupported(everyday, undefined)).toBe(false);
    expect(canReview(everyday)).toBe(false);

    renderWithClient(<EverydayPromoteMenu session={everyday} />, client, { withRouter: true });

    expect((await screen.findByTestId("everyday-lens-badge")).textContent).toContain(
      "Devil's Advocate",
    );
    const trigger = await screen.findByTestId("everyday-promote-trigger");
    fireEvent.pointerDown(trigger);
    fireEvent.click(trigger);

    const promoteNote = await screen.findByTestId("promote-to-note");
    fireEvent.click(promoteNote);

    await waitFor(() => {
      expect(promoteSpy).toHaveBeenCalledWith(everyday.id, { target: "note" });
    });
  });
});
