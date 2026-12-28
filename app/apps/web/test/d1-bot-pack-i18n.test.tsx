import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  matchesPackSearchAlias,
  resolveBuiltinPackId,
  resolveLocalizedPackCopy,
} from "@/components/bots/bot-pack-copy";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { translate } from "@/lib/i18n";
import { useLocaleStore } from "@/stores/locale";
import { ClientWrapper } from "./utils";

const HEX_A = "a".repeat(64);

function makeBot(overrides?: Partial<BotRosterItem>): BotRosterItem {
  return {
    botId: "bot-cc-1",
    name: "Coding Coordinator Bot",
    role: "coding",
    originTemplateId: "coding_coordinator",
    isPrimary: false,
    status: "idle",
    autonomyLevel: 0,
    soulSha256: HEX_A,
    modelLabel: "default",
    harnessLabel: "tier-2",
    currentRunId: null,
    ephemeralSessions: [],
    computerState: "idle",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
    ...overrides,
  };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  act(() => {
    useLocaleStore.getState().setLanguage("en");
  });
});

describe("D1 Bot Pack i18n, Workspace Descriptions, InstallerModal & Starter Chips", () => {
  it("fills composer textarea when clicking a starter prompt chip without calling onRunBot, and hides chips when runs exist", () => {
    const onRunBot = vi.fn();

    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });

    const { rerender } = render(
      <BotWorkspace
        bots={[makeBot()]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        botRuns={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onRunBot={onRunBot}
      />,
      { wrapper: ClientWrapper },
    );

    const chipsBox = screen.getByTestId("bot-starter-chips");
    expect(chipsBox).toBeTruthy();

    const firstChip = screen.getByTestId("bot-starter-chip-0");
    expect(firstChip.textContent).toBe(translate("ko", "bots.pack.coding_coordinator.starter1"));
    fireEvent.click(firstChip);

    const textarea = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
    expect(textarea.value).toBe(translate("ko", "bots.pack.coding_coordinator.starter1"));
    expect(onRunBot).not.toHaveBeenCalled();

    act(() => {
      useLocaleStore.getState().setLanguage("en");
    });

    const secondChip = screen.getByTestId("bot-starter-chip-1");
    expect(secondChip.textContent).toBe(translate("en", "bots.pack.coding_coordinator.starter2"));
    fireEvent.click(secondChip);
    expect(textarea.value).toBe(translate("ko", "bots.pack.coding_coordinator.starter1"));
    fireEvent.click(screen.getByTestId("starter-overwrite-keep"));
    fireEvent.click(secondChip);
    fireEvent.click(screen.getByTestId("starter-overwrite-replace"));
    expect(textarea.value).toBe(translate("en", "bots.pack.coding_coordinator.starter2"));
    expect(onRunBot).not.toHaveBeenCalled();

    rerender(
      <BotWorkspace
        bots={[makeBot()]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        botRuns={[
          {
            runId: "run-1",
            botId: "bot-cc-1",
            state: "done",
            prompt: "Previous prompt",
            summary: "Done",
            createdAt: 1000,
            updatedAt: 2000,
          },
        ]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onRunBot={onRunBot}
      />,
    );

    expect(screen.queryByTestId("bot-starter-chips")).toBeNull();
  });

  it("renames codebase_gardener display copy to 프로젝트 개선 while preserving aliases and user-renamed bots", () => {
    expect(translate("ko", "bots.pack.codebase_gardener.title")).toBe("프로젝트 개선");
    expect(translate("en", "bots.pack.codebase_gardener.title")).toBe("Project improvement");
    expect(
      resolveLocalizedPackCopy({ packId: "codebase_gardener" }, "ko").title,
    ).toBe("프로젝트 개선");
    expect(
      resolveLocalizedPackCopy({ packId: "codebase_gardener" }, "en").title,
    ).toBe("Project improvement");

    for (const alias of [
      "코드 정원사",
      "코드 정원사 봇",
      "프로젝트 개선",
      "codebase-gardener",
      "codebase_gardener",
      "project improvement",
    ]) {
      expect(
        resolveBuiltinPackId({ title: alias, allowTitleAliasFallback: true }),
      ).toBe("codebase_gardener");
      expect(matchesPackSearchAlias("codebase_gardener", alias)).toBe(true);
    }
    expect(matchesPackSearchAlias("codebase_gardener", "정원사")).toBe(true);
    expect(matchesPackSearchAlias("pr_review", "코드 정원사")).toBe(false);

    render(
      <BotWorkspace
        bots={[
          makeBot({
            botId: "bot-cg-custom",
            name: "내 커스텀 점검 봇",
            role: "codebase_gardener",
            originTemplateId: "codebase_gardener",
          }),
        ]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        botRuns={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onRunBot={() => {}}
      />,
      { wrapper: ClientWrapper },
    );
    expect(screen.getAllByText("내 커스텀 점검 봇").length).toBeGreaterThan(0);
  });
});
