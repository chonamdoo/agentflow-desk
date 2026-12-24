import type { Session } from "@codeden/contracts";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AssistantMessage } from "@/components/thread/messages";
import { SideChatTellPm } from "@/components/workbench/side-chat-tell-pm";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { lastFinishedAnswer } from "@/lib/tell-pm";
import type { TranscriptState } from "@/lib/transcript/reducer";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const toast = vi.hoisted(() => ({ success: vi.fn(), error: vi.fn() }));
vi.mock("sonner", () => ({ toast }));

const turn = (id: string, status: "running" | "completed" | "failed") => ({
  id,
  threadId: "root",
  status,
  startedAt: null,
  completedAt: null,
  error: null,
});

const transcript = (answers: [string, "running" | "completed" | "failed"][]) =>
  ({
    sessionId: "s",
    seq: 1,
    rootThreadId: "root",
    threads: { root: { id: "root", turnIds: [], itemIds: answers.map((_, i) => `i${i}`) } },
    turns: Object.fromEntries(answers.map(([, status], i) => [`t${i}`, turn(`t${i}`, status)])),
    items: Object.fromEntries(
      answers.map(([text], i) => [
        `i${i}`,
        {
          item: { id: `i${i}`, kind: "assistant_message", status: "completed", text },
          turnId: `t${i}`,
          threadId: "root",
        },
      ]),
    ),
  }) as unknown as TranscriptState;

async function setup() {
  const client = createMockClient();
  const session = (await client.getSnapshot()).sessions.find(
    (s) => s.role === "agent" && s.projectId && !s.archivedAt && !s.forkedFrom,
  ) as Session;
  const send = vi
    .spyOn(client.orchestration, "send")
    .mockResolvedValue({ sessionId: "s-pm", status: "sent" });
  return { client, session, send };
}

const withSession = (client: CodeDenClient, session: Session): CodeDenClient => ({
  ...client,
  getSnapshot: async () => {
    const snapshot = await client.getSnapshot();
    return {
      ...snapshot,
      sessions: snapshot.sessions.map((s) => (s.id === session.id ? session : s)),
    };
  },
});

const showMenu = async (client: CodeDenClient, session: Session, text = "첫 줄\n둘째 줄") => {
  renderWithClient(
    <AssistantMessage
      item={{ id: "a1", kind: "assistant_message", status: "completed", text }}
      streaming={false}
      sessionId={session.id}
      menuTurnId="turn-1"
    />,
    client,
    { withRouter: true },
  );
  fireEvent.keyDown(await screen.findByRole("button", { name: "답변 더 보기" }), { key: "Enter" });
  await screen.findByRole("menuitem", { name: "대화 번호" });
};

const asideOf = (session: Session) =>
  ({
    ...session,
    id: "s-side",
    title: "Side chat",
    forkedFrom: { sessionId: session.id, checkpoint: null, kind: "side_chat" },
  }) as Session;

function Aside({ session, answers }: { session: Session; answers: TranscriptState }) {
  const [shown, setShown] = useState(true);
  return (
    <>
      <button type="button" onClick={() => setShown((was) => !was)}>
        switch tab
      </button>
      {shown && <SideChatTellPm session={session} transcript={answers} />}
    </>
  );
}

beforeEach(() => act(() => useLocaleStore.getState().setLanguage("ko")));
afterEach(() => {
  cleanup();
  useConnectionStore.setState({ disconnected: false });
  vi.restoreAllMocks();
  toast.success.mockClear();
  toast.error.mockClear();
});

