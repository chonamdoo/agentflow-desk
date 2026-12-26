import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotCreateModal } from "@/components/bots/bot-create-modal";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { renderWithClient } from "./utils";

const HEX = "a".repeat(64);

function makeBot(overrides?: Partial<BotRosterItem>): BotRosterItem {
  return {
    botId: "bot-ux-1",
    name: "코딩 도우미",
    role: "저장소 점검 및 초안 작성",
    isPrimary: false,
    status: "idle",
    autonomyLevel: 0,
    soulSha256: HEX,
    modelLabel: "default",
    harnessLabel: "tier-2",
    currentRunId: null,
    ephemeralSessions: [],
    computerState: "idle",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [
      {
        routineId: "daily-triage",
        name: "아침 점검",
        triggerKind: "cron",
        paused: true,
      },
    ],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
    ...overrides,
  };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("Bot UX simplification & Korean slug / plain-Korean permissions", () => {
  it("generates a collision-resistant ASCII slug for Korean and mixed bot names and auto-opens advanced settings on duplicate slug errors", () => {
    const onSubmit = vi.fn();
    const { rerender } = render(
      <BotCreateModal open={true} onSubmit={onSubmit} onCancel={() => {}} />,
    );

    const dialog = screen.getByTestId("bot-create-modal");
    const submitBtn = within(dialog).getByRole("button", {
      name: "Create Bot",
    }) as HTMLButtonElement;
    expect(submitBtn.disabled).toBe(true);

    fireEvent.change(within(dialog).getByLabelText("Bot display name"), {
      target: { value: "코딩 봇" },
    });
    fireEvent.change(within(dialog).getByLabelText("Bot role"), {
      target: { value: "코드 리뷰와 요약" },
    });

    expect(submitBtn.disabled).toBe(false);
    fireEvent.click(submitBtn);

    expect(onSubmit).toHaveBeenCalledTimes(1);
    const submitted = onSubmit.mock.calls[0]?.[0] as {
      displayName: string;
      slug: string;
      autonomyLevel: number;
    };
    expect(submitted.displayName).toBe("코딩 봇");
    expect(submitted.slug).toMatch(/^bot-[0-9a-f]{6}$/);
    expect(submitted.autonomyLevel).toBe(1);

    fireEvent.change(within(dialog).getByLabelText("Bot display name"), {
      target: { value: "AI 코딩 봇" },
    });
    fireEvent.click(submitBtn);
    const mixedSubmitted = onSubmit.mock.calls[1]?.[0] as { slug: string };
    expect(mixedSubmitted.slug).toMatch(/^ai-[0-9a-f]{6}$/);

    const detailsBefore = dialog.querySelector("details");
    expect(detailsBefore?.open).toBe(false);

    rerender(
      <BotCreateModal
        open={true}
        error="bot_already_exists: slug already exists"
        onSubmit={onSubmit}
        onCancel={() => {}}
      />,
    );
    expect(dialog.querySelector("details")?.open).toBe(true);
  });

  it("renders plain-Korean permission labels, 1-click L1 enable button, collapsed overview diagnostics, and routine toggle without a synthetic test-run trigger", () => {
    const onAutonomyChange = vi.fn();
    const onToggleRoutine = vi.fn();
    const onOpenCreateBot = vi.fn();

    renderWithClient(
      <BotWorkspace
        bots={[makeBot()]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onAutonomyChange={onAutonomyChange}
        onToggleRoutine={onToggleRoutine}
        onOpenCreateBot={onOpenCreateBot}
      />,
    );

    expect(screen.queryByTestId("bot-quick-enable-draft-btn")).toBeNull();
    expect(screen.queryByTestId("bot-inspector")).toBeNull();
    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));

    const inspector = screen.getByTestId("bot-inspector");
    const overviewPanel = within(inspector).getByTestId("inspector-panel-overview");
    const overviewDetails = [...overviewPanel.querySelectorAll("details")];
    expect(overviewDetails.map((details) => details.dataset.testid)).toContain(
      "diagnostics-drawer",
    );
    expect(
      overviewDetails.filter((details) => details.open).map((details) => details.dataset.testid),
    ).toEqual(["inspector-disclosure-dashboard"]);

    fireEvent.click(within(inspector).getByRole("tab", { name: "확인 기준" }));
    const permissionsPanel = within(inspector).getByTestId("inspector-panel-permissions");
    const quickDraftBtn = within(permissionsPanel).getByTestId("bot-quick-enable-draft-btn");
    expect(quickDraftBtn.textContent).toBe("위험할 때만 확인 켜기");
    fireEvent.click(quickDraftBtn);
    expect(onAutonomyChange).toHaveBeenCalledWith("bot-ux-1", 1);
    expect(permissionsPanel.textContent).toContain("매번 확인");
    expect(permissionsPanel.textContent).toContain("위험할 때만 확인");
    expect(permissionsPanel.textContent).toContain("바로 실행");
    expect(permissionsPanel.textContent).not.toContain("Action Guards");
    expect(permissionsPanel.textContent).not.toContain("Capabilities");

    fireEvent.click(within(inspector).getByRole("tab", { name: "설정" }));
    const routinesDisclosure = within(inspector).getByTestId("inspector-disclosure-routines");
    fireEvent.click(routinesDisclosure.querySelector("summary") as HTMLElement);
    expect(within(inspector).getByTestId("routine-test-run-daily-triage")).toBeTruthy();
    const toggleBtn = within(inspector).getByTestId("routine-toggle-daily-triage");
    fireEvent.click(toggleBtn);
    expect(onToggleRoutine).toHaveBeenCalledWith("bot-ux-1", "daily-triage", false);
  });
});
