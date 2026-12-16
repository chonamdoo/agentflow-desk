import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { StrictMode, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type BotRoomSummary,
  type BotRosterItem,
  BotWorkspace,
} from "@/components/bots/bot-workspace";
import { AmbientTopBar } from "@/components/shell/ambient-bar";
import { Transcript } from "@/components/thread/transcript";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { emptyTranscript } from "@/lib/transcript/reducer";
import { BotsPage } from "@/routes/bots";
import { useBotDraftStore } from "@/stores/bot-drafts";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

const INDEX_CSS_PATH = resolve(import.meta.dirname, "../src/index.css");
const THREAD_VIEW_PATH = resolve(import.meta.dirname, "../src/components/thread/thread-view.tsx");

const mediaListeners = new Set<() => void>();
let currentViewportWidth = 1280;

function installViewportMock(width: number) {
  currentViewportWidth = width;
  Object.defineProperty(window, "innerWidth", {
    configurable: true,
    writable: true,
    value: width,
  });
  vi.spyOn(window, "matchMedia").mockImplementation(
    (query: string) =>
      ({
        get matches() {
          return (
            (query.includes("767.98px") && currentViewportWidth < 768) ||
            (query.includes("1023.98px") && currentViewportWidth < 1024) ||
            (query.includes("1279.98px") && currentViewportWidth < 1280)
          );
        },
        media: query,
        onchange: null,
        addListener: () => {},
        removeListener: () => {},
        addEventListener: (_event: string, listener: EventListenerOrEventListenerObject) => {
          if (typeof listener === "function")
            mediaListeners.add(() => listener(new Event("change")));
        },
        removeEventListener: () => {},
        dispatchEvent: () => false,
      }) as unknown as MediaQueryList,
  );
}

function setViewportWidth(width: number) {
  currentViewportWidth = width;
  Object.defineProperty(window, "innerWidth", {
    configurable: true,
    writable: true,
    value: width,
  });
  for (const notify of mediaListeners) {
    notify();
  }
  window.dispatchEvent(new Event("resize"));
}

const SAMPLE_BOT: BotRosterItem = {
  botId: "bot-deep-drill",
  name: "딥 드릴",
  role: "이슈 분석 · 읽기 전용",
  isPrimary: true,
  status: "thinking",
  autonomyLevel: 1,
  writeMode: "read_only",
  soulSha256: "a".repeat(64),
  modelLabel: "claude",
  harnessLabel: "default",
  ephemeralSessions: [],
  computerState: "idle",
  memoryNotes: [],
  guards: [],
  capabilities: [],
  routines: [],
  deliverables: [],
  vaultCredentialRefs: [],
  usageSummary: { tokens24h: 0, costUsd24h: 0 },
};

const SECOND_BOT: BotRosterItem = {
  ...SAMPLE_BOT,
  botId: "bot-ui-design",
  name: "UI 디자인",
  role: "화면 구성과 사용성 검토",
  isPrimary: false,
  status: "idle",
};

const SAMPLE_ROOM: BotRoomSummary = {
  roomId: "room-release",
  name: "릴리즈 점검",
  memberCount: 2,
  members: [],
  activeChainStatus: "idle",
};

