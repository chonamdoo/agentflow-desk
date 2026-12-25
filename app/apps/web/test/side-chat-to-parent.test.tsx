import type { Session } from "@codeden/contracts";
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

async function show(parentArchivedAt: string | null) {
  act(() => useLocaleStore.getState().setLanguage("ko"));
  useConnectionStore.setState({ auth: "ok", disconnected: false });
  const client = createMockClient();
  const snapshot = await client.getSnapshot();
  const parent = snapshot.sessions.find(
    (s) => s.role === "agent" && s.projectId && !s.archivedAt && !s.forkedFrom,
  ) as Session;
  const aside = { ...parent, id: "s-aside", forkedFrom: { sessionId: parent.id } } as Session;
  useComposerStore.getState().setText(parent.id, "쓰던 글");
  renderWithClient(
    <SideChatActions session={aside} transcript={answered} />,
    {
      ...client,
      getSnapshot: async () => ({
        ...snapshot,
        sessions: snapshot.sessions.map((s) =>
          s.id === parent.id ? { ...s, archivedAt: parentArchivedAt } : s,
        ),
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

  it("keeps what was already written and adds the answer after it", async () => {
    const draft = await show(null);
    const button = await screen.findByRole("button", { name: "본 대화에 넣기" });
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(button);
    expect(draft()).toBe("쓰던 글\n\n정원에서 빼요.");
  });

  it("says why it cannot add to an archived chat and leaves the draft alone", async () => {
    const draft = await show("2026-12-25T00:00:00.000Z");
    expect(await screen.findByText("본 대화를 보관해서 넣을 수 없어요.")).toBeTruthy();
    const button = screen.getByRole("button", { name: "본 대화에 넣기" });
    fireEvent.click(button);
    expect((button as HTMLButtonElement).disabled).toBe(true);
    expect(draft()).toBe("쓰던 글");
  });
});
