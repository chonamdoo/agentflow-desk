import type { Session, SessionSnapshot, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createBrowserHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SessionComposer } from "@/components/composer/composer";
import { PastSideChats } from "@/components/composer/side-chat-item";
import { AppShell } from "@/components/shell/app-shell";
import { AssistantMessage } from "@/components/thread/messages";
import { ThreadHeader } from "@/components/thread/thread-header";
import { DropdownMenu, DropdownMenuContent } from "@/components/ui/dropdown-menu";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ChildThreadPanel } from "@/components/workbench/child-thread-panel";
import { RightPanel } from "@/components/workbench/right-panel";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey, useSession, useTranscript } from "@/lib/queries";
import { useSideChatClosedNote } from "@/lib/side-chat";
import { FactoryViewPage } from "@/routes/factory-view";
import { ProjectPage } from "@/routes/project";
import { useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { useLocaleStore } from "@/stores/locale";
import { useTranscriptsStore } from "@/stores/transcripts";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

const toast = vi.hoisted(() =>
  Object.assign(vi.fn(), {
    error: vi.fn(),
    success: vi.fn(),
    info: vi.fn(),
    warning: vi.fn(),
    message: vi.fn(),
    loading: vi.fn(),
    custom: vi.fn(),
    dismiss: vi.fn(),
    promise: vi.fn(),
  }),
);
vi.mock("sonner", async (original) => ({
  ...(await original<typeof import("sonner")>()),
  toast,
}));

const PROVIDER = "local-llm";
const PM = "s-pm-storefront";
const PROJECT = "p-storefront";
const SIDE = "s-side-followup";
const QUESTION = "마감일은?";

const histories: ReturnType<typeof createBrowserHistory>[] = [];
const day = (hour: number) => new Date(Date.UTC(2026, 11, 23, hour)).toISOString();

function sideChat(parent: Session, id: string, init: Partial<Session> = {}): Session {
  return {
    ...parent,
    id,
    role: "agent",
    parentSessionId: parent.id,
    provider: parent.provider,
    autonomy: "read_only",
    status: "idle",
    title: "Side chat",
    purpose: `Side chat: ${parent.title}`,
    rootThreadId: `t-${id}`,
    forkedFrom: { sessionId: parent.id, checkpoint: null, kind: "side_chat" },
    createdAt: day(1),
    updatedAt: day(1),
    ...init,
  };
}

function snapshotOf(session: Session, turnCount: number): SessionSnapshot {
  const threadId = session.rootThreadId ?? session.id;
  return {
    seq: 1,
    session,
    threads: [
      {
        id: threadId,
        sessionId: session.id,
        parentThreadId: null,
        parentItemId: null,
        title: null,
        agentType: null,
        createdAt: day(1),
      },
    ],
    turns: Array.from({ length: turnCount }, (_, index) => ({
      id: `${session.id}-turn-${index}`,
      sessionId: session.id,
      threadId,
      status: "completed" as const,
      startedAt: day(2),
      completedAt: day(2),
      error: null,
    })),
    items: [],
    earlierTurns: 0,
    hasMoreTurns: false,
  };
}

async function world(
  build: (parent: Session) => { chat: Session; turns: number }[],
  parentId = PM,
  providerId = PROVIDER,
) {
  const base = createMockClient();
  const found = (await base.getSnapshot()).sessions.find((s) => s.id === parentId) as Session;
  const parent = { ...found, provider: providerId };
  const chats = build(parent);
  const reads: string[] = [];
  const client: CodeDenClient = {
    ...base,
    getSnapshot: async () => {
      const next = await base.getSnapshot();
      const template = next.runner.providers[0] as (typeof next.runner.providers)[number];
      return {
        ...next,
        settings: {
          ...next.settings,
          appearance: { ...next.settings.appearance, language: "ko" },
        },
        runner: {
          ...next.runner,
          providers: [
            ...next.runner.providers,
            {
              ...template,
              id: providerId,
              displayName: "Local LLM",
              capabilities: {
                ...Object.fromEntries(
                  Object.entries(template.capabilities).map(([key, value]) => [
                    key,
                    typeof value === "boolean" ? false : value,
                  ]),
                ),
                readOnly: true,
              } as typeof template.capabilities,
            },
          ],
        },
        sessions: [
          ...next.sessions.map((s) => (s.id === parent.id ? parent : s)),
          ...chats.map((c) => c.chat),
        ],
      };
    },
    getSessionSnapshot: async (id, query) => {
      const side = chats.find((c) => c.chat.id === id);
      if (!side) return base.getSessionSnapshot(id, query);
      reads.push(id);
      return snapshotOf(side.chat, side.turns);
    },
  };
  return { client, parent, chats: chats.map((c) => c.chat), reads };
}

function Closer({ parentId, chat }: { parentId: string; chat: Session }) {
  const note = useSideChatClosedNote();
  return (
    <button type="button" onClick={() => note(parentId, chat)}>
      close
    </button>
  );
}

const askedChat = (parent: Session) => [
  { chat: sideChat(parent, SIDE, { title: QUESTION, purpose: QUESTION }), turns: 1 },
];

beforeEach(() => {
  localStorage.clear();
  act(() => useLocaleStore.getState().setLanguage("ko"));
  useComposerStore.setState({ drafts: {}, pendingFocus: null });
  useConnectionStore.setState({ viewOnly: false });
  useLayoutStore.setState({
    sidebarWidth: null,
    sidebarCollapsed: false,
    rightOpen: true,
    rightSheetOpen: false,
    rightWidth: 460,
    rightTab: "diff",
    childThread: null,
    sideChat: null,
    activeRightSessionId: null,
    shellSessionId: null,
    dismissedRightForSession: {},
  });
});

afterEach(() => {
  toast.mockReset();
  act(() => useUiStore.getState().setPaletteOpen(false));
  useTranscriptsStore.setState({ byId: {} });
  useConnectionStore.setState({ viewOnly: false });
  for (const history of histories.splice(0)) history.destroy();
  window.history.replaceState(null, "", "/");
  vi.restoreAllMocks();
});

describe("which side chats count as asked", () => {
  const list = (client: CodeDenClient, parentId: string) =>
    renderWithClient(
      <DropdownMenu open>
        <DropdownMenuContent>
          <PastSideChats parentId={parentId} />
        </DropdownMenuContent>
      </DropdownMenu>,
      client,
    );
  const titles = () =>
    screen.queryAllByRole("menuitem").map((row) => row.firstElementChild?.textContent);

  it("lists only chats with a question, whatever their settings or name", async () => {
    const { client, parent, reads } = await world((p) => [
      {
        chat: sideChat(p, "asked-first", { title: "먼저 물어본 것", purpose: QUESTION }),
        turns: 1,
      },
      {
        chat: sideChat(p, "asked-later", {
          title: "나중에 물어본 것",
          createdAt: day(0),
          updatedAt: day(3),
        }),
        turns: 1,
      },
      { chat: sideChat(p, "renamed", { title: "이름만 바꾼 것", updatedAt: day(3) }), turns: 0 },
      { chat: sideChat(p, "remodeled", { model: "other", updatedAt: day(3) }), turns: 0 },
      { chat: sideChat(p, "untitled", { title: null }), turns: 0 },
    ]);
    list(client, parent.id);
    await waitFor(() => expect(titles()).toEqual(["먼저 물어본 것", "나중에 물어본 것"]));
    expect(reads.sort()).toEqual(["asked-later", "remodeled", "renamed"]);
  });

  it("uses a conversation already loaded instead of reading it again", async () => {
    const { client, parent, chats, reads } = await world((p) => [
      { chat: sideChat(p, "renamed", { title: "이름만 바꾼 것", updatedAt: day(3) }), turns: 0 },
      { chat: sideChat(p, "asked-first", { title: "먼저", purpose: QUESTION }), turns: 1 },
    ]);
    useTranscriptsStore.getState().load(snapshotOf(chats[0] as Session, 0));
    list(client, parent.id);
    await waitFor(() => expect(titles()).toEqual(["먼저"]));
    expect(reads).toEqual([]);
  });

  it("keeps an asked chat listed while it is being read again", async () => {
    const { client, parent } = await world((p) => [
      { chat: sideChat(p, "asked-later", { title: "물어본 것", updatedAt: day(3) }), turns: 1 },
    ]);
    let calls = 0;
    const { queryClient } = list(
      {
        ...client,
        getSessionSnapshot: (id, query) =>
          calls++ === 0 ? client.getSessionSnapshot(id, query) : new Promise(() => {}),
      },
      parent.id,
    );
    await waitFor(() => expect(titles()).toEqual(["물어본 것"]));
    act(() => {
      queryClient.setQueryData<Snapshot>(snapshotKey, (old) =>
        old
          ? {
              ...old,
              sessions: old.sessions.map((s) =>
                s.id === "asked-later" ? { ...s, updatedAt: day(4) } : s,
              ),
            }
          : old,
      );
    });
    await waitFor(() => expect(calls).toBe(2));
    expect(titles()).toEqual(["물어본 것"]);
  });

  it("keeps a chat listed when its conversation cannot be read", async () => {
    const { client, parent } = await world((p) => [
      { chat: sideChat(p, "unknown", { title: "읽지 못한 것", updatedAt: day(3) }), turns: 0 },
    ]);
    list(
      {
        ...client,
        getSessionSnapshot: async () => {
          throw new Error("offline");
        },
      },
      parent.id,
    );
    await waitFor(() => expect(titles()).toEqual(["읽지 못한 것"]));
  });

  it.each([
    ["was renamed", { title: "이름만 바꾼 것", updatedAt: day(3) }, true],
    ["changed its model", { model: "other", updatedAt: day(3) }, true],
    ["has no title", { title: null }, false],
  ])("says nothing on closing an unasked chat that %s", async (_name, changed, loaded) => {
    const { client, parent, chats } = await world((p) => [
      { chat: sideChat(p, SIDE, changed), turns: 0 },
    ]);
    const chat = chats[0] as Session;
    if (loaded) useTranscriptsStore.getState().load(snapshotOf(chat, 0));
    renderWithClient(<Closer parentId={parent.id} chat={chat} />, client);
    fireEvent.click(screen.getByRole("button", { name: "close" }));
    expect(toast).not.toHaveBeenCalled();
  });
});

function setViewportWidth(width: number) {
  Object.defineProperty(window, "innerWidth", {
    configurable: true,
    writable: true,
    value: width,
  });
  vi.spyOn(window, "matchMedia").mockImplementation(
    (query: string) =>
      ({
        matches:
          (query.includes("767.98px") && width < 768) ||
          (query.includes("1023.98px") && width < 1024) ||
          (query.includes("1279.98px") && width < 1280) ||
          (query.includes("min-width: 640px") && width >= 640) ||
          (query.includes("min-width: 1024px") && width >= 1024) ||
          (query.includes("min-width: 1280px") && width >= 1280),
        media: query,
        onchange: null,
        addListener: () => {},
        removeListener: () => {},
        addEventListener: () => {},
        removeEventListener: () => {},
        dispatchEvent: () => false,
      }) as MediaQueryList,
  );
}

function renderApp(client: CodeDenClient, path: string, width = 1440) {
  setViewportWidth(width);
  window.history.replaceState(null, "", path);
  const root = createRootRoute({ component: () => <Outlet /> });
  const shell = createRoute({ getParentRoute: () => root, id: "shell", component: AppShell });
  const session = createRoute({
    getParentRoute: () => shell,
    path: "/sessions/$sessionId",
    component: function SessionView() {
      const { sessionId } = session.useParams();
      const found = useSession(sessionId);
      useTranscript(sessionId);
      return found ? (
        <>
          <ThreadHeader session={found} running={false} />
          <SessionComposer session={found} running={false} />
        </>
      ) : null;
    },
  });
  const project = createRoute({
    getParentRoute: () => shell,
    path: "/projects/$projectId",
    component: function Project() {
      const { projectId } = project.useParams();
      return <ProjectPage projectId={projectId} tab="chat" />;
    },
  });
  const pm = createRoute({
    getParentRoute: () => shell,
    path: "/projects/$projectId/pm",
    component: function Pm() {
      const { projectId } = pm.useParams();
      return <ProjectPage projectId={projectId} tab="chat" focusPm />;
    },
  });
  const home = createRoute({
    getParentRoute: () => shell,
    path: "/home",
    component: () => null,
  });
  const factory = createRoute({
    getParentRoute: () => root,
    path: "/projects/$projectId/factory/view",
    component: function Factory() {
      const { projectId } = factory.useParams();
      return <FactoryViewPage key={projectId} projectId={projectId} />;
    },
  });
  const history = createBrowserHistory();
  histories.push(history);
  const router = createRouter({
    routeTree: root.addChildren([shell.addChildren([session, project, pm, home]), factory]),
    history,
  });
  const view = render(
    <ClientProvider client={client}>
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
  return { ...view, router };
}

const panel = () => screen.queryByTestId("side-chat-panel");

async function showSideChat(parentId: string) {
  await waitFor(() => expect(useLayoutStore.getState().shellSessionId).toBe(parentId));
  act(() => useLayoutStore.getState().openSideChat(parentId, SIDE));
  await screen.findByTestId("side-chat-panel");
}

const CLOSED = "잠깐 물어보기를 닫았어요";
const pressToggle = () =>
  fireEvent.keyDown(window, { key: "\\", code: "Backslash", ctrlKey: true });

const CLOSE_PATHS: [string, number, () => Promise<unknown> | unknown][] = [
  [
    "the panel's close button",
    1440,
    () => fireEvent.click(screen.getByRole("button", { name: "Close panel" })),
  ],
  [
    "the header's panel toggle",
    1440,
    () => fireEvent.click(screen.getByRole("button", { name: "오른쪽 패널 토글" })),
  ],
  ["the keyboard shortcut", 1440, pressToggle],
  [
    "the command palette",
    1440,
    async () => {
      act(() => useUiStore.getState().setPaletteOpen(true));
      fireEvent.click(await screen.findByRole("option", { name: /오른쪽 패널 토글/ }));
    },
  ],
  [
    "Escape on the phone sheet",
    390,
    () => fireEvent.keyDown(screen.getByTestId("side-chat-panel"), { key: "Escape" }),
  ],
  [
    "the side chat's own close button",
    1440,
    () => fireEvent.click(screen.getByRole("button", { name: "잠깐 물어보기 닫기" })),
  ],
];

describe("closing an asked side chat", () => {
  it.each(CLOSE_PATHS)("offers it again after %s", async (_name, width, close) => {
    const { client, parent } = await world(askedChat);
    renderApp(client, `/sessions/${parent.id}`, width);
    await showSideChat(parent.id);
    await close();
    await waitFor(() => expect(panel()).toBeNull());
    expect(toast).toHaveBeenCalledTimes(1);
    expect(toast.mock.calls[0]?.[0]).toBe(CLOSED);
    act(() => toast.mock.calls[0]?.[1].action.onClick());
    expect(await screen.findByTestId("side-chat-panel")).toBeTruthy();
  });

  it("says nothing while another tab is showing, and nothing on opening the panel", async () => {
    const found = (await createMockClient().getSnapshot()).sessions.find(
      (s) => s.role === "agent" && s.projectId === PROJECT && !s.archivedAt && !s.forkedFrom,
    ) as Session;
    const { client, parent } = await world(askedChat, found.id);
    renderApp(client, `/sessions/${parent.id}`);
    await showSideChat(parent.id);
    act(() => useLayoutStore.getState().openRightTab("diff"));
    await waitFor(() => expect(panel()).toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "Close panel" }));
    pressToggle();
    expect(toast).not.toHaveBeenCalled();
  });

  it("says nothing when the chat was never asked", async () => {
    const { client, parent } = await world((p) => [{ chat: sideChat(p, SIDE), turns: 0 }]);
    renderApp(client, `/sessions/${parent.id}`);
    await showSideChat(parent.id);
    await waitFor(() => expect(useTranscriptsStore.getState().byId[SIDE]).toBeDefined());
    fireEvent.click(screen.getByRole("button", { name: "Close panel" }));
    await waitFor(() => expect(panel()).toBeNull());
    expect(toast).not.toHaveBeenCalled();
  });
});