function InPlaceBotSwitchHarness() {
  const [selectedBotId, setSelectedBotId] = useState(SAMPLE_BOT.botId);
  return (
    <div>
      <button
        type="button"
        data-testid="switch-inplace-bot-a"
        onClick={() => setSelectedBotId(SAMPLE_BOT.botId)}
      >
        botA
      </button>
      <button
        type="button"
        data-testid="switch-inplace-bot-b"
        onClick={() => setSelectedBotId(SECOND_BOT.botId)}
      >
        botB
      </button>
      <BotWorkspace
        bots={[SAMPLE_BOT, SECOND_BOT]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        selectedBotId={selectedBotId}
        onSelectBot={setSelectedBotId}
        selectedRoomId={null}
        onSelectRoom={() => {}}
      />
    </div>
  );
}

function HydrationFocusHarness({ keepFocus }: { keepFocus: boolean }) {
  const [bots, setBots] = useState<BotRosterItem[]>([]);
  const stop = (
    <button type="button" data-testid="hydrate-stop" onClick={() => setBots([SAMPLE_BOT])}>
      stop
    </button>
  );
  return (
    <div>
      {keepFocus ? <div data-keep-focus>{stop}</div> : stop}
      <BotWorkspace
        bots={bots}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        selectedBotId={bots[0]?.botId}
        onSelectBot={() => {}}
        selectedRoomId={null}
        onSelectRoom={() => {}}
      />
    </div>
  );
}

function renderBotsWithRoutes(
  initialPath: string,
  bots: BotRosterItem[] = [SAMPLE_BOT, SECOND_BOT],
  strict = false,
) {
  const rootRoute = createRootRoute({ component: () => <Outlet /> });
  const botsListRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/bots",
    component: () => <BotsPage initialBots={bots} initialRooms={[SAMPLE_ROOM]} />,
  });
  const botDetailRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/bots/$botId",
    component: () => {
      const { botId } = botDetailRoute.useParams();
      return (
        <BotsPage key={botId} routeBotId={botId} initialBots={bots} initialRooms={[SAMPLE_ROOM]} />
      );
    },
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([botsListRoute, botDetailRoute]),
    history: createMemoryHistory({ initialEntries: [initialPath] }),
  });
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const tree = (
    <ClientProvider client={createMockClient()}>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>
  );
  const view = render(strict ? <StrictMode>{tree}</StrictMode> : tree);
  return { ...view, router };
}

function splitTopLevel(selector: string, isSeparator: (ch: string) => boolean): string[] {
  const parts: string[] = [];
  let depth = 0;
  let current = "";
  for (const ch of selector) {
    if (ch === "(" || ch === "[") depth++;
    else if (ch === ")" || ch === "]") depth--;
    if (depth === 0 && isSeparator(ch)) {
      parts.push(current);
      current = "";
    } else {
      current += ch;
    }
  }
  parts.push(current);
  return parts.map((part) => part.trim()).filter(Boolean);
}

function stripNested(compound: string): string {
  let depth = 0;
  let out = "";
  for (const ch of compound) {
    if (ch === "(" || ch === "[") depth++;
    if (depth === 0) out += ch;
    if (ch === ")" || ch === "]") depth--;
  }
  return out;
}

