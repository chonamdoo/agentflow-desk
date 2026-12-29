import type {
  AssistantGenuiBlock,
  Item,
  ItemOf,
  SessionSnapshot,
  Snapshot,
} from "@codeden/contracts";
import { QueryObserver } from "@tanstack/react-query";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  evaluateExpressReplyInSnapshots,
  findUserQuestionInSnapshots,
  isUncertainQuestionOutcomeError,
  parseA2UiExpressQuestionCard,
  QUESTION_CHECK_FAILED_NOTICE,
  QUESTION_CHECKING_NOTICE,
  QUESTION_STILL_OPEN_NOTICE,
  QUESTION_UNKNOWN_OUTCOME_NOTICE,
  recheckExpressQuestionOutcome,
  recheckRespondQuestionOutcome,
  resetQuestionOutcomeStoreForTests,
} from "@/components/nara";
import { QuestionCard } from "@/components/thread/cards/question-card";
import { ThreadView } from "@/components/thread/thread-view";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

const EXPRESS_CARD: Record<string, unknown> = {
  version: "1.0",
  surfaceId: "express-check-first",
  catalogId: "agentflow.a2ui.v1",
  root: "root",
  components: [
    { id: "root", component: "Card", child: "c1" },
    { id: "c1", component: "Column", children: ["title", "pick", "send"] },
    { id: "title", component: "Text", text: "배포 확인", variant: "h3" },
    {
      id: "pick",
      component: "ChoicePicker",
      label: "어떻게 진행할까요?",
      options: [
        { id: "ship", label: "배포 진행", recommended: true },
        { id: "hold", label: "보류" },
      ],
      value: { "@path": "/pick" },
    },
    {
      id: "send",
      component: "Button",
      label: "보내기",
      action: { event: { name: "choice.submit", context: { pick: { "@path": "/pick" } } } },
    },
  ],
  dataModel: { pick: "" },
};

function makeQuestionItem(
  overrides: Partial<ItemOf<"user_question">> = {},
): ItemOf<"user_question"> {
  return {
    id: "q-item-1",
    kind: "user_question",
    status: "in_progress",
    requestId: "req-q-1",
    mcpServer: "deploy",
    questions: [
      {
        id: "q0",
        header: "Deploy",
        question: "계속 진행할까요?",
        options: [
          { id: "yes", label: "진행" },
          { id: "no", label: "중지" },
        ],
        multiSelect: false,
        allowFreeText: true,
      },
    ],
    ...overrides,
  };
}

function makeSessionSnapshot(
  sessionId: string,
  threadId: string,
  items: Item[],
  session = makeSession({
    id: sessionId,
    role: "agent",
    status: "waiting",
    provider: "codex",
    purpose: "Check first verification",
    workKey: `issue:${sessionId}`,
    rootThreadId: threadId,
  }),
): SessionSnapshot {
  const ts = "2026-12-29T06:00:00.000Z";
  return {
    session,
    seq: items.length,
    earlierTurns: 0,
    threads: [
      {
        id: threadId,
        sessionId,
        parentThreadId: null,
        parentItemId: null,
        title: null,
        agentType: null,
        createdAt: ts,
      },
    ],
    turns: [
      {
        id: "t-1",
        threadId,
        sessionId,
        status: items.some((it) => it.status === "in_progress") ? "running" : "completed",
        kind: "work",
        startedAt: ts,
        completedAt: null,
        error: null,
      },
    ],
    items: items.map((item, position) => ({
      sessionId,
      threadId,
      turnId: "t-1",
      position,
      createdAt: ts,
      updatedAt: ts,
      item,
    })),
  };
}

function stubViewportObservers() {
  const origRO = globalThis.ResizeObserver;
  const rect = {
    x: 0,
    y: 0,
    top: 0,
    left: 0,
    right: 390,
    bottom: 844,
    width: 390,
    height: 844,
    toJSON: () => ({}),
  } as DOMRect;
  const rectSpy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue(rect);
  const clientHeightSpy = vi
    .spyOn(HTMLElement.prototype, "clientHeight", "get")
    .mockReturnValue(844);
  globalThis.ResizeObserver = class {
    constructor(private readonly cb: ResizeObserverCallback) {}
    observe(target: Element) {
      this.cb(
        [{ target, contentRect: rect } as ResizeObserverEntry],
        this as unknown as ResizeObserver,
      );
    }
    unobserve() {}
    disconnect() {}
  };
  return () => {
    globalThis.ResizeObserver = origRO;
    rectSpy.mockRestore();
    clientHeightSpy.mockRestore();
  };
}

afterEach(() => {
  cleanup();
  resetQuestionOutcomeStoreForTests();
  useConnectionStore.setState({ viewOnly: false, disconnected: false });
  useLayoutStore.setState({ childThread: null });
  useTranscriptsStore.setState({ byId: {} });
  vi.restoreAllMocks();
});

