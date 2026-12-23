import type { Session } from "@codeden/contracts";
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
