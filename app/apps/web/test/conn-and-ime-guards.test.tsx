import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { type KeyboardEvent, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { Composer } from "@/components/composer/composer";
import { isSendKey } from "@/components/composer/composer-box";
import { StartComposer } from "@/components/orchestration/role-chat";
import { createMockClient } from "@/lib/api/mock";
import { dispatchBotEvent } from "@/lib/realtime";
import { BotsPage } from "@/routes/bots";
import { useBotDraftStore } from "@/stores/bot-drafts";
import { purgePersistedComposerDrafts, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import {
  isComposerDisabled,
  readComposerText,
  setComposerText,
  writeComposerDomText,
} from "./composer-test-helpers";
import { renderWithClient } from "./utils";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function makeBot(id: string, name: string): BotRosterItem {
  return {
    botId: id,
    name,
    role: "도움 봇",
    originTemplateId: null,
    isPrimary: false,
    status: "idle",
    autonomyLevel: 1,
    soulSha256: "a".repeat(64),
    modelLabel: "claude-sonnet-4-6",
    harnessLabel: "claude",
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
  };
}

function WorkspaceSwitchHarness({
  bots,
  onRunBot,
  onToggleBotState,
}: {
  bots: BotRosterItem[];
  onRunBot: (botId: string, prompt: string) => unknown;
  onToggleBotState?: (botId: string, nextState: "active" | "paused") => void;
}) {
  const [selected, setSelected] = useState("bot-a");
  return (
    <div>
      <button type="button" data-testid="select-a" onClick={() => setSelected("bot-a")}>
        A
      </button>
      <button type="button" data-testid="select-b" onClick={() => setSelected("bot-b")}>
        B
      </button>
      <BotWorkspace
        bots={bots}
        selectedBotId={selected}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        onRunBot={onRunBot}
        onToggleBotState={onToggleBotState}
      />
    </div>
  );
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useConnectionStore.setState(useConnectionStore.getInitialState());
  purgePersistedComposerDrafts();
});

describe("Bug #14: Web BotsPage per-bot runBusy, prompt clear race, and ghost streaming bubble", () => {
  it("clears draft synchronously on submit without clobbering another bot's draft and restores only the failed bot's draft", async () => {
    const submitADeferred = Promise.withResolvers<boolean>();
    const onRunBot = vi.fn((botId: string) => {
      if (botId === "bot-a") {
        return submitADeferred.promise;
      }
      return true;
    });

    const bots = [makeBot("bot-a", "봇 A"), makeBot("bot-b", "봇 B")];
    renderWithClient(<WorkspaceSwitchHarness bots={bots} onRunBot={onRunBot} />);

    const input = screen.getByTestId("bot-run-prompt-input");
    setComposerText(input, "봇 A 프롬프트");
    fireEvent.keyDown(input, { key: "Enter" });
    expect(readComposerText(input)).toBe("");

    fireEvent.click(screen.getByTestId("select-b"));
    setComposerText(screen.getByTestId("bot-run-prompt-input"), "봇 B 작성 중");

    await act(async () => {
      submitADeferred.resolve(false);
      await submitADeferred.promise;
    });

    expect(readComposerText(screen.getByTestId("bot-run-prompt-input"))).toBe(
      "봇 B 작성 중",
    );

    fireEvent.click(screen.getByTestId("select-a"));
    await waitFor(() => {
      expect(readComposerText(screen.getByTestId("bot-run-prompt-input"))).toBe(
        "봇 A 프롬프트",
      );
    });
  });

  it("clears ghost streaming bubble on WS reconnect and when loadBotScope hydrates a newer assistant message", async () => {
    let messageRows: Array<Record<string, unknown>> = [
      {
        messageId: "m-1",
        conversationId: "conv-1",
        botId: "bot-stream",
        seq: 1,
        role: "assistant",
        content: "기존 응답",
        createdAt: 1000,
      },
    ];

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
      if (path === "/api/bots/status") {
        return jsonResponse({ estop: false, estopEpoch: 1, runDriverRunning: true });
      }
      if (path === "/api/bots") {
        return jsonResponse({
          bots: [
            {
              botId: "bot-stream",
              slug: "bot-stream",
              displayName: "스트림 봇",
              kind: "specialist",
              role: "스트리밍",
              soulSha256: "a".repeat(64),
              autonomyLevel: 1,
              execTier: 1,
              policyEpoch: 1,
              state: "active",
            },
          ],
        });
      }
      if (path === "/api/bots/bot-stream/messages") {
        return jsonResponse({
          ok: true,
          conversationId: "conv-1",
          messages: messageRows,
        });
      }
      return jsonResponse({ runs: [], blocks: [], rooms: [], packs: [], cards: [], library: [] });
    });

    useConnectionStore.setState({ socket: "open" });
    renderWithClient(<BotsPage routeBotId="bot-stream" />);

    await screen.findByTestId("bot-chat-msg-m-1");

    act(() => {
      dispatchBotEvent({
        type: "bot.chat.delta",
        payload: {
          botId: "bot-stream",
          conversationId: "conv-1",
          messageId: "m-ghost",
          seq: 1,
          delta: "끊긴 응답 조각",
        },
        ts: "2026-11-26T00:00:01.000Z",
      });
    });
    expect(screen.getByTestId("bot-chat-streaming").textContent).toContain("끊긴 응답 조각");

    messageRows = [
      ...messageRows,
      {
        messageId: "m-2",
        conversationId: "conv-1",
        botId: "bot-stream",
        seq: 2,
        role: "assistant",
        content: "완료된 서버 응답",
        createdAt: 2000,
      },
    ];

    act(() => {
      useConnectionStore.getState().setSocket("closed");
    });
    act(() => {
      useConnectionStore.getState().setSocket("open");
    });

    await waitFor(() => {
      expect(screen.queryByTestId("bot-chat-streaming")).toBeNull();
      expect(screen.getByTestId("bot-chat-msg-m-2").textContent).toContain("완료된 서버 응답");
    });
  });
});

