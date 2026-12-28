import type { Item, SessionSnapshot } from "@codeden/contracts";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BotChatMessageRow } from "@/components/bots/bots-api";
import { TurnJumpRail } from "@/components/ui/turn-jump-rail";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { transcriptFromSnapshot } from "@/lib/transcript/reducer";
import { buildTimeline } from "@/lib/transcript/timeline";
import {
  computeRailLayout,
  computeVerticalSlots,
  extractBotTurnItems,
  extractSessionTurnItems,
  fisheyeOpacity,
  fisheyeWidth,
  pickBucketRepresentativeIndex,
  pointInHoverTriangle,
  slotRange,
  type TurnRailItem,
  type TurnRailLabels,
  truncateGraphemes,
  turnToSlot,
} from "@/lib/transcript/turn-rail";
import { useConnectionStore } from "@/stores/connection";
import {
  deriveProfileId,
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

function makeItems(count: number): TurnRailItem[] {
  return Array.from({ length: count }, (_, i) => ({
    id: `s1:th1:t${i + 1}`,
    scope: "session" as const,
    threadId: "th1",
    turnId: `t${i + 1}`,
    anchorId: `u${i + 1}`,
    rowKey: `u${i + 1}`,
    firstRowIndex: i * 2,
    lastRowIndex: i * 2 + 1,
    title: `질문 ${i + 1}`,
    preview: `답변 미리보기 ${i + 1}`,
    streaming: i === count - 1,
    workingOnly: false,
    bookmarkRef: {
      scope: { kind: "session" as const, sessionId: "s1", threadId: "th1" },
      target: { kind: "turn" as const, turnId: `t${i + 1}` },
    },
  }));
}

function makeBotMsg(
  overrides: Partial<BotChatMessageRow> &
    Pick<BotChatMessageRow, "messageId" | "role" | "content" | "seq">,
): BotChatMessageRow {
  return {
    conversationId: "conv-1",
    botId: "bot-1",
    createdAt: 1700000000000 + overrides.seq * 1000,
    ...overrides,
  };
}

function makeMockBox(width: number, height: number, columnLeft?: number) {
  const scroller = document.createElement("div");
  Object.defineProperty(scroller, "clientWidth", { configurable: true, value: width });
  Object.defineProperty(scroller, "clientHeight", { configurable: true, value: height });
  const content = document.createElement("div");
  const colRectLeft = columnLeft ?? Math.max(0, (width - 680) / 2);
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

beforeEach(() => {
  localStorage.clear();
  useTurnBookmarksStore.getState().resetForTests();
  useConnectionStore.setState({ auth: "ok", draftScope: SCOPE_A });
  useTurnBookmarksStore.getState().syncScope(SCOPE_A, true);
});

afterEach(() => {
  vi.restoreAllMocks();
  localStorage.clear();
  useTurnBookmarksStore.getState().resetForTests();
});

describe("turn-rail geometry (Option 1)", () => {
  it("matches exact viewport width and height thresholds", () => {
    expect(computeRailLayout({ width: 791, height: 600 }).mode).toBe("hidden");
    expect(computeRailLayout({ width: 792, height: 600 })).toMatchObject({
      mode: "overlay",
      gap: 56,
      railX: 8,
      cardX: 56,
      cardWidth: 208,
      previewLines: 3,
    });
    expect(computeRailLayout({ width: 1223, height: 600 }).mode).toBe("overlay");
    expect(computeRailLayout({ width: 1224, height: 600 })).toMatchObject({
      mode: "beside",
      gap: 272,
      cardWidth: 208,
    });
    expect(computeRailLayout({ width: 1384, height: 600 })).toMatchObject({
      mode: "beside",
      gap: 352,
      cardWidth: 288,
    });
    expect(computeRailLayout({ width: 1440, height: 121 }).mode).toBe("hidden");
    expect(computeRailLayout({ width: 1440, height: 122 }).previewLines).toBe(2);
    expect(computeRailLayout({ width: 1440, height: 141 }).previewLines).toBe(2);
    expect(computeRailLayout({ width: 1440, height: 142 }).previewLines).toBe(3);
  });

  it("clamps conservatively using measured columnLeft", () => {
    const layout = computeRailLayout({ width: 1440, height: 600, columnLeft: 200 });
    expect(layout.mode).toBe("overlay");
    expect(layout.gap).toBe(200);
  });
});

describe("turn-rail vertical slots, bucketing, fisheye, and hover triangle", () => {
  it("handles 0..1, compact, full, and 500-turn bucketing without gaps or overlap", () => {
    expect(computeVerticalSlots(0, 600, 0).visible).toBe(false);
    expect(computeVerticalSlots(1, 600, 0).visible).toBe(false);

    const compact = computeVerticalSlots(2, 600, 0);
    expect(compact.visible).toBe(true);
    expect(compact.slotCount).toBe(2);
    expect(compact.hitHeight).toBeGreaterThanOrEqual(28);

    const capped = computeVerticalSlots(500, 600, 0);
    expect(capped.slotCount).toBe(120);
    let covered = 0;
    for (let i = 0; i < capped.slotCount; i++) {
      const [start, end] = slotRange(i, capped.slotCount, 500);
      expect(start).toBe(covered);
      expect(end).toBeGreaterThan(start);
      for (let j = start; j < end; j++) {
        expect(turnToSlot(j, capped.slotCount, 500)).toBe(i);
      }
      covered = end;
    }
    expect(covered).toBe(500);
  });

  it("picks active, then latest bookmarked, then lower midpoint as representative", () => {
    expect(pickBucketRepresentativeIndex(10, 14, 11, () => false)).toBe(11);
    expect(pickBucketRepresentativeIndex(10, 14, 2, (i) => i === 10 || i === 13)).toBe(13);
    expect(pickBucketRepresentativeIndex(10, 14, 2, () => false)).toBe(12);
  });

  it("computes exact fisheye widths, opacities, and hover triangle containment", () => {
    expect([0, 1, 2, 3, 4, 5, 9].map(fisheyeWidth)).toEqual([24, 20, 16, 14, 10, 8, 8]);
    expect(fisheyeOpacity(24)).toBeCloseTo(1, 5);
    expect(fisheyeOpacity(20)).toBeCloseTo(0.92, 5);
    expect(fisheyeOpacity(16)).toBeCloseTo(0.84, 5);
    expect(fisheyeOpacity(14)).toBeCloseTo(0.8, 5);
    expect(fisheyeOpacity(10)).toBeCloseTo(0.72, 5);
    expect(fisheyeOpacity(8)).toBeCloseTo(0.68, 5);

    expect(pointInHoverTriangle(42, 100, 20, 100, 56, 60, 160)).toBe(true);
    expect(pointInHoverTriangle(42, 200, 20, 100, 56, 60, 160)).toBe(false);
    expect(truncateGraphemes("😀😀😀😀", 2)).toBe("😀😀");
  });
});

describe("turn extraction", () => {
  it("extracts session turns from visible timeline rows and handles fallbacks", () => {
    const ts = "2026-12-29T00:00:00.000Z";
    const snapshot: SessionSnapshot = {
      session: makeSession({
        id: "s1",
        projectId: "p1",
        purpose: "turn rail test",
        workKey: "test:turn-rail",
        title: "Test",
        role: "worker",
        status: "running",
        rootThreadId: "th1",
        model: "m1",
        provider: "codex",
        createdAt: ts,
        updatedAt: ts,
      }),
      seq: 1,
      earlierTurns: 0,
      hasMoreTurns: false,
      threads: [
        {
          id: "th1",
          sessionId: "s1",
          parentThreadId: null,
          parentItemId: null,
          title: null,
          agentType: null,
          createdAt: ts,
        },
      ],
      turns: [
        {
          id: "t1",
          sessionId: "s1",
          threadId: "th1",
          status: "completed",
          startedAt: ts,
          completedAt: ts,
          error: null,
        },
        {
          id: "t2",
          sessionId: "s1",
          threadId: "th1",
          status: "failed",
          startedAt: "2026-12-29T00:01:00.000Z",
          completedAt: null,
          error: null,
        },
      ],
      items: [
        {
          sessionId: "s1",
          position: 1,
          turnId: "t1",
          threadId: "th1",
          createdAt: ts,
          updatedAt: ts,
          item: {
            kind: "user_message",
            id: "u1",
            status: "completed",
            input: {
              text: "",
              attachments: [
                {
                  type: "file",
                  name: "spec.md",
                  source: { type: "artifact", artifactId: "art-1" },
                },
              ],
            },
          } as Item,
        },
        {
          sessionId: "s1",
          position: 2,
          turnId: "t1",
          threadId: "th1",
          createdAt: ts,
          updatedAt: ts,
          item: {
            kind: "assistant_message",
            id: "a1",
            status: "completed",
            text: "첫 번째 답변입니다.",
          } as Item,
        },
        {
          sessionId: "s1",
          position: 3,
          turnId: "t2",
          threadId: "th1",
          createdAt: ts,
          updatedAt: ts,
          item: {
            kind: "user_message",
            id: "u2",
            status: "completed",
            input: { text: "두 번째 질문", attachments: [] },
          } as Item,
        },
      ],
    };

    const transcript = transcriptFromSnapshot(snapshot);
    const rows = buildTimeline(transcript, "th1");
    const items = extractSessionTurnItems({
      rows,
      transcript,
      sessionId: "s1",
      threadId: "th1",
      labels: LABELS,
    });
    expect(items).toHaveLength(2);
    expect(items[0]).toMatchObject({
      turnId: "t1",
      anchorId: "u1",
      title: "spec.md",
      preview: "첫 번째 답변입니다.",
    });
    expect(items[1]).toMatchObject({
      turnId: "t2",
      anchorId: "u2",
      title: "두 번째 질문",
      preview: "답변 실패",
    });
  });

  it("extracts 1:1 bot turns and excludes orphan replies, other conversations, and temp IDs", () => {
    const items = extractBotTurnItems({
      messages: [
        makeBotMsg({ messageId: "orphan", seq: 1, role: "assistant", content: "고아 답변" }),
        makeBotMsg({ messageId: "u1", seq: 2, role: "user", content: "안녕" }),
        makeBotMsg({
          messageId: "a1-other",
          seq: 3,
          role: "assistant",
          content: "다른 대화",
          conversationId: "conv-other",
        }),
        makeBotMsg({ messageId: "a1", seq: 4, role: "assistant", content: "반가워요" }),
        makeBotMsg({ messageId: "temp-u2", seq: 5, role: "user", content: "임시 질문" }),
      ],
      activeBot: { botId: "bot-1", name: "도우미" },
      bots: [],
      labels: LABELS,
    });
    expect(items).toHaveLength(2);
    expect(items[0]?.title).toBe("안녕");
    expect(items[0]?.preview).toBe("반가워요");
    expect(items[0]?.bookmarkRef).not.toBeNull();
    expect(items[1]?.title).toBe("임시 질문");
    expect(items[1]?.bookmarkRef).toBeNull();
  });
});

describe("turn bookmarks store", () => {
  it("persists opaque profile keys, syncs storage events, preserves future versions, and cleans up on delete", () => {
    const profileId = deriveProfileId(SCOPE_A, true);
    expect(profileId).toBeTruthy();
    expect(profileId).not.toContain("desk-a.example");
    expect(profileId).not.toContain("acct-1");

    const ref = {
      scope: { kind: "session" as const, sessionId: "s1", threadId: "th1" },
      target: { kind: "turn" as const, turnId: "t1" },
    };
    const res = useTurnBookmarksStore.getState().toggle(ref);
    expect(res).toEqual({ ok: true, bookmarked: true });
    expect(useTurnBookmarksStore.getState().has(ref)).toBe(true);

    const serialized = serializeBookmarkKey(profileId ?? "", ref);
    const fullKey = `nara-turn-bookmarks-v1/${serialized}`;
    expect(localStorage.getItem(fullKey)).toContain('"version":1');

    useTurnBookmarksStore.getState().syncScope(SCOPE_B, true);
    expect(useTurnBookmarksStore.getState().has(ref)).toBe(false);

    useTurnBookmarksStore.getState().syncScope(SCOPE_A, true);
    expect(useTurnBookmarksStore.getState().has(ref)).toBe(true);

    localStorage.setItem(fullKey, JSON.stringify({ version: 2, profileId }));
    expect(useTurnBookmarksStore.getState().toggle(ref)).toEqual({ ok: false, reason: "failed" });
    expect(localStorage.getItem(fullKey)).toContain('"version":2');

    const botRef = {
      scope: { kind: "bot" as const, botId: "b1", conversationId: "c1" },
      target: { kind: "message" as const, messageId: "m1" },
    };
    expect(useTurnBookmarksStore.getState().toggle(botRef)).toEqual({ ok: true, bookmarked: true });
    expect(useTurnBookmarksStore.getState().deleteBot("b1", "c1")).toBe(1);
    expect(useTurnBookmarksStore.getState().has(botRef)).toBe(false);

    expect(useTurnBookmarksStore.getState().deleteSession("s1")).toBe(1);
    expect(localStorage.getItem(fullKey)).toBeNull();
  });

  it("locks writes when auth is not ok", () => {
    useTurnBookmarksStore.getState().syncScope(SCOPE_A, false);
    const ref = {
      scope: { kind: "session" as const, sessionId: "s1", threadId: "th1" },
      target: { kind: "turn" as const, turnId: "t1" },
    };
    expect(useTurnBookmarksStore.getState().toggle(ref)).toEqual({ ok: false, reason: "locked" });
  });
});

describe("TurnJumpRail component", () => {
  it("renders Option 1 overlay card on hover/focus, bookmarks without closing, navigates by keyboard, and issues zero fetch calls", () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const onJump = vi.fn();
    const { scroller, content } = makeMockBox(1000, 600);
    const items = makeItems(4);

    render(
      <TurnJumpRail
        items={items}
        activeId={items[3]?.id ?? null}
        jumpId={null}
        hasMoreBefore
        scrollElement={scroller}
        contentElement={content}
        onJump={onJump}
      />,
    );

    const rail = screen.getByTestId("turn-jump-rail");
    expect(rail.getAttribute("data-mode")).toBe("overlay");
    expect(screen.getByTestId("turn-rail-earlier-dots")).toBeTruthy();

    const slider = screen.getByTestId("turn-rail-slider");
    fireEvent.focus(slider);
    const card = screen.getByTestId("turn-rail-preview-card");
    expect(card.getAttribute("data-mode")).toBe("overlay");

    const bmBtn = screen.getByTestId("turn-rail-bookmark-btn");
    fireEvent.click(bmBtn);
    expect(screen.getByTestId("turn-rail-preview-card")).toBeTruthy();
    expect(bmBtn.getAttribute("aria-pressed")).toBe("true");

    fireEvent.keyDown(slider, { key: "Home" });
    expect(slider.getAttribute("aria-valuenow")).toBe("1");
    fireEvent.keyDown(slider, { key: "Enter" });
    expect(onJump).toHaveBeenCalledWith(items[0]);
    expect(screen.queryByTestId("turn-rail-preview-card")).toBeNull();
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("switches to beside mode at W >= 1224 and hides below W = 792", () => {
    const items = makeItems(3);
    const wide = makeMockBox(1400, 600);
    const { rerender } = render(
      <TurnJumpRail
        items={items}
        activeId={items[0]?.id ?? null}
        jumpId={null}
        scrollElement={wide.scroller}
        contentElement={wide.content}
        onJump={() => {}}
      />,
    );
    expect(screen.getByTestId("turn-jump-rail").getAttribute("data-mode")).toBe("beside");

    const narrow = makeMockBox(760, 600);
    rerender(
      <TurnJumpRail
        items={items}
        activeId={items[0]?.id ?? null}
        jumpId={null}
        scrollElement={narrow.scroller}
        contentElement={narrow.content}
        onJump={() => {}}
      />,
    );
    expect(screen.getByTestId("turn-jump-rail").getAttribute("data-mode")).toBe("hidden");
  });

  it("drills down into buckets for >120 turns and returns via Previous range button", () => {
    const items = makeItems(300);
    const box = makeMockBox(1400, 600);
    render(
      <TurnJumpRail
        items={items}
        activeId={items[0]?.id ?? null}
        jumpId={null}
        scrollElement={box.scroller}
        contentElement={box.content}
        onJump={() => {}}
      />,
    );

    const slider = screen.getByTestId("turn-rail-slider");
    act(() => {
      slider.getBoundingClientRect = () =>
        ({
          left: 8,
          top: 12,
          right: 48,
          bottom: 588,
          width: 40,
          height: 576,
          x: 8,
          y: 12,
          toJSON: () => ({}),
        }) as DOMRect;
      fireEvent.pointerDown(slider, { clientX: 20, clientY: 20 });
      fireEvent.pointerUp(slider, { clientX: 20, clientY: 20 });
    });

    const backBtn = screen.getByTestId("turn-rail-back-btn");
    expect(backBtn).toBeTruthy();
    fireEvent.click(backBtn);
    expect(screen.queryByTestId("turn-rail-back-btn")).toBeNull();
  });
});