async function askBtw() {
  const box = (await screen.findByRole("combobox", { name: "메시지" })) as HTMLTextAreaElement;
  await waitFor(() => expect(useTranscriptsStore.getState().byId[PM]).toBeDefined());
  fireEvent.change(box, { target: { value: `/btw ${QUESTION}` } });
  fireEvent.keyDown(box, { key: "Enter" });
}

async function started(providerId = PROVIDER) {
  const made = await world(askedChat, PM, providerId);
  let answer = () => {};
  const startSideChat = vi.fn(
    () =>
      new Promise<{ sessionId: string }>((resolve) => {
        answer = () => resolve({ sessionId: SIDE });
      }),
  );
  return {
    ...made,
    client: { ...made.client, startSideChat },
    startSideChat,
    answer: () => answer(),
  };
}

describe("/btw shows the side chat it starts", () => {
  it("stays on a chat that already has the panel", async () => {
    const { client, startSideChat, answer } = await started();
    const { router } = renderApp(client, `/sessions/${PM}`);
    await askBtw();
    await waitFor(() => expect(startSideChat).toHaveBeenCalled());
    const before = window.history.length;
    act(() => answer());
    expect(await screen.findByTestId("side-chat-panel")).toBeTruthy();
    expect(router.state.location.pathname).toBe(`/sessions/${PM}`);
    expect(window.history.length).toBe(before);
  });

  it("does not pull back a user who has left the screen", async () => {
    const { client, startSideChat, answer } = await started();
    const { router } = renderApp(client, `/projects/${PROJECT}`);
    await askBtw();
    await waitFor(() => expect(startSideChat).toHaveBeenCalled());
    await act(async () => {
      router.history.push("/projects/p-billing/factory/view");
    });
    await act(async () => answer());
    expect(router.state.location.pathname).toBe("/projects/p-billing/factory/view");
    expect(useLayoutStore.getState().sideChat).toBeNull();
  });

  it("does not pull back a user who switched the project's tab", async () => {
    const { client, startSideChat, answer } = await started();
    const { router } = renderApp(client, `/projects/${PROJECT}`);
    await askBtw();
    await waitFor(() => expect(startSideChat).toHaveBeenCalled());
    await act(async () => {
      router.history.push(`/projects/${PROJECT}?tab=work`);
    });
    await act(async () => answer());
    expect(router.state.location.href).toBe(`/projects/${PROJECT}?tab=work`);
    expect(useLayoutStore.getState().sideChat).toBeNull();
  });

  it("leaves another chat's screen as it is", async () => {
    const { client, startSideChat, answer } = await started();
    const other = (await client.getSnapshot()).sessions.find(
      (s) => s.role === "agent" && s.projectId === PROJECT && !s.archivedAt && !s.forkedFrom,
    ) as Session;
    const { router } = renderApp(client, `/sessions/${PM}`);
    await askBtw();
    await waitFor(() => expect(startSideChat).toHaveBeenCalled());
    await act(async () => {
      router.history.push(`/sessions/${other.id}`);
    });
    await waitFor(() => expect(useLayoutStore.getState().activeRightSessionId).toBe(other.id));
    const before = useLayoutStore.getState();
    await act(async () => answer());
    expect(router.state.location.pathname).toBe(`/sessions/${other.id}`);
    expect(useLayoutStore.getState()).toMatchObject({
      sideChat: null,
      activeRightSessionId: other.id,
      rightTab: before.rightTab,
      rightOpen: before.rightOpen,
      rightSheetOpen: before.rightSheetOpen,
    });
  });

  it.each([
    ["the chat's own screen", `/sessions/${PM}`],
    ["the factory view of the same PM", `/projects/${PROJECT}/factory/view`],
  ])("shows it when the user moved to %s", async (_name, to) => {
    const { client, startSideChat, answer } = await started();
    const { router } = renderApp(client, `/projects/${PROJECT}`);
    await askBtw();
    await waitFor(() => expect(startSideChat).toHaveBeenCalled());
    await act(async () => {
      router.history.push(to);
    });
    await waitFor(() => expect(useLayoutStore.getState().shellSessionId).toBe(PM));
    act(() => answer());
    expect(await screen.findByTestId("side-chat-panel")).toBeTruthy();
    expect(router.state.location.pathname).toBe(to);
  });
});

