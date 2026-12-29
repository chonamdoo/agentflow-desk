import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BotWorkspace, type BotRosterItem, type BotRoomSummary } from "@/components/bots/bot-workspace";
import type { BotRoomMessageRow } from "@/components/bots/bots-api";
import { TurnJumpRail as DesignSystemTurnJumpRail } from "@/components/ui/design-system";
import { TurnJumpRail } from "@/components/ui/turn-jump-rail";
import {
  extractRoomTurnItems,
  type TurnRailItem,
  type TurnRailLabels,
} from "@/lib/transcript/turn-rail";
import { useConnectionStore } from "@/stores/connection";
import {
  deriveProfileId,
  formatTurnBookmarkScopeKey,
  serializeBookmarkKey,
  useTurnBookmarksStore,
} from "@/stores/turn-bookmarks";

const LABELS: TurnRailLabels = {
  streaming: "답변 작성 중…",
  working: "작업 중…",
  failed: "답변 실패",
  interrupted: "중단됨",
  noReply: "표시할 답변 없음",
  toolOnlyTitle: "도구 작업",
  replyFallbackTitle: "답변",
  attachmentOnly: (name, count) => `${name} 외 ${count}개`,
  attachmentCount: (count) => `첨부 파일 ${count}개`,
};

const SCOPE_A = {
  origin: "https://desk-a.example",
  hostEnvironmentId: "host-a",
  accountScope: "acct-1",
  deviceId: "dev-1",
};

const SCOPE_B = {
  origin: "https://desk-b.example",
  hostEnvironmentId: "host-b",
  accountScope: "acct-2",
  deviceId: "dev-2",
};

function makeRoomMsg(
  overrides: Partial<BotRoomMessageRow> &
    Pick<BotRoomMessageRow, "messageId" | "senderRole" | "content">,
): BotRoomMessageRow {
  return {
    roomId: "room-1",
    createdAt: 1700000000000,
    ...overrides,
  };
}

function makeRoomItems(): TurnRailItem[] {
  return extractRoomTurnItems({
    roomId: "room-1",
    resolveBotName: (id) => ({ "bot-alpha": "알파", "bot-beta": "베타" })[id],
    messages: [
      makeRoomMsg({
        messageId: "u1",
        senderRole: "user",
        content: "일정 정리해 주세요",
        seqOrder: 1,
        turnSeq: 1,
      }),
      makeRoomMsg({
        messageId: "a1",
        senderRole: "assistant",
        senderBotId: "bot-alpha",
        content: "초안을 만들었습니다.",
        seqOrder: 2,
        turnSeq: 1,
      }),
      makeRoomMsg({
        messageId: "a2",
        senderRole: "assistant",
        senderBotId: "bot-beta",
        content: "검토를 마쳤습니다.",
        seqOrder: 3,
        turnSeq: 1,
      }),
      makeRoomMsg({
        messageId: "u2",
        senderRole: "owner",
        content: "배포 체크리스트도 확인해 주세요",
        seqOrder: 4,
        turnSeq: 2,
      }),
      makeRoomMsg({
        messageId: "a3",
        senderRole: "assistant",
        senderBotId: "bot-beta",
        content: "체크리스트 작성 중입니다.",
        seqOrder: 5,
        turnSeq: 2,
        status: "running",
      }),
      makeRoomMsg({
        messageId: "temp-u3",
        senderRole: "user",
        content: "임시 전송 메시지",
        seqOrder: 6,
        turnSeq: 3,
      }),
    ],
    labels: LABELS,
  });
}

function makeMockBox(width: number, height: number) {
  const scroller = document.createElement("div");
  Object.defineProperty(scroller, "clientWidth", { configurable: true, value: width });
  Object.defineProperty(scroller, "clientHeight", { configurable: true, value: height });
  const content = document.createElement("div");
  const colRectLeft = Math.max(0, (width - 680) / 2);
  content.getBoundingClientRect = () =>
    ({
      left: colRectLeft,
      top: 0,
      right: colRectLeft + 680,
      bottom: height,
      width: 680,
      height,
      x: colRectLeft,
      y: 0,
      toJSON: () => ({}),
    }) as DOMRect;
  return { scroller, content };
}

