import type { Session, Snapshot } from "@codeden/contracts";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { SideChatActions } from "@/components/workbench/side-chat-actions";
import { createMockClient } from "@/lib/api/mock";
import type { TranscriptState } from "@/lib/transcript/reducer";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const answered = {
  sessionId: "s-aside",
  seq: 1,
  rootThreadId: "root",
  threads: { root: { id: "root", turnIds: ["t"], itemIds: ["i"] } },
  turns: { t: { id: "t", threadId: "root", status: "completed" } },
  items: {
    i: {
      item: { id: "i", kind: "assistant_message", status: "completed", text: "정원에서 빼요." },
      turnId: "t",
      threadId: "root",
    },
  },
} as unknown as TranscriptState;

type Options = {
  provider?: string;
  draft?: string;
  change?: (snapshot: Snapshot, parent: Session) => Partial<Snapshot>;
  lookup?: () => Promise<never>;
};

async function show({ provider, draft = "쓰던 글", change, lookup }: Options = {}) {
  act(() => useLocaleStore.getState().setLanguage("ko"));
  useConnectionStore.setState({ auth: "ok", disconnected: false });
  const client = createMockClient();
  const snapshot = await client.getSnapshot();
  const found = snapshot.sessions.find(
    (s) => s.role === "agent" && s.projectId && !s.archivedAt && !s.forkedFrom,
  ) as Session;
  const parent = { ...found, provider: provider ?? found.provider };
  const aside = { ...parent, id: "s-aside", forkedFrom: { sessionId: parent.id } } as Session;
  useComposerStore.getState().setText(parent.id, draft);
  renderWithClient(
    <SideChatActions session={aside} transcript={answered} />,
    {
      ...client,
      getSessions: lookup ?? (async () => []),
      getSnapshot: async () => ({
        ...snapshot,
        sessions: snapshot.sessions.map((s) => (s.id === parent.id ? parent : s)),
        ...change?.(snapshot, parent),
      }),
    },
    { withRouter: true },
  );
  return () => getDraft(useComposerStore.getState(), parent.id).text;
}

describe("adding a side chat answer to the chat it was asked from", () => {
  afterEach(() => {
    cleanup();
    useComposerStore.setState({ drafts: {} });
  });

  const enabledButton = async () => {
    const button = await screen.findByRole("button", { name: "본 대화에 넣기" });
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
    return button;
  };

  it.each(["claude", "codex", "agy", "acme-local"])(
    "keeps what was already written and adds the answer after it in a %s chat",
    async (provider) => {
      const draft = await show({ provider });
      fireEvent.click(await enabledButton());
      expect(draft()).toBe("쓰던 글\n\n정원에서 빼요.");
    },
  );

  it("adds only the answer when nothing was written", async () => {
    const draft = await show({ draft: "" });
    fireEvent.click(await enabledButton());
    expect(draft()).toBe("정원에서 빼요.");
  });

  const archivedAt = "2026-12-25T00:00:00.000Z";
  const withoutParent = (snapshot: Snapshot, parent: Session) => ({
    sessions: snapshot.sessions.filter((s) => s.id !== parent.id),
  });
  it.each<[string, Options]>([
    [
      "본 대화를 보관해서 넣을 수 없어요.",
      {
        change: (snapshot, parent) => ({
          sessions: snapshot.sessions.map((s) => (s.id === parent.id ? { ...s, archivedAt } : s)),
        }),
      },
    ],
    [
      "프로젝트를 보관해서 넣을 수 없어요.",
      {
        change: (snapshot, parent) => ({
          projects: snapshot.projects.filter((p) => p.id !== parent.projectId),
        }),
      },
    ],
    ["본 대화를 지워서 넣을 수 없어요.", { change: withoutParent }],
    [
      "본 대화를 확인하지 못해 넣을 수 없어요.",
      { change: withoutParent, lookup: () => Promise.reject(new Error("offline")) },
    ],
  ])("says why it cannot add and leaves the draft alone: %s", async (reason, options) => {
    const draft = await show(options);
    expect(await screen.findByText(reason)).toBeTruthy();
    const button = screen.getByRole("button", { name: "본 대화에 넣기" }) as HTMLButtonElement;
    fireEvent.click(button);
    expect(button.disabled).toBe(true);
    expect(draft()).toBe("쓰던 글");
  });
});
