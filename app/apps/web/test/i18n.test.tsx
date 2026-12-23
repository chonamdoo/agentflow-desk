import type { Snapshot } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { SuggestionMenu } from "@/components/composer/suggestion-menu";
import { GeneralSettings } from "@/components/settings/sections-core";
import { NotificationSettings } from "@/components/settings/sections-media";
import { UpdateModeSetting } from "@/components/settings/update-mode";
import { SetupChecklist } from "@/components/setup/checklist";
import { AmbientTopBar } from "@/components/shell/ambient-bar";
import { CommandPalette } from "@/components/shell/command-palette";
import { LiveEffects } from "@/components/shell/live-effects";
import { Sidebar } from "@/components/shell/sidebar/sidebar";
import { SidebarHistory } from "@/components/shell/sidebar/sidebar-footer";
import { SideChatPanel } from "@/components/workbench/side-chat-panel";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { MESSAGES, type MessageKey, t, translate } from "@/lib/i18n";
import { HomePage } from "@/routes/home";
import { InboxPage } from "@/routes/inbox";
import { SettingsPage } from "@/routes/settings";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

function extractPlaceholders(value: string): string[] {
  return [...value.matchAll(/\{([a-zA-Z0-9_]+)\}/g)].map((m) => m[1] ?? "").sort();
}

describe("EN/KO i18n catalog and helpers", () => {
  it("defaults to English and keeps complete EN/KO key and placeholder parity", () => {
    expect(useLocaleStore.getState().language).toBe("en");
    const enKeys = Object.keys(MESSAGES.en).sort() as MessageKey[];
    const koKeys = Object.keys(MESSAGES.ko).sort() as MessageKey[];
    expect(koKeys).toEqual(enKeys);

    for (const key of enKeys) {
      expect(MESSAGES.en[key].trim().length).toBeGreaterThan(0);
      expect(MESSAGES.ko[key].trim().length).toBeGreaterThan(0);
      expect(extractPlaceholders(MESSAGES.ko[key])).toEqual(extractPlaceholders(MESSAGES.en[key]));
    }
  });

  it.each([
    [
      "en",
      "Check for updates",
      "Use Check now to look for a new version in the configured update feed.",
      "PRs that need a human merge, factory decisions that need review, conflicts, and factory items held at their budget limit.",
    ],
    [
      "ko",
      "버전 확인",
      "업데이트를 확인하면 설정된 배포 주소에서 새 버전을 조회합니다.",
      "사람이 병합해야 하는 PR, 팩토리가 확인을 요청한 결정, 충돌, 항목별 예산 한도에 도달해 보류된 팩토리 작업.",
    ],
  ] as const)(
    "shows the saved auto mode and supported inbox categories in %s",
    async (lang, mode, help, categories) => {
      const client = createMockClient();
      await client.updateSettings({ updates: { mode: "auto" } });
      act(() => useLocaleStore.getState().setLanguage(lang));
      renderWithClient(
        <>
          <UpdateModeSetting />
          <NotificationSettings />
        </>,
        client,
      );
      await waitFor(() => expect(screen.getByTestId("update-mode").textContent).toBe(mode));
      expect(screen.getByText(help)).toBeTruthy();
      expect(screen.getByText(categories)).toBeTruthy();
    },
  );

  it("interpolates named parameters in both English and Korean", () => {
    expect(translate("en", "ambient.workingCount", { count: 3 })).toBe("3 working");
    expect(translate("ko", "ambient.workingCount", { count: 3 })).toBe("3개 작업 중");
    expect(translate("en", "settings.images.projectCapHelp", { cap: 20, used: 4 })).toBe(
      "Effective cap: 20 · 4 today",
    );
    expect(translate("ko", "settings.images.projectCapHelp", { cap: 20, used: 4 })).toBe(
      "적용 한도: 20 · 오늘 4장",
    );

    act(() => useLocaleStore.getState().setLanguage("ko"));
    expect(t("nav.inbox")).toBe("확인");
    expect(document.documentElement.lang).toBe("ko");
  });
});