function makeBotRoster(botId: string, name: string): BotRosterItem {
  return {
    botId,
    name,
    role: "worker",
    isPrimary: botId === "bot-alpha",
    roomEligible: true,
    status: "idle",
    autonomyLevel: 1,
    soulSha256: "abc",
    modelLabel: "m1",
    harnessLabel: "h1",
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

const originalInnerWidth = window.innerWidth;
const originalMatchMedia = window.matchMedia;

function setViewportMode({ width, coarse }: { width: number; coarse: boolean }) {
  Object.defineProperty(window, "innerWidth", { configurable: true, value: width });
  window.matchMedia = vi.fn().mockImplementation((query: string) => ({
    matches:
      query === "(hover: none) and (pointer: coarse)"
        ? coarse
        : query === "(max-width: 767px)"
          ? width < 768
          : false,
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  }));
}

beforeEach(() => {
  localStorage.clear();
  setViewportMode({ width: 1400, coarse: false });
  useTurnBookmarksStore.getState().resetForTests();
  useConnectionStore.setState({ auth: "ok", draftScope: SCOPE_A });
  useTurnBookmarksStore.getState().syncScope(SCOPE_A, true);
});

afterEach(() => {
  vi.restoreAllMocks();
  Object.defineProperty(window, "innerWidth", { configurable: true, value: originalInnerWidth });
  window.matchMedia = originalMatchMedia;
  localStorage.clear();
  useTurnBookmarksStore.getState().resetForTests();
});

describe("group room turn extraction", () => {
  it("groups multi-bot replies per turn, deduplicates speakers, excludes orphans/other rooms, and guards temp IDs", () => {
    const items = extractRoomTurnItems({
      roomId: "room-1",
      resolveBotName: (id) => ({ "bot-alpha": "알파", "bot-beta": "베타" })[id],
      activeChainRunning: true,
      messages: [
        makeRoomMsg({
          messageId: "orphan",
          senderRole: "assistant",
          senderBotId: "bot-alpha",
          content: "고아 응답",
          seqOrder: 0,
        }),
        makeRoomMsg({
          messageId: "other-u",
          roomId: "room-2",
          senderRole: "user",
          content: "다른 방 질문",
          seqOrder: 1,
        }),
        makeRoomMsg({
          messageId: "u1",
          senderRole: "user",
          content: "초안 부탁해요",
          seqOrder: 2,
          turnSeq: 1,
        }),
        makeRoomMsg({
          messageId: "a1",
          senderRole: "assistant",
          senderBotId: "bot-alpha",
          content: "알파 초안",
          seqOrder: 3,
          turnSeq: 1,
        }),
        makeRoomMsg({
          messageId: "a2",
          senderRole: "assistant",
          senderBotId: "bot-alpha",
          content: "알파 보완",
          seqOrder: 4,
          turnSeq: 1,
        }),
        makeRoomMsg({
          messageId: "a3",
          senderRole: "assistant",
          senderBotId: "bot-beta",
          content: "베타 검토 완료",
          seqOrder: 5,
          turnSeq: 1,
        }),
        makeRoomMsg({
          messageId: "u2",
          senderRole: "owner",
          content: "실패 케이스 확인",
          seqOrder: 6,
          turnSeq: 2,
        }),
        makeRoomMsg({
          messageId: "a4",
          senderRole: "assistant",
          senderBotId: "bot-beta",
          content: "",
          status: "failed",
          seqOrder: 7,
          turnSeq: 2,
        }),
        makeRoomMsg({
          messageId: "a-late-t1",
          senderRole: "assistant",
          senderBotId: "bot-alpha",
          content: "1번 턴 뒤늦은 응답",
          seqOrder: 8,
          turnSeq: 1,
        }),
        makeRoomMsg({
          messageId: "optimistic-u3",
          senderRole: "user",
          content: "전송 중 질문",
          seqOrder: 9,
          turnSeq: 3,
        }),
      ],
      labels: LABELS,
    });

    expect(items).toHaveLength(3);
    expect(items[0]).toMatchObject({
      scope: "room",
      anchorId: "u1",
      rowKey: "room-message-u1",
      title: "초안 부탁해요",
      speakers: ["알파", "베타"],
      preview: "1번 턴 뒤늦은 응답",
      bookmarkRef: {
        scope: { kind: "room", roomId: "room-1" },
        target: { kind: "message", messageId: "u1" },
      },
    });
    expect(items[1]).toMatchObject({
      anchorId: "u2",
      speakers: ["베타"],
      preview: "답변 실패",
    });
    expect(items[2]).toMatchObject({
      anchorId: "optimistic-u3",
      streaming: true,
      bookmarkRef: null,
    });
  });

  it("does not attach an unmatched turnSeq reply to a different turn", () => {
    const items = extractRoomTurnItems({
      roomId: "room-1",
      resolveBotName: (id) => ({ "bot-alpha": "알파", "bot-beta": "베타" })[id],
      messages: [
        makeRoomMsg({
          messageId: "u1",
          senderRole: "user",
          content: "첫 질문",
          seqOrder: 1,
          turnSeq: 1,
        }),
        makeRoomMsg({
          messageId: "a1",
          senderRole: "assistant",
          senderBotId: "bot-alpha",
          content: "첫 답변",
          seqOrder: 2,
          turnSeq: 1,
        }),
        makeRoomMsg({
          messageId: "a-mismatch",
          senderRole: "assistant",
          senderBotId: "bot-beta",
          content: "다른 턴 응답",
          seqOrder: 3,
          turnSeq: 99,
        }),
        makeRoomMsg({
          messageId: "u-null",
          senderRole: "user",
          content: "낙관적 질문",
          seqOrder: 4,
        }),
        makeRoomMsg({
          messageId: "a-null-seq",
          senderRole: "assistant",
          senderBotId: "bot-beta",
          content: "낙관적 질문 응답",
          seqOrder: 5,
          turnSeq: 2,
        }),
        makeRoomMsg({
          messageId: "a-null-mismatch",
          senderRole: "assistant",
          senderBotId: "bot-alpha",
          content: "다른 턴 번호 응답",
          seqOrder: 6,
          turnSeq: 3,
        }),
      ],
      labels: LABELS,
    });

    expect(items).toHaveLength(2);
    expect(items[0]).toMatchObject({
      anchorId: "u1",
      speakers: ["알파"],
      preview: "첫 답변",
    });
    expect(items[1]).toMatchObject({
      anchorId: "u-null",
      speakers: ["베타"],
      preview: "낙관적 질문 응답",
    });
  });
});

describe("room bookmark isolation and cleanup", () => {
  it("isolates room:<roomId> bookmarks from matching session and bot IDs and cleans up safely", () => {
    const profileA = deriveProfileId(SCOPE_A, true) ?? "";
    const roomRef = {
      scope: { kind: "room" as const, roomId: "shared-id" },
      target: { kind: "message" as const, messageId: "m1" },
    };
    const roomOtherRef = {
      scope: { kind: "room" as const, roomId: "room-other" },
      target: { kind: "message" as const, messageId: "m1" },
    };
    const sessionRef = {
      scope: { kind: "session" as const, sessionId: "shared-id", threadId: "shared-id" },
      target: { kind: "message" as const, messageId: "m1" },
    };
    const botRef = {
      scope: { kind: "bot" as const, botId: "shared-id", conversationId: "shared-id" },
      target: { kind: "message" as const, messageId: "m1" },
    };

    expect(formatTurnBookmarkScopeKey(roomRef.scope)).toBe("room:shared-id");
    expect(serializeBookmarkKey(profileA, roomRef)).not.toBe(
      serializeBookmarkKey(profileA, sessionRef),
    );
    expect(serializeBookmarkKey(profileA, roomRef)).not.toBe(
      serializeBookmarkKey(profileA, botRef),
    );

    expect(useTurnBookmarksStore.getState().toggle(roomRef)).toEqual({
      ok: true,
      bookmarked: true,
    });
    expect(useTurnBookmarksStore.getState().toggle(roomOtherRef)).toEqual({
      ok: true,
      bookmarked: true,
    });
    expect(useTurnBookmarksStore.getState().toggle(sessionRef)).toEqual({
      ok: true,
      bookmarked: true,
    });
    expect(useTurnBookmarksStore.getState().toggle(botRef)).toEqual({
      ok: true,
      bookmarked: true,
    });

    useConnectionStore.setState({ auth: "ok", draftScope: SCOPE_B });
    expect(useTurnBookmarksStore.getState().has(roomRef)).toBe(false);
    expect(useTurnBookmarksStore.getState().toggle(roomRef)).toEqual({
      ok: true,
      bookmarked: true,
    });
    expect(useTurnBookmarksStore.getState().deleteRoom("shared-id")).toBe(1);
    expect(useTurnBookmarksStore.getState().has(roomRef)).toBe(false);

    useConnectionStore.setState({ auth: "unauthorized", draftScope: SCOPE_A });
    expect(useTurnBookmarksStore.getState().has(roomRef)).toBe(false);
    expect(useTurnBookmarksStore.getState().toggle(roomRef)).toEqual({
      ok: false,
      reason: "locked",
    });

    useConnectionStore.setState({ auth: "ok", draftScope: SCOPE_A });
    expect(useTurnBookmarksStore.getState().has(roomRef)).toBe(true);
    expect(useTurnBookmarksStore.getState().has(roomOtherRef)).toBe(true);
    expect(useTurnBookmarksStore.getState().has(sessionRef)).toBe(true);
    expect(useTurnBookmarksStore.getState().has(botRef)).toBe(true);

    expect(useTurnBookmarksStore.getState().deleteRoom("shared-id")).toBe(1);
    expect(useTurnBookmarksStore.getState().has(roomRef)).toBe(false);
    expect(useTurnBookmarksStore.getState().has(roomOtherRef)).toBe(true);
    expect(useTurnBookmarksStore.getState().has(sessionRef)).toBe(true);
    expect(useTurnBookmarksStore.getState().has(botRef)).toBe(true);
  });

  it("cleans up only the captured profileId when deleteRoom receives an explicit profile", () => {
    const profileA = deriveProfileId(SCOPE_A, true);
    const roomRef = {
      scope: { kind: "room" as const, roomId: "room-del" },
      target: { kind: "message" as const, messageId: "m1" },
    };

    expect(useTurnBookmarksStore.getState().toggle(roomRef)).toEqual({
      ok: true,
      bookmarked: true,
    });
    useConnectionStore.setState({ auth: "ok", draftScope: SCOPE_B });
    expect(useTurnBookmarksStore.getState().toggle(roomRef)).toEqual({
      ok: true,
      bookmarked: true,
    });

    expect(useTurnBookmarksStore.getState().deleteRoom("room-del", profileA)).toBe(1);
    expect(useTurnBookmarksStore.getState().has(roomRef)).toBe(true);

    useConnectionStore.setState({ auth: "ok", draftScope: SCOPE_A });
    expect(useTurnBookmarksStore.getState().has(roomRef)).toBe(false);
  });
});

describe("TurnJumpRail desktop speaker badges and keyboard navigation", () => {
  it("shows speaker badges in preview card and handles Alt+ArrowUp/Alt+ArrowDown safely", () => {
    expect(DesignSystemTurnJumpRail).toBe(TurnJumpRail);
    const items = makeRoomItems();
    const box = makeMockBox(1400, 600);
    const onJump = vi.fn();

    render(
      <div>
        <dialog open>
          <button type="button" data-testid="other-dialog-btn">
            확인
          </button>
        </dialog>
        <TurnJumpRail
          conversationKey="room:room-1"
          items={items}
          activeId={items[1]?.id ?? null}
          jumpId={null}
          scrollElement={box.scroller}
          contentElement={box.content}
          onJump={onJump}
        />
      </div>,
    );

    const slider = screen.getByTestId("turn-rail-slider");
    fireEvent.focus(slider);
    fireEvent.keyDown(slider, { key: "Home" });
    const badges = screen.getByTestId("turn-rail-speaker-badges");
    expect(badges.getAttribute("aria-label")).toBe("Speakers");
    expect(badges.textContent).toContain("알파");
    expect(badges.textContent).toContain("베타");

    fireEvent.keyDown(window, { key: "ArrowDown", altKey: true });
    expect(onJump).toHaveBeenCalledWith(items[1]);

    const otherBtn = screen.getByTestId("other-dialog-btn");
    fireEvent.keyDown(otherBtn, { key: "ArrowUp", altKey: true });
    expect(onJump).toHaveBeenCalledTimes(1);

    fireEvent.keyDown(window, { key: "ArrowUp", altKey: true });
    expect(onJump).toHaveBeenLastCalledWith(items[0]);

    fireEvent.focus(slider);
    fireEvent.keyDown(slider, { key: "Home" });
    fireEvent.keyDown(slider, { key: "ArrowDown", altKey: true });
    expect(onJump).toHaveBeenLastCalledWith(items[1]);
  });

  it("ignores Alt+Arrow and range-pop Escape inside editable inputs and during IME composition", () => {
    const items = Array.from({ length: 300 }, (_, i) => ({
      id: `room:room-1:m${i + 1}`,
      scope: "room" as const,
      messageId: `m${i + 1}`,
      anchorId: `m${i + 1}`,
      rowKey: `room-message-m${i + 1}`,
      firstRowIndex: i * 2,
      lastRowIndex: i * 2 + 1,
      title: `턴 ${i + 1}`,
      preview: `응답 ${i + 1}`,
      streaming: false,
      workingOnly: false,
      bookmarkRef: null,
    }));
    const box = makeMockBox(1400, 600);
    const onJump = vi.fn();

    render(
      <div>
        <textarea data-testid="composer-textarea" />
        <input data-testid="composer-input" type="text" />
        <div data-testid="composer-editable" contentEditable suppressContentEditableWarning />
        <TurnJumpRail
          conversationKey="room:room-1"
          items={items}
          activeId={items[10]?.id ?? null}
          jumpId={null}
          scrollElement={box.scroller}
          contentElement={box.content}
          onJump={onJump}
        />
      </div>,
    );

    const rail = screen.getByTestId("turn-jump-rail");
    rail.getBoundingClientRect = () =>
      ({
        left: 8,
        top: 0,
        right: 48,
        bottom: 600,
        width: 40,
        height: 600,
        x: 8,
        y: 0,
        toJSON: () => ({}),
      }) as DOMRect;
    const slider = screen.getByTestId("turn-rail-slider");
    fireEvent.pointerDown(slider, { clientX: 20, clientY: 120 });
    fireEvent.pointerUp(slider, { clientX: 20, clientY: 120 });
    expect(screen.getByTestId("turn-rail-back-btn")).toBeTruthy();

    for (const testId of ["composer-textarea", "composer-input", "composer-editable"]) {
      const el = screen.getByTestId(testId);
      el.focus();
      fireEvent.keyDown(el, { key: "ArrowUp", altKey: true });
      fireEvent.keyDown(el, { key: "ArrowDown", altKey: true });
      fireEvent.keyDown(el, { key: "Escape" });
      fireEvent.keyDown(window, { key: "ArrowUp", altKey: true });
      fireEvent.keyDown(window, { key: "Escape" });
    }
    expect(onJump).not.toHaveBeenCalled();
    expect(screen.getByTestId("turn-rail-back-btn")).toBeTruthy();

    fireEvent.keyDown(slider, { key: "ArrowDown", altKey: true, isComposing: true });
    fireEvent.keyDown(window, { key: "ArrowDown", altKey: true, isComposing: true });
    fireEvent.keyDown(window, { key: "Escape", isComposing: true });
    expect(onJump).not.toHaveBeenCalled();
    expect(screen.getByTestId("turn-rail-back-btn")).toBeTruthy();

    const composerInput = screen.getByTestId("composer-input");
    composerInput.focus();
    fireEvent.pointerMove(slider, { clientX: 20, clientY: 310 });
    expect(screen.getByTestId("turn-rail-preview-card")).toBeTruthy();
    const escEvent = new KeyboardEvent("keydown", {
      key: "Escape",
      bubbles: true,
      cancelable: true,
    });
    composerInput.dispatchEvent(escEvent);
    expect(escEvent.defaultPrevented).toBe(false);
    expect(screen.getByTestId("turn-rail-preview-card")).toBeTruthy();
  });

  it("transitions between mobile, overlay, and hidden on window resize + rAF without remounting", () => {
    const items = makeRoomItems();
    const box = makeMockBox(700, 600);
    const rafCallbacks: FrameRequestCallback[] = [];
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      rafCallbacks.push(cb);
      return rafCallbacks.length;
    });
    vi.spyOn(window, "cancelAnimationFrame").mockImplementation(() => {});

    setViewportMode({ width: 1024, coarse: false });
    render(
      <TurnJumpRail
        conversationKey="room:room-1"
        items={items}
        activeId={items[0]?.id ?? null}
        jumpId={null}
        scrollElement={box.scroller}
        contentElement={box.content}
        onJump={() => {}}
      />,
    );

    expect(screen.getByTestId("turn-jump-rail").getAttribute("data-mode")).toBe("mobile");

    setViewportMode({ width: 1024, coarse: false });
    Object.defineProperty(box.scroller, "clientWidth", { configurable: true, value: 820 });
    box.scroller.getBoundingClientRect = () => new DOMRect(0, 0, 820, 600);
    box.content.getBoundingClientRect = () => new DOMRect(70, 0, 680, 1200);
    expect(screen.getByTestId("turn-jump-rail").getAttribute("data-mode")).toBe("mobile");
    fireEvent(window, new Event("resize"));
    act(() => {
      while (rafCallbacks.length > 0) {
        rafCallbacks.shift()?.(16);
      }
    });
    expect(screen.getByTestId("turn-jump-rail").getAttribute("data-mode")).toBe("overlay");

    Object.defineProperty(box.scroller, "clientWidth", { configurable: true, value: 0 });
    box.scroller.getBoundingClientRect = () => new DOMRect(0, 0, 0, 600);
    box.content.getBoundingClientRect = () => new DOMRect(0, 0, 0, 1200);
    fireEvent(window, new Event("resize"));
    act(() => {
      while (rafCallbacks.length > 0) {
        rafCallbacks.shift()?.(16);
      }
    });
    expect(screen.getByTestId("turn-jump-rail").getAttribute("data-mode")).toBe("hidden");
  });
});