describe("question uncertain outcome helpers", () => {
  it("classifies uncertain vs definite question response errors", () => {
    expect(
      isUncertainQuestionOutcomeError(new ApiRequestError(0, "network", "Can't reach server")),
    ).toBe(true);
    expect(isUncertainQuestionOutcomeError(new ApiRequestError(408, "http_error", "timeout"))).toBe(
      true,
    );
    expect(
      isUncertainQuestionOutcomeError(new ApiRequestError(502, "http_error", "bad gateway")),
    ).toBe(true);
    expect(
      isUncertainQuestionOutcomeError(new ApiRequestError(503, "http_error", "unavailable")),
    ).toBe(true);
    expect(
      isUncertainQuestionOutcomeError(new ApiRequestError(504, "http_error", "gateway timeout")),
    ).toBe(true);
    expect(
      isUncertainQuestionOutcomeError(
        new ApiRequestError(200, "af_timeout", "timed out", { timedOut: true }),
      ),
    ).toBe(true);
    expect(isUncertainQuestionOutcomeError(new SyntaxError("Unexpected end of JSON input"))).toBe(
      true,
    );

    expect(isUncertainQuestionOutcomeError(new ApiRequestError(0, "offline", "offline"))).toBe(
      false,
    );
    expect(
      isUncertainQuestionOutcomeError(new ApiRequestError(400, "invalid_request", "bad input")),
    ).toBe(false);
    expect(
      isUncertainQuestionOutcomeError(new ApiRequestError(403, "readonly_forbidden", "readonly")),
    ).toBe(false);
    expect(
      isUncertainQuestionOutcomeError(
        new ApiRequestError(409, "request_already_settled", "settled"),
      ),
    ).toBe(false);
    expect(
      isUncertainQuestionOutcomeError(new ApiRequestError(409, "turn_not_active", "inactive")),
    ).toBe(false);
  });

  it("finds user_question items and express replies from snapshot pools", () => {
    const q = makeQuestionItem();
    const snap = makeSessionSnapshot("s1", "th-1", [q]);
    expect(findUserQuestionInSnapshots([snap], "q-item-1", "req-q-1")?.id).toBe("q-item-1");

    const parsed = parseA2UiExpressQuestionCard(EXPRESS_CARD);
    expect(parsed).not.toBeNull();
    if (!parsed) throw new Error("Expected parsed Express card");
    const openSnap = makeSessionSnapshot("s1", "th-1", [
      {
        id: "a-1",
        kind: "assistant_message",
        status: "completed",
        text: "배포할까요?",
        genuiBlocks: [
          {
            blockId: "b-1",
            fenceIndex: 0,
            block: { kind: "choice_list", title: "배포 확인", options: [] },
            a2ui: EXPRESS_CARD as unknown as AssistantGenuiBlock["a2ui"],
          },
        ],
      },
    ]);
    expect(evaluateExpressReplyInSnapshots([openSnap], "a-1", parsed)).toBe("open");

    const cardEntry = openSnap.items[0];
    if (!cardEntry) throw new Error("Expected card item");
    const settledSnap = makeSessionSnapshot("s1", "th-1", [
      cardEntry.item,
      {
        id: "u-1",
        kind: "user_message",
        status: "completed",
        input: { text: "배포 확인\n어떻게 진행할까요?: 배포 진행", attachments: [] },
      },
    ]);
    expect(evaluateExpressReplyInSnapshots([settledSnap], "a-1", parsed)).toBe("settled");
    expect(evaluateExpressReplyInSnapshots([settledSnap], "missing-id", parsed)).toBe("missing");
  });
});

