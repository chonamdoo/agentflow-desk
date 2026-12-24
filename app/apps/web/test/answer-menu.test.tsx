import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { AssistantMessageItem, type Session } from "@codeden/contracts";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SessionComposer } from "@/components/composer/composer";
import { quoteAnswer } from "@/components/thread/answer-menu";
import { AssistantMessage } from "@/components/thread/messages";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { platform } from "@/lib/platform";
import { activeSessions } from "@/lib/session-filter";
import type { TranscriptState } from "@/lib/transcript/reducer";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useLayoutStore } from "@/stores/layout";
import { useLocaleStore } from "@/stores/locale";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

const transcript = (sessionId: string, turnIds: string[]): TranscriptState => ({
  sessionId,
  seq: 1,
  rootThreadId: "root",
  threads: {
    root: {
      id: "root",
      parentThreadId: null,
      parentItemId: null,
      title: null,
      agentType: null,
      turnIds,
      itemIds: [],
    },
  },
  turns: Object.fromEntries(
    turnIds.map((id) => [
      id,
      {
        id,
        threadId: "root",
        status: "completed",
        startedAt: "2026-12-23T00:00:00.000Z",
        completedAt: "2026-12-23T00:00:05.000Z",
        error: null,
      },
    ]),
  ),
  items: {},
  usage: null,
  title: null,
  model: null,
  earlierTurns: 0,
  hasMoreTurns: false,
});

async function setup(readOnly = true) {
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const session = snapshot.sessions.find(
    (s) => s.role === "agent" && s.projectId && !s.archivedAt && !s.forkedFrom,
  ) as Session;
  const client: CodeDenClient = {
    ...base,
    getSnapshot: async () => {
      const next = await base.getSnapshot();
      return {
        ...next,
        runner: {
          ...next.runner,
          providers: next.runner.providers.map((p) => ({
            ...p,
            capabilities: { ...p.capabilities, readOnly },
          })),
        },
      };
    },
  };
  useLayoutStore.setState({ activeRightSessionId: session.id });
  useTranscriptsStore.setState({ byId: { [session.id]: transcript(session.id, ["turn-1"]) } });
  return { client, session };
}

const answer = (session: Session, menuTurnId?: string) => (
  <AssistantMessage
    item={{ id: "a1", kind: "assistant_message", status: "completed", text: "첫 줄\n둘째 줄" }}
    streaming={false}
    sessionId={session.id}
    menuTurnId={menuTurnId}
  />
);
const openMenu = async (name: string) =>
  fireEvent.keyDown(await screen.findByRole("button", { name }), { key: "Enter" });
const item = (name: string | RegExp) => screen.findByRole("menuitem", { name });

