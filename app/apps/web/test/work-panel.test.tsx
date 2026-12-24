import { isWorkTaskSession, WORK_TASKS_CAPABILITY } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { translate } from "@/lib/i18n";
import { startRealtime } from "@/lib/realtime";
import { createAppRouter } from "@/router";
import { useComposerStore } from "@/stores/composer";
import { useLayoutStore } from "@/stores/layout";
import { useLocaleStore } from "@/stores/locale";
import { useWorkSeenStore } from "@/stores/work-seen";
import "./focused-deeplink-setup";

const t = (key: Parameters<typeof translate>[1], params?: Parameters<typeof translate>[2]) =>
  translate("en", key, params);

function setWidth(width: number) {
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: width });
  vi.spyOn(window, "matchMedia").mockImplementation((query: string) => {
    const max = /max-width:\s*([\d.]+)px/.exec(query)?.[1];
    return {
      matches: max !== undefined && width <= Number(max),
      media: query,
      onchange: null,
      addListener: () => {},
      removeListener: () => {},
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    } as MediaQueryList;
  });
}

let stop: (() => void) | undefined;

async function openApp(
  opts: { client?: CodeDenClient; width?: number; path?: (projectId: string) => string } = {},
) {
  setWidth(opts.width ?? 1440);
  const client = opts.client ?? createMockClient();
  const snapshot = await client.getSnapshot();
  const pm = snapshot.sessions.find((s) => s.role === "pm" && !s.archivedAt && s.projectId);
  if (!pm?.projectId) throw new Error("expected a PM conversation");
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  stop = startRealtime(client, queryClient);
  const router = createAppRouter(
    createMemoryHistory({
      initialEntries: [opts.path?.(pm.projectId) ?? `/projects/${pm.projectId}/pm`],
    }),
  );
  render(
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
  await screen.findByLabelText(
    t("composer.messageAria"),
    { exact: true, selector: "textarea" },
    { timeout: 10_000 },
  );
  return { client, router, pm, projectId: pm.projectId };
}

async function send(text: string) {
  const box = screen.getByLabelText(t("composer.messageAria"), {
    exact: true,
    selector: "textarea",
  });
  await act(async () => {
    fireEvent.change(box, { target: { value: text } });
  });
  await act(async () => {
    fireEvent.keyDown(box, { key: "Enter" });
  });
}

async function approvePlan() {
  const button = await screen.findByRole("button", { name: t("work.planStart") });
  await waitFor(() => expect(button.hasAttribute("disabled")).toBe(false));
  fireEvent.click(button);
}

async function startSplit(task = "봄밤 낭독회 모집") {
  await send(`/swarm ${task}`);
  await approvePlan();
  await screen.findByTestId("work-pm-chat");
  await screen.findAllByText(new RegExp(t("work.status.needs_review")));
}

const panel = () => screen.queryByTestId("work-panel");
const panelTabs = () =>
  Array.from(
    screen
      .getByRole("tab", { name: t("work.tab") })
      .closest('[role="tablist"]')
      ?.querySelectorAll('[role="tab"]') ?? [],
  ).map((tab) => tab.getAttribute("aria-label"));
const row = (title: string) =>
  within(screen.getByTestId("work-panel")).getByRole("link", { name: new RegExp(`^${title}`) });

beforeEach(() => {
  localStorage.clear();
  useLocaleStore.getState().setLanguage("en");
  useComposerStore.setState({ drafts: {} });
  useWorkSeenStore.setState({ seen: {} });
  useLayoutStore.setState({
    rightTab: "work",
    rightMode: null,
    work: null,
    workPanels: {},
    sideChat: null,
    activeRightSessionId: null,
  });
});

afterEach(() => {
  cleanup();
  stop?.();
  stop = undefined;
});

describe("work panel", () => {
  it("stays shut and silent while the conversation is not split", async () => {
    await openApp();
    expect(panel()).toBeNull();
    expect(screen.queryByTestId("work-strip")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: t("thread.toggleRightPanel") }));
    expect(await screen.findByText(t("work.emptyTitle"))).toBeTruthy();
  });

  it("shows nothing when the server does not have the feature", async () => {
    const base = createMockClient();
    const sent = vi.fn(base.orchestration.send);
    const client = {
      ...base,
      orchestration: { ...base.orchestration, send: sent },
      getSnapshot: async () => {
        const snapshot = await base.getSnapshot();
        const { [WORK_TASKS_CAPABILITY]: _off, ...items } = snapshot.capabilities?.items ?? {};
        return {
          ...snapshot,
          capabilities: { ...snapshot.capabilities, items },
        } as typeof snapshot;
      },
    };
    await openApp({ client });
    expect(screen.queryByRole("button", { name: t("thread.toggleRightPanel") })).toBeNull();
    await send("/swarm 포스터");
    await waitFor(() => expect(sent).toHaveBeenCalled());
    expect(sent.mock.calls[0]?.[2]?.text).toBe("/swarm 포스터");
    expect(panel()).toBeNull();
  });

  it("starts nothing until the plan is approved", async () => {
    const { client, pm } = await openApp();
    await send("/swarm");
    expect(screen.queryByRole("button", { name: t("work.planStart") })).toBeNull();
    await send("/swarm 봄밤 낭독회 모집");
    expect(
      await screen.findByRole("heading", { name: t("work.planTitle", { count: 4 }) }),
    ).toBeTruthy();
    expect(panel()).toBeNull();
    const board = await client.workTasks?.board(pm.id);
    expect(board?.tasks.every((task) => task.status === "not_started")).toBe(true);
    expect((await client.getSnapshot()).sessions.some(isWorkTaskSession)).toBe(false);
    await approvePlan();
    await screen.findByTestId("work-pm-chat");
    expect(screen.queryByText(t("role.swarmStarted", { count: 0 }))).toBeNull();
    expect(row("신청 화면에 모집 기간 표시")).toBeTruthy();
    expect(
      within(screen.getByTestId("work-panel")).getByText(t("work.waitingGroup", { count: 1 })),
    ).toBeTruthy();
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: t("work.planStart") })).toBeNull(),
    );
  });

  it("swaps the middle to the task, keeps the list, and counts new PM answers", async () => {
    const { client, router, pm, projectId } = await openApp();
    await startSplit();
    fireEvent.click(row("신청 화면에 모집 기간 표시"));
    await screen.findByTestId("work-assigned", undefined, { timeout: 10_000 });
    expect(router.state.location.pathname).toMatch(/^\/sessions\//);
    expect(panel()).toBeTruthy();
    expect(screen.queryByTestId("work-back-to-pm")).toBeNull();
    expect(screen.queryByTestId("work-unread")).toBeNull();
    const board = await client.workTasks?.board(pm.id);
    const request = board?.tasks.find((task) => task.ref === "copy")?.request;
    if (!request) throw new Error("expected an open request");
    await act(() =>
      client.respond(request.sessionId, request.id, { kind: "approval", decision: "allow_once" }),
    );
    expect((await screen.findByTestId("work-unread")).textContent).toBe("1");
    fireEvent.click(screen.getByTestId("work-pm-chat"));
    await waitFor(() => expect(router.state.location.pathname).toBe(`/projects/${projectId}/pm`));
    await waitFor(() => expect(screen.queryByTestId("work-unread")).toBeNull());
    expect(panel()).toBeTruthy();
  });

  it("keeps work items, issue or PR, details and side chat beside a task conversation", async () => {
    const { router } = await openApp();
    await startSplit();
    fireEvent.click(row("신청 화면에 모집 기간 표시"));
    await screen.findByTestId("work-assigned", undefined, { timeout: 10_000 });
    expect(panelTabs()).toEqual([t("work.tab"), "Work Items", "Issue / PR", "Details"]);
    fireEvent.click(screen.getByRole("tab", { name: "Details" }));
    expect(await screen.findByTestId("details-panel")).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: "Issue / PR" }));
    await waitFor(() => expect(screen.queryByTestId("details-panel")).toBeNull());
    expect(screen.getByRole("tab", { name: "Issue / PR" }).getAttribute("aria-selected")).toBe(
      "true",
    );
    const taskSessionId = router.state.location.pathname.split("/")[2] ?? "";
    act(() => useLayoutStore.getState().openSideChat(taskSessionId, "side-of-task"));
    expect(panelTabs()[0]).toBe(t("sideChat.title"));
  });

  it("adds no session tabs to the PM conversation", async () => {
    await openApp();
    await startSplit();
    expect(panelTabs()).toEqual([t("work.tab")]);
  });

  it("answers from the conversation and folds finished work away", async () => {
    const { client, pm } = await openApp();
    const respond = vi.spyOn(client, "respond");
    await startSplit();
    fireEvent.click(
      await screen.findByRole("button", { name: t("work.choose", { title: "B안" }) }),
    );
    await waitFor(() =>
      expect(respond).toHaveBeenCalledWith(expect.any(String), expect.any(String), {
        kind: "answer",
        answers: { choice: ["b"] },
      }),
    );
    const finished = await screen.findByRole("button", {
      name: t("work.finishedGroup", { count: 1 }),
    });
    expect(finished.getAttribute("aria-expanded")).toBe("false");
    expect(within(screen.getByTestId("work-panel")).queryByText("포스터 시안")).toBeNull();
    fireEvent.click(finished);
    expect(row("포스터 시안")).toBeTruthy();
    const waiting = (await client.workTasks?.board(pm.id))?.tasks.find(
      (entry) => entry.ref === "publish",
    );
    expect(waiting?.status).toBe("waiting");
  });

  it("closes into the summary strip when the window drops below 1180px", async () => {
    await openApp();
    await startSplit();
    expect(panel()).toBeTruthy();
    expect(screen.queryByTestId("work-strip")).toBeNull();
    act(() => {
      setWidth(1179);
      window.dispatchEvent(new Event("resize"));
    });
    await waitFor(() => expect(panel()).toBeNull());
    expect(screen.queryByRole("dialog")).toBeNull();
    const strip = await screen.findByTestId("work-strip");
    expect(strip.textContent).toContain(t("work.stripNeeds", { count: 2, total: 4 }));
    expect(
      screen.getByLabelText(t("composer.messageAria"), { exact: true, selector: "textarea" }),
    ).toBeTruthy();
    fireEvent.click(strip);
    await waitFor(() => expect(panel()).toBeTruthy());
    expect(within(screen.getByRole("dialog")).getByTestId("work-panel")).toBeTruthy();
    act(() => {
      setWidth(1440);
      window.dispatchEvent(new Event("resize"));
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(panel()).toBeTruthy();
  });

  it("offers a way back to the PM on a phone, where the list is not beside it", async () => {
    const { router, projectId } = await openApp({ width: 390 });
    await send("/swarm 봄밤 낭독회 모집");
    await approvePlan();
    fireEvent.click(await screen.findByTestId("work-strip"));
    await screen.findByTestId("work-panel");
    fireEvent.click(row("신청 화면에 모집 기간 표시"));
    const back = await screen.findByTestId("work-back-to-pm", undefined, { timeout: 10_000 });
    expect(panel()).toBeNull();
    fireEvent.click(back);
    await waitFor(() => expect(router.state.location.pathname).toBe(`/projects/${projectId}/pm`));
  });
});