it("shows the tab picked between the side chat and a subagent", async () => {
  const { client, parent } = await world(askedChat);
  const helper = {
    id: "t-helper",
    sessionId: PM,
    parentThreadId: parent.rootThreadId,
    parentItemId: null,
    title: "자료 조사 맡은 일",
    agentType: null,
    createdAt: day(2),
  };
  const read = await client.getSessionSnapshot(PM);
  useTranscriptsStore.getState().load({ ...read, threads: [...read.threads, helper] });
  useLayoutStore.getState().openSideChat(PM, SIDE);
  useLayoutStore.getState().openChildThread(PM, helper.id);
  renderWithClient(<RightPanel sessionId={PM} width={460} />, client, { withRouter: true });

  expect(await screen.findByText(helper.title)).toBeTruthy();
  expect(panel()).toBeNull();

  fireEvent.click(screen.getByRole("tab", { name: "잠깐 물어보기" }));
  expect(await screen.findByTestId("side-chat-panel")).toBeTruthy();
  expect(screen.queryByText(helper.title)).toBeNull();

  fireEvent.click(screen.getByRole("tab", { name: "서브에이전트" }));
  expect(await screen.findByText(helper.title)).toBeTruthy();
  expect(panel()).toBeNull();

  act(() => {
    useLayoutStore.getState().closeSideChat();
    useLayoutStore.getState().openRightTab("diff");
  });
  expect(screen.getByText(helper.title)).toBeTruthy();
});

