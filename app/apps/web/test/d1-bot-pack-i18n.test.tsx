import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  matchesPackSearchAlias,
  resolveBotDisplayName,
  resolveBuiltinPackId,
  resolveLocalizedPackCopy,
} from "@/components/bots/bot-pack-copy";
import { BotTemplatesModal } from "@/components/bots/bot-templates-modal";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { translate } from "@/lib/i18n";
import { useLocaleStore } from "@/stores/locale";
import { readComposerText } from "./composer-test-helpers";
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

    const textarea = screen.getByTestId("bot-run-prompt-input");
    expect(readComposerText(textarea)).toBe(
      translate("ko", "bots.pack.coding_coordinator.starter1"),
    );
    expect(onRunBot).not.toHaveBeenCalled();

    act(() => {
      useLocaleStore.getState().setLanguage("en");
    });

    const secondChip = screen.getByTestId("bot-starter-chip-1");
    expect(secondChip.textContent).toBe(translate("en", "bots.pack.coding_coordinator.starter2"));
    fireEvent.click(secondChip);
    expect(readComposerText(textarea)).toBe(
      translate("ko", "bots.pack.coding_coordinator.starter1"),
    );
    fireEvent.click(screen.getByTestId("starter-overwrite-keep"));
    fireEvent.click(secondChip);
    fireEvent.click(screen.getByTestId("starter-overwrite-replace"));
    expect(readComposerText(textarea)).toBe(
      translate("en", "bots.pack.coding_coordinator.starter2"),
    );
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

    for (const legacyName of [
      "코드 정원사",
      "Codebase Gardener",
      "codebase_gardener",
      "codebase-gardener",
    ]) {
      expect(
        resolveBotDisplayName(
          { name: legacyName, originTemplateId: "codebase_gardener" },
          "ko",
        ),
      ).toBe("프로젝트 개선");
      expect(
        resolveBotDisplayName(
          { name: legacyName, originTemplateId: "codebase-gardener" },
          "en",
        ),
      ).toBe("Project improvement");
      expect(
        resolveBotDisplayName({ name: legacyName, originTemplateId: null }, "ko"),
      ).toBe(legacyName);
      expect(
        resolveBotDisplayName(
          { name: legacyName, originTemplateId: "pr_review" },
          "ko",
        ),
      ).toBe(legacyName);
    }
    expect(
      resolveBotDisplayName(
        { name: "내 커스텀 점검 봇", originTemplateId: "codebase_gardener" },
        "ko",
      ),
    ).toBe("내 커스텀 점검 봇");

    cleanup();
    render(
      <BotTemplatesModal
        open
        data={{
          categories: [
            { id: "all", labelKo: "전체", count: 1 },
            { id: "coding", labelKo: "개발·코드", count: 1 },
          ],
          templates: [
            {
              templateId: "codebase_gardener",
              packId: "codebase_gardener",
              packVersion: 1,
              galleryCategory: "coding",
              titleKo: "프로젝트 개선",
              summaryKo: "읽기 전용 점검",
              source: "builtin",
              sampleChatMd: "예시",
              firstStepsKo: ["확인"],
              bundledSkills: [{ skillId: "codebase-gardener", nameKo: "프로젝트 개선" }],
              defaultTriggers: [{ label: "off", whenKo: "매주" }],
              integrations: [],
              needsSetup: false,
            },
          ],
          rolePacks: [],
        }}
        bots={[
          makeBot({
            botId: "bot-cg-installed",
            name: "내 커스텀 점검 봇",
            role: "점검",
            originTemplateId: "codebase_gardener",
          }),
        ]}
        onClose={() => {}}
        onOpenBlankBot={() => {}}
        onPreviewReady={() => {}}
      />,
      { wrapper: ClientWrapper },
    );

    const searchInput = screen.getByRole("searchbox", { name: "내 봇과 템플릿 찾기" });
    for (const q of ["코드 정원사", "프로젝트 개선", "codebase-gardener"]) {
      fireEvent.change(searchInput, { target: { value: q } });
      expect(screen.getAllByText("내 커스텀 점검 봇").length).toBeGreaterThan(0);
      expect(screen.getAllByText("프로젝트 개선").length).toBeGreaterThan(0);
    }
  });
});