describe("TurnJumpRail mobile responsive drawer (390x844)", () => {
  it("opens accessible drawer, shows speakers, toggles bookmarks, filters bookmarked-only, jumps, and restores focus on Escape", () => {
    setViewportMode({ width: 390, coarse: true });
    const items = makeRoomItems();
    const box = makeMockBox(390, 844);
    const onJump = vi.fn();

    render(
      <TurnJumpRail
        conversationKey="room:room-1"
        items={items}
        activeId={items[1]?.id ?? null}
        jumpId={null}
        scrollElement={box.scroller}
        contentElement={box.content}
        onJump={onJump}
      />,
    );

    const rail = screen.getByTestId("turn-jump-rail");
    expect(rail.getAttribute("data-mode")).toBe("mobile");
    expect(screen.queryByTestId("turn-rail-slider")).toBeNull();

    const trigger = screen.getByTestId("turn-rail-mobile-trigger");
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(trigger.getAttribute("aria-label")).toBe("Jump (2 / 3)");

    fireEvent.click(trigger);
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    const drawer = screen.getByRole("dialog", { name: "Conversation turn jump rail" });
    expect(drawer.getAttribute("aria-modal")).toBe("true");
    expect(trigger.getAttribute("aria-controls")).toBe(drawer.id);
    expect(drawer.parentElement).toBe(document.body);
    expect(screen.getByTestId("turn-rail-mobile-backdrop").parentElement).toBe(document.body);

    const closeBtn = within(drawer).getByTestId("turn-rail-mobile-close");
    expect(document.activeElement).toBe(closeBtn);

    const filterBtn = screen.getByTestId("turn-rail-filter-bookmarked");
    const lastFocusable = within(drawer).getByTestId("turn-rail-mobile-item-2");
    lastFocusable.focus();
    fireEvent.keyDown(window, { key: "Tab" });
    expect(document.activeElement).toBe(filterBtn);
    fireEvent.keyDown(window, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(lastFocusable);

    drawer.focus();
    fireEvent.keyDown(window, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(lastFocusable);

    expect(filterBtn.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(filterBtn);
    expect(filterBtn.getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("turn-rail-filter-empty")).toBeTruthy();

    fireEvent.click(filterBtn);
    const firstRow = within(drawer).getByTestId("turn-rail-mobile-item-0");
    expect(firstRow.textContent).toContain("알파");
    expect(firstRow.textContent).toContain("베타");
    const secondRow = within(drawer).getByTestId("turn-rail-mobile-item-1");
    expect(secondRow.getAttribute("aria-current")).toBe("true");

    const bmBtn0 = within(drawer).getByTestId("turn-rail-mobile-bookmark-0");
    fireEvent.click(bmBtn0);
    expect(bmBtn0.getAttribute("aria-pressed")).toBe("true");
    expect(useTurnBookmarksStore.getState().has(items[0]?.bookmarkRef)).toBe(true);
    expect(screen.getByRole("dialog", { name: "Conversation turn jump rail" })).toBeTruthy();

    fireEvent.click(filterBtn);
    expect(within(drawer).queryByTestId("turn-rail-mobile-item-1")).toBeNull();
    expect(within(drawer).getByTestId("turn-rail-mobile-item-0")).toBeTruthy();

    fireEvent.click(within(drawer).getByTestId("turn-rail-mobile-item-0"));
    expect(onJump).toHaveBeenCalledWith(items[0]);
    expect(screen.queryByRole("dialog", { name: "Conversation turn jump rail" })).toBeNull();
    expect(document.activeElement).toBe(trigger);

    fireEvent.click(trigger);
    expect(screen.getByRole("dialog", { name: "Conversation turn jump rail" })).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Conversation turn jump rail" })).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });

  it("hides mobile trigger when visible height falls below 122px to avoid overlap", () => {
    setViewportMode({ width: 390, coarse: true });
    const items = makeRoomItems();
    const tiny = makeMockBox(390, 110);

    render(
      <TurnJumpRail
        conversationKey="room:room-1"
        items={items}
        activeId={items[0]?.id ?? null}
        jumpId={null}
        scrollElement={tiny.scroller}
        contentElement={tiny.content}
        onJump={() => {}}
      />,
    );

    expect(screen.getByTestId("turn-jump-rail").getAttribute("data-mode")).toBe("hidden");
    expect(screen.queryByTestId("turn-rail-mobile-trigger")).toBeNull();
  });

  it("stays visible without flicker when parent height is 150px and scroller shrinks by 44px", () => {
    const rafCallbacks: FrameRequestCallback[] = [];
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      rafCallbacks.push(cb);
      return rafCallbacks.length;
    });
    setViewportMode({ width: 390, coarse: true });
    const items = makeRoomItems();
    const box = makeMockBox(390, 106);
    const parent = document.createElement("div");
    Object.defineProperty(parent, "clientWidth", { configurable: true, value: 390 });
    Object.defineProperty(parent, "clientHeight", { configurable: true, value: 150 });
    vi.spyOn(parent, "getBoundingClientRect").mockReturnValue(
      new DOMRect(0, 0, 390, 150),
    );
    document.body.appendChild(parent);
    parent.appendChild(box.scroller);

    try {
      render(
        <TurnJumpRail
          conversationKey="room:room-1"
          items={items}
          activeId={items[0]?.id ?? null}
          jumpId={null}
          scrollElement={box.scroller}
          contentElement={box.content}
          onJump={() => {}}
        />,
        { container: parent },
      );

      expect(screen.getByTestId("turn-jump-rail").getAttribute("data-mode")).toBe("mobile");
      const trigger = screen.getByTestId("turn-rail-mobile-trigger");
      fireEvent.click(trigger);
      expect(screen.getByTestId("turn-rail-mobile-drawer")).toBeTruthy();

      fireEvent(window, new Event("resize"));
      act(() => {
        while (rafCallbacks.length > 0) {
          rafCallbacks.shift()?.(16);
        }
      });

      expect(screen.getByTestId("turn-jump-rail").getAttribute("data-mode")).toBe("mobile");
      expect(screen.getByTestId("turn-rail-mobile-drawer")).toBeTruthy();
    } finally {
      parent.remove();
    }
  });

  it("uses mobile trigger fallback on desktop when side panels narrow the center pane without flicker and hides when a fixed bar clips below 122px", () => {
    const rafCallbacks: FrameRequestCallback[] = [];
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      rafCallbacks.push(cb);
      return rafCallbacks.length;
    });
    setViewportMode({ width: 1320, coarse: false });
    const items = makeRoomItems();
    const box = makeMockBox(654, 106);
    const parent = document.createElement("div");
    Object.defineProperty(parent, "clientWidth", { configurable: true, value: 665 });
    Object.defineProperty(parent, "clientHeight", { configurable: true, value: 150 });
    vi.spyOn(parent, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 665, 150));
    document.body.appendChild(parent);
    parent.appendChild(box.scroller);

    try {
      render(
        <TurnJumpRail
          conversationKey="room:desktop-fallback"
          items={items}
          activeId={items[0]?.id ?? null}
          jumpId={null}
          scrollElement={box.scroller}
          contentElement={box.content}
          onJump={() => {}}
        />,
        { container: parent },
      );

      expect(screen.getByTestId("turn-jump-rail").getAttribute("data-mode")).toBe("mobile");
      expect(screen.queryByTestId("turn-rail-slider")).toBeNull();
      expect(screen.getByTestId("turn-rail-mobile-trigger")).toBeTruthy();

      fireEvent(window, new Event("resize"));
      act(() => {
        while (rafCallbacks.length > 0) {
          rafCallbacks.shift()?.(16);
        }
      });
      expect(screen.getByTestId("turn-jump-rail").getAttribute("data-mode")).toBe("mobile");

      const topBar = document.createElement("div");
      topBar.style.position = "fixed";
      vi.spyOn(topBar, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 665, 30));
      parent.appendChild(topBar);
      fireEvent(window, new Event("resize"));
      act(() => {
        while (rafCallbacks.length > 0) {
          rafCallbacks.shift()?.(16);
        }
      });
      expect(screen.getByTestId("turn-jump-rail").getAttribute("data-mode")).toBe("hidden");
      expect(screen.queryByTestId("turn-rail-mobile-trigger")).toBeNull();
    } finally {
      parent.remove();
    }
  });

  it("keeps auxiliary panels hidden on desktop when disableDesktopFallback is set even with wide full-width content", () => {
    setViewportMode({ width: 1100, coarse: false });
    const items = makeRoomItems();
    const box = makeMockBox(1100, 700);
    vi.spyOn(box.content, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 1100, 700));
    const onJump = vi.fn();

    render(
      <TurnJumpRail
        conversationKey="room:aux-panel"
        items={items}
        activeId={items[0]?.id ?? null}
        jumpId={null}
        scrollElement={box.scroller}
        contentElement={box.content}
        disableDesktopFallback
        onJump={onJump}
      />,
    );

    expect(screen.getByTestId("turn-jump-rail").getAttribute("data-mode")).toBe("hidden");
    expect(screen.queryByTestId("turn-rail-mobile-trigger")).toBeNull();
    expect(screen.queryByTestId("turn-rail-slider")).toBeNull();
    fireEvent.keyDown(window, { key: "ArrowDown", altKey: true });
    expect(onJump).not.toHaveBeenCalled();
  });
});

