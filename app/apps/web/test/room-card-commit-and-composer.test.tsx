import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { isComposerDisabled, readComposerText, setComposerText } from "./composer-test-helpers";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  type BotRoomSummary,
  type BotRosterItem,
  BotWorkspace,
  compareRoomMessages,
  mergeRoomMessages,
  reconcileRoomReplyTarget,
} from "@/components/bots/bot-workspace";
import {
  BOT_MESSAGE_SEND_TIMEOUT_MS,
  checkRoomDelivery,
  commitRoomCard,
  normalizeRoomMessageRow,
  postBotRoomMessage,
} from "@/components/bots/bots-api";
import { RoomExecutionHoldNotice } from "@/components/bots/room-execution-hold";
import * as roomOutboxModule from "@/components/bots/room-outbox";
import { useRoomOutbox } from "@/components/bots/use-room-outbox";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useLocaleStore } from "@/stores/locale";
import { useNewSessionStore } from "@/stores/new-session";

const SAMPLE_BOTS: BotRosterItem[] = [
  {
    botId: "bot-research",
    name: "리서치 봇",
    role: "research",
    isPrimary: true,
    status: "idle",
    autonomyLevel: 1,
    soulSha256: "sha-research",
    modelLabel: "gpt-5",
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
  },
  {
    botId: "bot-architect",
    name: "아주긴한글이름을가진설계아키텍트봇",
    role: "architect",
    isPrimary: false,
    status: "idle",
    autonomyLevel: 1,
    soulSha256: "sha-architect",
    modelLabel: "gpt-5",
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
  },
];

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

beforeEach(() => {
  useLocaleStore.setState({ language: "en" });
  useComposerStore.setState({ drafts: {}, options: {}, focusToken: 0 });
  useNewSessionStore.setState({ drafts: {}, firstMessages: {} });
});

afterEach(() => {
  cleanup();
  useLocaleStore.setState(useLocaleStore.getInitialState());
  vi.restoreAllMocks();
});

describe("Group Room API clients (commitRoomCard, postBotRoomMessage, fetchBotRoomDetail)", () => {
  it("handles idempotent HTTP 409 card_already_settled and rejects other 409/410 errors cleanly", async () => {
    vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(
        jsonResponse(
          {
            error: {
              code: "card_already_settled",
              message: "Action proposal card has already been settled",
            },
          },
          409,
        ),
      )
      .mockResolvedValueOnce(
        jsonResponse(
          {
            error: {
              code: "room_not_active",
              message: "Room is halted",
            },
          },
          409,
        ),
      )
      .mockResolvedValueOnce(
        jsonResponse(
          {
            error: {
              code: "card_expired",
              message: "Action proposal card has expired",
            },
          },
          410,
        ),
      );

    const settledRes = await commitRoomCard("room-1", "card-settled", {
      actionKind: "save_research_artifact",
    });
    expect(settledRes.ok).toBe(true);
    if (settledRes.ok) {
      expect(settledRes.alreadySettled).toBe(true);
      expect(settledRes.status).toBe("already_settled");
    }

    const otherConflict = await commitRoomCard("room-1", "card-halted", {
      actionKind: "save_research_artifact",
    });
    expect(otherConflict.ok).toBe(false);
    if (!otherConflict.ok) {
      expect(otherConflict.statusCode).toBe(409);
      expect(otherConflict.code).toBe("room_not_active");
    }

    const expiredRes = await commitRoomCard("room-1", "card-expired", {
      actionKind: "save_research_artifact",
    });
    expect(expiredRes.ok).toBe(false);
    if (!expiredRes.ok) {
      expect(expiredRes.statusCode).toBe(410);
      expect(expiredRes.code).toBe("card_expired");
    }
  });

  it("sends replyTarget bot, all, and omitted auto modes in postBotRoomMessage", async () => {
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(
        jsonResponse({ ok: true, message: { messageId: "m1", content: "hi" } }),
      )
      .mockResolvedValueOnce(
        jsonResponse({ ok: true, message: { messageId: "m2", content: "all" } }),
      )
      .mockResolvedValueOnce(
        jsonResponse({ ok: true, message: { messageId: "m3", content: "auto" } }),
      );

    await postBotRoomMessage("room-alpha", {
      clientMessageId: "intent-bot",
      content: "설계 확인",
      replyTarget: { mode: "bot", botId: "bot-architect" },
    });
    await postBotRoomMessage("room-alpha", {
      clientMessageId: "intent-all",
      content: "모두 의견 주세요",
      replyTarget: { mode: "all" },
    });
    await postBotRoomMessage("room-alpha", {
      clientMessageId: "intent-auto",
      content: "자동 라우팅",
    });

    expect(JSON.parse(String(fetchSpy.mock.calls[0]?.[1]?.body))).toEqual({
      clientMessageId: "intent-bot",
      content: "설계 확인",
      sendMode: "steer",
      replyTarget: { mode: "bot", botId: "bot-architect" },
    });
    expect(JSON.parse(String(fetchSpy.mock.calls[1]?.[1]?.body))).toEqual({
      clientMessageId: "intent-all",
      content: "모두 의견 주세요",
      sendMode: "steer",
      replyTarget: { mode: "all" },
    });
    expect(JSON.parse(String(fetchSpy.mock.calls[2]?.[1]?.body))).toEqual({
      clientMessageId: "intent-auto",
      content: "자동 라우팅",
      sendMode: "steer",
    });
  });

  it("treats an empty 200 room send body as uncertain delivery and preserves 409 launchState", async () => {
    vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(jsonResponse({ ok: true }))
      .mockResolvedValueOnce(
        jsonResponse(
          {
            error: {
              code: "room_queue_launch_uncertain",
              message: "launch uncertain",
              state: "unknown",
            },
            state: "unknown",
            launchState: "unknown",
          },
          409,
        ),
      );

    expect(
      await postBotRoomMessage("room-alpha", {
        clientMessageId: "intent-empty-200",
        roomSendScope: "a".repeat(64),
        content: "확인 불가 응답",
      }),
    ).toEqual({
      ok: false,
      error: "전송 결과를 확인하지 못했어요.",
    });

    expect(
      await postBotRoomMessage("room-alpha", {
        clientMessageId: "intent-unknown-409",
        roomSendScope: "a".repeat(64),
        content: "결과 불명",
      }),
    ).toEqual({
      ok: false,
      error: "launch uncertain",
      statusCode: 409,
      code: "room_queue_launch_uncertain",
      launchState: "unknown",
    });
  });
});