it("shows the summary of a subagent that wrote no text", async () => {
  const { client, parent } = await world(askedChat);
  const helper = {
    id: "t-quiet",
    sessionId: PM,
    parentThreadId: parent.rootThreadId,
    parentItemId: "i-quiet",
    title: "자료 조사 맡은 일",
    agentType: null,
    createdAt: day(2),
  };
  const task = {
    sessionId: PM,
    threadId: parent.rootThreadId as string,
    turnId: "turn-quiet",
    position: 0,
    item: {
      id: "i-quiet",
      kind: "subagent" as const,
      status: "completed" as const,
      childThreadId: helper.id,
      summary: "신청한 사람은 12명이에요.",
    },
    createdAt: day(2),
    updatedAt: day(2),
  };
  const read = await client.getSessionSnapshot(PM);
  useTranscriptsStore.getState().load({
    ...read,
    threads: [...read.threads, helper],
    items: [...read.items, task],
  });
  renderWithClient(<ChildThreadPanel sessionId={PM} threadId={helper.id} />, client, {
    withRouter: true,
  });

  expect(await screen.findByText("신청한 사람은 12명이에요.")).toBeTruthy();
});

it("opens a closed side chat again from its note and keeps the factory PM chat open", async () => {
  const real = await vi.importActual<typeof import("sonner")>("sonner");
  toast.mockImplementation(real.toast);
  render(<real.Toaster />);
  const { client, startSideChat, answer } = await started();
  renderApp(client, `/projects/${PROJECT}/factory/view`, 390);
  fireEvent.click(await screen.findByTestId("factory-view-chat-open"));
  await askBtw();
  await waitFor(() => expect(startSideChat).toHaveBeenCalled());
  act(() => answer());
  await screen.findByTestId("side-chat-panel");
  fireEvent.click(screen.getByRole("button", { name: "잠깐 물어보기 닫기" }));
  const reopen = await screen.findByRole("button", { name: "다시 열기" });
  expect(reopen.closest("[data-sonner-toast]")?.className).toContain("pointer-events-auto");

  await act(() => new Promise((done) => setTimeout(done, 0)));
  reopen.setPointerCapture = () => {};
  fireEvent.pointerDown(reopen);
  fireEvent.click(reopen);

  expect(await screen.findByTestId("side-chat-panel")).toBeTruthy();
  expect(screen.getByText("Project manager chat")).toBeTruthy();
  act(() => void real.toast.dismiss());
});