describe("BotWorkspace group room TurnJumpRail integration", () => {
  it("mounts TurnJumpRail for group rooms and jumps to the target room message", () => {
    const scrollIntoViewMock = vi.fn();
    Element.prototype.scrollIntoView = scrollIntoViewMock;

    const room: BotRoomSummary = {
      roomId: "room-int-1",
      name: "기획 회의실",
      memberCount: 2,
      members: ["bot-alpha", "bot-beta"],
      activeChainStatus: "idle",
      messages: [
        makeRoomMsg({
          messageId: "ru1",
          roomId: "room-int-1",
          senderRole: "user",
          content: "첫 안건 정리해 주세요",
          seqOrder: 1,
          turnSeq: 1,
        }),
        makeRoomMsg({
          messageId: "ra1",
          roomId: "room-int-1",
          senderRole: "assistant",
          senderBotId: "bot-alpha",
          content: "첫 안건 요약입니다.",
          seqOrder: 2,
          turnSeq: 1,
        }),
        makeRoomMsg({
          messageId: "ru2",
          roomId: "room-int-1",
          senderRole: "user",
          content: "둘째 안건도 확인해 주세요",
          seqOrder: 3,
          turnSeq: 2,
        }),
        makeRoomMsg({
          messageId: "ra2",
          roomId: "room-int-1",
          senderRole: "assistant",
          senderBotId: "bot-beta",
          content: "둘째 안건 검토 완료.",
          seqOrder: 4,
          turnSeq: 2,
        }),
      ],
    };

    const bots = [makeBotRoster("bot-alpha", "알파"), makeBotRoster("bot-beta", "베타")];
    setViewportMode({ width: 390, coarse: true });
    const rafCallbacks: FrameRequestCallback[] = [];
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      rafCallbacks.push(cb);
      return rafCallbacks.length;
    });
    vi.spyOn(window, "cancelAnimationFrame").mockImplementation(() => {});

    render(
      <BotWorkspace
        bots={bots}
        rooms={[room]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        selectedRoomId="room-int-1"
        onDispatchTicket={() => {}}
        renderBotChrome={({ thread, rail }) => (
          <div>
            <div data-testid="room-scroll-mock" style={{ overflowY: "auto" }}>
              {thread}
            </div>
            {rail}
          </div>
        )}
      />,
    );

    const scrollEl = screen.getByTestId("room-scroll-mock");
    Object.defineProperty(scrollEl, "clientWidth", { configurable: true, value: 390 });
    Object.defineProperty(scrollEl, "clientHeight", { configurable: true, value: 844 });
    fireEvent(window, new Event("resize"));
    act(() => {
      while (rafCallbacks.length > 0) {
        rafCallbacks.shift()?.(16);
      }
    });

    const trigger = screen.getByTestId("turn-rail-mobile-trigger");
    fireEvent.click(trigger);
    fireEvent.click(screen.getByTestId("turn-rail-mobile-item-0"));

    expect(scrollIntoViewMock).toHaveBeenCalledTimes(1);
    const targetMsg = screen.getByTestId("room-message-ru1");
    expect(targetMsg.getAttribute("data-focused")).toBe("true");
  });
});
