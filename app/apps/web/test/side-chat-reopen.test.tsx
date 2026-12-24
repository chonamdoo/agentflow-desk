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
const navigate = vi.hoisted(() => vi.fn());
vi.mock("@tanstack/react-router", async (original) => ({
  ...(await original<typeof import("@tanstack/react-router")>()),
  useNavigate: () => navigate,
}));

function Closer({ parentId, chat }: { parentId: string; chat: Session }) {
  const note = useSideChatClosedNote();
  return (
    <button type="button" onClick={() => note(parentId, chat)}>
      close
    </button>
  );
}

async function setup(question?: string) {
  const client = createMockClient();
  const parent = (await client.getSnapshot()).sessions.find(
    (s) => s.role === "agent" && s.projectId && !s.archivedAt && !s.forkedFrom,
  ) as Session;
  const { sessionId } = await client.startSideChat(parent.id, question ? { question } : {});
  const chat = (await client.getSnapshot()).sessions.find((s) => s.id === sessionId) as Session;
  return { client, parentId: parent.id, sessionId, chat };
}

const goesTo = (sessionId: string) => ({ to: "/sessions/$sessionId", params: { sessionId } });

beforeEach(() => act(() => useLocaleStore.getState().setLanguage("ko")));
afterEach(() => {
  toast.mockReset();
  navigate.mockReset();
  act(() =>
    useLayoutStore.setState({ sideChat: null, activeRightSessionId: null, shellSessionId: null }),
  );
  useTranscriptsStore.setState({ byId: {} });
});

it.each([
  ["stays when the chat's panel is on screen", true],
  ["moves to the chat when its panel is not on screen", false],
])("opens the chosen side chat without starting another and %s", async (_name, onScreen) => {
  const { client, parentId, sessionId } = await setup("마감일은?");
  const start = vi.spyOn(client, "startSideChat");
  act(() =>
    useLayoutStore.setState({
      activeRightSessionId: parentId,
      shellSessionId: onScreen ? parentId : null,
    }),
  );
  renderWithClient(
    <DropdownMenu open>
      <DropdownMenuContent>
        <PastSideChats parentId={parentId} />
      </DropdownMenuContent>
    </DropdownMenu>,
    client,
  );
  await screen.findByText("물어본 대화");
  const items = screen.getAllByRole("menuitem");
  expect(items).toHaveLength(1);
  fireEvent.click(items[0] as HTMLElement);
  expect(useLayoutStore.getState().sideChat).toEqual({ parentSessionId: parentId, sessionId });
  expect(start).not.toHaveBeenCalled();
  if (onScreen) expect(navigate).not.toHaveBeenCalled();
  else expect(navigate).toHaveBeenCalledWith(goesTo(parentId));
});

it("says nothing when a side chat closes before anything was asked or loaded", async () => {
  const { client, parentId, chat } = await setup();
  renderWithClient(<Closer parentId={parentId} chat={chat} />, client);
  fireEvent.click(screen.getByRole("button", { name: "close" }));
  useTranscriptsStore.setState({
    byId: { [chat.id]: { turns: {}, items: {}, threads: {} } as never },
  });
  fireEvent.click(screen.getByRole("button", { name: "close" }));
  expect(toast).not.toHaveBeenCalled();
});

it.each([
  ["it was opened with a question", "마감일은?", {}],
  ["a message was sent later", undefined, { updatedAt: "2099-01-01T00:00:00.000Z" }],
])("offers to open a closed side chat again when %s", async (_name, question, changed) => {
  const { client, parentId, chat } = await setup(question);
  renderWithClient(<Closer parentId={parentId} chat={{ ...chat, ...changed }} />, client);
  fireEvent.click(screen.getByRole("button", { name: "close" }));
  await waitFor(() => expect(toast).toHaveBeenCalledTimes(1));
  const options = toast.mock.calls[0]?.[1];
  expect(options.action.label).toBe("다시 열기");
  act(() => options.action.onClick());
  expect(useLayoutStore.getState().sideChat).toEqual({
    parentSessionId: parentId,
    sessionId: chat.id,
  });
  expect(navigate).toHaveBeenCalledWith(goesTo(parentId));
});