describe("Settings language selector and persistence", () => {
  it("switches between English and Korean, updates <html lang>, localStorage, and PATCH /api/settings", async () => {
    const base = createMockClient();
    const updateSettings = vi.fn(base.updateSettings.bind(base));
    const client = { ...base, updateSettings };

    renderWithClient(<GeneralSettings />, client, { withRouter: true });

    const selector = await screen.findByTestId("language-selector");
    const enBtn = within(selector).getByRole("button", { name: "English" });
    const koBtn = within(selector).getByRole("button", { name: "한국어" });

    expect(enBtn.getAttribute("aria-pressed")).toBe("true");
    expect(koBtn.getAttribute("aria-pressed")).toBe("false");
    expect(screen.getByText("Appearance")).toBeTruthy();

    fireEvent.click(koBtn);

    await waitFor(() => {
      expect(useLocaleStore.getState().language).toBe("ko");
      expect(document.documentElement.lang).toBe("ko");
      expect(screen.getByText("화면 표시")).toBeTruthy();
      expect(screen.getByText("언어")).toBeTruthy();
    });

    expect(updateSettings).toHaveBeenCalledWith({ appearance: { language: "ko" } });
    const stored = JSON.parse(window.localStorage.getItem("agentflow.locale") ?? "{}") as {
      state?: { language?: string };
    };
    expect(stored.state?.language).toBe("ko");

    fireEvent.click(enBtn);

    await waitFor(() => {
      expect(useLocaleStore.getState().language).toBe("en");
      expect(document.documentElement.lang).toBe("en");
      expect(screen.getByText("Appearance")).toBeTruthy();
    });
    expect(updateSettings).toHaveBeenCalledWith({ appearance: { language: "en" } });
  });

  it("translates SettingsPage navigation and section header when set to Korean", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
    renderWithClient(<SettingsPage section="general" />, createMockClient(), { withRouter: true });

    expect(await screen.findByRole("heading", { name: "설정" })).toBeTruthy();
    const rail = screen.getByTestId("settings-rail");
    expect(within(rail).getByText("일반")).toBeTruthy();
    expect(within(rail).getByText("알림 · 음성")).toBeTruthy();
    expect(within(rail).getByText("기기 · 업데이트")).toBeTruthy();
  });
});