const SCREENS: [string, string][] = [
  ["the project chat", `/projects/${PROJECT}`],
  ["the factory view", `/projects/${PROJECT}/factory/view`],
];

async function openAnswerMenu() {
  const menus = await screen.findAllByRole("button", { name: "답변 더 보기" });
  fireEvent.keyDown(menus.at(-1) as HTMLElement, { key: "Enter" });
}

function panelTabs() {
  const column = screen.getByTestId("side-chat-panel").closest("aside") as HTMLElement;
  return within(column).getAllByRole("tab");
}

describe.each(SCREENS)("a side chat beside %s", (name, path) => {
  beforeEach(() => {
    vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(800);
    vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(800);
  });

  it("does not open by itself", async () => {
    const { client } = await world(askedChat);
    renderApp(client, path);
    await screen.findAllByRole("button", { name: "답변 더 보기" });
    expect(panel()).toBeNull();
    expect(screen.queryByRole("button", { name: "Close panel" })).toBeNull();
  });

  it.each([PROVIDER, "never-seen"])(
    "opens /btw on the same address with only its own tab for %s",
    async (provider) => {
      const { client, startSideChat, answer } = await started(provider);
      const { router } = renderApp(client, path);
      await askBtw();
      await waitFor(() => expect(startSideChat).toHaveBeenCalledWith(PM, { question: QUESTION }));
      act(() => answer());
      expect(await screen.findByTestId("side-chat-panel")).toBeTruthy();
      expect(router.state.location.href).toBe(path);
      expect(panelTabs()).toHaveLength(1);
    },
  );

  it("offers to ask on the side from an answer and opens it on the same address", async () => {
    const { client, startSideChat, answer } = await started();
    const { router } = renderApp(client, path);
    await openAnswerMenu();
    fireEvent.click(await screen.findByRole("menuitem", { name: "하던 일은 두고 잠깐 물어보기" }));
    await waitFor(() => expect(startSideChat).toHaveBeenCalled());
    act(() => answer());
    expect(await screen.findByTestId("side-chat-panel")).toBeTruthy();
    expect(router.state.location.href).toBe(path);
  });

  it("opens a chat asked before on the same address", async () => {
    const { client } = await world(askedChat);
    const { router } = renderApp(client, path);
    await openAnswerMenu();
    fireEvent.click(
      await screen.findByRole("menuitem", { name: new RegExp(QUESTION.slice(0, -1)) }),
    );
    expect(await screen.findByTestId("side-chat-panel")).toBeTruthy();
    expect(router.state.location.href).toBe(path);
  });

  const shellOnly =
    name === "the project chat" ? ["the keyboard shortcut", "the command palette"] : [];
  const closes = CLOSE_PATHS.filter(([way]) =>
    [
      "the panel's close button",
      "Escape on the phone sheet",
      "the side chat's own close button",
      ...shellOnly,
    ].includes(way),
  );

  it.each(closes)("says once that it closed after %s", async (_way, width, close) => {
    const { client } = await world(askedChat);
    const { router } = renderApp(client, path, width);
    await showSideChat(PM);
    await close();
    await waitFor(() => expect(panel()).toBeNull());
    expect(toast).toHaveBeenCalledTimes(1);
    expect(toast.mock.calls[0]?.[0]).toBe(CLOSED);
    act(() => toast.mock.calls[0]?.[1].action.onClick());
    expect(await screen.findByTestId("side-chat-panel")).toBeTruthy();
    expect(router.state.location.href).toBe(path);
  });

  it("is a sheet on a phone", async () => {
    const { client } = await world(askedChat);
    renderApp(client, path, 390);
    await showSideChat(PM);
    expect(screen.getByTestId("side-chat-panel").closest('[role="dialog"]')).not.toBeNull();
  });

  it("does not stay on a screen without that chat", async () => {
    const { client } = await world(askedChat);
    const { router } = renderApp(client, path);
    await showSideChat(PM);
    await act(async () => {
      router.history.push(`/projects/${PROJECT}?tab=work`);
    });
    await waitFor(() => expect(panel()).toBeNull());
    expect(useLayoutStore.getState().shellSessionId).toBeNull();
  });
});

