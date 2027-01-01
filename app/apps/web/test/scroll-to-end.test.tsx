import type { Item, SessionSnapshot, Snapshot } from "@codeden/contracts";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotBrowserCard, createEmptyBotBrowserState } from "@/components/bots/bot-browser-card";
import { ThreadView } from "@/components/thread/thread-view";
import { Transcript } from "@/components/thread/transcript";
import { ScrollToEndPill } from "@/components/ui/scroll-to-end-pill";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { jumpToEnd, observeScrollEnd } from "@/lib/scroll-to-end";
import { useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

const TS = "2026-12-27T05:00:00.000Z";

function setMetrics(
  el: HTMLElement,
  metrics: { scrollHeight: number; clientHeight: number; scrollTop: number },
) {
  let scrollTop = metrics.scrollTop;
  let clientHeight = metrics.clientHeight;
  let scrollHeight = metrics.scrollHeight;
  Object.defineProperty(el, "scrollHeight", {
    configurable: true,
    get: () => scrollHeight,
  });
  Object.defineProperty(el, "clientHeight", {
    configurable: true,
    get: () => clientHeight,
  });
  Object.defineProperty(el, "scrollTop", {
    configurable: true,
    get: () => scrollTop,
    set: (v: number) => {
      scrollTop = v;
    },
  });
  return {
    setClientHeight(next: number) {
      clientHeight = next;
    },
    setScrollHeight(next: number) {
      scrollHeight = next;
    },
    getScrollTop() {
      return scrollTop;
    },
  };
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useTranscriptsStore.setState({
    byId: {},
    subagentStopStatus: {},
    lruOrder: [],
    activeSessionId: null,
    pinnedIds: {},
    evictedCount: 0,
  });
  useConnectionStore.setState({ disconnected: false, viewOnly: false });
  useComposerStore.setState({
    drafts: {},
    options: {},
    focusToken: 0,
    pendingFocus: null,
    storageWarning: null,
  });
});

