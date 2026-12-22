import type { Session } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { PastSideChats } from "@/components/composer/side-chat-item";
import { DropdownMenu, DropdownMenuContent } from "@/components/ui/dropdown-menu";
import { createMockClient } from "@/lib/api/mock";
import { useSideChatClosedNote } from "@/lib/side-chat";
import { useLayoutStore } from "@/stores/layout";
import { useLocaleStore } from "@/stores/locale";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

const toast = vi.hoisted(() => vi.fn());
vi.mock("sonner", () => ({ toast }));

function Closer({ parentId, sessionId }: { parentId: string; sessionId: string }) {
  const note = useSideChatClosedNote();
  return (
    <button type="button" onClick={() => note(parentId, sessionId)}>
      close
    </button>
  );
}

async function setup() {
  const client = createMockClient();
  const parent = (await client.getSnapshot()).sessions.find(
    (s) => s.role === "agent" && s.projectId && !s.archivedAt && !s.forkedFrom,
  ) as Session;
  const { sessionId } = await client.startSideChat(parent.id, { question: "마감일은?" });
  return { client, parentId: parent.id, sessionId };
}

beforeEach(() => act(() => useLocaleStore.getState().setLanguage("ko")));
afterEach(() => {
  toast.mockReset();
  act(() => useLayoutStore.setState({ sideChat: null, activeRightSessionId: null }));
  useTranscriptsStore.setState({ byId: {} });
});

it("lists the side chats of this chat and opens the chosen one without starting another", async () => {
  const { client, parentId, sessionId } = await setup();
  const start = vi.spyOn(client, "startSideChat");
  renderWithClient(
    <DropdownMenu open>
      <DropdownMenuContent>
        <PastSideChats parentId={parentId} />
      </DropdownMenuContent>
    </DropdownMenu>,
    client,
  );
  await screen.findByText("잠깐 물어본 대화 다시 열기");
  const items = screen.getAllByRole("menuitem");
  expect(items).toHaveLength(1);
  fireEvent.click(items[0] as HTMLElement);
  expect(useLayoutStore.getState().sideChat).toEqual({ parentSessionId: parentId, sessionId });
  expect(start).not.toHaveBeenCalled();
});

it("offers to open a closed side chat again only when something was asked", async () => {
  const { client, parentId, sessionId } = await setup();
  act(() => useLayoutStore.setState({ activeRightSessionId: parentId }));
  const empty = { turns: {}, items: {}, threads: {} } as never;
  useTranscriptsStore.setState({ byId: { [sessionId]: empty } });
  renderWithClient(<Closer parentId={parentId} sessionId={sessionId} />, client, {
    withRouter: true,
  });
  fireEvent.click(await screen.findByRole("button", { name: "close" }));
  expect(toast).not.toHaveBeenCalled();

  useTranscriptsStore.setState({
    byId: { [sessionId]: { turns: { t1: {} }, items: {}, threads: {} } as never },
  });
  fireEvent.click(screen.getByRole("button", { name: "close" }));
  await waitFor(() => expect(toast).toHaveBeenCalledTimes(1));
  const options = toast.mock.calls[0]?.[1];
  expect(options.action.label).toBe("다시 열기");
  act(() => options.action.onClick());
  expect(useLayoutStore.getState().sideChat).toEqual({ parentSessionId: parentId, sessionId });
});
