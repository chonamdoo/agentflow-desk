import { SessionUsage } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { type ComponentProps, useEffect, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  type BotRoomSummary,
  type BotRosterItem,
  BotWorkspace,
} from "@/components/bots/bot-workspace";
import * as channelsApi from "@/components/channels/channels-api";
import { mockUsageApi } from "@/components/usage/mock-data";
import { createMockClient } from "@/lib/api/mock";
import { useBotDraftStore } from "@/stores/bot-drafts";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

const ATTACH_NAME = /^(파일 첨부|Attach files)$/;
const INPUT_TOOLS_NAME = /^(입력 도구|Input tools)$/;
const CONTEXT_NAME = /컨텍스트|대화 문맥|Context/i;

type WorkspaceProps = ComponentProps<typeof BotWorkspace>;
type DisableableControl = HTMLButtonElement | HTMLTextAreaElement | HTMLInputElement;

const SAMPLE_BOT: BotRosterItem = {
  botId: "bot-auth-2298",
  name: "권한 점검 봇",
  role: "이슈 분석 · 읽기 전용",
  isPrimary: true,
  status: "idle",
  autonomyLevel: 1,
  writeMode: "read_only",
  soulSha256: "b".repeat(64),
  modelLabel: "claude",
  harnessLabel: "default",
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

const SECOND_BOT: BotRosterItem = {
  ...SAMPLE_BOT,
  botId: "bot-auth-2298-b",
  name: "보조 점검 봇",
  isPrimary: false,
  soulSha256: "c".repeat(64),
};

const SAMPLE_ROOM: BotRoomSummary = {
  roomId: "room-auth-2298",
  name: "권한 점검 룸",
  memberCount: 2,
  members: [SAMPLE_BOT.botId, SECOND_BOT.botId],
  activeChainStatus: "idle",
  turnSeq: 3,
  roomSendScope: "scope:room-auth-2298",
  messages: [
    {
      messageId: "msg-room-2298-1",
      roomId: "room-auth-2298",
      senderRole: "user",
      content: "기존 계정 문맥 점검",
      seqOrder: 1,
    },
  ],
};

function makeDeskUsage(sessionId: string, usedPercent = 60) {
  const usedTokens = Math.round((200_000 * usedPercent) / 100);
  return SessionUsage.parse({
    sessionId,
    totals: {
      inputTokens: usedTokens,
      outputTokens: 4_000,
      cacheReadTokens: 0,
      cacheWriteTokens: 0,
      reasoningTokens: 0,
      totalTokens: usedTokens + 4_000,
      costUsd: 0.36,
      resolvedCostUsd: 0.36,
      costStatus: "reported",
      usageStatus: "observed",
      estimatedCostUsd: 0,
      unpricedTurns: 0,
      turns: 1,
      sessions: 1,
      cacheHitRate: null,
    },
    turns: 1,
    contextUsage: {
      model: "claude-sonnet-4-6",
      usageStatus: "observed",
      usedTokens,
      remainingTokens: 200_000 - usedTokens,
      contextWindowTokens: 200_000,
      usedPercent,
      compaction: {
        owner: "desk",
        source: "desk_bot_window",
        inheritedFrom: null,
        thresholdPercent: null,
        thresholdTokens: null,
        wouldTrigger: null,
        recentMessagesWindow: 20,
        scope: "conversation",
        deskCompactCount: 0,
        providerCompactCount: 1,
        autoCompactCount: 1,
        manualCompactCount: 0,
        totalCompactCount: 1,
        countStatus: "exact",
      },
    },
  });
}

function mockDeskUsage(sessionId: string, usedPercent = 60) {
  return vi.spyOn(mockUsageApi, "session").mockResolvedValue(makeDeskUsage(sessionId, usedPercent));
}

function mockDeskUsageWithoutContext(sessionId: string) {
  return vi
    .spyOn(mockUsageApi, "session")
    .mockResolvedValue({ ...makeDeskUsage(sessionId), contextUsage: undefined });
}

function buildWorkspaceProps(
  mode: "bot" | "room",
  overrides: Partial<WorkspaceProps> = {},
): WorkspaceProps {
  return {
    bots: mode === "room" ? [SAMPLE_BOT, SECOND_BOT] : [SAMPLE_BOT],
    rooms: mode === "room" ? [SAMPLE_ROOM] : [],
    needsYouCards: [],
    studios: [],
    afProjects: [],
    boardSnapshot: null,
    onDispatchTicket: vi.fn(),
    selectedBotId: SAMPLE_BOT.botId,
    onSelectBot: vi.fn(),
    selectedRoomId: mode === "room" ? SAMPLE_ROOM.roomId : null,
    onSelectRoom: vi.fn(),
    ...overrides,
  };
}

function renderWorkspace(mode: "bot" | "room", overrides: Partial<WorkspaceProps> = {}) {
  stubUnrelatedChannelReads();
  return renderWithClient(
    <BotWorkspace {...buildWorkspaceProps(mode, overrides)} />,
    createMockClient(),
    { withRouter: true },
  );
}

function PauseRestoreHarness({
  onBindSetPaused,
}: {
  onBindSetPaused: (setter: ((paused: boolean) => void) | null) => void;
}) {
  const [paused, setPaused] = useState(false);
  useEffect(() => {
    onBindSetPaused(setPaused);
    return () => {
      onBindSetPaused(null);
    };
  }, [onBindSetPaused]);
  return (
    <BotWorkspace
      {...buildWorkspaceProps("bot", {
        bots: [{ ...SAMPLE_BOT, status: paused ? "paused" : "idle" }],
        estopActive: paused,
      })}
    />
  );
}

function stubSpeechRecognition() {
  const startSpy = vi.fn();
  class FakeSpeechRecognition {
    lang = "";
    continuous = false;
    interimResults = false;
    onresult: ((event: unknown) => void) | null = null;
    onerror: ((event: unknown) => void) | null = null;
    onend: (() => void) | null = null;
    start = startSpy;
    stop = vi.fn();
    abort = vi.fn();
  }
  const win = window as unknown as { SpeechRecognition?: unknown };
  const hadOwn = Object.prototype.hasOwnProperty.call(win, "SpeechRecognition");
  const previous = win.SpeechRecognition;
  win.SpeechRecognition = FakeSpeechRecognition;
  return {
    startSpy,
    restore() {
      if (hadOwn) {
        win.SpeechRecognition = previous;
      } else {
        delete win.SpeechRecognition;
      }
    },
  };
}

function getControl(testId: string): DisableableControl {
  return screen.getByTestId(testId) as DisableableControl;
}

function expectControlsDisabled(testIds: readonly string[], disabled: boolean) {
  for (const id of testIds) {
    expect(getControl(id).disabled).toBe(disabled);
  }
}

async function waitForControlsDisabled(testIds: readonly string[], disabled: boolean) {
  await waitFor(() => {
    expectControlsDisabled(testIds, disabled);
  });
}

async function waitForMenuTrigger(testId: string): Promise<HTMLButtonElement> {
  return waitFor(() => {
    const button = screen.getByTestId(testId) as HTMLButtonElement;
    expect(button.isConnected).toBe(true);
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-haspopup")).toBe("menu");
    expect(button.getAttribute("aria-label")).toMatch(INPUT_TOOLS_NAME);
    return button;
  });
}

async function openToolsMenu(testId: string): Promise<HTMLElement> {
  const trigger = await waitForMenuTrigger(testId);
  trigger.focus();
  fireEvent.keyDown(trigger, { key: "Enter" });
  return waitFor(() => {
    const menu = document.querySelector('[role="menu"]');
    if (!menu || !menu.isConnected || !menu.querySelector('[role="menuitem"]')) {
      throw new Error("tools menu did not open");
    }
    return menu as HTMLElement;
  });
}

function findContextMenuItem(menu: HTMLElement): HTMLElement {
  const item = menu.querySelector('[role="menuitem"][data-composer-picker="context"]');
  if (!item || !CONTEXT_NAME.test(item.textContent ?? "")) {
    throw new Error("context menu item not found");
  }
  return item as HTMLElement;
}

async function openContextDialog(testId: string): Promise<{
  reading: HTMLElement;
  dialog: HTMLElement;
}> {
  const menu = await openToolsMenu(testId);
  fireEvent.click(findContextMenuItem(menu));
  const reading = await screen.findByTestId("context-window-reading");
  const dialog =
    (reading.closest('[role="dialog"]') as HTMLElement | null) ??
    (document.querySelector('[role="dialog"]') as HTMLElement | null);
  if (!dialog) throw new Error("context dialog not found");
  return { reading, dialog };
}

async function expectContextOverlaysClosed() {
  await waitFor(() => {
    expect(screen.queryByTestId("context-window-reading")).toBeNull();
    expect(document.querySelector('[role="menu"]')).toBeNull();
    expect(document.querySelector('[role="dialog"]')).toBeNull();
  });
}

function expectLockedTriggerBlocksMenu(testId: string) {
  const trigger = screen.getByTestId(testId) as HTMLButtonElement;
  expect(trigger.disabled).toBe(true);
  expect(trigger.getAttribute("aria-haspopup")).toBe("menu");
  expect(trigger.getAttribute("aria-label")).toMatch(INPUT_TOOLS_NAME);
  fireEvent.keyDown(trigger, { key: "Enter" });
  fireEvent.click(trigger);
  expect(document.querySelector('[role="menu"]')).toBeNull();
  expect(screen.queryByTestId("context-window-reading")).toBeNull();
}

async function expectViewOnlyComposerGuards(config: {
  formTestId: string;
  attachBtnTestId: string;
  promptInputTestId: string;
  fileInputTestId: string;
  submitBtnTestId: string;
  blockedDraft: string;
  speechStartSpy: ReturnType<typeof vi.fn>;
  expectCompactionMeta?: boolean;
}) {
  const form = await screen.findByTestId(config.formTestId);
  const fileInput = screen.getByTestId(config.fileInputTestId) as HTMLInputElement;
  const fileClickSpy = vi.spyOn(fileInput, "click");

  const menu = await openToolsMenu(config.attachBtnTestId);
  const trigger = screen.getByTestId(config.attachBtnTestId) as HTMLButtonElement;
  const attachItem = within(menu).getByRole("menuitem", { name: ATTACH_NAME });
  expect(attachItem.getAttribute("aria-disabled")).toBe("true");
  fireEvent.click(attachItem);
  expect(document.querySelector('[role="menu"]')).toBeTruthy();
  expect(fileClickSpy).not.toHaveBeenCalled();
  expect(fileInput.disabled).toBe(true);

  const contextItem = findContextMenuItem(menu);
  expect(contextItem).toBeTruthy();
  fireEvent.click(contextItem);

  const reading = await screen.findByTestId("context-window-reading");
  expect(reading.textContent).toContain("60%");
  if (config.expectCompactionMeta) {
    expect(screen.getByTestId("context-compaction-source")).toBeTruthy();
    expect(screen.getByTestId("context-compaction-policy")).toBeTruthy();
  }
  fireEvent.keyDown(reading, { key: "Escape" });
  await expectContextOverlaysClosed();
  await waitFor(() => {
    expect(document.activeElement).toBe(trigger);
  });

  const promptInput = screen.getByTestId(config.promptInputTestId) as HTMLTextAreaElement;
  expect(promptInput.disabled).toBe(true);
  fireEvent.change(promptInput, { target: { value: config.blockedDraft } });
  expect(promptInput.value).toBe("");

  const micButton = form.querySelector(".message-voice button") as HTMLButtonElement | null;
  expect(micButton).toBeTruthy();
  expect(micButton?.disabled).toBe(true);
  if (micButton) fireEvent.click(micButton);
  expect(config.speechStartSpy).not.toHaveBeenCalled();

  expect(getControl(config.submitBtnTestId).disabled).toBe(true);
  fireEvent.submit(form);
}

function resetAuthState() {
  useConnectionStore.setState({
    ...useConnectionStore.getInitialState(),
    auth: "ok",
    hostMode: "normal",
    hostInstanceId: "host-acct-a",
    accountScope: "acct-a",
    checkingDrafts: false,
    viewOnly: false,
  });
  useComposerDraftAuthEpoch.setState(1);
  useBotDraftStore.getState().purgeAll();
}

function stubUnrelatedChannelReads() {
  vi.spyOn(channelsApi, "fetchBotChannelBindings").mockResolvedValue({ bindings: [] });
  vi.spyOn(channelsApi, "fetchUnifiedConnectors").mockResolvedValue({
    connectors: [],
    gate: { blocked: false, code: null, hostMode: "normal", estop: false },
    mcpConnectors: [],
  });
}

beforeEach(() => {
  resetAuthState();
  stubUnrelatedChannelReads();
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  resetAuthState();
});

describe("bot and room context controls under auth lock, draft epoch change, and viewOnly (#2298)", () => {
  it("disables bot composer tools, closes an open context dialog on auth lock, and restores cleanly", async () => {
    mockDeskUsage(`bot:${SAMPLE_BOT.botId}`);
    renderWorkspace("bot");

    const { reading } = await openContextDialog("bot-attach-btn");
    expect(reading.textContent).toContain("60%");

    act(() => {
      useConnectionStore.getState().setAuth("unauthorized");
    });

    await expectContextOverlaysClosed();
    expectControlsDisabled(["bot-attach-btn", "bot-run-prompt-input", "bot-attach-input"], true);
    expectLockedTriggerBlocksMenu("bot-attach-btn");

    act(() => {
      useConnectionStore.setState({
        auth: "ok",
        checkingDrafts: false,
        accountScope: "acct-b",
        hostInstanceId: "host-acct-a",
      });
    });

    await waitForControlsDisabled(["bot-attach-btn", "bot-run-prompt-input"], false);
    const restored = await openContextDialog("bot-attach-btn");
    expect(restored.reading.textContent).toContain("60%");
  });

  it("closes an open bot menu on checkingDrafts lock and closes an open bot context dialog on draft epoch change", async () => {
    mockDeskUsage(`bot:${SAMPLE_BOT.botId}`);
    renderWorkspace("bot");

    await openToolsMenu("bot-attach-btn");
    expect(document.querySelector('[role="menu"]')).toBeTruthy();

    act(() => {
      useConnectionStore.setState({ checkingDrafts: true });
    });

    await waitFor(() => {
      expect(document.querySelector('[role="menu"]')).toBeNull();
      expect(getControl("bot-attach-btn").disabled).toBe(true);
    });

    act(() => {
      useConnectionStore.setState({ checkingDrafts: false });
    });

    await waitForControlsDisabled(["bot-attach-btn"], false);
    const { reading } = await openContextDialog("bot-attach-btn");
    expect(reading.textContent).toContain("60%");

    act(() => {
      useComposerDraftAuthEpoch.setState((epoch) => epoch + 1);
    });

    await expectContextOverlaysClosed();
  });

  it("disables room composer tools, closes open room context on auth lock and draft epoch change, and restores", async () => {
    mockDeskUsage(`room:${SAMPLE_ROOM.roomId}`);
    renderWorkspace("room", { onSendRoomMessage: vi.fn() });

    const { reading } = await openContextDialog("room-attach-btn");
    expect(reading.textContent).toContain("60%");

    act(() => {
      useConnectionStore.getState().setAuth("unauthorized");
    });

    await expectContextOverlaysClosed();
    expectControlsDisabled(
      ["room-attach-btn", "room-composer-input", "room-file-input", "room-reply-target-pill"],
      true,
    );
    expectLockedTriggerBlocksMenu("room-attach-btn");

    act(() => {
      useConnectionStore.setState({
        auth: "ok",
        checkingDrafts: false,
        accountScope: "acct-b",
        hostInstanceId: "host-acct-a",
      });
    });

    await waitForControlsDisabled(["room-attach-btn", "room-composer-input"], false);
    const reopened = await openContextDialog("room-attach-btn");
    expect(reopened.reading.textContent).toContain("60%");

    act(() => {
      useComposerDraftAuthEpoch.setState((epoch) => epoch + 1);
    });

    await expectContextOverlaysClosed();
  });

  it("allows reading bot context in stable viewOnly while blocking attachment, typing, recording, sending, and permission escalation", async () => {
    const speech = stubSpeechRecognition();
    const onRunBot = vi.fn();
    const onToggleBotState = vi.fn();
    const onDeleteBot = vi.fn();
    const onWriteModeChange = vi.fn();
    const onAutonomyChange = vi.fn();

    mockDeskUsage(`bot:${SAMPLE_BOT.botId}`);
    useConnectionStore.setState({ auth: "ok", checkingDrafts: false, viewOnly: true });

    try {
      renderWorkspace("bot", {
        onRunBot,
        onToggleBotState,
        onDeleteBot,
        onWriteModeChange,
        onAutonomyChange,
      });

      await expectViewOnlyComposerGuards({
        formTestId: "bot-run-form",
        attachBtnTestId: "bot-attach-btn",
        promptInputTestId: "bot-run-prompt-input",
        fileInputTestId: "bot-attach-input",
        submitBtnTestId: "bot-run-submit-btn",
        blockedDraft: "should not type",
        speechStartSpy: speech.startSpy,
        expectCompactionMeta: true,
      });
      expect(onRunBot).not.toHaveBeenCalled();

      fireEvent.click(screen.getByTestId("toggle-inspector-btn"));
      await screen.findByTestId("settings-browser-read-toggle");
      expectControlsDisabled(
        [
          "settings-browser-read-toggle",
          "settings-browser-interact-toggle",
          "inspector-toggle-bot-state",
          "inspector-archive-bot",
        ],
        true,
      );
      fireEvent.click(getControl("inspector-toggle-bot-state"));
      fireEvent.click(getControl("inspector-archive-bot"));
      expect(onToggleBotState).not.toHaveBeenCalled();
      expect(onDeleteBot).not.toHaveBeenCalled();

      fireEvent.click(screen.getByRole("tab", { name: "확인 기준" }));
      const workspaceWriteBtn = (await screen.findByTestId(
        "bot-write-mode-workspace_write",
      )) as HTMLButtonElement;
      expect(workspaceWriteBtn.disabled).toBe(true);
      fireEvent.click(workspaceWriteBtn);
      expect(onWriteModeChange).not.toHaveBeenCalled();

      for (const level of [0, 1, 2]) {
        const autonomyBtn = getControl(`autonomy-mode-btn-${level}`);
        expect(autonomyBtn.disabled).toBe(true);
        fireEvent.click(autonomyBtn);
      }
      expect(onAutonomyChange).not.toHaveBeenCalled();

      act(() => {
        useConnectionStore.setState({ viewOnly: false });
      });

      await waitForControlsDisabled(
        ["bot-run-prompt-input", "bot-attach-input", "bot-write-mode-workspace_write"],
        false,
      );
    } finally {
      speech.restore();
    }
  });

  it("allows reading room context in stable viewOnly while blocking attachment, typing, recording, and sending", async () => {
    const speech = stubSpeechRecognition();
    const onSendRoomMessage = vi.fn();
    const onStopRoom = vi.fn();

    mockDeskUsage(`room:${SAMPLE_ROOM.roomId}`);
    useConnectionStore.setState({ auth: "ok", checkingDrafts: false, viewOnly: true });

    try {
      renderWorkspace("room", { onSendRoomMessage, onStopRoom });

      await expectViewOnlyComposerGuards({
        formTestId: "room-composer-form",
        attachBtnTestId: "room-attach-btn",
        promptInputTestId: "room-composer-input",
        fileInputTestId: "room-file-input",
        submitBtnTestId: "room-composer-submit-btn",
        blockedDraft: "should not type in room",
        speechStartSpy: speech.startSpy,
      });
      expect(getControl("room-reply-target-pill").disabled).toBe(true);
      expect(onSendRoomMessage).not.toHaveBeenCalled();
      expect(onStopRoom).not.toHaveBeenCalled();

      act(() => {
        useConnectionStore.setState({ viewOnly: false });
      });

      await waitForControlsDisabled(
        ["room-composer-input", "room-file-input", "room-reply-target-pill"],
        false,
      );
    } finally {
      speech.restore();
    }
  });

  it("handles estop pause and restore on real BotWorkspace while preserving context inspection and recovery", async () => {
    mockDeskUsage(`bot:${SAMPLE_BOT.botId}`);

    let setPausedState: ((paused: boolean) => void) | null = null;
    const bindSetPaused = (setter: ((paused: boolean) => void) | null) => {
      setPausedState = setter;
    };

    renderWithClient(<PauseRestoreHarness onBindSetPaused={bindSetPaused} />, createMockClient(), {
      withRouter: true,
    });
    await waitForMenuTrigger("bot-attach-btn");

    act(() => {
      setPausedState?.(true);
    });
    await waitForControlsDisabled(["bot-run-prompt-input", "bot-attach-input"], true);

    act(() => {
      setPausedState?.(false);
    });
    await waitForControlsDisabled(["bot-run-prompt-input", "bot-attach-input"], false);

    const restored = await openContextDialog("bot-attach-btn");
    expect(restored.reading.textContent).toContain("60%");
  });

  it("keeps bot and room + as a stable Input tools menu without usage, with only attachment and zero extra fetches", async () => {
    for (const [mode, sessionId, triggerId, fileInputId] of [
      ["bot", `bot:${SAMPLE_BOT.botId}`, "bot-attach-btn", "bot-attach-input"],
      ["room", `room:${SAMPLE_ROOM.roomId}`, "room-attach-btn", "room-file-input"],
    ] as const) {
      const sessionSpy = mockDeskUsageWithoutContext(sessionId);
      const view = renderWorkspace(mode, mode === "room" ? { onSendRoomMessage: vi.fn() } : {});
      const trigger = await waitForMenuTrigger(triggerId);
      await waitFor(() => {
        expect(sessionSpy).toHaveBeenCalled();
      });
      await act(async () => {
        await Promise.resolve();
      });
      const callsBeforeOpen = sessionSpy.mock.calls.length;

      const menu = await openToolsMenu(triggerId);
      const items = within(menu).getAllByRole("menuitem");
      expect(items).toHaveLength(1);
      for (const item of items) {
        expect((item.textContent ?? "").trim().length).toBeGreaterThan(0);
      }
      const attachItem = within(menu).getByRole("menuitem", { name: ATTACH_NAME });
      expect(attachItem.getAttribute("aria-disabled")).not.toBe("true");
      expect(menu.querySelector('[data-composer-picker="context"]')).toBeNull();
      expect(menu.querySelector('[role="separator"]')).toBeNull();
      expect(sessionSpy.mock.calls.length - callsBeforeOpen).toBe(0);

      fireEvent.keyDown(menu, { key: "Escape" });
      await expectContextOverlaysClosed();
      await waitFor(() => {
        expect(document.activeElement).toBe(trigger);
      });

      const fileInput = screen.getByTestId(fileInputId) as HTMLInputElement;
      const fileClickSpy = vi.spyOn(fileInput, "click");
      const reopened = await openToolsMenu(triggerId);
      fireEvent.click(within(reopened).getByRole("menuitem", { name: ATTACH_NAME }));
      expect(fileClickSpy).toHaveBeenCalledTimes(1);

      view.unmount();
      vi.restoreAllMocks();
    }
  });

  it("does not refetch usage on opening +, refetches at most once on selecting context, and restores focus on Escape", async () => {
    const sessionSpy = mockDeskUsage(`bot:${SAMPLE_BOT.botId}`);
    renderWorkspace("bot");

    const trigger = await waitForMenuTrigger("bot-attach-btn");
    await waitFor(() => {
      expect(sessionSpy).toHaveBeenCalled();
    });
    await act(async () => {
      await Promise.resolve();
    });
    const callsBeforeOpen = sessionSpy.mock.calls.length;

    const menu = await openToolsMenu("bot-attach-btn");
    const contextItem = findContextMenuItem(menu);
    expect(sessionSpy.mock.calls.length - callsBeforeOpen).toBe(0);

    fireEvent.click(contextItem);
    const reading = await screen.findByTestId("context-window-reading");
    expect(reading.textContent).toContain("60%");
    expect(sessionSpy.mock.calls.length - callsBeforeOpen).toBeLessThanOrEqual(1);

    fireEvent.keyDown(reading, { key: "Escape" });
    await expectContextOverlaysClosed();
    await waitFor(() => {
      expect(document.activeElement).toBe(trigger);
    });
  });

  it("keeps stable Input tools trigger and locks attachment without usage in viewOnly", async () => {
    const sessionSpy = mockDeskUsageWithoutContext(`room:${SAMPLE_ROOM.roomId}`);
    useConnectionStore.setState({ auth: "ok", checkingDrafts: false, viewOnly: true });
    const onSendRoomMessage = vi.fn();

    renderWorkspace("room", { onSendRoomMessage });
    const form = await screen.findByTestId("room-composer-form");
    const fileInput = screen.getByTestId("room-file-input") as HTMLInputElement;
    const promptInput = screen.getByTestId("room-composer-input") as HTMLTextAreaElement;
    const fileClickSpy = vi.spyOn(fileInput, "click");

    await waitFor(() => {
      expect(sessionSpy).toHaveBeenCalled();
    });
    await act(async () => {
      await Promise.resolve();
    });

    expectLockedTriggerBlocksMenu("room-attach-btn");
    expect(fileInput.disabled).toBe(true);
    expect(promptInput.disabled).toBe(true);
    expect(getControl("room-composer-submit-btn").disabled).toBe(true);
    expect(fileClickSpy).not.toHaveBeenCalled();
    fireEvent.change(promptInput, { target: { value: "blocked room draft" } });
    expect(promptInput.value).toBe("");
    fireEvent.submit(form);
    expect(onSendRoomMessage).not.toHaveBeenCalled();
  });
});