describe("moving inside the app to a factory view whose status is already loaded", () => {
  const factoryView = `/projects/${PROJECT}/factory/view`;

  it("keeps /btw beside the factory view", async () => {
    const { client, startSideChat, answer } = await started();
    const { router } = renderApp(client, factoryView);
    await screen.findByRole("combobox", { name: "메시지" });
    await act(async () => {
      router.history.push(`/projects/${PROJECT}`);
    });
    await waitFor(() => expect(useLayoutStore.getState().shellSessionId).toBe(PM));
    await act(async () => {
      router.history.push(factoryView);
    });
    await askBtw();
    await waitFor(() => expect(startSideChat).toHaveBeenCalled());
    act(() => answer());
    expect(await screen.findByTestId("side-chat-panel")).toBeTruthy();
    expect(router.state.location.pathname).toBe(factoryView);
  });
});

const ASK_ASIDE = "하던 일은 두고 잠깐 물어보기";

const featureOff = (s: Snapshot): Snapshot => ({
  ...s,
  capabilities: {
    schema: s.capabilities?.schema ?? 1,
    items: {
      ...s.capabilities?.items,
      "sessions.side_chat": { state: "unavailable", reason: "disabled" },
    },
  },
});
const cannotOnlyRead = (s: Snapshot): Snapshot => ({
  ...s,
  runner: {
    ...s.runner,
    providers: s.runner.providers.map((p) =>
      p.id === PROVIDER ? { ...p, capabilities: { ...p.capabilities, readOnly: false } } : p,
    ),
  },
});
const archivedProject = (s: Snapshot): Snapshot => ({
  ...s,
  projects: s.projects.filter((p) => p.id !== PROJECT),
});