describe("Direct bot prompt boundaries", () => {
  const scope = {
    origin: "https://desk.test",
    hostEnvironmentId: "host-a",
    accountScope: "owner-a",
    deviceId: "device-a",
  };

  function botPrompt() {
    return screen.getByTestId("bot-run-prompt-input");
  }

  function renderBotPrompt() {
    useConnectionStore.setState({ auth: "ok", draftScope: scope });
    const bots = [
      { ...makeBot("bot-a", "봇 A"), originTemplateId: "coding_coordinator" },
      makeBot("bot-b", "봇 B"),
    ];
    const onRunBot = vi.fn();
    const onToggleBotState = vi.fn();
    renderWithClient(
      <WorkspaceSwitchHarness
        bots={bots}
        onRunBot={onRunBot}
        onToggleBotState={onToggleBotState}
      />,
    );
    const input = botPrompt();
    const submit = screen.getByTestId("bot-run-submit-btn") as HTMLButtonElement;
    const form = screen.getByTestId("bot-run-form");
    return { input, submit, form, onRunBot, onToggleBotState };
  }

  it.each([
    { prompt: "direct request", lock: { checkingDrafts: true } },
    { prompt: "follow-up note", lock: { hostMode: "quarantine" as const } },
    { prompt: "/status", lock: { hostMode: "adopting" as const } },
    { prompt: "/status", lock: { hostMode: "boot-hold" as const } },
    { prompt: "offline request", lock: { disconnected: true } },
    { prompt: "/skills", lock: { disconnected: true } },
  ])("blocks $prompt during $lock without consuming the prompt", ({ prompt, lock }) => {
    const { input, submit, form, onRunBot, onToggleBotState } = renderBotPrompt();
    const connected = useConnectionStore.getState();
    setComposerText(input, prompt);
    act(() => useConnectionStore.setState(lock));
    expect(submit.disabled).toBe(true);
    fireEvent.submit(form);
    expect(onRunBot).not.toHaveBeenCalled();
    expect(onToggleBotState).not.toHaveBeenCalled();
    expect(screen.queryByTestId("bot-status-summary-panel")).toBeNull();
    expect(screen.queryByTestId("bot-skills-panel")).toBeNull();
    act(() => useConnectionStore.setState(connected));
    expect(readComposerText(input)).toBe(prompt);
    expect(submit.disabled).toBe(false);
  });

  it("checks browser connectivity at submit even before the offline event arrives", () => {
    const { input, form, onRunBot, onToggleBotState } = renderBotPrompt();
    vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
    setComposerText(input, "offline request");
    fireEvent.submit(form);
    expect(onRunBot).not.toHaveBeenCalled();
    expect(onToggleBotState).not.toHaveBeenCalled();
    expect(readComposerText(input)).toBe("offline request");

    setComposerText(input, "/status");
    fireEvent.submit(form);
    expect(onRunBot).not.toHaveBeenCalled();
    expect(onToggleBotState).not.toHaveBeenCalled();
    expect(screen.queryByTestId("bot-status-summary-panel")).toBeNull();
    expect(readComposerText(input)).toBe("/status");
  });

  it("hides the prompt and overwrite preview while verifying, then resumes only same-owner work", () => {
    renderBotPrompt();
    setComposerText(botPrompt(), "private prompt");
    fireEvent.click(screen.getByTestId("bot-starter-chip-0"));
    expect(screen.getByTestId("starter-overwrite-preview").textContent).toBe("private prompt");
    act(() => useConnectionStore.setState({ checkingDrafts: true, draftScope: null }));
    expect(isComposerDisabled(botPrompt())).toBe(true);
    expect(readComposerText(botPrompt())).toBe("");
    expect(screen.queryByTestId("starter-overwrite-dialog")).toBeNull();
    setComposerText(botPrompt(), "blocked edit");
    expect(readComposerText(botPrompt())).toBe("");
    fireEvent.compositionStart(botPrompt());
    fireEvent.compositionUpdate(botPrompt(), { data: "가" });
    fireEvent.compositionEnd(botPrompt(), { data: "가" });
    expect(useBotDraftStore.getState().hasPendingComposition()).toBe(false);
    expect(readComposerText(botPrompt())).toBe("");
    act(() => useConnectionStore.setState({ checkingDrafts: false, draftScope: { ...scope } }));
    expect(readComposerText(botPrompt())).toBe("private prompt");
    expect(screen.queryByTestId("starter-overwrite-dialog")).toBeNull();
  });

  it("commits Korean input to its original bot only after composition ends", () => {
    const { onRunBot } = renderBotPrompt();
    fireEvent.compositionStart(botPrompt());
    writeComposerDomText(botPrompt(), "가");
    fireEvent.compositionUpdate(botPrompt(), { data: "가" });
    expect(useBotDraftStore.getState().hasPendingComposition()).toBe(true);
    fireEvent.keyDown(botPrompt(), { key: "Enter" });
    expect(onRunBot).not.toHaveBeenCalled();
    fireEvent.compositionEnd(botPrompt(), { data: "가" });
    expect(useBotDraftStore.getState().hasPendingComposition()).toBe(false);
    expect(readComposerText(botPrompt())).toBe("가");
    fireEvent.keyDown(botPrompt(), { key: "Enter" });
    expect(onRunBot).toHaveBeenCalledExactlyOnceWith("bot-a", "가");
  });

  it("ends in-progress Korean input during account checks and resumes Enter for its owner", () => {
    const { onRunBot } = renderBotPrompt();
    setComposerText(botPrompt(), "초안");
    fireEvent.compositionStart(botPrompt());
    fireEvent.keyDown(botPrompt(), { key: "Enter" });
    expect(onRunBot).not.toHaveBeenCalled();
    act(() => useConnectionStore.setState({ checkingDrafts: true, draftScope: null }));
    fireEvent.compositionEnd(botPrompt(), { data: "가" });
    expect(useBotDraftStore.getState().hasPendingComposition()).toBe(false);
    expect(readComposerText(botPrompt())).toBe("");
    act(() => useConnectionStore.setState({ checkingDrafts: false, draftScope: { ...scope } }));
    expect(readComposerText(botPrompt())).toBe("초안");
    fireEvent.keyDown(botPrompt(), { key: "Enter" });
    expect(onRunBot).toHaveBeenCalledExactlyOnceWith("bot-a", "초안");
  });

  it("discards a late composition end from a previous owner", () => {
    const { onRunBot } = renderBotPrompt();
    setComposerText(botPrompt(), "owner A");
    const staleOwnerAEditor = botPrompt();
    fireEvent.compositionStart(staleOwnerAEditor);
    act(() => useConnectionStore.setState({ checkingDrafts: true, draftScope: null }));
    act(() =>
      useConnectionStore.setState({
        checkingDrafts: false,
        draftScope: { ...scope, accountScope: "owner-b" },
      }),
    );
    expect(readComposerText(botPrompt())).toBe("");
    setComposerText(botPrompt(), "owner B");
    writeComposerDomText(staleOwnerAEditor, "owner A가");
    fireEvent.compositionUpdate(staleOwnerAEditor, { data: "가" });
    fireEvent.compositionEnd(staleOwnerAEditor, { data: "가" });
    expect(useBotDraftStore.getState().hasPendingComposition()).toBe(false);
    expect(readComposerText(botPrompt())).toBe("owner B");
    fireEvent.keyDown(botPrompt(), { key: "Enter" });
    expect(onRunBot).toHaveBeenCalledExactlyOnceWith("bot-a", "owner B");
  });

  it("hides room drafts during verification and discards them when the owner changes", async () => {
    useConnectionStore.setState({ auth: "ok", draftScope: scope });
    const room = {
      roomId: "shared-room",
      name: "Group",
      members: ["bot-a"],
      memberCount: 1,
      activeChainStatus: "idle" as const,
      roomSendScope: "a".repeat(64),
    };
    const writes: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = String(input);
      if (init?.method === "POST" && url.endsWith("/messages")) writes.push(url);
      if (url.endsWith("/api/bots/rooms")) return jsonResponse({ rooms: [room] });
      if (url.endsWith("/api/bots/rooms/shared-room")) return jsonResponse({ room });
      return jsonResponse({});
    });
    renderWithClient(
      <BotsPage
        routeRoomId={room.roomId}
        initialRooms={[room]}
        initialBots={[makeBot("bot-a", "봇 A")]}
      />,
    );
    const input = () => screen.getByTestId("room-composer-input");
    const reply = () => screen.getByTestId("room-reply-target-pill");
    await waitFor(() => expect(isComposerDisabled(input())).toBe(false));
    setComposerText(input(), "owner A only");
    fireEvent.change(screen.getByTestId("room-file-input"), {
      target: { files: [new File(["private"], "owner-a.txt", { type: "text/plain" })] },
    });
    await screen.findByText("owner-a.txt");
    fireEvent.click(reply());
    fireEvent.click(screen.getByTestId("room-reply-option-all"));
    fireEvent.click(reply());
    expect(screen.getByTestId("room-reply-target-menu")).toBeTruthy();
    act(() => useConnectionStore.setState({ checkingDrafts: true, draftScope: null }));
    expect(isComposerDisabled(input())).toBe(true);
    expect(readComposerText(input())).toBe("");
    expect(screen.queryByText("owner-a.txt")).toBeNull();
    expect(screen.queryByTestId("room-reply-target-menu")).toBeNull();
    expect(reply().textContent).toBe("답장: 자동");
    setComposerText(input(), "blocked edit");
    fireEvent.submit(screen.getByTestId("room-composer-form"));
    act(() => useConnectionStore.setState({ checkingDrafts: false, draftScope: { ...scope } }));
    expect(readComposerText(input())).toBe("owner A only");
    expect(screen.getByText("owner-a.txt")).toBeTruthy();
    expect(reply().textContent).toContain("모든 봇");
    act(() => useConnectionStore.setState({ draftScope: { ...scope, accountScope: "owner-b" } }));
    await waitFor(() => expect(isComposerDisabled(input())).toBe(false));
    expect(readComposerText(input())).toBe("");
    expect(screen.queryByText("owner-a.txt")).toBeNull();
    expect(reply().textContent).toBe("답장: 자동");
    expect(writes).toEqual([]);
  });

  it("discards all bots' local prompts and ignores a late failure after account replacement", async () => {
    const { onRunBot } = renderBotPrompt();
    const pending = Promise.withResolvers<boolean>();
    onRunBot.mockReturnValueOnce(pending.promise);
    setComposerText(botPrompt(), "sent by owner A");
    fireEvent.keyDown(botPrompt(), { key: "Enter" });
    expect(onRunBot).toHaveBeenCalledWith("bot-a", "sent by owner A");
    fireEvent.click(screen.getByTestId("select-b"));
    setComposerText(botPrompt(), "unsent by owner A");
    expect(readComposerText(botPrompt())).toBe("unsent by owner A");
    act(() => useConnectionStore.setState({ draftScope: { ...scope, accountScope: "owner-b" } }));
    expect(readComposerText(botPrompt())).toBe("");
    await act(async () => {
      pending.resolve(false);
      await pending.promise;
    });
    expect(readComposerText(botPrompt())).toBe("");
    fireEvent.click(screen.getByTestId("select-a"));
    expect(readComposerText(botPrompt())).toBe("");
  });

  it("recovers a failure held during identity checks and keeps offline edits for manual retry", async () => {
    const { input, onRunBot } = renderBotPrompt();
    const pending = Promise.withResolvers<boolean>();
    onRunBot.mockReturnValueOnce(pending.promise);
    setComposerText(input, "  retry me  ");
    fireEvent.keyDown(input, { key: "Enter" });
    expect(readComposerText(input)).toBe("");
    act(() => {
      useConnectionStore.setState({ checkingDrafts: true, draftScope: null, disconnected: true });
    });
    await act(async () => {
      pending.reject(new Error("connection lost"));
    });
    expect(readComposerText(input)).toBe("");
    act(() => useConnectionStore.setState({ checkingDrafts: false, draftScope: { ...scope } }));
    expect(readComposerText(input)).toBe("  retry me  ");
    setComposerText(input, "offline edit");
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onRunBot).toHaveBeenCalledTimes(1);
    act(() => useConnectionStore.setState({ disconnected: false }));
    expect(readComposerText(input)).toBe("offline edit");
    expect(onRunBot).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByTestId("bot-run-submit-btn"));
    expect(onRunBot).toHaveBeenLastCalledWith("bot-a", "offline edit");
  });
});