describe("QuestionCard uncertain outcome check-first flow", () => {
  it("hides mutation controls, handles loading/error/open states, preserves answer, and settles without resending", async () => {
    const item = makeQuestionItem();
    const client = createMockClient();
    const respond = vi
      .spyOn(client, "respond")
      .mockRejectedValueOnce(new ApiRequestError(0, "network", "Connection dropped"));

    const getSessionSnapshot = vi.spyOn(client, "getSessionSnapshot");
    const checkGate = Promise.withResolvers<SessionSnapshot>();
    getSessionSnapshot.mockImplementationOnce(() => checkGate.promise);

    renderWithClient(<QuestionCard item={item} sessionId="s-card" />, client);

    const input = screen.getByTestId("question-dock-input") as HTMLTextAreaElement;
    fireEvent.change(input, { target: { value: "배포 메모 유지" } });
    fireEvent.click(screen.getByTestId("question-dock-submit"));

    await waitFor(() => {
      expect(screen.getAllByTestId("nara-ask-check-first")).toHaveLength(1);
    });
    expect(screen.queryByTestId("question-dock-submit")).toBeNull();
    expect(screen.queryByTestId("question-dock-cancel")).toBeNull();
    expect(screen.getByTestId("nara-question-card").getAttribute("data-unknown")).toBe("true");
    expect(screen.getByTestId("question-dock-outcome-notice").textContent).toBe(
      QUESTION_UNKNOWN_OUTCOME_NOTICE,
    );
    expect(input.value).toBe("배포 메모 유지");
    expect(input.disabled).toBe(true);
    expect((screen.getByTestId("question-dock-option-0") as HTMLButtonElement).disabled).toBe(true);
    expect(respond).toHaveBeenCalledTimes(1);

    fireEvent.keyDown(input, { key: "Enter" });
    expect(respond).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId("nara-ask-check-first"));
    await waitFor(() => {
      expect(screen.getByTestId("nara-question-card").getAttribute("data-state")).toBe("loading");
    });
    expect((screen.getByTestId("nara-ask-check-first") as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId("nara-ask-check-first").textContent).toBe("확인 중…");
    expect(screen.getByTestId("question-dock-outcome-notice").textContent).toBe(
      QUESTION_CHECKING_NOTICE,
    );

    await act(async () => {
      checkGate.reject(new ApiRequestError(503, "http_error", "Still unreachable"));
    });
    await waitFor(() => {
      expect(screen.getByTestId("nara-question-card").getAttribute("data-state")).toBe("failed");
    });
    expect(screen.getByTestId("question-dock-outcome-notice").getAttribute("role")).toBe("alert");
    expect(screen.getByTestId("question-dock-outcome-notice").textContent).toContain(
      QUESTION_CHECK_FAILED_NOTICE,
    );
    expect(screen.queryByTestId("question-dock-submit")).toBeNull();
    expect(respond).toHaveBeenCalledTimes(1);

    getSessionSnapshot.mockResolvedValueOnce(makeSessionSnapshot("s-card", "th-card", [item]));
    fireEvent.click(screen.getByTestId("nara-ask-check-first"));
    await waitFor(() => {
      expect(screen.getByTestId("question-dock-submit")).toBeTruthy();
    });
    expect(screen.getByTestId("question-dock-cancel")).toBeTruthy();
    expect(screen.queryByTestId("nara-ask-check-first")).toBeNull();
    expect(screen.getByTestId("question-dock-outcome-notice").textContent).toBe(
      QUESTION_STILL_OPEN_NOTICE,
    );
    expect(input.value).toBe("배포 메모 유지");
    expect(respond).toHaveBeenCalledTimes(1);

    respond.mockRejectedValueOnce(new ApiRequestError(504, "http_error", "Gateway timeout"));
    fireEvent.click(screen.getByTestId("question-dock-submit"));
    await waitFor(() => {
      expect(screen.getByTestId("nara-ask-check-first")).toBeTruthy();
    });
    expect(respond).toHaveBeenCalledTimes(2);

    getSessionSnapshot.mockResolvedValueOnce(
      makeSessionSnapshot("s-card", "th-card", [
        makeQuestionItem({ status: "completed", answers: { q0: ["yes"] } }),
      ]),
    );
    fireEvent.click(screen.getByTestId("nara-ask-check-first"));
    await waitFor(() => {
      expect(screen.getByTestId("answered-question-card")).toBeTruthy();
    });
    expect(screen.getByTestId("answered-question-card").textContent).toContain("진행");
    expect(respond).toHaveBeenCalledTimes(2);
  });

  it("does not enter unknownOutcome on definite 400 rejection", async () => {
    const item = makeQuestionItem();
    const client = createMockClient();
    vi.spyOn(client, "respond").mockRejectedValueOnce(
      new ApiRequestError(400, "invalid_request", "Bad answer format"),
    );

    renderWithClient(<QuestionCard item={item} sessionId="s-card-400" />, client);
    fireEvent.click(screen.getByTestId("question-dock-option-0"));
    fireEvent.click(screen.getByTestId("question-dock-submit"));

    await waitFor(() => {
      expect(screen.getByRole("alert").textContent).toContain("Bad answer format");
    });
    expect(screen.queryByTestId("nara-ask-check-first")).toBeNull();
    expect(screen.getByTestId("question-dock-submit")).toBeTruthy();
  });

  it("resets submit success lock across requestId changes and ignores stale check errors", async () => {
    const first = makeQuestionItem({ id: "q-1", requestId: "req-1" });
    const second = makeQuestionItem({ id: "q-2", requestId: "req-2" });
    const third = makeQuestionItem({ id: "q-3", requestId: "req-3" });
    const client = createMockClient();
    const respond = vi.spyOn(client, "respond").mockResolvedValueOnce(undefined);
    let setCurrentItem: (next: ItemOf<"user_question">) => void = () => {};
    function Harness() {
      const [current, setCurrent] = useState(first);
      setCurrentItem = setCurrent;
      return <QuestionCard item={current} sessionId="s-reuse" />;
    }
    renderWithClient(<Harness />, client);

    fireEvent.click(screen.getByTestId("question-dock-option-0"));
    fireEvent.click(screen.getByTestId("question-dock-submit"));
    await waitFor(() => {
      expect(respond).toHaveBeenCalledTimes(1);
    });

    act(() => setCurrentItem(second));
    const submitSecond = screen.getByTestId("question-dock-submit") as HTMLButtonElement;
    fireEvent.click(screen.getByTestId("question-dock-option-0"));
    expect(submitSecond.disabled).toBe(false);

    respond.mockRejectedValueOnce(new ApiRequestError(0, "network", "Drop 2"));
    fireEvent.click(submitSecond);
    await waitFor(() => {
      expect(screen.getByTestId("nara-ask-check-first")).toBeTruthy();
    });

    const gateSecond = Promise.withResolvers<SessionSnapshot>();
    const getSnap = vi
      .spyOn(client, "getSessionSnapshot")
      .mockImplementationOnce(() => gateSecond.promise);
    fireEvent.click(screen.getByTestId("nara-ask-check-first"));
    await waitFor(() => {
      expect(getSnap).toHaveBeenCalledTimes(1);
    });

    act(() => setCurrentItem(third));
    expect(screen.getByTestId("question-dock-submit")).toBeTruthy();
    expect(screen.queryByTestId("nara-ask-check-first")).toBeNull();

    await act(async () => {
      gateSecond.reject(new ApiRequestError(503, "http_error", "Late error for req-2"));
    });
    expect(screen.getByTestId("question-dock-submit")).toBeTruthy();
    expect(screen.queryByTestId("nara-ask-check-first")).toBeNull();
    expect(screen.queryByTestId("question-dock-closed")).toBeNull();
  });

  it("falls back to targeted item snapshot lookup when active cache misses an off-window question", async () => {
    const targetItem = makeQuestionItem({ id: "q-old", requestId: "req-old" });
    const activeOnlySnap = makeSessionSnapshot("s-window", "th-w", []);
    const targetedSnap = makeSessionSnapshot("s-window", "th-w", [targetItem]);
    const client = createMockClient();
    const getSnap = vi.spyOn(client, "getSessionSnapshot").mockResolvedValueOnce(targetedSnap);

    useTranscriptsStore.getState().load(activeOnlySnap);
    const { queryClient } = renderWithClient(<div />, client);
    queryClient.setQueryData(["session", "s-window", 20, null], activeOnlySnap);
    const obs = new QueryObserver(queryClient, {
      queryKey: ["session", "s-window", 20, null],
      queryFn: async () => activeOnlySnap,
      staleTime: Number.POSITIVE_INFINITY,
    });
    const unsubscribe = obs.subscribe(() => {});
    try {
      const res = await recheckRespondQuestionOutcome({
        client,
        queryClient,
        sessionId: "s-window",
        itemId: "q-old",
        requestId: "req-old",
        lang: "ko",
      });
      expect(res.kind).toBe("open");
      expect(getSnap).toHaveBeenCalledWith("s-window", {
        turns: 20,
        countEarlier: false,
        item: "q-old",
      });
      expect(useTranscriptsStore.getState().byId["s-window"]?.items["q-old"]).toBeTruthy();
    } finally {
      unsubscribe();
    }

    const cardItem: Item = {
      id: "a-old-express",
      kind: "assistant_message",
      status: "completed",
      text: "이전 턴 질문",
      genuiBlocks: [
        {
          blockId: "b-old",
          fenceIndex: 0,
          block: { kind: "choice_list", title: "배포 확인", options: [] },
          a2ui: EXPRESS_CARD as unknown as AssistantGenuiBlock["a2ui"],
        },
      ],
    };
    const activeWithReply = makeSessionSnapshot("s-exp-win", "th-ew", [
      {
        id: "u-late-reply",
        kind: "user_message",
        status: "completed",
        input: { text: "배포 확인\n어떻게 진행할까요?: 배포 진행", attachments: [] },
      },
    ]);
    const targetedExpress = {
      ...makeSessionSnapshot("s-exp-win", "th-ew", []),
      focused: {
        threads: activeWithReply.threads,
        turns: activeWithReply.turns,
        items: [
          {
            sessionId: "s-exp-win",
            threadId: "th-ew",
            turnId: "t-1",
            position: 0,
            createdAt: "2026-12-29T05:00:00.000Z",
            updatedAt: "2026-12-29T05:00:00.000Z",
            item: cardItem,
          },
        ],
      },
    };
    const activeFocusedOnOldTurn = {
      ...makeSessionSnapshot("s-exp-win", "th-ew", []),
      focused: {
        threads: activeWithReply.threads,
        turns: activeWithReply.turns,
        items: [
          {
            sessionId: "s-exp-win",
            threadId: "th-ew",
            turnId: "t-0",
            position: 0,
            createdAt: "2026-12-29T04:00:00.000Z",
            updatedAt: "2026-12-29T04:00:00.000Z",
            item: {
              id: "u-older-duplicate",
              kind: "user_message" as const,
              status: "completed" as const,
              input: { text: "배포 확인\n어떻게 진행할까요?: 배포 진행", attachments: [] },
            },
          },
        ],
      },
    };
    const targetedStillOpen = {
      ...makeSessionSnapshot("s-exp-win", "th-ew", []),
      focused: {
        threads: activeWithReply.threads,
        turns: activeWithReply.turns,
        items: [
          {
            sessionId: "s-exp-win",
            threadId: "th-ew",
            turnId: "t-1",
            position: 0,
            createdAt: "2026-12-29T05:00:00.000Z",
            updatedAt: "2026-12-29T05:00:00.000Z",
            item: cardItem,
          },
        ],
      },
    };
    getSnap.mockResolvedValueOnce(targetedStillOpen);
    queryClient.setQueryData(["session", "s-exp-win", 20, null], activeFocusedOnOldTurn);
    const oldFocusObs = new QueryObserver(queryClient, {
      queryKey: ["session", "s-exp-win", 20, null],
      queryFn: async () => activeFocusedOnOldTurn,
      staleTime: Number.POSITIVE_INFINITY,
    });
    const unsubOldFocus = oldFocusObs.subscribe(() => {});
    try {
      const parsed = parseA2UiExpressQuestionCard(EXPRESS_CARD);
      if (!parsed) throw new Error("Expected parsed Express card");
      const openRes = await recheckExpressQuestionOutcome({
        client,
        queryClient,
        sessionId: "s-exp-win",
        messageId: "a-old-express",
        payload: parsed,
        lang: "ko",
      });
      expect(openRes.kind).toBe("open");
    } finally {
      unsubOldFocus();
    }

    getSnap.mockResolvedValueOnce(targetedExpress);
    queryClient.setQueryData(["session", "s-exp-win", 20, null], activeWithReply);
    const expObs = new QueryObserver(queryClient, {
      queryKey: ["session", "s-exp-win", 20, null],
      queryFn: async () => activeWithReply,
      staleTime: Number.POSITIVE_INFINITY,
    });
    const unsubExp = expObs.subscribe(() => {});
    try {
      const parsed = parseA2UiExpressQuestionCard(EXPRESS_CARD);
      if (!parsed) throw new Error("Expected parsed Express card");
      const expressRes = await recheckExpressQuestionOutcome({
        client,
        queryClient,
        sessionId: "s-exp-win",
        messageId: "a-old-express",
        payload: parsed,
        lang: "ko",
      });
      expect(expressRes.kind).toBe("settled");
    } finally {
      unsubExp();
    }
  });
});