beforeEach(() => {
  act(() => useLocaleStore.getState().setLanguage("ko"));
  useComposerStore.setState({ drafts: {}, pendingFocus: null });
  useLayoutStore.setState({ sideChat: null, rightTab: "diff", rightOpen: false });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("answer menu", () => {
  it("quotes the answer above what is already written, without sending it", async () => {
    const { client, session } = await setup();
    const send = vi.spyOn(client, "sendMessage");
    useComposerStore.getState().setText(session.id, "그럼 언제 끝나?");
    renderWithClient(answer(session, "turn-1"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    fireEvent.click(await item("이 답변으로 이어 묻기"));
    expect(getDraft(useComposerStore.getState(), session.id).text).toBe(
      "> 첫 줄\n> 둘째 줄\n\n그럼 언제 끝나?",
    );
    expect(send).not.toHaveBeenCalled();
    expect(quoteAnswer("가".repeat(5_000), "").length).toBeLessThan(2_010);
  });

  it("asks on the side from that answer and lists it with the other chats", async () => {
    const { client, session } = await setup();
    const start = vi.spyOn(client, "startSideChat");
    renderWithClient(answer(session, "turn-1"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    fireEvent.click(await item("하던 일은 두고 잠깐 물어보기"));
    await waitFor(() =>
      expect(useLayoutStore.getState().sideChat?.parentSessionId).toBe(session.id),
    );
    expect(start.mock.calls).toEqual([[session.id, { turnId: "turn-1" }]]);
    const opened = useLayoutStore.getState().sideChat?.sessionId as string;
    const listed = (await client.getSnapshot()).sessions;
    expect(listed.some((s) => s.id === opened)).toBe(true);
    expect(activeSessions(listed, session.projectId as string).map((s) => s.id)).toContain(opened);
  });

  it("opens the side chat that has no question yet instead of making another", async () => {
    const { client, session } = await setup();
    const { sessionId: unused } = await client.startSideChat(session.id, { turnId: "turn-1" });
    const start = vi.spyOn(client, "startSideChat");
    useTranscriptsStore.setState((state) => ({
      byId: { ...state.byId, [unused]: transcript(unused, []) },
    }));
    renderWithClient(answer(session, "turn-1"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    fireEvent.click(await item("하던 일은 두고 잠깐 물어보기"));
    await waitFor(() => expect(useLayoutStore.getState().sideChat?.sessionId).toBe(unused));
    expect(start).not.toHaveBeenCalled();
  });

  it("copies the chat ID and leaves the menu out of helper threads", async () => {
    const { client, session } = await setup();
    const write = vi.spyOn(platform, "writeClipboard").mockResolvedValue(true);
    const shown = renderWithClient(answer(session, "turn-1"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    fireEvent.click(await item("대화 번호"));
    await waitFor(() => expect(write).toHaveBeenCalledWith(session.id));
    shown.unmount();
    renderWithClient(answer(session), client, { withRouter: true });
    await screen.findByText(/첫 줄/);
    expect(screen.queryByRole("button", { name: "답변 더 보기" })).toBeNull();
  });
});

const decisionAnswer = () => {
  const fixture = JSON.parse(
    readFileSync(
      resolve(
        import.meta.dirname,
        "../../../../design/fixtures/decision-cards/core-a2ui/01-grounding-choice-list.json",
      ),
      "utf8",
    ),
  ) as { assistantText: string; expected: { genuiBlocks: Record<string, object>[] } };
  const [first] = fixture.expected.genuiBlocks;
  return AssistantMessageItem.parse({
    id: "a1",
    status: "completed",
    kind: "assistant_message",
    text: fixture.assistantText,
    genuiBlocks: [{ ...first, blockId: "a1:0", a2ui: { surfaceId: "a1:0", ...first?.a2ui } }],
  });
};

const slowSideChat = (client: CodeDenClient) => {
  const gate = Promise.withResolvers<void>();
  const create = client.startSideChat.bind(client);
  const start = vi.spyOn(client, "startSideChat").mockImplementation(async (id, input) => {
    await gate.promise;
    return create(id, input);
  });
  return { start, answer: () => gate.resolve() };
};

describe("answer menu while things are slow or old", () => {
  it("leaves the chat on screen alone when the side chat arrives late", async () => {
    const { client, session } = await setup();
    const { start, answer: arrive } = slowSideChat(client);
    renderWithClient(answer(session, "turn-1"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    fireEvent.click(await item("하던 일은 두고 잠깐 물어보기"));
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    act(() => useLayoutStore.getState().setActiveRightSessionId("another"));
    await act(async () => {
      arrive();
      await start.mock.results[0]?.value;
    });
    expect(useLayoutStore.getState().activeRightSessionId).toBe("another");
    expect(useLayoutStore.getState().sideChat).toBeNull();
  });

  it("stays put when an earlier side chat was opened large in the meantime", async () => {
    const { client, session } = await setup();
    const { start, answer: arrive } = slowSideChat(client);
    renderWithClient(answer(session, "turn-1"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    fireEvent.click(await item("하던 일은 두고 잠깐 물어보기"));
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    act(() => {
      window.history.pushState({}, "", "/sessions/earlier");
      useLayoutStore.setState({
        sideChat: { parentSessionId: session.id, sessionId: "earlier" },
        activeRightSessionId: "earlier",
      });
    });
    await act(async () => {
      arrive();
      await start.mock.results[0]?.value;
    });
    expect(useLayoutStore.getState().activeRightSessionId).toBe("earlier");
    window.history.pushState({}, "", "/");
  });

  it("keeps both doors shut until the first request answers", async () => {
    const { client, session } = await setup();
    const { start, answer: arrive } = slowSideChat(client);
    renderWithClient(answer(session, "turn-1"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    fireEvent.click(await item("하던 일은 두고 잠깐 물어보기"));
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    await openMenu("답변 더 보기");
    expect((await item("하던 일은 두고 잠깐 물어보기")).getAttribute("aria-disabled")).toBe("true");
    await act(async () => arrive());
  });

  it("does not quote into a composer that an earlier turn hides", async () => {
    const { client, session } = await setup();
    renderWithClient(answer(session, "turn-old"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    const quote = await item(/이 답변으로 이어 묻기/);
    expect(quote.getAttribute("aria-disabled")).toBe("true");
    expect(quote.textContent).toContain("최신 대화로 돌아가면 쓸 수 있어요.");
  });

  it("has nothing to quote when the answer is only a card", async () => {
    const { client, session } = await setup();
    const card = decisionAnswer();
    const fence = card.text.slice(card.text.indexOf("```a2ui"), card.text.lastIndexOf("```") + 3);
    renderWithClient(
      <AssistantMessage
        item={{ ...card, text: fence }}
        streaming={false}
        sessionId={session.id}
        menuTurnId="turn-1"
      />,
      client,
      { withRouter: true },
    );
    await openMenu("답변 더 보기");
    const quote = await item(/이 답변으로 이어 묻기/);
    expect(quote.getAttribute("aria-disabled")).toBe("true");
    expect(quote.textContent).toContain("인용할 글이 없어요.");
  });

  it.each([
    ["orchestrator", false],
    ["pm", false],
    ["agent", true],
  ] as const)("puts the side chat in the input tools of a %s chat: %s", async (role, listed) => {
    const { client, session } = await setup();
    const { queryClient } = renderWithClient(
      <SessionComposer session={{ ...session, role }} running={false} />,
      client,
      { withRouter: true },
    );
    await waitFor(() => {
      expect(queryClient.getQueryCache().getAll().length).toBeGreaterThan(0);
      expect(queryClient.isFetching()).toBe(0);
    });
    const plus = await screen.findByRole("button", { name: /^(입력 도구|파일 첨부)$/ });
    expect(plus.getAttribute("aria-label") === "입력 도구").toBe(listed);
  });

  it("quotes what is on screen, not the card source", async () => {
    const { client, session } = await setup();
    renderWithClient(
      <AssistantMessage
        item={decisionAnswer()}
        streaming={false}
        sessionId={session.id}
        menuTurnId="turn-1"
      />,
      client,
      { withRouter: true },
    );
    await openMenu("답변 더 보기");
    fireEvent.click(await item(/이 답변으로 이어 묻기/));
    const quoted = getDraft(useComposerStore.getState(), session.id).text;
    expect(quoted).toContain("> ");
    expect(quoted).not.toContain("a2ui");
  });
});

describe("past side chats in the answer menu", () => {
  async function asked(
    role: Session["role"],
    count: number,
    archived = 0,
    each: Partial<Session> = {},
  ) {
    const { client, session } = await setup();
    const { sessionId } = await client.startSideChat(session.id, { question: "마감일은?" });
    const first = (await client.getSnapshot()).sessions.find((s) => s.id === sessionId) as Session;
    const chats = Array.from({ length: count }, (_, i) => ({
      ...first,
      id: `side-${i}`,
      title: `물음 ${i}`,
      createdAt: new Date(Date.UTC(2026, 11, 23, 0, i)).toISOString(),
      archivedAt: i < archived ? "2026-12-23T01:00:00.000Z" : null,
      ...each,
    }));
    const shown: CodeDenClient = {
      ...client,
      getSnapshot: async () => {
        const next = await client.getSnapshot();
        const others = next.sessions.filter((s) => s.id !== sessionId);
        return {
          ...next,
          sessions: [...others.map((s) => (s.id === session.id ? { ...s, role } : s)), ...chats],
        };
      },
    };
    renderWithClient(answer(session, "turn-1"), shown, { withRouter: true });
    await openMenu("답변 더 보기");
    await item("이 답변");
    return { client: shown, session };
  }
  const listedChats = () => screen.queryAllByRole("menuitem", { name: /^물음 / });

  it.each(["pm", "orchestrator"] as const)(
    "shows the five newest of a %s chat under asking on the side, then all of them, and opens one",
    async (role) => {
      const { client, session } = await asked(role, 30);
      const start = vi.spyOn(client, "startSideChat");
      const heading = await screen.findByText("물어본 대화");
      const ask = await item("하던 일은 두고 잠깐 물어보기");
      expect(ask.compareDocumentPosition(heading)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
      expect(listedChats().map((row) => row.textContent?.slice(0, 5))).toEqual(
        [29, 28, 27, 26, 25].map((i) => `물음 ${i}`),
      );
      fireEvent.click(await item("모두 보기"));
      const rows = listedChats();
      expect(rows).toHaveLength(30);
      expect(rows[29]?.textContent).toContain("물음 0");
      expect(document.activeElement).toBe(rows[5]);
      expect(screen.queryByRole("menuitem", { name: "모두 보기" })).toBeNull();
      fireEvent.click(rows[26] as HTMLElement);
      expect(useLayoutStore.getState().sideChat).toEqual({
        parentSessionId: session.id,
        sessionId: "side-3",
      });
      expect(start).not.toHaveBeenCalled();
    },
  );

  it("shows five without a button to see more", async () => {
    await asked("pm", 5);
    await screen.findByText("물어본 대화");
    expect(listedChats()).toHaveLength(5);
    expect(screen.queryByRole("menuitem", { name: "모두 보기" })).toBeNull();
  });

  it("leaves out one that nothing was asked on", async () => {
    const at = "2026-12-23T00:00:00.000Z";
    const purpose = "Side chat: 결제 흐름 고치기";
    await asked("pm", 2, 0, { title: "Side chat", purpose, createdAt: at, updatedAt: at });
    expect(screen.queryByText("물어본 대화")).toBeNull();
  });

  it("leaves out an archived one", async () => {
    await asked("pm", 3, 1);
    await screen.findByText("물어본 대화");
    expect(listedChats()).toHaveLength(2);
    expect(screen.queryByRole("menuitem", { name: /^물음 0/ })).toBeNull();
  });

  it.each([
    ["pm", 0],
    ["agent", 3],
  ] as const)("adds no heading to a %s chat with %s side chats", async (role, count) => {
    await asked(role, count);
    expect(screen.queryByText("물어본 대화")).toBeNull();
    expect(listedChats()).toHaveLength(0);
  });
});

describe("asking on the side from the input tools", () => {
  it.each([
    ["the AI has no read-only mode", false, ["turn-1"], "이 AI는 읽기만 하는 대화를 열 수 없어요."],
    ["there is no reply yet", true, [], "첫 답변을 받은 뒤에 쓸 수 있어요."],
  ] as const)("says why it is closed when %s", async (_name, readOnly, turns, reason) => {
    const { client, session } = await setup(readOnly);
    const start = vi.spyOn(client, "startSideChat");
    useTranscriptsStore.setState({ byId: { [session.id]: transcript(session.id, [...turns]) } });
    renderWithClient(<SessionComposer session={session} running={false} />, client, {
      withRouter: true,
    });
    await openMenu("입력 도구");
    const entry = await item(/잠깐 물어보기/);
    expect(entry.textContent).toContain(reason);
    expect(entry.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(entry);
    expect(start).not.toHaveBeenCalled();
  });

  it.each([
    ["registered and can only read", true, "false"],
    ["registered and cannot only read", false, "true"],
    ["not registered", undefined, "false"],
  ] as const)("goes by the capability for an unknown AI that is %s", async (_name, can, closed) => {
    const { client, session } = await setup();
    const unknown = { ...session, provider: "acme" };
    const base = await client.getSnapshot();
    const [first] = base.runner.providers;
    const added =
      can === undefined || !first
        ? []
        : [{ ...first, id: "acme", capabilities: { ...first.capabilities, readOnly: can } }];
    renderWithClient(
      <SessionComposer session={unknown} running={false} />,
      {
        ...client,
        getSnapshot: async () => ({
          ...base,
          runner: { ...base.runner, providers: [...base.runner.providers, ...added] },
        }),
      },
      { withRouter: true },
    );
    await openMenu("입력 도구");
    const entry = await item(/잠깐 물어보기/);
    await waitFor(() => expect(entry.getAttribute("aria-disabled") ?? "false").toBe(closed));
  });

  it("stays hidden where the side panel can't show it", async () => {
    const { client, session } = await setup();
    useLayoutStore.setState({ activeRightSessionId: "another" });
    renderWithClient(<SessionComposer session={session} running={false} />, client, {
      withRouter: true,
    });
    await openMenu("입력 도구");
    await screen.findByRole("menu");
    expect(screen.queryByRole("menuitem", { name: /잠깐 물어보기/ })).toBeNull();
  });
});