const MISSING_PROJECT: Record<string, string> = {
  [`/projects/${PROJECT}`]: "프로젝트를 찾을 수 없습니다",
  [`/projects/${PROJECT}/factory/view`]: "Project not found",
};

async function startedWith(edit: (s: Snapshot) => Snapshot) {
  const made = await started();
  const client: CodeDenClient = {
    ...made.client,
    getSnapshot: async () => edit(await made.client.getSnapshot()),
  };
  return { ...made, client };
}

describe.each(SCREENS)("what keeps a side chat closed beside %s", (_name, path) => {
  beforeEach(() => {
    vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(800);
    vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(800);
  });

  it("does not offer or start it when the server turns the feature off", async () => {
    const { client, startSideChat } = await startedWith(featureOff);
    renderApp(client, path);
    await openAnswerMenu();
    await screen.findByRole("menu");
    expect(screen.queryByRole("menuitem", { name: ASK_ASIDE })).toBeNull();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    await askBtw();
    await waitFor(() => expect(toast.error).toHaveBeenCalled());
    expect(startSideChat).not.toHaveBeenCalled();
    expect(panel()).toBeNull();
  });

  it("says why and does not start it for an AI that cannot only read", async () => {
    const { client, startSideChat } = await startedWith(cannotOnlyRead);
    renderApp(client, path);
    await openAnswerMenu();
    const entry = await screen.findByRole("menuitem", { name: new RegExp(ASK_ASIDE) });
    expect(entry.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(entry);
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    await askBtw();
    await waitFor(() =>
      expect(toast.error).toHaveBeenCalledWith("이 AI는 읽기만 하는 대화를 열 수 없어요."),
    );
    expect(startSideChat).not.toHaveBeenCalled();
    expect(panel()).toBeNull();
  });

  it("has no way to ask in an archived project", async () => {
    const { client, startSideChat } = await startedWith(archivedProject);
    renderApp(client, path);
    expect(await screen.findByText(MISSING_PROJECT[path] as string)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "답변 더 보기" })).toBeNull();
    expect(screen.queryByRole("combobox", { name: "메시지" })).toBeNull();
    expect(startSideChat).not.toHaveBeenCalled();
    expect(panel()).toBeNull();
  });
});

describe("screens that already had a side chat", () => {
  it.each([
    ["the PM screen", `/projects/${PROJECT}/pm`],
    ["a session", `/sessions/${PM}`],
  ])("still opens it on %s", async (_name, path) => {
    const { client } = await world(askedChat);
    const { router } = renderApp(client, path);
    await showSideChat(PM);
    expect(router.state.location.pathname).toBe(path);
  });

  it("still opens the home chat's on the home screen", async () => {
    const { client, parent } = await world(askedChat, "s-orchestrator");
    const set = await client.getSnapshot();
    renderApp(
      {
        ...client,
        getSnapshot: async () => ({
          ...set,
          settings: { ...set.settings, setup: { completed: true, completedAt: day(1) } },
        }),
      },
      "/home",
    );
    await showSideChat(parent.id);
    expect(panel()).toBeTruthy();
  });

  it("returns focus to the main composer when Escape closes a phone side chat opened from the answer menu, and keeps returning to a visible opener", async () => {
    const heightSpy = vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(800);
    const widthSpy = vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(800);
    const opener = document.createElement("button");
    opener.textContent = "reopen";
    document.body.appendChild(opener);
    try {
      const { client } = await world(askedChat);
      renderApp(client, `/projects/${PROJECT}`, 390);
      const composer = await screen.findByRole("combobox", { name: "메시지" });
      await openAnswerMenu();
      const menuItem = await screen.findByRole("menuitem", {
        name: new RegExp(QUESTION.slice(0, -1)),
      });
      menuItem.focus();
      fireEvent.click(menuItem);
      const side = await screen.findByTestId("side-chat-panel");
      expect(side.closest('[role="dialog"]')).not.toBeNull();
      fireEvent.keyDown(side, { key: "Escape" });
      await waitFor(() => expect(panel()).toBeNull());
      await waitFor(() => expect(document.activeElement).toBe(composer));

      opener.focus();
      act(() => useLayoutStore.getState().openSideChat(PM, SIDE));
      const reopened = await screen.findByTestId("side-chat-panel");
      fireEvent.keyDown(reopened, { key: "Escape" });
      await waitFor(() => expect(panel()).toBeNull());
      await waitFor(() => expect(document.activeElement).toBe(opener));
    } finally {
      opener.remove();
      heightSpy.mockRestore();
      widthSpy.mockRestore();
    }
  });
});