describe("Shell and page controls", () => {
  it("waits for recent conversations and labels links even when titles are blank", async () => {
    const base = createMockClient();
    const pending = Promise.withResolvers<Snapshot>();
    renderWithClient(
      <SidebarHistory />,
      { ...base, getSnapshot: () => pending.promise },
      { withRouter: true },
    );
    fireEvent.click(await screen.findByRole("button", { name: "Recent conversations" }));
    expect(await screen.findByText("Loading conversations…")).toBeTruthy();
    expect(screen.queryByText("No recent conversations")).toBeNull();
    const first = makeSession({
      id: "first",
      role: "agent",
      provider: "claude",
      title: "  ",
      purpose: "Plan a release",
      workKey: "task:first",
      status: "idle",
    });
    const second = { ...first, id: "second", title: "", purpose: " " };
    pending.resolve({ ...(await base.getSnapshot()), sessions: [first, second] });
    expect((await screen.findByRole("link", { name: "Plan a release" })).getAttribute("href")).toBe(
      "/sessions/first",
    );
    expect(screen.getByRole("link", { name: "Untitled conversation" }).getAttribute("href")).toBe(
      "/sessions/second",
    );
  });

  it("distinguishes an unavailable snapshot from an empty history", async () => {
    renderWithClient(
      <SidebarHistory />,
      {
        ...createMockClient(),
        getSnapshot: async () => {
          throw new Error("offline");
        },
      },
      { withRouter: true },
    );
    fireEvent.click(await screen.findByRole("button", { name: "Recent conversations" }));
    expect(await screen.findByText("Unable to load conversations")).toBeTruthy();
    expect(screen.queryByText("No recent conversations")).toBeNull();
  });

  it("toggles language from SidebarFooter and translates Sidebar navigation", async () => {
    const base = createMockClient();
    const updateSettings = vi.fn(base.updateSettings.bind(base));
    const client = { ...base, updateSettings };

    renderWithClient(<Sidebar width={260} />, client, { withRouter: true });

    expect(await screen.findByText("Home")).toBeTruthy();
    expect(screen.getByText("Confirm")).toBeTruthy();
    expect(screen.getByText("Projects")).toBeTruthy();
    expect(screen.getByTestId("sidebar-bots-section")).toBeTruthy();

    expect(screen.getByRole("button", { name: "Recent conversations" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    fireEvent.click(await screen.findByTestId("sidebar-language-toggle"));

    await waitFor(() => {
      expect(screen.getByText("홈")).toBeTruthy();
      expect(screen.getByText("확인")).toBeTruthy();
      expect(screen.getByText("프로젝트")).toBeTruthy();
      expect(screen.getByTestId("sidebar-bots-section").textContent).toContain("봇");
      expect(document.documentElement.lang).toBe("ko");
    });
    expect(updateSettings).toHaveBeenCalledWith({ appearance: { language: "ko" } });
  });

  it("switches language from CommandPalette action", async () => {
    act(() => useUiStore.setState({ paletteOpen: true }));
    renderWithClient(<CommandPalette />, createMockClient(), { withRouter: true });

    const action = await screen.findByTestId("palette-switch-language");
    expect(action.textContent).toContain("Switch language (English / 한국어)");

    fireEvent.click(action);

    await waitFor(() => {
      expect(useLocaleStore.getState().language).toBe("ko");
      expect(document.documentElement.lang).toBe("ko");
    });
    act(() => useUiStore.setState({ paletteOpen: false }));
  });

  it("syncs server settings.appearance.language in LiveEffects without looping", async () => {
    const base = createMockClient();
    const client = {
      ...base,
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          settings: {
            ...snap.settings,
            appearance: { ...snap.settings.appearance, language: "ko" as const },
          },
        };
      },
    };

    renderWithClient(<LiveEffects />, client, { withRouter: true });

    await waitFor(() => {
      expect(useLocaleStore.getState().language).toBe("ko");
      expect(document.documentElement.lang).toBe("ko");
    });
  });

  it("renders Korean copy on HomePage, AmbientTopBar, and InboxPage when locale is ko", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));

    const base = createMockClient();
    const emptyHomeClient = {
      ...base,
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          sessions: snap.sessions.filter((s) => s.role !== "orchestrator"),
          roleSessions: { orchestrator: null, pms: snap.roleSessions?.pms ?? {} },
        };
      },
    };

    const home = renderWithClient(<HomePage />, emptyHomeClient, { withRouter: true });
    expect(await screen.findByText("무엇을 도와드릴까요?")).toBeTruthy();
    expect(screen.getByText("읽기 전용 홈")).toBeTruthy();
    home.unmount();

    const bar = renderWithClient(
      <AmbientTopBar enableLiveEstopStatus={false} />,
      createMockClient(),
      {
        withRouter: true,
      },
    );
    fireEvent.click(await screen.findByTestId("ambient-actions"));
    expect(await screen.findByText("전체 봇 멈춤")).toBeTruthy();
    bar.unmount();

    renderWithClient(<InboxPage />, createMockClient(), { withRouter: true });
    expect(await screen.findByRole("heading", { name: "확인함" })).toBeTruthy();
    expect(screen.getByText("응답 필요")).toBeTruthy();
  });

  it("renders Korean copy for composer slash menu, side chat panel, and setup checklist", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));

    const menu = renderWithClient(
      <SuggestionMenu
        id="ko-menu"
        title={t("composer.commandsAndSkillsTitle")}
        items={[
          {
            id: "btw",
            label: "/btw",
            group: "command",
            icon: "command",
            insert: "/btw",
            disabledReason: t("composer.sideChatNeedsReply"),
          },
          {
            id: "review",
            label: "/skill:review",
            group: "skill",
            icon: "skill",
            insert: "/review",
          },
        ]}
        active={0}
        isSlash
        onHover={() => {}}
        onPick={() => {}}
      />,
      createMockClient(),
    );
    const listbox = screen.getByRole("listbox", { name: "명령어 및 스킬" });
    expect(within(listbox).getByRole("group", { name: "명령어" })).toBeTruthy();
    expect(within(listbox).getByRole("group", { name: "스킬" })).toBeTruthy();
    expect(within(listbox).getByText("첫 답변을 받은 뒤에 쓸 수 있어요.")).toBeTruthy();
    menu.unmount();

    const sideChat = renderWithClient(
      <SideChatPanel sessionId="s-missing" onClose={() => {}} />,
      createMockClient(),
      { withRouter: true },
    );
    expect(await screen.findByText("크게 열기")).toBeTruthy();
    expect(screen.getByText("읽기만 하고 파일은 바꾸지 않아요")).toBeTruthy();
    sideChat.unmount();

    const setup = renderWithClient(<SetupChecklist />, createMockClient(), { withRouter: true });
    expect(await screen.findByRole("button", { name: "다시 확인" })).toBeTruthy();
    setup.unmount();
  });
});