describe("Bug #15: Korean IME keyCode 229 and Enter double-submit guards", () => {
  it("treats keyCode 229 as composing in isSendKey", () => {
    const makeKeyEvent = (overrides: {
      key?: string;
      shiftKey?: boolean;
      isComposing?: boolean;
      keyCode?: number;
      nativeKeyCode?: number;
    }) =>
      ({
        key: overrides.key ?? "Enter",
        shiftKey: overrides.shiftKey ?? false,
        keyCode: overrides.keyCode ?? 13,
        nativeEvent: {
          isComposing: overrides.isComposing ?? false,
          keyCode: overrides.nativeKeyCode ?? overrides.keyCode ?? 13,
        },
      }) as unknown as KeyboardEvent<HTMLTextAreaElement>;

    expect(isSendKey(makeKeyEvent({ key: "Enter" }))).toBe(true);
    expect(isSendKey(makeKeyEvent({ key: "Enter", shiftKey: true }))).toBe(false);
    expect(isSendKey(makeKeyEvent({ key: "Enter", isComposing: true }))).toBe(false);
    expect(isSendKey(makeKeyEvent({ key: "Enter", keyCode: 229 }))).toBe(false);
    expect(isSendKey(makeKeyEvent({ key: "Enter", keyCode: 13, nativeKeyCode: 229 }))).toBe(false);
  });

  it("blocks Korean IME keyCode 229 and rapid Enter double-submit in RoleChat StartComposer", async () => {
    const sendDeferred = Promise.withResolvers<{ sessionId: string; status: "sent" }>();
    const sendSpy = vi.fn(() => sendDeferred.promise);
    const baseClient = createMockClient();
    const client = {
      ...baseClient,
      orchestration: {
        ...baseClient.orchestration,
        send: sendSpy,
      },
    };

    renderWithClient(<StartComposer kind="orchestrator" projectId={null} />, client);

    const textarea = screen.getByLabelText("Message");
    setComposerText(textarea, "안녕하세요");
    fireEvent.keyDown(textarea, { key: "Enter", keyCode: 229 });
    expect(sendSpy).not.toHaveBeenCalled();

    fireEvent.keyDown(textarea, { key: "Enter", keyCode: 13 });
    await waitFor(() => {
      expect(sendSpy).toHaveBeenCalledTimes(1);
    });

    act(() => {
      useComposerStore.getState().setText("role:orchestrator", "중복 전송 시도");
    });
    fireEvent.keyDown(textarea, { key: "Enter", keyCode: 13 });
    expect(sendSpy).toHaveBeenCalledTimes(1);

    sendDeferred.resolve({ sessionId: "s-orch-1", status: "sent" });
  });

  it("blocks Enter submit in Composer while sending is true", () => {
    const onSend = vi.fn();
    useComposerStore.getState().setText("draft-1", "테스트 메시지");

    renderWithClient(
      <Composer
        draftKey="draft-1"
        source={{ kind: "session", sessionId: "s-1" }}
        placeholder="Type..."
        options={null}
        sending={true}
        onSend={onSend}
      />,
    );

    const textarea = screen.getByLabelText("Message");
    fireEvent.keyDown(textarea, { key: "Enter", keyCode: 13 });
    expect(onSend).not.toHaveBeenCalled();
  });
});