it("reopens the side chat sheet on the first shortcut press after adding an answer on a narrow screen, and keeps the inline panel open on desktop", async () => {
  const reply = "정원에서 신청한 사람 수를 빼요.";
  const made = await world(askedChat);
  const sideSession = made.chats[0] as Session;
  const repliedSnapshot: SessionSnapshot = {
    ...snapshotOf(sideSession, 1),
    items: [
      {
        sessionId: SIDE,
        threadId: sideSession.rootThreadId as string,
        turnId: `${SIDE}-turn-0`,
        position: 0,
        item: {
          id: "i-side-reply",
          kind: "assistant_message",
          status: "completed",
          text: reply,
        },
        createdAt: day(2),
        updatedAt: day(2),
      },
    ],
  };
  const client: CodeDenClient = {
    ...made.client,
    getSessionSnapshot: async (id, query) =>
      id === SIDE ? repliedSnapshot : made.client.getSessionSnapshot(id, query),
  };

  const narrow = renderApp(client, `/sessions/${made.parent.id}`, 390);
  await showSideChat(made.parent.id);
  useComposerStore.getState().setText(made.parent.id, "기존 초안");
  const sheet = screen.getByTestId("side-chat-panel").closest('[role="dialog"]') as HTMLElement;
  fireEvent.click(await within(sheet).findByRole("button", { name: "본 대화에 넣기" }));
  await waitFor(() => expect(panel()).toBeNull());
  expect(useLayoutStore.getState()).toMatchObject({ rightOpen: false, rightSheetOpen: false });
  expect(useLayoutStore.getState().dismissedRightForSession[made.parent.id]).toBe(true);
  const narrowBox = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
  expect(narrowBox.value).toBe(`기존 초안\n\n${reply}`);
  await waitFor(() => expect(document.activeElement).toBe(narrowBox));

  pressToggle();
  expect(await screen.findByTestId("side-chat-panel")).toBeTruthy();
  expect(screen.getByTestId("side-chat-panel").closest('[role="dialog"]')).not.toBeNull();
  narrow.unmount();

  useComposerStore.setState({ drafts: {}, pendingFocus: null });
  useLayoutStore.setState({
    rightOpen: true,
    rightSheetOpen: false,
    sideChat: null,
    activeRightSessionId: null,
    shellSessionId: null,
    dismissedRightForSession: {},
  });

  renderApp(client, `/sessions/${made.parent.id}`, 1440);
  await showSideChat(made.parent.id);
  useComposerStore.getState().setText(made.parent.id, "데스크톱 초안");
  const sidePanel = screen.getByTestId("side-chat-panel");
  fireEvent.click(await within(sidePanel).findByRole("button", { name: "본 대화에 넣기" }));
  expect(panel()).not.toBeNull();
  expect(useLayoutStore.getState().rightOpen).toBe(true);
  const wideBox = screen
    .getAllByRole("combobox", { name: "메시지" })
    .find((box) => !sidePanel.contains(box)) as HTMLTextAreaElement;
  expect(wideBox.value).toBe(`데스크톱 초안\n\n${reply}`);
  await waitFor(() => expect(document.activeElement).toBe(wideBox));
});

it("still opens past side chats from the answer menu on a view-only connection", async () => {
  const { client, parent } = await world(askedChat);
  useConnectionStore.setState({ viewOnly: true });
  renderWithClient(
    <AssistantMessage
      item={{ id: "a1", kind: "assistant_message", status: "completed", text: "답" }}
      streaming={false}
      sessionId={parent.id}
      menuTurnId="turn-1"
    />,
    client,
    { withRouter: true },
  );
  fireEvent.keyDown(await screen.findByRole("button", { name: "답변 더 보기" }), { key: "Enter" });
  expect(screen.queryByRole("menuitem", { name: "하던 일은 두고 잠깐 물어보기" })).toBeNull();
  fireEvent.click(await screen.findByRole("menuitem", { name: new RegExp(QUESTION.slice(0, 3)) }));
  expect(useLayoutStore.getState().sideChat?.sessionId).toBe(SIDE);
});
