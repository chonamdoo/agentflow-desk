import type { PackInstallPreview } from "@codeden/contracts/bots";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotCreateModal } from "@/components/bots/bot-create-modal";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { fetchBotsInitialHydration } from "@/components/bots/bots-api";
import { BotPackInstallerModal } from "@/components/bots/p45-pages/BotPackInstallerModal";
import { renderWithClient } from "./utils";

const HEX = "a".repeat(64);

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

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
        precheckStatus: "paused",
        lastTickResult: "paused",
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

  it("derives project display name from path basename when p.name is omitted instead of showing hash id", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
      if (path === "/api/af/state") {
        return jsonResponse({
          projects: [
            { id: "299774561c21", path: "/Users/namdoo/agentflow-desk" },
            { id: "win-1", path: "C:\\repos\\agentflow-core\\" },
          ],
        });
      }
      return jsonResponse({});
    });

    const hydrated = await fetchBotsInitialHydration();
    await waitFor(() => {
      expect(hydrated.afProjects?.map((p) => p.name)).toEqual(["agentflow-desk", "agentflow-core"]);
    });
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

    const quickDraftBtn = screen.getByTestId("bot-quick-enable-draft-btn");
    expect(quickDraftBtn.textContent).toBe("위험할 때만 확인 켜기");
    fireEvent.click(quickDraftBtn);
    expect(onAutonomyChange).toHaveBeenCalledWith("bot-ux-1", 1);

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

  it("collapses verification manifest details by default in BotPackInstallerModal", () => {
    const preview: PackInstallPreview = {
      intentId: "intent-ux-1",
      packName: "Coding Coordinator Bot",
      sourceFormat: "native_recipe_v2",
      bundleSha256: HEX,
      previewSha256: "b".repeat(64),
      targetAutonomyLevel: 0,
      routinesPaused: true,
      scriptsInert: true,
      enabledCapabilities: [],
      skillsCount: 0,
      blockers: [],
      lossReport: {
        droppedFields: [],
        droppedMultiAgentTopology: false,
        warnings: [],
      },
    };

    render(
      <BotPackInstallerModal preview={preview} onConfirmInstall={() => {}} onCancel={() => {}} />,
    );

    const modal = screen.getByTestId("bot-pack-installer-modal");
    const details = modal.querySelector("details");
    expect(details).not.toBeNull();
    expect(details?.open).toBe(false);
    expect(screen.getByTestId("pack-bundle-sha").textContent).toBe(HEX);
    const confirmBtn = within(modal).getByRole("button", { name: "안전 모드로 추가" });
    expect(confirmBtn.textContent).toBe("안전 모드로 추가");
  });

  it("shows plain 2-mode write selector in BotCreateModal and BotWorkspace without L0-L3 labels", () => {
    const onSubmit = vi.fn();
    render(<BotCreateModal open={true} onSubmit={onSubmit} onCancel={() => {}} />);

    const dialog = screen.getByTestId("bot-create-modal");
    const writeSection = within(dialog).getByTestId("create-bot-write-mode-section");
    expect(writeSection.textContent).toContain("읽기 전용");
    expect(writeSection.textContent).toContain("작업 폴더 수정");
    expect(dialog.textContent).not.toMatch(/\bL[0-3]\b/);

    fireEvent.change(within(dialog).getByLabelText("Bot display name"), {
      target: { value: "디자인 봇" },
    });
    fireEvent.change(within(dialog).getByLabelText("Bot role"), {
      target: { value: "화면 수정 도우미" },
    });
    fireEvent.click(within(dialog).getByTestId("create-bot-write-mode-workspace_write"));
    fireEvent.click(within(dialog).getByRole("button", { name: "Create Bot" }));

    expect(onSubmit).toHaveBeenCalledWith(
      expect.objectContaining({
        displayName: "디자인 봇",
        writeMode: "workspace_write",
      }),
    );

    cleanup();

    const onWriteModeChange = vi.fn();
    renderWithClient(
      <BotWorkspace
        bots={[makeBot({ writeMode: "read_only" })]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onWriteModeChange={onWriteModeChange}
      />,
    );

    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));
    const inspector = screen.getByTestId("bot-inspector");
    fireEvent.click(within(inspector).getByRole("tab", { name: "확인 기준" }));
    const writeSelector = within(inspector).getByTestId("bot-write-mode-selector");
    expect(writeSelector.textContent).toContain("읽기 전용");
    expect(writeSelector.textContent).toContain("작업 폴더 수정");
    expect(inspector.textContent).not.toMatch(/\bL[0-3]\b/);

    fireEvent.click(within(writeSelector).getByTestId("bot-write-mode-workspace_write"));
    expect(onWriteModeChange).toHaveBeenCalledWith("bot-ux-1", "workspace_write");
  });
});
