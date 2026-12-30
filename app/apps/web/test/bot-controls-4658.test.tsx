import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotListOverview } from "@/components/bots/bot-list-overview";
import { useBotStateConfirmations } from "@/components/bots/bot-pause-dialog";
import type { BotRoomSummary, BotRosterItem } from "@/components/bots/bot-workspace";
import { BotsUnifiedHeader } from "@/components/bots/bots-unified-header";
import { enPages } from "@/lib/i18n/messages/en-pages";
import { useConnectionStore } from "@/stores/connection";
import { ClientWrapper, renderWithClient } from "./utils";

function makeBot(
  id: string,
  name: string,
  status: BotRosterItem["status"] = "idle",
): BotRosterItem {
  return {
    botId: id,
    name,
    role: "테스트 역할",
    isPrimary: false,
    status,
    autonomyLevel: 1,
    soulSha256: "a".repeat(64),
    modelLabel: "default",
    harnessLabel: "claude-code",
    ephemeralSessions: [],
    computerState: "idle",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
  };
}

function makeRoom(roomId: string, name: string, memberCount = 2): BotRoomSummary {
  return {
    roomId,
    name,
    memberCount,
    activeChainStatus: "idle",
  };
}

function ListHarness({
  bots,
  rooms = [],
  viewOnly = false,
  selectedBotId,
  onToggleBotState,
  onDeleteBot,
  onOpenBotSettings,
  onAutonomyChange,
}: {
  bots: readonly BotRosterItem[];
  rooms?: readonly BotRoomSummary[];
  viewOnly?: boolean;
  selectedBotId?: string;
  onToggleBotState: (botId: string, nextState: "active" | "paused") => void;
  onDeleteBot: (botId: string) => void;
  onOpenBotSettings: (botId: string) => void;
  onAutonomyChange: (botId: string, level: 0 | 1 | 2) => void;
}) {
  const { requestPause, requestArchive, confirmDialog } = useBotStateConfirmations(
    (id) => bots.find((item) => item.botId === id)?.name,
    {
      pause: (id) => onToggleBotState(id, "paused"),
      archive: (id) => onDeleteBot(id),
    },
  );
  return (
    <div data-testid="harness-root">
      <BotListOverview
        isPhone={false}
        bots={bots}
        rooms={rooms}
        needsYouCards={[]}
        loading={false}
        loadError={null}
        estopActive={false}
        viewOnly={viewOnly}
        selectedBotId={selectedBotId}
        onRetry={vi.fn()}
        onSelectBot={vi.fn()}
        onSelectRoom={vi.fn()}
        onOpenCreateBot={vi.fn()}
        onOpenBotSettings={onOpenBotSettings}
        onAutonomyChange={onAutonomyChange}
        onToggleBotState={onToggleBotState}
        onRequestPauseBot={requestPause}
        onRequestArchiveBot={requestArchive}
      />
      {confirmDialog}
    </div>
  );
}

afterEach(() => {
  act(() => {
    useConnectionStore.setState({ viewOnly: false, auth: "ok", socket: "open" });
  });
  vi.restoreAllMocks();
});