function composerSubjectSelectors(block: string): string[] {
  const offenders: string[] = [];
  for (const match of block.matchAll(/([^{};]+)\{/g)) {
    const prelude = match[1].trim();
    if (prelude.startsWith("@")) continue;
    for (const selector of splitTopLevel(prelude, (ch) => ch === ",")) {
      const compounds = splitTopLevel(selector, (ch) => /[\s>+~]/.test(ch));
      const subject = stripNested(compounds.at(-1) ?? "");
      if (/\.message-(dock|box|body)(?![\w-])/.test(subject)) offenders.push(selector);
    }
  }
  return offenders;
}

function extractLayerBlocks(css: string, layerName: string): string[] {
  const blocks: string[] = [];
  const marker = `@layer ${layerName}`;
  let searchFrom = 0;
  while (searchFrom < css.length) {
    const start = css.indexOf(marker, searchFrom);
    if (start === -1) break;
    const braceOpen = css.indexOf("{", start);
    if (braceOpen === -1) break;
    let depth = 0;
    let end = braceOpen;
    for (let i = braceOpen; i < css.length; i++) {
      if (css[i] === "{") depth++;
      else if (css[i] === "}") {
        depth--;
        if (depth === 0) {
          end = i;
          break;
        }
      }
    }
    blocks.push(css.slice(braceOpen + 1, end));
    searchFrom = end + 1;
  }
  return blocks;
}

describe("web #1042 visual parity & Option A handle-owned 1:1 bot drafts", () => {
  afterEach(() => {
    mediaListeners.clear();
    vi.restoreAllMocks();
    useConnectionStore.setState({ auth: "ok", hostInstanceId: null, accountScope: null });
    useBotDraftStore.getState().purgeAll();
  });

  it("aligns ambient-bar, statusbar gap, starter flex-start, session 72px textarea, and mobile composer CSS layers", async () => {
    const css = readFileSync(INDEX_CSS_PATH, "utf8");
    const threadViewSource = readFileSync(THREAD_VIEW_PATH, "utf8");

    expect(css).toContain('[data-e810-shell="true"] [data-testid="ambient-footer"].statusbar {');
    expect(css).toContain("gap: var(--s2u);");
    expect(css).toContain(".request-example {\n    justify-content: flex-start;");
    expect(css).toContain(
      '[data-composer-surface="session"] .message-body {\n    min-height: var(--s9u);',
    );
    expect(css).toContain(
      "padding: var(--s2u) var(--s3_5u) max(var(--s3u), env(safe-area-inset-bottom));",
    );
    expect(css).toContain("border-radius: var(--r-composer);");
    expect(css).toContain("min-height: var(--s8u);");

    const utilityBlocks = extractLayerBlocks(css, "utilities");
    expect(utilityBlocks.length).toBeGreaterThan(0);
    for (const block of utilityBlocks) {
      expect(composerSubjectSelectors(block)).toEqual([]);
    }

    const mobileComposerStart = css.lastIndexOf("@media (width < 48rem)");
    const lastLayerComponents = css.lastIndexOf("@layer components");
    const lastLayerUtilities = css.lastIndexOf("@layer utilities");
    expect(mobileComposerStart).toBeGreaterThan(lastLayerComponents);
    expect(lastLayerUtilities).toBeLessThan(lastLayerComponents);

    expect(threadViewSource).toContain(
      'data-composer-surface={session.role === "orchestrator" ? "home" : "session"}',
    );

    renderWithClient(<AmbientTopBar enableLiveEstopStatus={false} />, createMockClient(), {
      withRouter: true,
    });
    const bar = await screen.findByTestId("ambient-bar");
    expect(bar.className).toContain("pl-[var(--s4u)]");
    expect(bar.className).toContain("gap-[var(--s2u)]");
    expect(bar.className).toContain("text-[length:var(--t-body)]");
  });

  it("lets Transcript contentClassName override default max-w-[808px] px-6 without responsive padding leakage", () => {
    const baseState = emptyTranscript("session-1");
    const defaultView = renderWithClient(
      <Transcript transcript={baseState} threadId="root" sessionId="session-1" />,
    );
    const defaultInner = defaultView.getByTestId("transcript-scroll").firstElementChild;
    expect(defaultInner?.className).toContain("max-w-[808px]");
    expect(defaultInner?.className).toContain("px-6");
    expect(defaultInner?.className).not.toContain("md:px-px");
    defaultView.unmount();

    const sidePanelView = renderWithClient(
      <Transcript
        transcript={baseState}
        threadId="root"
        sessionId="session-1"
        contentClassName="max-w-none px-4 pt-4"
      />,
    );
    const sideInner = sidePanelView.getByTestId("transcript-scroll").firstElementChild;
    expect(sideInner?.className).toContain("max-w-none");
    expect(sideInner?.className).toContain("px-4");
    expect(sideInner?.className).not.toContain("px-6");
    expect(sideInner?.className).not.toContain("max-w-[808px]");
    sidePanelView.unmount();

    const quickChatView = renderWithClient(
      <Transcript
        transcript={baseState}
        threadId="root"
        sessionId="session-1"
        contentClassName="max-w-none px-3 pt-3 pb-2 text-[13px]"
      />,
    );
    const quickInner = quickChatView.getByTestId("transcript-scroll").firstElementChild;
    expect(quickInner?.className).toContain("max-w-none");
    expect(quickInner?.className).toContain("px-3");
    expect(quickInner?.className).not.toContain("px-6");
  });

  it("preserves 1:1 bot draft across /bots -> /bots/$botId, isolates targets/logout, and keeps mobile list clean", async () => {
    useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-a", accountScope: "acct-a" });
    installViewportMock(1280);
    vi.spyOn(globalThis, "fetch").mockImplementation((input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/api/bots/templates")) {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              templates: [],
              categories: [{ id: "all", labelKo: "전체" }],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          ),
        );
      }
      return Promise.resolve(
        new Response(JSON.stringify({}), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      );
    });

    const view = renderBotsWithRoutes("/bots");
    const desktopInput = (await screen.findByTestId("bot-run-prompt-input")) as HTMLTextAreaElement;
    fireEvent.focus(desktopInput);
    fireEvent.change(desktopInput, {
      target: { value: "라우트 이동 초안 유지", selectionStart: 6 },
    });
    expect(desktopInput.value).toBe("라우트 이동 초안 유지");

    await act(async () => {
      setViewportWidth(390);
    });
    expect(await screen.findByTestId("mobile-bots-list")).toBeTruthy();
    expect(screen.queryByTestId("bot-run-prompt-input")).toBeNull();

    const botRow = screen.getByTestId(`mobile-bot-row-${SAMPLE_BOT.botId}`);
    const roomRow = screen.getByTestId(`mobile-room-row-${SAMPLE_ROOM.roomId}`);
    expect(botRow.querySelector("[data-bot-state]")?.getAttribute("data-bot-state")).toBe(
      "WORKING",
    );
    expect(botRow.querySelector("svg.lucide-chevron-right")?.getAttribute("aria-hidden")).toBe(
      "true",
    );
    for (const icon of roomRow.querySelectorAll("svg")) {
      expect(icon.getAttribute("aria-hidden")).toBe("true");
    }

    fireEvent.click(screen.getByTestId("open-templates-gallery-btn"));
    fireEvent.click(await screen.findByTestId("template-category-my_bots"));
    fireEvent.click(await screen.findByTestId("picker-open-my-bot-btn"));

    await waitFor(() => {
      expect(view.router.state.location.pathname).toBe(`/bots/${SAMPLE_BOT.botId}`);
    });
    const detailInput = (await screen.findByTestId("bot-run-prompt-input")) as HTMLTextAreaElement;
    expect(detailInput.value).toBe("라우트 이동 초안 유지");

    await act(async () => {
      await view.router.navigate({ to: "/bots/$botId", params: { botId: SECOND_BOT.botId } });
    });
    const secondInput = (await screen.findByTestId("bot-run-prompt-input")) as HTMLTextAreaElement;
    expect(secondInput.value).toBe("");

    await act(async () => {
      useConnectionStore.getState().setAuth("unauthorized");
      useConnectionStore.getState().setAuth("ok");
      await view.router.navigate({ to: "/bots/$botId", params: { botId: SAMPLE_BOT.botId } });
    });
    const postLogoutInput = (await screen.findByTestId(
      "bot-run-prompt-input",
    )) as HTMLTextAreaElement;
    expect(postLogoutInput.value).toBe("");
    view.unmount();
  });

  it("keeps typing, caret, and draft ownership under StrictMode double render", async () => {
    useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-a", accountScope: "acct-a" });
    installViewportMock(1280);
    vi.spyOn(globalThis, "fetch").mockImplementation(() =>
      Promise.resolve(
        new Response(JSON.stringify({ templates: [], categories: [] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      ),
    );
    renderBotsWithRoutes("/bots", [SAMPLE_BOT, SECOND_BOT], true);
    const input = (await screen.findByTestId("bot-run-prompt-input")) as HTMLTextAreaElement;

    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "스트릭트", selectionStart: 4 } });
    expect(input.value).toBe("스트릭트");
    fireEvent.change(input, { target: { value: "스트릭트 모드 입력", selectionStart: 9 } });
    expect(input.value).toBe("스트릭트 모드 입력");
    expect(input.selectionStart).toBe(9);
  });

  it("does not steal focus when blurred or on cold-boot hostInstanceId discovery, and rejects stale 500 restore", async () => {
    useConnectionStore.setState({ auth: "ok", hostInstanceId: null, accountScope: null });
    installViewportMock(1280);

    let resolveStaleFailure: ((res: Response) => void) | null = null;
    vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes(`/api/bots/${SAMPLE_BOT.botId}/messages`) && init?.method === "POST") {
        return new Promise<Response>((resolve) => {
          resolveStaleFailure = resolve;
        });
      }
      return Promise.resolve(
        new Response(JSON.stringify({}), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      );
    });

    const view = renderBotsWithRoutes("/bots");
    const promptInput = (await screen.findByTestId("bot-run-prompt-input")) as HTMLTextAreaElement;
    const otherButton = screen.getByTestId("open-create-bot-btn");

    fireEvent.focus(promptInput);
    fireEvent.change(promptInput, { target: { value: "블러 유지 초안", selectionStart: 3 } });
    fireEvent.blur(promptInput, { relatedTarget: otherButton });
    otherButton.focus();
    expect(document.activeElement).toBe(otherButton);

    await act(async () => {
      useConnectionStore.getState().setHostMode("normal", "host-bg-1");
    });
    expect(document.activeElement).toBe(otherButton);
    expect(promptInput.value).toBe("블러 유지 초안");

    await act(async () => {
      setViewportWidth(390);
    });
    expect(await screen.findByTestId("mobile-bots-list")).toBeTruthy();
    await act(async () => {
      setViewportWidth(1280);
    });
    const restoredInput = (await screen.findByTestId(
      "bot-run-prompt-input",
    )) as HTMLTextAreaElement;
    expect(restoredInput.value).toBe("블러 유지 초안");
    expect(document.activeElement).not.toBe(restoredInput);

    fireEvent.change(restoredInput, { target: { value: "지연 실패 예정 초안" } });
    fireEvent.click(screen.getByTestId("bot-run-submit-btn"));
    await waitFor(() => {
      expect(resolveStaleFailure).not.toBeNull();
    });

    await act(async () => {
      await view.router.navigate({ to: "/bots/$botId", params: { botId: SAMPLE_BOT.botId } });
    });
    const detailInput = (await screen.findByTestId("bot-run-prompt-input")) as HTMLTextAreaElement;
    expect(detailInput.value).toBe("");
    fireEvent.change(detailInput, { target: { value: "새로 작성 중인 다음 초안" } });
    expect(detailInput.value).toBe("새로 작성 중인 다음 초안");

    const restoreSpy = vi.spyOn(useBotDraftStore.getState(), "restoreFailedSubmit");
    await act(async () => {
      resolveStaleFailure?.(
        new Response(JSON.stringify({ error: { code: "internal", message: "stale failure" } }), {
          status: 500,
          headers: { "content-type": "application/json" },
        }),
      );
      await Promise.resolve();
    });
    await waitFor(() => {
      expect(restoreSpy).toHaveBeenCalled();
    });
    expect(restoreSpy).toHaveLastReturnedWith(false);
    expect(detailInput.value).toBe("새로 작성 중인 다음 초안");
    view.unmount();
  });

  it("blocks zero-byte leakage from IME mid-composition across account/host switch, logout, same-account re-login, late compositionEnd, trailing change, and deferred blur rAF while preserving cold-boot re-key and botA->botB isolation", async () => {
    const authTransitions = [
      {
        label: "acct-switch",
        run: () => useConnectionStore.getState().setAccountScope("acct-2"),
      },
      {
        label: "host-switch",
        run: () => useConnectionStore.getState().setHostMode("normal", "host-2"),
      },
      {
        label: "logout",
        run: () => useConnectionStore.getState().setAuth("unauthorized"),
      },
      {
        label: "same-account-relogin",
        run: () => {
          useConnectionStore.getState().setAuth("unauthorized");
          useConnectionStore.setState({
            auth: "ok",
            hostInstanceId: "host-1",
            accountScope: "acct-1",
          });
        },
      },
    ];

    for (const transition of authTransitions) {
      useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-1", accountScope: "acct-1" });
      useBotDraftStore.getState().purgeAll();
      const rafState: { cb: FrameRequestCallback | null } = { cb: null };
      vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
        rafState.cb = cb;
        return 88;
      });
      const cancelRafSpy = vi.spyOn(window, "cancelAnimationFrame").mockImplementation(() => {});

      const harness = renderWithClient(<InPlaceBotSwitchHarness />, createMockClient(), {
        withRouter: true,
      });
      const staleTextarea = (await screen.findByTestId(
        "bot-run-prompt-input",
      )) as HTMLTextAreaElement;
      fireEvent.focus(staleTextarea);
      fireEvent.compositionStart(staleTextarea);
      Object.defineProperty(staleTextarea, "value", {
        configurable: true,
        writable: true,
        value: `${transition.label}-미확정IME`,
      });
      fireEvent.compositionUpdate(staleTextarea, { data: `${transition.label}-미확정IME` });
      fireEvent.blur(staleTextarea, { relatedTarget: null });
      const pendingBlurRaf = rafState.cb;
      expect(pendingBlurRaf).not.toBeNull();
      expect(useBotDraftStore.getState().hasPendingComposition()).toBe(true);

      await act(async () => {
        transition.run();
      });

      expect(useBotDraftStore.getState().entries).toEqual({});
      expect(useBotDraftStore.getState().hasPendingComposition()).toBe(false);

      fireEvent.compositionEnd(staleTextarea, { data: `${transition.label}-늦은조합` });
      fireEvent.change(staleTextarea, { target: { value: `${transition.label}-후속변경` } });
      await act(async () => {
        pendingBlurRaf?.(16);
      });
      fireEvent.click(screen.getByTestId("switch-inplace-bot-b"));

      expect(useBotDraftStore.getState().entries).toEqual({});
      const freshTextarea = (await screen.findByTestId(
        "bot-run-prompt-input",
      )) as HTMLTextAreaElement;
      expect(freshTextarea).not.toBe(staleTextarea);
      expect(freshTextarea.value).toBe("");

      fireEvent.blur(freshTextarea, { relatedTarget: null });
      harness.unmount();
      expect(cancelRafSpy).toHaveBeenCalledWith(88);
      vi.restoreAllMocks();
    }

    useConnectionStore.setState({ auth: "ok", hostInstanceId: null, accountScope: null });
    useBotDraftStore.getState().purgeAll();
    const coldRafState: { cb: FrameRequestCallback | null } = { cb: null };
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      coldRafState.cb = cb;
      return 91;
    });
    const coldHarness = renderWithClient(<InPlaceBotSwitchHarness />, createMockClient(), {
      withRouter: true,
    });
    const inputA = (await screen.findByTestId("bot-run-prompt-input")) as HTMLTextAreaElement;
    fireEvent.focus(inputA);
    fireEvent.compositionStart(inputA);
    Object.defineProperty(inputA, "value", {
      configurable: true,
      writable: true,
      value: "콜드부트조합",
    });
    fireEvent.compositionUpdate(inputA, { data: "콜드부트조합" });
    await act(async () => {
      useConnectionStore.getState().setHostMode("normal", "host-cold-1");
    });
    fireEvent.click(screen.getByTestId("switch-inplace-bot-b"));
    const inputB = (await screen.findByTestId("bot-run-prompt-input")) as HTMLTextAreaElement;
    expect(inputB).not.toBe(inputA);
    expect(inputB.value).toBe("");

    fireEvent.click(screen.getByTestId("switch-inplace-bot-a"));
    const inputARestored = (await screen.findByTestId(
      "bot-run-prompt-input",
    )) as HTMLTextAreaElement;
    expect(inputARestored.value).toBe("콜드부트조합");
    coldHarness.unmount();
  });

  it("flushes mid-IME composition before same-bot /bots -> /bots/$botId remount under StrictMode while blocking logout, account-switch, and host-switch leakage", async () => {
    installViewportMock(1280);
    vi.spyOn(globalThis, "fetch").mockImplementation(() =>
      Promise.resolve(
        new Response(JSON.stringify({ templates: [], categories: [] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      ),
    );

    for (const strict of [false, true]) {
      useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-a", accountScope: "acct-a" });
      useBotDraftStore.getState().purgeAll();

      const view = renderBotsWithRoutes("/bots", [SAMPLE_BOT, SECOND_BOT], strict);
      const listInput = (await screen.findByTestId("bot-run-prompt-input")) as HTMLTextAreaElement;
      fireEvent.focus(listInput);
      fireEvent.compositionStart(listInput);
      Object.defineProperty(listInput, "value", {
        configurable: true,
        writable: true,
        value: strict ? "스트릭트미확정조합" : "일반미확정조합",
      });
      fireEvent.compositionUpdate(listInput, {
        data: strict ? "스트릭트미확정조합" : "일반미확정조합",
      });
      expect(useBotDraftStore.getState().hasPendingComposition()).toBe(true);
      expect(useBotDraftStore.getState().entries).toEqual({});

      await act(async () => {
        await view.router.navigate({ to: "/bots/$botId", params: { botId: SAMPLE_BOT.botId } });
      });

      const detailInput = (await screen.findByTestId(
        "bot-run-prompt-input",
      )) as HTMLTextAreaElement;
      expect(detailInput).not.toBe(listInput);
      expect(detailInput.value).toBe(strict ? "스트릭트미확정조합" : "일반미확정조합");
      expect(useBotDraftStore.getState().hasPendingComposition()).toBe(false);
      view.unmount();
    }

    const leakTransitions = [
      {
        label: "logout",
        run: () => {
          useConnectionStore.getState().setAuth("unauthorized");
          useConnectionStore.setState({
            auth: "ok",
            hostInstanceId: "host-a",
            accountScope: "acct-a",
          });
        },
      },
      {
        label: "account-switch",
        run: () => useConnectionStore.getState().setAccountScope("acct-b"),
      },
      {
        label: "host-switch",
        run: () => useConnectionStore.getState().setHostMode("normal", "host-b"),
      },
    ];

    for (const transition of leakTransitions) {
      useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-a", accountScope: "acct-a" });
      useBotDraftStore.getState().purgeAll();

      const view = renderBotsWithRoutes("/bots", [SAMPLE_BOT, SECOND_BOT], true);
      const listInput = (await screen.findByTestId("bot-run-prompt-input")) as HTMLTextAreaElement;
      fireEvent.focus(listInput);
      fireEvent.compositionStart(listInput);
      Object.defineProperty(listInput, "value", {
        configurable: true,
        writable: true,
        value: `${transition.label}-미확정비밀`,
      });
      fireEvent.compositionUpdate(listInput, { data: `${transition.label}-미확정비밀` });
      expect(useBotDraftStore.getState().hasPendingComposition()).toBe(true);

      await act(async () => {
        transition.run();
        await view.router.navigate({ to: "/bots/$botId", params: { botId: SAMPLE_BOT.botId } });
      });

      expect(useBotDraftStore.getState().entries).toEqual({});
      expect(useBotDraftStore.getState().hasPendingComposition()).toBe(false);
      const detailInput = (await screen.findByTestId(
        "bot-run-prompt-input",
      )) as HTMLTextAreaElement;
      expect(detailInput.value).toBe("");
      view.unmount();
    }
  });
  it.each([
    [true, "hydrate-stop"],
    [false, "bot-run-prompt-input"],
  ])(
    "keeps operator focus when late hydration activates a bot (keep-focus=%s)",
    async (keepFocus, focusedId) => {
      renderWithClient(<HydrationFocusHarness keepFocus={keepFocus} />, createMockClient(), {
        withRouter: true,
      });
      const stop = await screen.findByTestId("hydrate-stop");
      stop.focus();
      fireEvent.click(stop);
      const input = await screen.findByTestId("bot-run-prompt-input");
      await waitFor(() => expect(document.activeElement).toBe(screen.getByTestId(focusedId)));
      expect((input as HTMLTextAreaElement).disabled).toBe(false);
    },
  );
});