describe("ThreadView docked question uncertain outcome check-first flow", () => {
  it("preserves uncertain outcome when navigating away to another session and back", async () => {
    const restoreObservers = stubViewportObservers();
    try {
      const baseClient = createMockClient();
      const baseSnap = await baseClient.getSnapshot();
      const sA = makeSession({
        id: "s-nav-a",
        projectId: baseSnap.projects[0]?.id ?? "p-storefront",
        role: "agent",
        status: "waiting",
        provider: "codex",
        purpose: "Session A uncertain",
        workKey: "issue:s-nav-a",
        rootThreadId: "th-nav-a",
      });
      const sB = makeSession({
        id: "s-nav-b",
        projectId: baseSnap.projects[0]?.id ?? "p-storefront",
        role: "agent",
        status: "waiting",
        provider: "codex",
        purpose: "Session B clean",
        workKey: "issue:s-nav-b",
        rootThreadId: "th-nav-b",
      });
      const qA = makeQuestionItem({ id: "qa", requestId: "req-nav-a" });
      const qB = makeQuestionItem({ id: "qb", requestId: "req-nav-b" });
      const snapA = makeSessionSnapshot("s-nav-a", "th-nav-a", [qA], sA);
      const snapB = makeSessionSnapshot("s-nav-b", "th-nav-b", [qB], sB);
      let failAReads = false;

      const client = {
        ...baseClient,
        getSnapshot: async (): Promise<Snapshot> => ({
          ...baseSnap,
          sessions: [sA, sB, ...baseSnap.sessions],
        }),
        getSessionSnapshot: vi.fn(async (sid: string) => {
          if (sid === "s-nav-a") {
            if (failAReads) throw new ApiRequestError(0, "network", "Still down");
            return snapA;
          }
          return snapB;
        }),
        respond: vi.fn(async () => {
          failAReads = true;
          throw new ApiRequestError(0, "network", "Drop A");
        }),
      };

      let setSid: (next: string) => void = () => {};
      function NavHarness() {
        const [sid, setSessionId] = useState("s-nav-a");
        setSid = setSessionId;
        return <ThreadView key={sid} sessionId={sid} />;
      }
      renderWithClient(<NavHarness />, client);
      await waitFor(() => {
        expect(screen.getByTestId("nara-question-dock")).toBeTruthy();
      });
      fireEvent.click(screen.getByTestId("question-dock-option-0"));
      fireEvent.click(screen.getByTestId("question-dock-submit"));
      await waitFor(() => {
        expect(screen.getByTestId("nara-ask-check-first")).toBeTruthy();
      });

      act(() => setSid("s-nav-b"));
      await waitFor(() => {
        expect(screen.getByTestId("question-dock-submit")).toBeTruthy();
      });
      expect(screen.queryByTestId("nara-ask-check-first")).toBeNull();

      act(() => setSid("s-nav-a"));
      await waitFor(() => {
        expect(screen.getByTestId("nara-ask-check-first")).toBeTruthy();
      });
      expect(screen.queryByTestId("question-dock-submit")).toBeNull();
    } finally {
      restoreObservers();
    }
  });

  it("keeps slow POST pending lock across keyed remount and blocks duplicate submit", async () => {
    const restoreObservers = stubViewportObservers();
    try {
      const baseClient = createMockClient();
      const baseSnap = await baseClient.getSnapshot();
      const sA = makeSession({
        id: "s-slow-a",
        projectId: baseSnap.projects[0]?.id ?? "p-storefront",
        role: "agent",
        status: "waiting",
        provider: "codex",
        purpose: "Slow POST A",
        workKey: "issue:s-slow-a",
        rootThreadId: "th-slow-a",
      });
      const sB = makeSession({
        id: "s-slow-b",
        projectId: baseSnap.projects[0]?.id ?? "p-storefront",
        role: "agent",
        status: "waiting",
        provider: "codex",
        purpose: "Other B",
        workKey: "issue:s-slow-b",
        rootThreadId: "th-slow-b",
      });
      const snapA = makeSessionSnapshot(
        "s-slow-a",
        "th-slow-a",
        [makeQuestionItem({ id: "q-slow-a", requestId: "req-slow-a" })],
        sA,
      );
      const snapB = makeSessionSnapshot(
        "s-slow-b",
        "th-slow-b",
        [makeQuestionItem({ id: "q-slow-b", requestId: "req-slow-b" })],
        sB,
      );
      const postGate = Promise.withResolvers<void>();
      const client = {
        ...baseClient,
        getSnapshot: async (): Promise<Snapshot> => ({
          ...baseSnap,
          sessions: [sA, sB, ...baseSnap.sessions],
        }),
        getSessionSnapshot: vi.fn(async (sid: string) => (sid === "s-slow-a" ? snapA : snapB)),
        respond: vi.fn(() => postGate.promise),
      };

      let setSid: (next: string) => void = () => {};
      function KeyedHarness() {
        const [sid, setSessionId] = useState("s-slow-a");
        setSid = setSessionId;
        return <ThreadView key={sid} sessionId={sid} />;
      }
      renderWithClient(<KeyedHarness />, client);
      await waitFor(() => {
        expect(screen.getByTestId("question-dock-submit")).toBeTruthy();
      });
      fireEvent.click(screen.getByTestId("question-dock-option-0"));
      fireEvent.click(screen.getByTestId("question-dock-submit"));
      await waitFor(() => {
        expect(client.respond).toHaveBeenCalledTimes(1);
      });

      act(() => setSid("s-slow-b"));
      await waitFor(() => {
        expect(screen.getByTestId("question-dock-submit")).toBeTruthy();
      });

      act(() => setSid("s-slow-a"));
      await waitFor(() => {
        expect(screen.getByTestId("nara-question-card").getAttribute("data-state")).toBe("sending");
      });
      const submitAgain = screen.getByTestId("question-dock-submit") as HTMLButtonElement;
      expect(submitAgain.disabled).toBe(true);
      fireEvent.click(submitAgain);
      expect(client.respond).toHaveBeenCalledTimes(1);

      await act(async () => {
        postGate.resolve();
      });
    } finally {
      restoreObservers();
    }
  });

  it("reuses the same clientMessageId for Express retry after open check-first and keyed remount", async () => {
    const restoreObservers = stubViewportObservers();
    try {
      const baseClient = createMockClient();
      const baseSnap = await baseClient.getSnapshot();
      const sessionId = "s-exp-retry";
      const threadId = "th-exp-retry";
      const otherId = "s-exp-other";
      const sA = makeSession({
        id: sessionId,
        projectId: baseSnap.projects[0]?.id ?? "p-storefront",
        role: "agent",
        status: "idle",
        provider: "codex",
        purpose: "Express retry idempotency",
        workKey: "issue:s-exp-retry",
        rootThreadId: threadId,
      });
      const sB = makeSession({
        id: otherId,
        projectId: baseSnap.projects[0]?.id ?? "p-storefront",
        role: "agent",
        status: "idle",
        provider: "codex",
        purpose: "Other session",
        workKey: "issue:s-exp-other",
        rootThreadId: "th-exp-other",
      });
      const cardItem: Item = {
        id: "a-exp-retry",
        kind: "assistant_message",
        status: "completed",
        text: "배포할까요?",
        genuiBlocks: [
          {
            blockId: "b-exp-retry",
            fenceIndex: 0,
            block: { kind: "choice_list", title: "배포 확인", options: [] },
            a2ui: EXPRESS_CARD as unknown as AssistantGenuiBlock["a2ui"],
          },
        ],
      };
      const snapA = makeSessionSnapshot(sessionId, threadId, [cardItem], sA);
      const snapB = makeSessionSnapshot(otherId, "th-exp-other", [], sB);
      let failReads = false;
      const sentIds: string[] = [];

      const client = {
        ...baseClient,
        getSnapshot: async (): Promise<Snapshot> => ({
          ...baseSnap,
          sessions: [sA, sB, ...baseSnap.sessions],
        }),
        getSessionSnapshot: vi.fn(async (sid: string) => {
          if (sid === otherId) return snapB;
          if (failReads) throw new ApiRequestError(504, "http_error", "Transient drop");
          return snapA;
        }),
        sendMessage: vi.fn(
          async (
            _sid: string,
            _input: unknown,
            _mode: unknown,
            opts?: { clientMessageId?: string },
          ) => {
            if (opts?.clientMessageId) sentIds.push(opts.clientMessageId);
            if (sentIds.length === 1) {
              failReads = true;
              throw new ApiRequestError(504, "http_error", "Gateway timeout");
            }
            return { messageId: "m-ok", turnId: "t-ok" } as never;
          },
        ),
      };

      let setSid: (next: string) => void = () => {};
      function KeyedHarness() {
        const [sid, setSessionId] = useState(sessionId);
        setSid = setSessionId;
        return <ThreadView key={sid} sessionId={sid} />;
      }
      renderWithClient(<KeyedHarness />, client);
      await waitFor(() => {
        expect(screen.getByTestId("question-dock-submit")).toBeTruthy();
      });
      fireEvent.click(screen.getByTestId("question-dock-option-0"));
      fireEvent.click(screen.getByTestId("question-dock-submit"));
      await waitFor(() => {
        expect(screen.getByTestId("nara-ask-check-first")).toBeTruthy();
      });

      act(() => setSid(otherId));
      await waitFor(() => {
        expect(screen.queryByTestId("nara-question-dock")).toBeNull();
      });
      act(() => setSid(sessionId));
      await waitFor(() => {
        expect(screen.getByTestId("nara-ask-check-first")).toBeTruthy();
      });

      failReads = false;
      fireEvent.click(screen.getByTestId("nara-ask-check-first"));
      await waitFor(() => {
        expect(screen.getByTestId("question-dock-submit")).toBeTruthy();
      });
      expect(screen.getByTestId("question-dock-outcome-notice").textContent).toBe(
        QUESTION_STILL_OPEN_NOTICE,
      );

      fireEvent.click(screen.getByTestId("question-dock-option-0"));
      fireEvent.click(screen.getByTestId("question-dock-submit"));
      await waitFor(() => {
        expect(client.sendMessage).toHaveBeenCalledTimes(2);
      });
      expect(sentIds).toHaveLength(2);
      expect(sentIds[1]).toBe(sentIds[0]);
    } finally {
      restoreObservers();
    }
  });
  it("requeries real docked /respond question at 390px phone viewport without resending mutation", async () => {
    const restoreObservers = stubViewportObservers();
    try {
      const baseClient = createMockClient();
      const baseSnap = await baseClient.getSnapshot();
      const sessionId = "s-thread-respond-uncertain";
      const threadId = `th-${sessionId}`;
      const session = makeSession({
        id: sessionId,
        projectId: baseSnap.projects[0]?.id ?? "p-storefront",
        role: "agent",
        status: "waiting",
        provider: "codex",
        purpose: "Docked respond uncertain check-first",
        workKey: `issue:${sessionId}`,
        rootThreadId: threadId,
      });
      const openItem = makeQuestionItem();
      const settledItem = makeQuestionItem({ status: "completed", answers: { q0: ["yes"] } });
      let currentSnapshot = makeSessionSnapshot(sessionId, threadId, [openItem], session);
      let failSnapshotReads = false;

      const client = {
        ...baseClient,
        getSnapshot: async (): Promise<Snapshot> => ({
          ...baseSnap,
          sessions: [session, ...baseSnap.sessions],
        }),
        getSessionSnapshot: vi.fn(async () => {
          if (failSnapshotReads) {
            throw new ApiRequestError(0, "network", "Still unreachable");
          }
          return currentSnapshot;
        }),
        respond: vi.fn(async () => {
          currentSnapshot = makeSessionSnapshot(sessionId, threadId, [settledItem], {
            ...session,
            status: "running",
          });
          failSnapshotReads = true;
          throw new ApiRequestError(0, "network", "Response lost");
        }),
      };

      renderWithClient(<ThreadView sessionId={sessionId} />, client);

      await waitFor(() => {
        expect(screen.getByTestId("nara-question-dock")).toBeTruthy();
      });
      fireEvent.click(screen.getByTestId("question-dock-option-0"));
      fireEvent.click(screen.getByTestId("question-dock-submit"));

      await waitFor(() => {
        expect(screen.getAllByTestId("nara-ask-check-first")).toHaveLength(1);
      });
      expect(screen.queryByTestId("question-dock-submit")).toBeNull();
      expect(screen.queryByTestId("question-dock-cancel")).toBeNull();
      expect(screen.queryByTestId("question-dock-stop")).toBeNull();
      expect(client.respond).toHaveBeenCalledTimes(1);

      failSnapshotReads = false;
      const callsBeforeCheck = client.getSessionSnapshot.mock.calls.length;
      fireEvent.click(screen.getByTestId("nara-ask-check-first"));

      await waitFor(() => {
        expect(screen.queryByTestId("nara-question-dock")).toBeNull();
      });
      expect(screen.getByTestId("answered-question-card").textContent).toContain("진행");
      expect(client.getSessionSnapshot.mock.calls.length).toBeGreaterThan(callsBeforeCheck);
      expect(client.respond).toHaveBeenCalledTimes(1);
    } finally {
      restoreObservers();
    }
  });

  it("requeries docked A2UI Express question after uncertain sendMessage failure without resending", async () => {
    const restoreObservers = stubViewportObservers();
    try {
      const baseClient = createMockClient();
      const baseSnap = await baseClient.getSnapshot();
      const sessionId = "s-thread-express-uncertain";
      const threadId = `th-${sessionId}`;
      const session = makeSession({
        id: sessionId,
        projectId: baseSnap.projects[0]?.id ?? "p-storefront",
        role: "agent",
        status: "idle",
        provider: "codex",
        purpose: "Docked express uncertain check-first",
        workKey: `issue:${sessionId}`,
        rootThreadId: threadId,
      });
      const cardItem: Item = {
        id: "a-express-1",
        kind: "assistant_message",
        status: "completed",
        text: "배포할까요?",
        genuiBlocks: [
          {
            blockId: "b-express-1",
            fenceIndex: 0,
            block: { kind: "choice_list", title: "배포 확인", options: [] },
            a2ui: EXPRESS_CARD as unknown as AssistantGenuiBlock["a2ui"],
          },
        ],
      };
      let currentSnapshot = makeSessionSnapshot(sessionId, threadId, [cardItem], session);
      let failSnapshotReads = false;

      const client = {
        ...baseClient,
        getSnapshot: async (): Promise<Snapshot> => ({
          ...baseSnap,
          sessions: [session, ...baseSnap.sessions],
        }),
        getSessionSnapshot: vi.fn(async () => {
          if (failSnapshotReads) {
            throw new ApiRequestError(504, "http_error", "Still timing out");
          }
          return currentSnapshot;
        }),
        sendMessage: vi.fn(async () => {
          currentSnapshot = makeSessionSnapshot(
            sessionId,
            threadId,
            [
              cardItem,
              {
                id: "u-express-reply",
                kind: "user_message",
                status: "completed",
                input: { text: "배포 확인\n어떻게 진행할까요?: 배포 진행", attachments: [] },
              },
            ],
            { ...session, status: "running" },
          );
          failSnapshotReads = true;
          throw new ApiRequestError(504, "http_error", "Gateway timeout");
        }),
      };

      renderWithClient(<ThreadView sessionId={sessionId} />, client);

      await waitFor(() => {
        expect(screen.getByTestId("nara-question-dock")).toBeTruthy();
      });
      expect(screen.getByTestId("nara-question-dock").getAttribute("data-question-via")).toBe(
        "messages",
      );
      fireEvent.click(screen.getByTestId("question-dock-option-0"));
      fireEvent.click(screen.getByTestId("question-dock-submit"));

      await waitFor(() => {
        expect(screen.getAllByTestId("nara-ask-check-first")).toHaveLength(1);
      });
      expect(screen.queryByTestId("question-dock-submit")).toBeNull();
      expect(client.sendMessage).toHaveBeenCalledTimes(1);

      failSnapshotReads = false;
      fireEvent.click(screen.getByTestId("nara-ask-check-first"));

      await waitFor(() => {
        expect(screen.queryByTestId("nara-question-dock")).toBeNull();
      });
      expect(client.sendMessage).toHaveBeenCalledTimes(1);
    } finally {
      restoreObservers();
    }
  });
});