describe("individual bot controls (#4658)", () => {
  it("opens row menu by context-click, keyboard, and button for the targeted bot only and requires confirmation", async () => {
    const bots = [
      makeBot("bot-alpha", "아주 긴 이름을 가진 첫 번째 테스트 봇입니다"),
      makeBot("bot-beta", "둘째 봇", "paused"),
    ];
    const rooms = [makeRoom("room-1", "협업 그룹")];
    const onToggleBotState = vi.fn();
    const onDeleteBot = vi.fn();
    const onOpenBotSettings = vi.fn();
    const onAutonomyChange = vi.fn();

    renderWithClient(
      <ListHarness
        bots={bots}
        rooms={rooms}
        selectedBotId="bot-alpha"
        onToggleBotState={onToggleBotState}
        onDeleteBot={onDeleteBot}
        onOpenBotSettings={onOpenBotSettings}
        onAutonomyChange={onAutonomyChange}
      />,
    );

    expect(screen.getByTestId("bot-list-row-bot-alpha").getAttribute("aria-current")).toBe("page");
    expect(screen.getByTestId("bot-list-row-bot-beta").getAttribute("aria-current")).toBeNull();

    const betaRow = screen.getByTestId("bot-list-row-bot-beta");
    fireEvent.contextMenu(betaRow, { clientX: 80, clientY: 120 });
    const betaMenu = await screen.findByTestId("ds-context-menu");
    expect(
      within(betaMenu).getByRole("menuitem", { name: enPages["botMenu.resume"] }),
    ).toBeTruthy();
    fireEvent.click(within(betaMenu).getByRole("menuitem", { name: enPages["botMenu.settings"] }));
    expect(onOpenBotSettings).toHaveBeenCalledWith("bot-beta");

    const alphaRow = screen.getByTestId("bot-list-row-bot-alpha");
    fireEvent.keyDown(alphaRow, { key: "F10", shiftKey: true });
    const alphaMenu = await screen.findByTestId("ds-context-menu");
    fireEvent.click(within(alphaMenu).getByRole("menuitem", { name: enPages["botMenu.pause"] }));

    const pauseDialog = await screen.findByTestId("bot-pause-dialog");
    expect(pauseDialog.textContent).toContain("아주 긴 이름을 가진 첫 번째 테스트 봇입니다");
    expect(onToggleBotState).not.toHaveBeenCalled();
    fireEvent.click(within(pauseDialog).getByTestId("bot-pause-cancel"));
    await waitFor(() => expect(screen.queryByTestId("bot-pause-dialog")).toBeNull());
    expect(onToggleBotState).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("bot-row-menu-btn-bot-alpha"));
    const alphaBtnMenu = await screen.findByTestId("ds-context-menu");
    fireEvent.click(
      within(alphaBtnMenu).getByRole("menuitem", { name: enPages["botMenu.delete"] }),
    );

    const archiveDialog = await screen.findByTestId("bot-archive-dialog");
    expect(archiveDialog.textContent).toContain("Archives");
    expect(onDeleteBot).not.toHaveBeenCalled();
    fireEvent.click(within(archiveDialog).getByTestId("bot-archive-cancel"));
    await waitFor(() => expect(screen.queryByTestId("bot-archive-dialog")).toBeNull());
    expect(onDeleteBot).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("bot-row-menu-btn-bot-alpha"));
    fireEvent.click(
      within(await screen.findByTestId("ds-context-menu")).getByRole("menuitem", {
        name: enPages["botMenu.delete"],
      }),
    );
    fireEvent.click(await screen.findByTestId("bot-archive-confirm"));
    await waitFor(() => {
      expect(onDeleteBot).toHaveBeenCalledWith("bot-alpha");
    });

    expect(screen.queryByTestId("bot-room-menu-btn-room-1")).toBeNull();
    fireEvent.contextMenu(screen.getByTestId("bot-room-row-room-1"));
    expect(screen.queryByTestId("ds-context-menu")).toBeNull();
  });

  it("disables mutating menu items on view-only devices", async () => {
    act(() => {
      useConnectionStore.setState({ viewOnly: true });
    });
    const bots = [makeBot("bot-alpha", "알파 봇")];
    renderWithClient(
      <ListHarness
        bots={bots}
        viewOnly
        onToggleBotState={vi.fn()}
        onDeleteBot={vi.fn()}
        onOpenBotSettings={vi.fn()}
        onAutonomyChange={vi.fn()}
      />,
    );

    fireEvent.click(screen.getByTestId("bot-row-menu-btn-bot-alpha"));
    const menu = await screen.findByTestId("ds-context-menu");
    expect(
      (within(menu).getByRole("menuitem", { name: enPages["botMenu.pause"] }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      (within(menu).getByRole("menuitem", { name: enPages["botMenu.delete"] }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      (
        within(menu).getByRole("menuitem", {
          name: enPages["botMenu.settings"],
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(false);
  });

  it("hides the legacy status more row when global E-Stop is inactive and shows recovery only when active", () => {
    const noopRef = { current: null };
    const { rerender } = renderWithClient(
      <BotsUnifiedHeader
        view="bot"
        botsCount={2}
        activeBot={makeBot("bot-alpha", "알파 봇")}
        status={{ estop: false, runDriverRunning: true, classBEnabled: true }}
        lastDispatchedTicket={null}
        estopButton={null}
        statusMenuRef={vi.fn()}
        openCreateRoomTriggerRef={noopRef}
        onOpenCreateRoom={vi.fn()}
        onOpenCreateBot={vi.fn()}
        onBackToList={vi.fn()}
      />,
    );
    expect(screen.queryByTestId("bots-status-bar")).toBeNull();
    expect(screen.queryByLabelText("운영 상태 더보기")).toBeNull();

    rerender(
      <ClientWrapper>
        <BotsUnifiedHeader
          view="bot"
          botsCount={2}
          activeBot={makeBot("bot-alpha", "알파 봇")}
          status={{ estop: true, runDriverRunning: false, classBEnabled: true }}
          lastDispatchedTicket={null}
          estopButton={
            <button type="button" data-testid="estop-toggle-btn">
              전체 봇 다시 켜기
            </button>
          }
          statusMenuRef={vi.fn()}
          openCreateRoomTriggerRef={noopRef}
          onOpenCreateRoom={vi.fn()}
          onOpenCreateBot={vi.fn()}
          onBackToList={vi.fn()}
        />
      </ClientWrapper>,
    );
    const bar = screen.getByTestId("bots-status-bar");
    expect(bar.textContent).toContain("전체 봇 멈춤 활성");
    expect(within(bar).getByTestId("estop-toggle-btn")).toBeTruthy();
  });
});