describe("handing an answer to the PM", () => {
  it.each(["claude", "codex", "agy", "acme"])(
    "offers the same hand-over in a %s chat",
    async (provider) => {
      const { client, session, send } = await setup();
      const chat = { ...session, provider };
      await showMenu(withSession(client, chat), chat);
      fireEvent.click(screen.getByRole("menuitem", { name: "새 작업으로 맡기기" }));
      await waitFor(() => expect(send).toHaveBeenCalledTimes(1));
      expect(send.mock.calls[0]?.slice(0, 2)).toEqual(["pm", session.projectId]);
    },
  );

  it("sends the whole answer with the chat it came from, once", async () => {
    const { client, session, send } = await setup();
    const long = `${"가".repeat(3_000)}\n끝`;
    await showMenu(client, session, long);
    fireEvent.click(screen.getByRole("menuitem", { name: "새 작업으로 맡기기" }));
    await waitFor(() => expect(toast.success).toHaveBeenCalledTimes(1));
    expect(send).toHaveBeenCalledTimes(1);
    const [role, projectId, input, whenBusy] = send.mock.calls[0] ?? [];
    expect([role, projectId, whenBusy]).toEqual(["pm", session.projectId, "queue"]);
    expect(input?.text).toContain("새 작업을 맡아 주세요");
    expect(input?.text).toContain(session.id);
    expect(input?.text).toContain(`> ${"가".repeat(3_000)}\n> 끝`);
    expect(toast.success.mock.calls[0]?.[1].description).toBe("PM이 읽고 답하기 시작해요.");
  });

  it("says the PM reads it later when it is still answering", async () => {
    const { client, session, send } = await setup();
    send.mockResolvedValue({ sessionId: "s-pm", status: "queued" });
    await showMenu(client, session);
    fireEvent.click(screen.getByRole("menuitem", { name: "새 작업으로 맡기기" }));
    await waitFor(() => expect(toast.success).toHaveBeenCalled());
    expect(toast.success.mock.calls[0]?.[1].description).toBe("PM이 하던 답변을 마치면 읽어요.");
  });

  it("asks only once when the menu is opened again before the first request ends", async () => {
    const { client, session, send } = await setup();
    const sent = Promise.withResolvers<{ sessionId: string; status: "sent" }>();
    send.mockReturnValue(sent.promise);
    await showMenu(client, session);
    fireEvent.click(screen.getByRole("menuitem", { name: "새 작업으로 맡기기" }));
    await waitFor(() => expect(send).toHaveBeenCalledTimes(1));
    fireEvent.keyDown(screen.getByRole("button", { name: "답변 더 보기" }), { key: "Enter" });
    const again = await screen.findByRole("menuitem", { name: "새 작업으로 맡기기" });
    expect(again.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(again);
    expect(send).toHaveBeenCalledTimes(1);
    await act(async () => sent.resolve({ sessionId: "s-pm", status: "sent" }));
    await waitFor(() =>
      expect(
        screen.getByRole("menuitem", { name: "새 작업으로 맡기기" }).getAttribute("aria-disabled"),
      ).toBeNull(),
    );
  });

  it.each(["sent", "failed"] as const)(
    "says nothing to someone who signed in after a request that %s",
    async (end) => {
      const { client, session, send } = await setup();
      const sent = Promise.withResolvers<{ sessionId: string; status: "sent" }>();
      send.mockReturnValue(sent.promise);
      await showMenu(client, session);
      fireEvent.click(screen.getByRole("menuitem", { name: "새 작업으로 맡기기" }));
      await waitFor(() => expect(send).toHaveBeenCalledTimes(1));
      act(() => useComposerDraftAuthEpoch.setState((epoch) => epoch + 1));
      await act(async () => {
        if (end === "sent") sent.resolve({ sessionId: "s-pm", status: "sent" });
        else sent.reject(new Error("refused"));
      });
      await act(async () => {});
      expect(toast.success).not.toHaveBeenCalled();
      expect(toast.error).not.toHaveBeenCalled();
    },
  );

  it("sends nothing while disconnected", async () => {
    const { client, session, send } = await setup();
    await showMenu(client, session);
    act(() => useConnectionStore.setState({ disconnected: true }));
    fireEvent.click(screen.getByRole("menuitem", { name: "새 작업으로 맡기기" }));
    await waitFor(() => expect(toast.error).toHaveBeenCalled());
    expect(send).not.toHaveBeenCalled();
  });

  it.each([
    ["a chat without a project", { projectId: null }],
    ["an archived chat", { archivedAt: "2026-12-23T00:00:00.000Z" }],
    ["the PM's own chat", { role: "pm" }],
  ] as const)("is not offered in %s", async (_name, change) => {
    const { client, session } = await setup();
    const changed = { ...session, ...change } as Session;
    await showMenu(withSession(client, changed), changed);
    expect(screen.queryByRole("menuitem", { name: "새 작업으로 맡기기" })).toBeNull();
  });
});

describe("telling the PM what a side chat found", () => {
  it("picks the last answer that finished", () => {
    expect(lastFinishedAnswer(undefined)).toBeNull();
    expect(lastFinishedAnswer(transcript([["하나", "failed"]]))).toBeNull();
    expect(
      lastFinishedAnswer(
        transcript([
          ["하나", "completed"],
          ["둘", "completed"],
          ["셋", "running"],
        ]),
      ),
    ).toEqual({ id: "i1", text: "둘" });
  });

  it("sends once when the button is pressed twice in a row", async () => {
    const { client, session, send } = await setup();
    send.mockReturnValue(Promise.withResolvers<{ sessionId: string; status: "sent" }>().promise);
    renderWithClient(
      <Aside session={asideOf(session)} answers={transcript([["하나", "completed"]])} />,
      client,
      { withRouter: true },
    );
    const button = await screen.findByRole("button", { name: "PM 대화에 알려 주기" });
    act(() => {
      button.click();
      button.click();
    });
    await waitFor(() => expect(send).toHaveBeenCalled());
    expect(send).toHaveBeenCalledTimes(1);
    expect((button as HTMLButtonElement).disabled).toBe(true);
  });

  it("still knows what it told after the panel was closed while sending", async () => {
    const { client, session, send } = await setup();
    const sent = Promise.withResolvers<{ sessionId: string; status: "sent" }>();
    send.mockReturnValue(sent.promise);
    renderWithClient(
      <Aside session={asideOf(session)} answers={transcript([["하나", "completed"]])} />,
      client,
      { withRouter: true },
    );
    fireEvent.click(await screen.findByRole("button", { name: "PM 대화에 알려 주기" }));
    await waitFor(() => expect(send).toHaveBeenCalledTimes(1));
    fireEvent.click(screen.getByRole("button", { name: "switch tab" }));
    await act(async () => sent.resolve({ sessionId: "s-pm", status: "sent" }));
    await waitFor(() => expect(toast.success).toHaveBeenCalledTimes(1));
    expect(toast.success.mock.calls[0]?.[0]).toBe("PM에게 알려 줬어요");
    expect(toast.success.mock.calls[0]?.[1].action.label).toBe("PM 대화 열기");
    fireEvent.click(screen.getByRole("button", { name: "switch tab" }));
    expect(await screen.findByRole("button", { name: /PM에게 알려 줬어요/ })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "PM 대화에 알려 주기" })).toBeNull();
  });

  it("names the chat it was asked from and does not offer the same answer twice", async () => {
    const { client, session, send } = await setup();
    const side = asideOf(session);
    renderWithClient(
      <SideChatTellPm session={side} transcript={transcript([["하나", "completed"]])} />,
      client,
      { withRouter: true },
    );
    fireEvent.click(await screen.findByRole("button", { name: "PM 대화에 알려 주기" }));
    expect(await screen.findByRole("button", { name: /PM에게 알려 줬어요/ })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "PM 대화에 알려 주기" })).toBeNull();
    expect(send).toHaveBeenCalledTimes(1);
    expect(send.mock.calls[0]?.[2].text).toContain(session.id);
    expect(send.mock.calls[0]?.[2].text).toContain("> 하나");
  });
});