describe("scroll-to-end", () => {
  it("keeps scroll position pinned when container shrinks while following", () => {
    const resizeRef: { cb: ResizeObserverCallback | null } = { cb: null };
    class MockResizeObserver {
      constructor(cb: ResizeObserverCallback) {
        resizeRef.cb = cb;
      }
      observe() {}
      disconnect() {}
      unobserve() {}
    }
    vi.stubGlobal("ResizeObserver", MockResizeObserver);

    const scroller = document.createElement("div");
    const content = document.createElement("div");
    scroller.appendChild(content);
    const box = setMetrics(scroller, { scrollHeight: 1000, clientHeight: 500, scrollTop: 500 });
    const changes: boolean[] = [];

    const stop = observeScrollEnd({
      scroller,
      content,
      distanceToEnd: () => scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight,
      isFollowing: () => true,
      onChange: (v) => changes.push(v),
    });

    box.setClientHeight(300);
    expect(scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight).toBe(200);
    resizeRef.cb?.([], {} as ResizeObserver);

    expect(box.getScrollTop()).toBe(700);
    expect(scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight).toBe(0);
    expect(changes).toEqual([]);
    stop();
  });

  it("shows the pill instead of stranding at distance=200 when resize cannot advance scrollTop", async () => {
    const resizeRef: { cb: ResizeObserverCallback | null } = { cb: null };
    class MockResizeObserver {
      constructor(cb: ResizeObserverCallback) {
        resizeRef.cb = cb;
      }
      observe() {}
      disconnect() {}
      unobserve() {}
    }
    vi.stubGlobal("ResizeObserver", MockResizeObserver);

    const scroller = document.createElement("div");
    const content = document.createElement("div");
    scroller.appendChild(content);
    Object.defineProperty(scroller, "clientHeight", { configurable: true, get: () => 300 });
    let distance = 0;
    const changes: boolean[] = [];

    const stop = observeScrollEnd({
      scroller,
      content,
      distanceToEnd: () => distance,
      isFollowing: () => true,
      onChange: (v) => changes.push(v),
    });

    distance = 200;
    resizeRef.cb?.([], {} as ResizeObserver);

    expect(changes).toEqual([true]);

    scroller.dispatchEvent(new Event("scroll"));
    content.appendChild(document.createElement("div"));
    await Promise.resolve();
    expect(changes).toEqual([true]);

    distance = 40;
    scroller.dispatchEvent(new Event("scroll"));
    expect(changes).toEqual([true, false]);

    distance = 200;
    scroller.dispatchEvent(new Event("scroll"));
    expect(changes).toEqual([true, false]);
    stop();
  });

  it.each([
    { font: "16px", row: 52, room: 170, tooLow: 150 },
    { font: "", row: 52, room: 170, tooLow: 150 },
    { font: "64px", row: 224, room: 280, tooLow: 260 },
  ])(
    "keeps the button when its own row shrinks a short conversation ($font)",
    ({ font, row, room, tooLow }) => {
      document.documentElement.style.fontSize = font;
      const scroller = document.createElement("div");
      const content = document.createElement("div");
      scroller.appendChild(content);
      let roomWithoutButton = room;
      let shown = false;
      Object.defineProperty(scroller, "clientHeight", {
        configurable: true,
        get: () => roomWithoutButton - (shown ? row : 0),
      });
      const changes: boolean[] = [];
      const stop = observeScrollEnd({
        scroller,
        content,
        distanceToEnd: () => 400,
        isFollowing: () => false,
        onChange: (v) => {
          shown = v;
          changes.push(v);
        },
      });
      scroller.dispatchEvent(new Event("scroll"));
      scroller.dispatchEvent(new Event("scroll"));
      expect(changes).toEqual([true]);

      roomWithoutButton = tooLow;
      scroller.dispatchEvent(new Event("scroll"));
      scroller.dispatchEvent(new Event("scroll"));
      expect(changes).toEqual([true, false]);
      stop();
      document.documentElement.style.fontSize = "";
    },
  );

  it("hides the pill while a waiting ask card intersects and reveals it when resolved", async () => {
    const ioRef: { cb: IntersectionObserverCallback | null } = { cb: null };
    const observed = new Set<Element>();
    class MockIntersectionObserver {
      constructor(cb: IntersectionObserverCallback) {
        ioRef.cb = cb;
      }
      observe(el: Element) {
        observed.add(el);
      }
      unobserve(el: Element) {
        observed.delete(el);
      }
      disconnect() {
        observed.clear();
      }
    }
    class MockResizeObserver {
      observe() {}
      disconnect() {}
      unobserve() {}
    }
    vi.stubGlobal("IntersectionObserver", MockIntersectionObserver);
    vi.stubGlobal("ResizeObserver", MockResizeObserver);

    const scroller = document.createElement("div");
    const content = document.createElement("div");
    const card = document.createElement("article");
    card.setAttribute("data-part", "ask");
    card.setAttribute("data-state", "waiting");
    content.appendChild(card);
    scroller.appendChild(content);
    setMetrics(scroller, { scrollHeight: 1200, clientHeight: 400, scrollTop: 0 });
    const changes: boolean[] = [];

    const stop = observeScrollEnd({
      scroller,
      content,
      distanceToEnd: () => scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight,
      isFollowing: () => false,
      onChange: (v) => changes.push(v),
    });

    expect(observed.has(card)).toBe(true);
    expect(changes).toEqual([true]);

    ioRef.cb?.(
      [{ target: card, isIntersecting: true } as unknown as IntersectionObserverEntry],
      {} as IntersectionObserver,
    );
    expect(changes).toEqual([true, false]);

    card.setAttribute("data-state", "done");
    await waitFor(() => expect(changes).toEqual([true, false, true]));
    expect(observed.has(card)).toBe(false);
    stop();
  });

  it("short-circuits jumpToEnd before registering listeners when reduced motion is preferred", () => {
    vi.stubGlobal(
      "matchMedia",
      vi.fn(() => ({ matches: true }) as MediaQueryList),
    );
    const scroller = document.createElement("div");
    const addSpy = vi.spyOn(scroller, "addEventListener");
    const calls: ScrollBehavior[] = [];

    jumpToEnd(scroller, (behavior) => calls.push(behavior));

    expect(calls).toEqual(["auto"]);
    expect(addSpy).not.toHaveBeenCalled();
  });

  it("uses smooth scroll and settles on scrollend when reduced motion is not preferred", () => {
    vi.stubGlobal(
      "matchMedia",
      vi.fn(() => ({ matches: false }) as MediaQueryList),
    );
    const scroller = document.createElement("div");
    const calls: ScrollBehavior[] = [];

    jumpToEnd(scroller, (behavior) => calls.push(behavior));
    expect(calls).toEqual(["smooth"]);

    scroller.dispatchEvent(new Event("scrollend"));
    expect(calls).toEqual(["smooth", "auto"]);

    scroller.dispatchEvent(new Event("scrollend"));
    expect(calls).toEqual(["smooth", "auto"]);
  });

  it("aborts scrollend auto-snap when scrollTop moves upward before scrollend", () => {
    vi.stubGlobal(
      "matchMedia",
      vi.fn(() => ({ matches: false }) as MediaQueryList),
    );
    const scroller = document.createElement("div");
    const box = setMetrics(scroller, { scrollHeight: 1600, clientHeight: 500, scrollTop: 900 });
    const calls: ScrollBehavior[] = [];

    jumpToEnd(scroller, (behavior) => {
      calls.push(behavior);
      if (behavior === "smooth") box.setScrollHeight(1600);
    });
    expect(calls).toEqual(["smooth"]);

    Object.defineProperty(scroller, "scrollTop", {
      configurable: true,
      get: () => 400,
    });
    scroller.dispatchEvent(new Event("scroll"));
    scroller.dispatchEvent(new Event("scrollend"));
    expect(calls).toEqual(["smooth"]);
  });

  it("sets disabled, tabIndex, and responsive height on ScrollToEndPill", () => {
    const onSelect = vi.fn();
    const { rerender } = render(
      <ScrollToEndPill visible={false} onSelect={onSelect} testId="pill" />,
    );
    const btn = screen.getByTestId("pill") as HTMLButtonElement;
    expect(btn.disabled).toBe(true);
    expect(btn.tabIndex).toBe(-1);
    expect(btn.className).toContain("h-9");
    expect(btn.className).toContain("sm:h-8");

    rerender(<ScrollToEndPill visible onSelect={onSelect} testId="pill" />);
    expect(btn.disabled).toBe(false);
    expect(btn.tabIndex).toBe(0);
    fireEvent.click(btn);
    expect(onSelect).toHaveBeenCalledTimes(1);
  });

  it("marks browser approval and wall cards as waiting ask cards", () => {
    const base = createEmptyBotBrowserState();
    render(
      <BotBrowserCard
        botId="bot-1"
        botName="Browser Bot"
        state={{
          ...base,
          pendingApproval: {
            approvalId: "ap-1",
            botId: "bot-1",
            tool: "browser_click",
            origin: "https://example.com",
            url: "https://example.com/pay",
            targetSummary: "Submit",
          },
          activeWall: {
            botId: "bot-1",
            runId: "run-1",
            wallKind: "captcha",
            siteEtld1: "example.com",
            origin: "https://example.com",
            url: "https://example.com/check",
            signal: "captcha_challenge",
            message: "Security check required",
            at: TS,
          },
        }}
      />,
    );
    const approvalCard = screen.getByTestId("bot-browser-approval-card");
    const wallCard = screen.getByTestId("bot-browser-wall-card");
    expect(approvalCard.getAttribute("data-part")).toBe("ask");
    expect(approvalCard.getAttribute("data-state")).toBe("waiting");
    expect(wallCard.getAttribute("data-part")).toBe("ask");
    expect(wallCard.getAttribute("data-state")).toBe("waiting");
  });

  it("hides transcript ScrollToEndPill while external pinned-question-strip is visible and restores after dismiss", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const sessionId = "s-pinned-question-pill";
    const threadId = `th-${sessionId}`;
    const session = makeSession({
      id: sessionId,
      projectId: baseSnap.projects[0]?.id ?? "p-storefront",
      role: "agent",
      status: "idle",
      provider: "claude",
      purpose: "Pinned question hides scroll pill",
      workKey: `issue:${sessionId}`,
      rootThreadId: threadId,
    });
    const record = (position: number, item: Item): SessionSnapshot["items"][number] => ({
      sessionId,
      threadId,
      turnId: "t-1",
      position,
      createdAt: TS,
      updatedAt: TS,
      item,
    });
    const client = {
      ...baseClient,
      getSnapshot: async (): Promise<Snapshot> => ({
        ...baseSnap,
        sessions: [session, ...baseSnap.sessions],
      }),
      getSessionSnapshot: async (): Promise<SessionSnapshot> => ({
        session,
        seq: 2,
        threads: [
          {
            id: threadId,
            sessionId,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: TS,
          },
        ],
        turns: [
          {
            id: "t-1",
            threadId,
            sessionId,
            status: "running",
            kind: "work",
            startedAt: TS,
            completedAt: null,
            error: null,
          },
        ],
        items: [
          record(0, { id: "m-1", kind: "assistant_message", status: "completed", text: "Hello" }),
          record(1, {
            id: "q-1",
            kind: "user_question",
            status: "in_progress",
            requestId: "req-q1",
            questions: [
              {
                id: "q-item-1",
                header: "Mode",
                question: "Which target should we deploy?",
                options: [{ label: "Staging", description: "Deploy to staging" }],
                multiSelect: false,
                allowFreeText: true,
              },
            ],
          }),
        ],
        earlierTurns: 0,
        hasMoreTurns: false,
      }),
    };

    renderWithClient(<ThreadView sessionId={sessionId} />, client, { withRouter: true });

    const scroller = await screen.findByTestId("transcript-scroll");
    await screen.findByTestId("nara-question-dock");
    setMetrics(scroller, { scrollHeight: 1400, clientHeight: 400, scrollTop: 0 });
    act(() => {
      fireEvent.scroll(scroller);
    });

    expect(screen.queryByTestId("scroll-to-bottom-button")).toBeNull();

    fireEvent.click(screen.getByTestId("question-dock-toggle"));
    await waitFor(() => {
      expect(
        screen.getByTestId("nara-question-dock").getAttribute("data-question-dock-expanded"),
      ).toBe("false");
      const scrollBtn = screen.getByTestId("scroll-to-bottom-button") as HTMLButtonElement;
      expect(scrollBtn.disabled).toBe(false);
      expect(scrollBtn.tabIndex).toBe(0);
    });
  });

  it("resets awayFromEnd callback to false when Transcript unmounts", async () => {
    const onAwayFromEndChange = vi.fn();
    const transcript = {
      sessionId: "sess-unmount",
      rootThreadId: "th-1",
      threads: { "th-1": { id: "th-1", itemIds: ["m-1"], turnIds: ["t-1"] } },
      turns: {
        "t-1": {
          id: "t-1",
          threadId: "th-1",
          sessionId: "sess-unmount",
          status: "completed",
          kind: "work",
          startedAt: TS,
          completedAt: TS,
          error: null,
        },
      },
      items: {
        "m-1": {
          sessionId: "sess-unmount",
          threadId: "th-1",
          turnId: "t-1",
          position: 0,
          createdAt: TS,
          updatedAt: TS,
          item: { id: "m-1", kind: "assistant_message", status: "completed", text: "Hi" },
        },
      },
      lastSeq: 1,
    } as unknown as Parameters<typeof Transcript>[0]["transcript"];
    const view = renderWithClient(
      <Transcript
        transcript={transcript}
        threadId="th-1"
        sessionId="sess-unmount"
        onAwayFromEndChange={onAwayFromEndChange}
      />,
      createMockClient(),
    );
    const scroller = screen.getByTestId("transcript-scroll");
    setMetrics(scroller, { scrollHeight: 1400, clientHeight: 400, scrollTop: 0 });
    act(() => {
      fireEvent.scroll(scroller);
    });
    expect(onAwayFromEndChange).toHaveBeenCalledWith(true);
    onAwayFromEndChange.mockClear();
    view.unmount();
    expect(onAwayFromEndChange).toHaveBeenCalledWith(false);
  });

  it("cancels pending 150ms search realign when jumping via the turn rail", () => {
    vi.useFakeTimers();
    const rafCallbacks: FrameRequestCallback[] = [];
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      rafCallbacks.push(cb);
      return rafCallbacks.length;
    });
    vi.spyOn(window, "cancelAnimationFrame").mockImplementation(() => {});
    const flushRaf = () => {
      act(() => {
        const batch = rafCallbacks.splice(0, rafCallbacks.length);
        for (const cb of batch) {
          cb(16);
        }
      });
    };
    const scrollToSpy = vi.fn();
    const originalScrollTo = Element.prototype.scrollTo;
    Element.prototype.scrollTo = scrollToSpy;
    try {
      const transcript = {
        sessionId: "sess-rail-cancel",
        rootThreadId: "th-1",
        threads: {
          "th-1": { id: "th-1", itemIds: ["u-1", "a-1", "u-2", "a-2"], turnIds: ["t-1", "t-2"] },
        },
        turns: {
          "t-1": {
            id: "t-1",
            threadId: "th-1",
            sessionId: "sess-rail-cancel",
            status: "completed",
            kind: "work",
            startedAt: TS,
            completedAt: TS,
            error: null,
          },
          "t-2": {
            id: "t-2",
            threadId: "th-1",
            sessionId: "sess-rail-cancel",
            status: "completed",
            kind: "work",
            startedAt: TS,
            completedAt: TS,
            error: null,
          },
        },
        items: {
          "u-1": {
            sessionId: "sess-rail-cancel",
            threadId: "th-1",
            turnId: "t-1",
            position: 0,
            createdAt: TS,
            updatedAt: TS,
            item: {
              id: "u-1",
              kind: "user_message",
              status: "completed",
              input: { text: "First question", attachments: [] },
            },
          },
          "a-1": {
            sessionId: "sess-rail-cancel",
            threadId: "th-1",
            turnId: "t-1",
            position: 1,
            createdAt: TS,
            updatedAt: TS,
            item: {
              id: "a-1",
              kind: "assistant_message",
              status: "completed",
              text: "First reply",
            },
          },
          "u-2": {
            sessionId: "sess-rail-cancel",
            threadId: "th-1",
            turnId: "t-2",
            position: 2,
            createdAt: TS,
            updatedAt: TS,
            item: {
              id: "u-2",
              kind: "user_message",
              status: "completed",
              input: { text: "Second question", attachments: [] },
            },
          },
          "a-2": {
            sessionId: "sess-rail-cancel",
            threadId: "th-1",
            turnId: "t-2",
            position: 3,
            createdAt: TS,
            updatedAt: TS,
            item: {
              id: "a-2",
              kind: "assistant_message",
              status: "completed",
              text: "Second reply",
            },
          },
        },
        lastSeq: 4,
      } as unknown as Parameters<typeof Transcript>[0]["transcript"];
      const view = renderWithClient(
        <Transcript
          transcript={transcript}
          threadId="th-1"
          sessionId="sess-rail-cancel"
          focusItemId="u-1"
        />,
        createMockClient(),
      );
      const scroller = screen.getByTestId("transcript-scroll");
      setMetrics(scroller, { scrollHeight: 1600, clientHeight: 600, scrollTop: 0 });
      Object.defineProperty(scroller, "clientWidth", { configurable: true, value: 1200 });
      scroller.getBoundingClientRect = () =>
        ({
          left: 0,
          top: 0,
          right: 1200,
          bottom: 600,
          width: 1200,
          height: 600,
          x: 0,
          y: 0,
          toJSON: () => ({}),
        }) as DOMRect;
      fireEvent(window, new Event("resize"));
      flushRaf();
      const slider = screen.getByTestId("turn-rail-slider");
      scrollToSpy.mockClear();
      fireEvent.focus(slider);
      fireEvent.keyDown(slider, { key: "End" });
      fireEvent.keyDown(slider, { key: "Enter" });
      flushRaf();
      expect(scrollToSpy).toHaveBeenCalled();
      scrollToSpy.mockClear();
      act(() => {
        vi.advanceTimersByTime(150);
      });
      expect(scrollToSpy).not.toHaveBeenCalled();
      view.unmount();
    } finally {
      Element.prototype.scrollTo = originalScrollTo;
      vi.useRealTimers();
    }
  });
});