describe("Group Room Proposal Card Commits & Composer UX in BotWorkspace", () => {
  it("attaches files via picker, drag-drop, and clipboard paste, forwards attachments, and preserves draft on send error", async () => {
    const onSendRoomMessage = vi
      .fn()
      .mockResolvedValueOnce({ ok: false, error: "네트워크 오류" })
      .mockResolvedValueOnce({ ok: true, room: null, message: null });

    const room: BotRoomSummary = {
      roomId: "room-attach-1",
      name: "첨부 테스트 룸",
      memberCount: 2,
      members: ["bot-research", "bot-architect"],
      activeChainStatus: "idle",
      workspaceLabel: "room-attach-1",
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-attach-1"
          onSendRoomMessage={onSendRoomMessage}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    const attachBtn = screen.getByTestId("room-attach-btn");
    expect(attachBtn.className).toContain("shrink-0");

    const fileInput = screen.getByTestId("room-file-input") as HTMLInputElement;
    const notesFile = new File(["hello room"], "notes.txt", { type: "text/plain" });
    fireEvent.change(fileInput, { target: { files: [notesFile] } });

    await screen.findByText("notes.txt");

    const composerForm = screen.getByTestId("room-composer-form");
    const droppedFile = new File(["# Plan"], "plan.md", { type: "text/markdown" });
    fireEvent.drop(composerForm, { dataTransfer: { files: [droppedFile] } });
    await screen.findByText("plan.md");

    const roomInput = screen.getByTestId("room-composer-input");
    const pastedImg = new File([new Uint8Array([137, 80, 78, 71])], "shot.png", {
      type: "image/png",
    });
    fireEvent.paste(roomInput, { clipboardData: { files: [pastedImg] } });
    await screen.findAllByAltText("shot.png");

    const chips = Array.from(roomInput.querySelectorAll("[data-composer-chip]"));
    roomInput.replaceChildren(document.createTextNode("파일 검토 부탁해요"), ...chips);
    fireEvent.input(roomInput);
    fireEvent.submit(composerForm);

    await waitFor(() => {
      expect(onSendRoomMessage).toHaveBeenCalledTimes(1);
    });
    const firstCall = onSendRoomMessage.mock.calls[0];
    expect(firstCall?.[0]).toBe("room-attach-1");
    expect(firstCall?.[1].content).toBe("파일 검토 부탁해요[Image #1]");
    expect(firstCall?.[1].attachments).toHaveLength(3);

    await screen.findByTestId("room-composer-error");
    expect(readComposerText(roomInput)).toBe("파일 검토 부탁해요[Image #1]");
    expect(screen.getByText("notes.txt")).toBeTruthy();
    expect(screen.getByText("plan.md")).toBeTruthy();
    expect(screen.getAllByAltText("shot.png").length).toBeGreaterThanOrEqual(1);

    fireEvent.submit(composerForm);
    await waitFor(() => {
      expect(onSendRoomMessage).toHaveBeenCalledTimes(2);
      expect(onSendRoomMessage.mock.calls[1]).toEqual(firstCall);
    });
    await waitFor(() => {
      expect(readComposerText(roomInput)).toBe("");
      expect(screen.queryByText("notes.txt")).toBeNull();
      expect(screen.queryByText("plan.md")).toBeNull();
      expect(screen.queryByAltText("shot.png")).toBeNull();
    });
  });

  it("isolates a pending send by sender scope, blocks duplicate in-flight submits, and retries unchanged after halt", async () => {
    const send = vi
      .fn()
      .mockResolvedValueOnce({ ok: false, error: "offline" })
      .mockResolvedValueOnce({ ok: false, statusCode: 409, error: "conflict" })
      .mockResolvedValueOnce({ ok: false, error: "lost" })
      .mockResolvedValueOnce({ ok: false, statusCode: 403, error: "revoked" });
    const client = createMockClient();
    const view = (scope: string, state = "IDLE", foreignId?: string) => (
      <ClientProvider client={client}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[
            {
              roomId: "same",
              name: "same",
              memberCount: 1,
              activeChainStatus: "idle",
              roomSendScope: scope,
              state,
              turnSeq: 4,
              messages: foreignId
                ? [
                    normalizeRoomMessageRow({
                      roomId: "other-room",
                      messageId: "foreign",
                      senderRole: "user",
                      content: "외부 대화",
                      executionHold: { reason: "sender_corrected", clientMessageId: foreignId },
                    }),
                  ]
                : [],
            },
          ]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="same"
          onSendRoomMessage={send}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>
    );
    const scopeA = "a".repeat(64);
    const { rerender } = render(view(scopeA));
    const input = screen.getByTestId("room-composer-input");
    const form = screen.getByTestId("room-composer-form");
    await waitFor(() => expect(isComposerDisabled(input)).toBe(false));
    setComposerText(input, "동일한 요청");
    fireEvent.submit(form);
    fireEvent.submit(form);
    await screen.findByText("같은 요청 다시 보내기");
    expect(send).toHaveBeenCalledTimes(1);
    rerender(view("b".repeat(64)));
    await waitFor(() => expect(isComposerDisabled(input)).toBe(false));
    expect(readComposerText(input)).toBe("");
    expect(screen.queryByText("같은 요청 다시 보내기")).toBeNull();
    rerender(view(scopeA, "HALTED_LOOP", send.mock.calls[0]?.[1].clientMessageId));
    fireEvent.click(screen.getByText("같은 요청 다시 보내기"));
    await screen.findByText("conflict");
    expect(send.mock.calls[1]).toEqual(send.mock.calls[0]);
    expect(screen.queryByText("같은 요청 다시 보내기")).toBeNull();
    rerender(view(scopeA));
    fireEvent.submit(form);
    fireEvent.click(await screen.findByText("새 요청으로 편집"));
    await waitFor(() => expect(isComposerDisabled(input)).toBe(false));
    fireEvent.submit(form);
    await screen.findByText("revoked");
    expect(screen.queryByText("같은 요청 다시 보내기")).toBeNull();
    expect(readComposerText(input)).toBe("동일한 요청");
    expect(new Set(send.mock.calls.map(([, payload]) => payload.clientMessageId)).size).toBe(3);
  });

  it("unlocks a room send that never gets an answer and retries it with the same id", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const posts: string[] = [];
      vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
        if (!String(input).endsWith("/rooms/silent-room/messages")) {
          return Promise.resolve(jsonResponse({}));
        }
        posts.push(JSON.parse(String(init?.body)).clientMessageId);
        return new Promise((_, reject) => {
          init?.signal?.addEventListener("abort", () => reject(new Error("aborted")));
        });
      });
      render(
        <ClientProvider client={createMockClient()}>
          <BotWorkspace
            bots={SAMPLE_BOTS}
            rooms={[
              {
                roomId: "silent-room",
                name: "silent-room",
                memberCount: 1,
                activeChainStatus: "idle",
                roomSendScope: "c".repeat(64),
              },
            ]}
            needsYouCards={[]}
            studios={[]}
            afProjects={[]}
            selectedRoomId="silent-room"
            onDispatchTicket={vi.fn()}
          />
        </ClientProvider>,
      );
      const input = screen.getByTestId("room-composer-input");
      await waitFor(() => expect(isComposerDisabled(input)).toBe(false));
      setComposerText(input, "답 없는 요청");
      fireEvent.submit(screen.getByTestId("room-composer-form"));
      await waitFor(() => expect(posts).toHaveLength(1));
      expect(screen.queryByText("같은 요청 다시 보내기")).toBeNull();
      await act(() => vi.advanceTimersByTimeAsync(BOT_MESSAGE_SEND_TIMEOUT_MS));
      fireEvent.click(await screen.findByText("같은 요청 다시 보내기"));
      await waitFor(() => expect(posts).toHaveLength(2));
      expect(posts[1]).toBe(posts[0]);
      expect(readComposerText(input)).toBe("답 없는 요청");
    } finally {
      vi.useRealTimers();
    }
  });

  it("blocks re-POST on §39 409 unknown/reserved and exposes read-only status recheck only", async () => {
    const refresh = vi.fn();
    const send = vi.fn().mockResolvedValueOnce({
      ok: false,
      statusCode: 409,
      code: "room_queue_launch_uncertain",
      launchState: "unknown" as const,
      error: "launch state unknown",
    });
    const scope = "e".repeat(64);
    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[
            {
              roomId: "unknown-room",
              name: "unknown-room",
              memberCount: 1,
              activeChainStatus: "idle",
              roomSendScope: scope,
            },
          ]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="unknown-room"
          onSendRoomMessage={send}
          onRefreshRoom={refresh}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );
    const input = screen.getByTestId("room-composer-input");
    const form = screen.getByTestId("room-composer-form");
    await waitFor(() => expect(isComposerDisabled(input)).toBe(false));
    setComposerText(input, "불확정 요청");
    fireEvent.submit(form);

    const recheckBtn = await screen.findByTestId("room-composer-recheck-btn");
    expect(screen.queryByTestId("room-composer-retry-btn")).toBeNull();
    fireEvent.submit(form);
    expect(send).toHaveBeenCalledTimes(1);

    const lookup = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValue(jsonResponse({ status: "unknown" }));
    fireEvent.click(recheckBtn);
    await waitFor(() =>
      expect(
        screen.getByText("아직 실행 여부를 확인할 수 없어요. 잠시 후 다시 확인해 주세요."),
      ).toBeTruthy(),
    );
    expect(lookup).toHaveBeenCalledTimes(1);
    expect(lookup.mock.calls[0]?.[0]).toContain("/api/bots/rooms/unknown-room/delivery-status");
    expect(JSON.parse(String(lookup.mock.calls[0]?.[1]?.body))).toEqual({
      roomSendScope: scope,
      clientMessageId: send.mock.calls[0]?.[1].clientMessageId,
    });
    expect(send).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByText("새 요청으로 편집"));
    await waitFor(() => expect(isComposerDisabled(input)).toBe(false));
    expect(readComposerText(input)).toBe("불확정 요청");
  });

  it.each([
    { status: "not_executed" },
    { status: "resumable" },
    { status: "resumable", resumeToken: " " },
    { status: "accepted", resumeToken: "old" },
    { status: "accepted", extra: true },
  ])("rejects invalid delivery responses %j", async (body) => {
    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(jsonResponse(body));
    await expect(
      checkRoomDelivery("room", "1".repeat(64), "2".repeat(32), new AbortController().signal),
    ).rejects.toThrow();
  });

  it.each(["roomId", "scope", "clientMessageId"] as const)(
    "isolates held execution checks on a %s change without remounting",
    async (field) => {
      useLocaleStore.setState({ language: "en" });
      const scope = "a".repeat(64);
      const { result } = renderHook(() =>
        useRoomOutbox({
          activeRoomScope: scope,
          hasCustomSend: true,
          hasRefreshRoom: true,
          onRestored: vi.fn(),
          onClearError: vi.fn(),
        }),
      );
      const accepted = vi.fn();
      const view = (next: boolean, busy = false, locked = false) => (
        <RoomExecutionHoldNotice
          roomId={next && field === "roomId" ? "next" : "original"}
          scope={next && field === "scope" ? "b".repeat(64) : scope}
          hold={{
            reason: "sender_corrected",
            clientMessageId: next && field === "clientMessageId" ? "c".repeat(32) : "a".repeat(32),
          }}
          outbox={result.current}
          onAccepted={accepted}
          promptRevision={{ current: 0 }}
          busy={busy}
          locked={locked}
        />
      );
      const late = Promise.withResolvers<Response>();
      const active = Promise.withResolvers<Response>();
      const api = vi
        .spyOn(globalThis, "fetch")
        .mockReturnValueOnce(late.promise)
        .mockResolvedValueOnce(jsonResponse({ status: "resumable", resumeToken: "old" }))
        .mockResolvedValueOnce(jsonResponse({ status: "resumable", resumeToken: "locked" }))
        .mockReturnValueOnce(active.promise);
      const { rerender } = render(view(false));
      const check = () => screen.getByRole("button", { name: "Check status" });
      fireEvent.click(check());
      rerender(view(true));
      expect(api.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
      fireEvent.click(check());
      await screen.findByText("Run again");
      await act(async () => late.resolve(jsonResponse({ status: "accepted" })));
      expect(accepted).not.toHaveBeenCalled();
      rerender(view(false));
      fireEvent.click(check());
      await screen.findByText("Run again");
      rerender(view(false, false, true));
      expect(check()).toHaveProperty("disabled", true);
      rerender(view(false));
      fireEvent.click(check());
      rerender(view(false, true));
      expect(api.mock.calls[3]?.[1]?.signal?.aborted).toBe(false);
      await act(async () => active.resolve(jsonResponse({ status: "accepted" })));
      expect(accepted).toHaveBeenCalledTimes(1);
      rerender(view(false, false, true));
      rerender(view(false));
      expect(screen.getByText("Run request accepted.")).toBeTruthy();
      rerender(view(true));
      expect(check()).toHaveProperty("disabled", false);
      expect(api.mock.calls.every(([url]) => String(url).endsWith("/delivery-status"))).toBe(true);
    },
  );

  it("resumes only after confirmation, rechecks after failure, and ignores late scope responses", async () => {
    const send = vi
      .fn()
      .mockResolvedValue({ ok: false, statusCode: 409, launchState: "reserved", error: "예약" });
    const original = "3".repeat(64);
    const client = createMockClient();
    const view = (scope: string) => (
      <ClientProvider client={client}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[
            {
              roomId: "test/room",
              name: "모임",
              memberCount: 1,
              activeChainStatus: "idle",
              roomSendScope: scope,
            },
          ]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="test/room"
          onSendRoomMessage={send}
          onRefreshRoom={vi.fn()}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>
    );
    const { rerender } = render(view(original));
    const input = screen.getByTestId("room-composer-input");
    await waitFor(() => expect(isComposerDisabled(input)).toBe(false));
    setComposerText(input, "원본");
    fireEvent.submit(screen.getByTestId("room-composer-form"));
    const recheck = () => screen.findByTestId("room-composer-recheck-btn");
    const confirm = () => screen.findByTestId("room-delivery-confirm");
    const late = Promise.withResolvers<Response>();
    const btn = await recheck();
    const api = vi.spyOn(globalThis, "fetch").mockReturnValueOnce(late.promise);
    fireEvent.click(btn);
    fireEvent.click(btn);
    expect(api).toHaveBeenCalledTimes(1);
    rerender(view("4".repeat(64)));
    expect(api.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
    late.resolve(jsonResponse({ status: "accepted" }));
    await waitFor(() => expect(readComposerText(input)).toBe(""));
    rerender(view(original));
    await waitFor(() => expect(readComposerText(input)).toBe("원본"));
    const offer = (token: string) =>
      api.mockResolvedValueOnce(jsonResponse({ status: "resumable", resumeToken: token }));
    offer("cancelled");
    const lookup = await recheck();
    fireEvent.click(lookup);
    const confirmation = await confirm();
    expect(await recheck()).toBe(lookup);
    expect((lookup as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(lookup);
    expect(api).toHaveBeenCalledTimes(2);
    const step = screen.getByRole("group", { name: "원본 요청 재개 확인" });
    expect(within(step).getByRole("button", { name: "원본 요청 재개" })).toBe(confirmation);
    expect(step.contains(lookup)).toBe(false);
    fireEvent.click(within(step).getByRole("button", { name: "취소" }));
    expect(screen.queryByTestId("room-delivery-confirm")).toBeNull();
    expect((lookup as HTMLButtonElement).disabled).toBe(false);
    expect(api).toHaveBeenCalledTimes(2);
    offer("expired");
    fireEvent.click(await recheck());
    api.mockResolvedValueOnce(jsonResponse({ status: "accepted" }, 409));
    fireEvent.click(await confirm());
    await screen.findByText("재개 여부를 확인할 수 없어요. 전송 상태를 다시 확인해 주세요.");
    expect(screen.queryByTestId("room-composer-retry-btn")).toBeNull();
    expect(readComposerText(input)).toBe("원본");
    offer("valid");
    fireEvent.click(await recheck());
    const done = Promise.withResolvers<Response>();
    api.mockReturnValueOnce(done.promise);
    const action = await confirm();
    fireEvent.click(action);
    fireEvent.click(action);
    fireEvent.submit(screen.getByTestId("room-composer-form"));
    expect(api).toHaveBeenCalledTimes(6);
    const expected = {
      roomSendScope: original,
      clientMessageId: send.mock.calls[0]?.[1].clientMessageId,
    };
    for (const [i, [url, options]] of api.mock.calls.entries()) {
      const token = i === 3 ? "expired" : i === 5 ? "valid" : undefined;
      expect(url).toContain(
        `/api/bots/rooms/test%2Froom/${token ? "resume-delivery" : "delivery-status"}`,
      );
      expect(options?.method).toBe("POST");
      expect(JSON.parse(String(options?.body))).toEqual(
        token ? { ...expected, resumeToken: token } : expected,
      );
    }
    done.resolve(jsonResponse({ status: "accepted" }));
    await waitFor(() => expect(isComposerDisabled(input)).toBe(false));
    expect(readComposerText(input)).toBe("");
    expect(send).toHaveBeenCalledTimes(1);
  });

  it.each(["delivery-status", "resume-delivery"])(
    "times out %s without resending or clearing the original request",
    async (path) => {
      const send = vi
        .fn()
        .mockResolvedValue({ ok: false, statusCode: 409, launchState: "reserved", error: "예약" });
      const scope = "8".repeat(64);
      render(
        <ClientProvider client={createMockClient()}>
          <BotWorkspace
            bots={SAMPLE_BOTS}
            rooms={[
              {
                roomId: "timeout-room",
                name: "모임",
                memberCount: 1,
                activeChainStatus: "idle",
                roomSendScope: scope,
              },
            ]}
            needsYouCards={[]}
            studios={[]}
            afProjects={[]}
            selectedRoomId="timeout-room"
            onSendRoomMessage={send}
            onDispatchTicket={vi.fn()}
          />
        </ClientProvider>,
      );
      const input = screen.getByTestId("room-composer-input");
      const form = screen.getByTestId("room-composer-form");
      await waitFor(() => expect(isComposerDisabled(input)).toBe(false));
      setComposerText(input, "보관할 원본");
      fireEvent.submit(form);
      let action = await screen.findByTestId("room-composer-recheck-btn");
      const api = vi.spyOn(globalThis, "fetch");
      if (path === "resume-delivery") {
        api.mockResolvedValueOnce(jsonResponse({ status: "resumable", resumeToken: "once" }));
        fireEvent.click(action);
        action = await screen.findByTestId("room-delivery-confirm");
      }
      const late = Promise.withResolvers<Response>();
      api.mockReturnValueOnce(late.promise);
      vi.useFakeTimers();
      try {
        fireEvent.click(action);
        const call = api.mock.calls.at(-1);
        expect(call?.[0]).toContain(`/timeout-room/${path}`);
        expect(call?.[1]?.signal?.aborted).toBe(false);
        await act(() => vi.advanceTimersByTimeAsync(15_000));
        expect(call?.[1]?.signal?.aborted).toBe(true);
        await act(async () => late.resolve(jsonResponse({ status: "accepted" })));
      } finally {
        vi.useRealTimers();
      }
      const retry = screen.getByTestId("room-composer-recheck-btn") as HTMLButtonElement;
      expect(retry.disabled).toBe(false);
      expect(isComposerDisabled(input)).toBe(true);
      expect(readComposerText(input)).toBe("보관할 원본");
      expect(screen.queryByTestId("room-composer-retry-btn")).toBeNull();
      fireEvent.submit(form);
      expect(send).toHaveBeenCalledTimes(1);
      expect(api).toHaveBeenCalledTimes(path === "resume-delivery" ? 2 : 1);
      api.mockResolvedValueOnce(jsonResponse({ status: "accepted" }));
      fireEvent.click(retry);
      await waitFor(() => expect(isComposerDisabled(input)).toBe(false));
      const last = api.mock.calls.at(-1);
      expect(last?.[0]).toContain("/timeout-room/delivery-status");
      expect(JSON.parse(String(last?.[1]?.body))).toEqual({
        roomSendScope: scope,
        clientMessageId: send.mock.calls[0]?.[1].clientMessageId,
      });
      expect(readComposerText(input)).toBe("");
      expect(send).toHaveBeenCalledTimes(1);
    },
  );

  it.each([
    "new text with attachment",
    "same text without attachment",
    "same text after a sender correction",
  ])(
    "preserves the next draft when clearing the accepted receipt is slow (%s)",
    async (variant) => {
      const held = variant === "same text after a sender correction";
      const clearing = Promise.withResolvers<void>();
      const clear = vi.fn().mockReturnValue(clearing.promise);
      const scope = "6".repeat(64);
      const id = "7".repeat(32);
      vi.spyOn(roomOutboxModule, "openRoomOutbox").mockResolvedValue({
        clonedFromParent: false,
        read: async () => ({
          payload: {
            clientMessageId: id,
            roomSendScope: scope,
            content: "첫 번째 글",
            sendMode: "steer",
          },
          deliveryState: "unknown",
          recoveryLost: false,
          clonedFromParent: false,
        }),
        preSendCheck: async () => ({ ok: true, clonedFromParent: false, keyLost: false }),
        save: vi.fn(),
        clear,
      });
      const refresh = vi.fn();
      render(
        <ClientProvider client={createMockClient()}>
          <BotWorkspace
            bots={SAMPLE_BOTS}
            rooms={[
              {
                roomId: "slow",
                messages: held
                  ? [
                      normalizeRoomMessageRow({
                        roomId: "slow",
                        messageId: "held",
                        senderRole: "user",
                        content: "첫 번째 글",
                        executionHold: { reason: "sender_corrected", clientMessageId: id },
                      }),
                    ]
                  : [],
                name: "검토",
                memberCount: 1,
                activeChainStatus: "idle",
                roomSendScope: scope,
              },
            ]}
            needsYouCards={[]}
            studios={[]}
            afProjects={[]}
            selectedRoomId="slow"
            onRefreshRoom={refresh}
            onRecheckRoomDelivery={async () => ({ status: "accepted" })}
            onDispatchTicket={vi.fn()}
          />
        </ClientProvider>,
      );
      const input = screen.getByTestId("room-composer-input");
      if (held) {
        act(() => useLocaleStore.setState({ language: "en" }));
        await waitFor(() => expect(readComposerText(input)).toBe("첫 번째 글"));
        vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(jsonResponse({ status: "accepted" }));
        expect(screen.queryByTestId("room-composer-recheck-btn")).toBeNull();
        fireEvent.click(await screen.findByText("Check status"));
      } else {
        fireEvent.click(await screen.findByTestId("room-composer-recheck-btn"));
      }
      await waitFor(() => expect(clear).toHaveBeenCalledWith(id));
      await waitFor(() => expect(isComposerDisabled(input)).toBe(false));
      const calls = refresh.mock.calls.length;
      const withFile = variant === "new text with attachment";
      const text = withFile ? "새 글" : "첫 번째 글";
      expect(readComposerText(input)).toBe("첫 번째 글");
      setComposerText(input, "");
      setComposerText(input, text);
      if (withFile) {
        const file = new File(["new"], "next.txt", { type: "text/plain" });
        fireEvent.change(screen.getByTestId("room-file-input"), { target: { files: [file] } });
        await screen.findByText("next.txt");
      }
      clearing.resolve();
      await waitFor(() => expect(refresh).toHaveBeenCalledTimes(calls + 1));
      if (withFile) expect(screen.getByText("next.txt")).toBeTruthy();
      expect(readComposerText(input)).toBe(text);
    },
  );

  it("re-persists active retry on bfcache resume and isolates ownership_conflict without throwing", async () => {
    let resumeCallback: (() => void) | null = null;
    const unsub = vi.fn(() => {
      resumeCallback = null;
    });
    const save = vi.fn().mockResolvedValue(undefined);
    const read = vi
      .fn()
      .mockResolvedValueOnce({ payload: null, recoveryLost: false, clonedFromParent: false })
      .mockResolvedValueOnce({ payload: null, recoveryLost: true, clonedFromParent: false })
      .mockRejectedValueOnce(new roomOutboxModule.OutboxUnavailableError("ownership_conflict"));
    const preSendCheck = vi
      .fn()
      .mockResolvedValue({ ok: true, clonedFromParent: false, keyLost: false });
    vi.spyOn(roomOutboxModule, "openRoomOutbox").mockResolvedValue({
      clonedFromParent: false,
      read,
      preSendCheck,
      save,
      clear: vi.fn().mockResolvedValue(undefined),
      onResume: (listener) => {
        resumeCallback = listener;
        return unsub;
      },
    });
    const send = vi.fn().mockResolvedValueOnce({ ok: false, error: "offline" });
    const scope = "d".repeat(64);
    const client = createMockClient();

    render(
      <ClientProvider client={client}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[
            {
              roomId: "bfcache-room",
              name: "bfcache-room",
              memberCount: 1,
              activeChainStatus: "idle",
              roomSendScope: scope,
            },
          ]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="bfcache-room"
          onSendRoomMessage={send}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    const input = screen.getByTestId("room-composer-input");
    const form = screen.getByTestId("room-composer-form");
    await waitFor(() => expect(isComposerDisabled(input)).toBe(false));
    setComposerText(input, "bfcache 재저장 검증");
    fireEvent.submit(form);
    await screen.findByText("같은 요청 다시 보내기");
    expect(save).toHaveBeenCalledTimes(1);

    const firstResume = resumeCallback as (() => void) | null;
    expect(firstResume).not.toBeNull();
    firstResume?.();
    await waitFor(() => {
      expect(save).toHaveBeenCalledTimes(2);
    });
    expect(save.mock.calls[1]?.[0]).toEqual(save.mock.calls[0]?.[0]);

    const secondResume = resumeCallback as (() => void) | null;
    secondResume?.();
    const isolatedNotice = await screen.findByTestId("room-outbox-unavailable-notice");
    expect(isolatedNotice.textContent).toContain(
      "다른 탭이 이 세션의 전송 기록을 소유하고 있어요.",
    );
    expect(unsub).toHaveBeenCalledTimes(1);
  });

  it("hides quick-reply button on system/af-core and non-member messages and reconciles stale replyTarget", async () => {
    const onSendRoomMessage = vi.fn().mockResolvedValue({ ok: true, room: null, message: null });

    const baseRoom: BotRoomSummary = {
      roomId: "room-reconcile",
      name: "멤버 변경 방",
      memberCount: 2,
      members: ["bot-research", "bot-architect"],
      activeChainStatus: "idle",
      messages: [
        {
          messageId: "msg-sys-1",
          roomId: "room-reconcile",
          senderRole: "system",
          authorRef: "af-core",
          content: "af 실행 완료",
          seqOrder: 1,
        },
        {
          messageId: "msg-ghost-1",
          roomId: "room-reconcile",
          senderRole: "assistant",
          senderBotId: "bot-removed",
          content: "이전 멤버 답변",
          seqOrder: 2,
        },
        {
          messageId: "msg-active-1",
          roomId: "room-reconcile",
          senderRole: "assistant",
          senderBotId: "bot-architect",
          content: "설계 검토 완료",
          seqOrder: 3,
        },
      ],
    };

    const { rerender } = render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[baseRoom]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-reconcile"
          onSendRoomMessage={onSendRoomMessage}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    expect(screen.queryByTestId("room-msg-reply-btn-msg-sys-1")).toBeNull();
    expect(screen.queryByTestId("room-msg-reply-btn-msg-ghost-1")).toBeNull();
    const activeReplyBtn = screen.getByTestId("room-msg-reply-btn-msg-active-1");
    fireEvent.click(activeReplyBtn);
    expect(screen.getByTestId("room-reply-target-pill").textContent).toBe(
      "답장: 아주긴한글이름을가진설계아키텍트봇",
    );

    const pausedBots = SAMPLE_BOTS.map((b) =>
      b.botId === "bot-architect" ? { ...b, status: "paused" as const } : b,
    );
    rerender(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={pausedBots}
          rooms={[baseRoom]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-reconcile"
          onSendRoomMessage={onSendRoomMessage}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    expect(screen.queryByTestId("room-msg-reply-btn-msg-active-1")).toBeNull();
    const target = screen.getByTestId("room-reply-target-pill");
    expect(target.textContent).not.toBe("답장: 자동");
    const input = screen.getByTestId("room-composer-input");
    setComposerText(input, "다시 보내기");
    fireEvent.submit(screen.getByTestId("room-composer-form"));
    expect(onSendRoomMessage).not.toHaveBeenCalled();
    expect(readComposerText(input)).toBe("다시 보내기");
    fireEvent.click(target);
    fireEvent.click(screen.getByTestId("room-reply-option-auto"));
    fireEvent.submit(screen.getByTestId("room-composer-form"));
    await waitFor(() => {
      expect(onSendRoomMessage).toHaveBeenCalledWith("room-reconcile", {
        clientMessageId: expect.stringMatching(/^[a-f0-9]{32}$/),
        content: "다시 보내기",
        sendMode: "steer",
      });
    });
  });

  it("refreshes room on HTTP 410 card_expired, avoids arbitrary project/bot fallback, and preserves existing drafts", async () => {
    const onRefreshRoom = vi.fn();
    const onRefreshWorkspace = vi.fn();
    const onSelectBot = vi.fn();
    const onCommitRoomCard = vi
      .fn()
      .mockResolvedValueOnce({
        ok: false,
        error: "Action proposal card has expired",
        statusCode: 410,
        code: "card_expired",
      })
      .mockResolvedValueOnce({
        ok: true,
        status: "committed",
        committedAction: "start_coding_new_branch",
        committedRef: "session_start:unscoped:feat/x",
        delegated: false,
        afRunId: null,
        artifactPath: null,
        previewPath: null,
        message: null,
        prefill: {
          projectId: null,
          branchName: "feat/x",
          task: "unscoped task",
        },
        card: null,
        room: null,
      })
      .mockResolvedValueOnce({
        ok: true,
        status: "committed",
        committedAction: "start_coding_new_branch",
        committedRef: "session_start:proj-1:feat/y",
        delegated: false,
        afRunId: null,
        artifactPath: null,
        previewPath: null,
        message: null,
        prefill: {
          projectId: "proj-1",
          branchName: "feat/y",
          task: "overwrite attempt",
        },
        card: null,
        room: null,
      })
      .mockResolvedValueOnce({
        ok: true,
        status: "committed",
        committedAction: "continue_with_bot",
        committedRef: "bot:missing-bot",
        delegated: false,
        afRunId: null,
        artifactPath: null,
        previewPath: null,
        message: null,
        prefill: {
          botId: "missing-bot",
          prompt: "should not route",
        },
        card: null,
        room: null,
      });

    useComposerStore.getState().setText(newSessionDraftKey("proj-1"), "기존 사용자 작성 초안");

    const room: BotRoomSummary = {
      roomId: "room-guard-cards",
      name: "가드 검증 방",
      memberCount: 2,
      members: ["bot-research", "bot-architect"],
      activeChainStatus: "idle",
      ownerCards: [
        {
          cardId: "card-exp",
          kind: "action_proposal",
          roomId: "room-guard-cards",
          chainId: "c1",
          reason: "만료 테스트",
          status: "pending",
          optionsJson: JSON.stringify([
            { optionId: "o-exp", actionKind: "save_research_artifact", label: "문서 저장" },
          ]),
          createdAt: 1_700_000_000_000,
          seqOrder: 1,
        },
        {
          cardId: "card-noproj",
          kind: "action_proposal",
          roomId: "room-guard-cards",
          chainId: "c1",
          reason: "프로젝트 미지정",
          status: "pending",
          optionsJson: JSON.stringify([
            { optionId: "o-noproj", actionKind: "start_coding_new_branch", label: "미지정 브랜치" },
          ]),
          createdAt: 1_700_000_000_100,
          seqOrder: 2,
        },
        {
          cardId: "card-keepdraft",
          kind: "action_proposal",
          roomId: "room-guard-cards",
          chainId: "c1",
          reason: "초안 보존",
          status: "pending",
          optionsJson: JSON.stringify([
            {
              optionId: "o-keep",
              actionKind: "start_coding_new_branch",
              label: "초안 유지 브랜치",
            },
          ]),
          createdAt: 1_700_000_000_200,
          seqOrder: 3,
        },
        {
          cardId: "card-nobot",
          kind: "action_proposal",
          roomId: "room-guard-cards",
          chainId: "c1",
          reason: "봇 미존재",
          status: "pending",
          optionsJson: JSON.stringify([
            { optionId: "o-nobot", actionKind: "continue_with_bot", label: "없는 봇 이어가기" },
          ]),
          createdAt: 1_700_000_000_300,
          seqOrder: 4,
        },
      ],
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[
            {
              id: "proj-1",
              name: "agentflow-desk",
              kind: "af_project",
              categoryLabel: "/repo",
              updatedAt: "",
            },
          ]}
          selectedRoomId="room-guard-cards"
          onSelectBot={onSelectBot}
          onRefreshRoom={onRefreshRoom}
          onRefreshWorkspace={onRefreshWorkspace}
          onCommitRoomCard={onCommitRoomCard}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    fireEvent.click(screen.getByTestId("room-owner-card-commit-card-exp-o-exp"));
    await waitFor(() => {
      expect(onRefreshRoom).toHaveBeenCalledWith("room-guard-cards");
      expect(onRefreshWorkspace).toHaveBeenCalled();
    });

    fireEvent.click(screen.getByTestId("room-owner-card-commit-card-noproj-o-noproj"));
    const noProjFeedback = await screen.findByTestId("room-owner-card-feedback-card-noproj");
    expect(noProjFeedback.textContent).toContain("프로젝트가 지정되지 않아");
    expect(useComposerStore.getState().drafts[newSessionDraftKey("proj-1")]?.text).toBe(
      "기존 사용자 작성 초안",
    );

    fireEvent.click(screen.getByTestId("room-owner-card-commit-card-keepdraft-o-keep"));
    const keepFeedback = await screen.findByTestId("room-owner-card-feedback-card-keepdraft");
    expect(keepFeedback.textContent).toContain("기존 새 세션 초안을 유지");
    expect(useComposerStore.getState().drafts[newSessionDraftKey("proj-1")]?.text).toBe(
      "기존 사용자 작성 초안",
    );

    fireEvent.click(screen.getByTestId("room-owner-card-commit-card-nobot-o-nobot"));
    const noBotFeedback = await screen.findByTestId("room-owner-card-feedback-card-nobot");
    expect(noBotFeedback.textContent).toContain("대상 봇을 찾을 수 없어");
    expect(onSelectBot).not.toHaveBeenCalled();
  });

  it("ignores file drops under E-STOP and orders/dedups room messages without mixing seq and timestamps", async () => {
    const room: BotRoomSummary = {
      roomId: "room-estop-drop",
      name: "정지 방",
      memberCount: 1,
      members: ["bot-research"],
      activeChainStatus: "idle",
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-estop-drop"
          estopActive
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    const dropped = new File(["blocked"], "blocked.txt", { type: "text/plain" });
    const composerForm = screen.getByTestId("room-composer-form");
    const dragOverDataTransfer = { dropEffect: "copy" };
    const dragOverEvent = new Event("dragover", { bubbles: true, cancelable: true });
    Object.defineProperty(dragOverEvent, "dataTransfer", {
      value: dragOverDataTransfer,
      writable: true,
    });
    composerForm.dispatchEvent(dragOverEvent);
    expect(dragOverEvent.defaultPrevented).toBe(true);
    expect(dragOverDataTransfer.dropEffect).toBe("none");

    fireEvent.drop(composerForm, {
      dataTransfer: { files: [dropped] },
    });
    expect(screen.queryByText("blocked.txt")).toBeNull();

    const seqMsgOld = {
      messageId: "m-seq-1",
      roomId: "r1",
      senderRole: "user",
      content: "첫 메시지",
      seqOrder: 1,
      createdAt: 1_700_000_010_000,
    };
    const seqMsgNew = {
      messageId: "m-seq-2",
      roomId: "r1",
      senderRole: "user",
      content: "둘째 메시지",
      seqOrder: 2,
      createdAt: 1_700_000_001_000,
    };
    const optimisticNoSeq = {
      messageId: "m-opt",
      roomId: "r1",
      senderRole: "user",
      content: "낙관적 후속 메시지",
      seqOrder: null,
      turnSeq: null,
      createdAt: 1_700_000_005_000,
    };
    const dupEmptyId = {
      messageId: "",
      roomId: "r1",
      senderRole: "user",
      content: "첫 메시지",
      seqOrder: null,
      createdAt: 1_700_000_001_000,
    };
    expect(compareRoomMessages(seqMsgOld, seqMsgNew)).toBeLessThan(0);
    expect(compareRoomMessages(seqMsgNew, optimisticNoSeq)).toBeLessThan(0);
    expect(compareRoomMessages(seqMsgOld, optimisticNoSeq)).toBeLessThan(0);
    const merged = mergeRoomMessages([seqMsgOld, seqMsgNew], [optimisticNoSeq, dupEmptyId]);
    expect(merged.map((m) => m.messageId)).toEqual(["m-seq-1", "m-seq-2", "m-opt"]);
    expect(
      reconcileRoomReplyTarget({ mode: "bot", botId: "bot-gone" }, [{ botId: "bot-research" }]),
    ).toBeNull();
  });

  it("keeps Enter non-destructive, queues once and rejects replacing a stale turn without losing the draft", async () => {
    const send = vi
      .fn()
      .mockResolvedValueOnce({ ok: true, message: null, room: null })
      .mockResolvedValueOnce({ ok: true, queued: true, message: null, room: null })
      .mockResolvedValueOnce({ ok: false, code: "turn_seq_conflict", error: "턴이 바뀌었습니다." });
    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[
            {
              roomId: "active",
              name: "응답 중",
              members: ["bot-research", "bot-architect"],
              memberCount: 2,
              state: "TURN_ACTIVE",
              activeChainStatus: "running",
              turnSeq: 6,
            },
          ]}
          selectedRoomId="active"
          onSendRoomMessage={send}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );
    const input = screen.getByTestId("room-composer-input");
    setComposerText(input, "추가 지시");
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(readComposerText(input)).toBe(""));
    setComposerText(input, "다음 요청");
    fireEvent.click(screen.getByRole("button", { name: "대기열에 추가" }));
    await waitFor(() => expect(readComposerText(input)).toBe(""));
    setComposerText(input, "새 요청");
    fireEvent.click(screen.getByRole("button", { name: "답변 중단 후 보내기" }));
    await screen.findByTestId("room-composer-error");
    expect(readComposerText(input)).toBe("새 요청");
    expect(send.mock.calls.map(([, payload]) => payload)).toEqual([
      {
        clientMessageId: expect.stringMatching(/^[a-f0-9]{32}$/),
        content: "추가 지시",
        sendMode: "steer",
      },
      {
        clientMessageId: expect.stringMatching(/^[a-f0-9]{32}$/),
        content: "다음 요청",
        sendMode: "queue",
        turnSeq: 6,
      },
      {
        clientMessageId: expect.stringMatching(/^[a-f0-9]{32}$/),
        content: "새 요청",
        sendMode: "stop_and_send",
        turnSeq: 6,
      },
    ]);
    expect(new Set(send.mock.calls.map(([, payload]) => payload.clientMessageId)).size).toBe(3);
  });
});
