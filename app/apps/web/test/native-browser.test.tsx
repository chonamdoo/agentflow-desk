import {
  type BrowserServerMessage,
  CAPABILITIES_SCHEMA,
  type CodedenDesktopApi,
  type CodedenDesktopBrowserApi,
  NATIVE_BROWSER_APP_SHORTCUTS,
  type NativeBrowserShortcut,
  type Snapshot,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, renderHook, screen } from "@testing-library/react";
import type { ReactNode } from "react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { browserSocketQuery, openBrowserSocket } from "@/lib/api/browser-channel";
import type { BrowserChannel, BrowserConnection } from "@/lib/api/feature-apis";
import { createMockClient } from "@/lib/api/mock";
import {
  isOccluded,
  overlayElements,
  overlayRects,
  placementKey,
  toNativeBounds,
} from "@/lib/native-browser";
import { selectPlatform } from "@/lib/platform";
import { snapshotKey } from "@/lib/queries";
import { SHORTCUTS } from "@/lib/shortcuts";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";

const bridge = vi.hoisted(() => ({ current: null as CodedenDesktopBrowserApi | null }));
vi.mock("@/lib/platform", async (importActual) => {
  const actual = await importActual<typeof import("@/lib/platform")>();
  return {
    ...actual,
    platform: {
      ...actual.platform,
      get nativeBrowser() {
        return bridge.current;
      },
    },
  };
});

const { BrowserPanel } = await import("@/components/workbench/browser-panel");
const { useSessionBrowser } = await import("@/components/workbench/browser/use-session-browser");
const { NativeBrowserView } = await import("@/components/workbench/browser/native-browser-view");

type Box = { x: number; y: number; width: number; height: number };
const rect = (b: Box) =>
  ({ ...b, top: b.y, left: b.x, right: b.x + b.width, bottom: b.y + b.height }) as DOMRect;

/** Give an element a layout box (jsdom has none). */
function place(el: Element, box: Box) {
  el.getBoundingClientRect = () => rect(box);
}

describe("overlays over a native view", () => {
  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("counts portals and toasts, never the app root or the portal holding the view", () => {
    document.body.innerHTML = `
      <div id="root"><ol><li data-sonner-toast></li></ol></div>
      <div id="menu"></div>
      <div id="sheet"><div id="host"></div></div>
      <script></script>`;
    const host = document.getElementById("host") as Element;
    const ids = overlayElements(document, host).map((e) => e.id || e.tagName.toLowerCase());
    expect(ids).toEqual(["menu", "li"]);
  });

  it("measures zero-size wrappers by their children and detects overlap", () => {
    document.body.innerHTML = `<div id="root"></div><div id="dialog"><div id="overlay"></div></div>`;
    const wrapper = document.getElementById("dialog") as Element;
    place(wrapper, { x: 0, y: 0, width: 0, height: 0 });
    place(document.getElementById("overlay") as Element, { x: 0, y: 0, width: 1600, height: 900 });
    const rects = overlayRects([wrapper]);
    expect(rects).toHaveLength(1);
    const view = { x: 1100, y: 80, width: 500, height: 820 };
    expect(isOccluded(view, rects)).toBe(true);
    expect(isOccluded(view, [{ x: 0, y: 0, width: 1100, height: 900 }])).toBe(false);
    expect(isOccluded(view, [{ x: 1099, y: 0, width: 2, height: 81 }])).toBe(true);
  });

  it("sends bounds with fractions and re-places on a zoom change", () => {
    const box = { x: 880.456, y: 65.6, width: 399.555, height: 734.4 };
    expect(toNativeBounds(box)).toEqual({ x: 880.46, y: 65.6, width: 399.56, height: 734.4 });
    expect(placementKey(box, 1)).not.toBe(placementKey(box, 1.25));
  });

  it("asks the server for native views only from the desktop window", () => {
    expect(browserSocketQuery("s1", { native: true })).toBe("sessionId=s1&native=1");
    expect(browserSocketQuery("s1")).toBe("sessionId=s1");
  });

  it("forwards exactly the app shortcuts that use Ctrl/Cmd or Alt", () => {
    const withModifier = SHORTCUTS.map((s) => s.combo).filter((c) => /^(mod|alt)\+/.test(c));
    expect([...NATIVE_BROWSER_APP_SHORTCUTS].sort()).toEqual(withModifier.sort());
  });
});

describe("the desktop platform's native browser", () => {
  it("is offered only by an app that has it, and replays its shortcuts on the window", () => {
    const listeners: Array<(s: NativeBrowserShortcut) => void> = [];
    const api = {
      info: async () => ({}),
      onNotificationClick: () => () => {},
      onNavigate: () => () => {},
      browser: {
        show: vi.fn(),
        hide: vi.fn(),
        capture: async () => null,
        inspect: vi.fn(),
        onShortcut: (l: (s: NativeBrowserShortcut) => void) => {
          listeners.push(l);
          return () => {};
        },
      },
    } as unknown as CodedenDesktopApi;
    const p = selectPlatform({ codedenDesktop: api });
    expect(p.capabilities.nativeBrowser).toBe(true);
    expect(p.nativeBrowser).toBe(api.browser);
    const older = selectPlatform({ codedenDesktop: { ...api, browser: undefined } });
    expect(older.capabilities.nativeBrowser).toBe(false);
    expect(selectPlatform({}).nativeBrowser).toBeNull();

    const seen: string[] = [];
    const onKey = (e: KeyboardEvent) => seen.push(`${e.ctrlKey ? "ctrl+" : ""}${e.key}`);
    window.addEventListener("keydown", onKey);
    for (const l of listeners) {
      l({ key: "k", code: "KeyK", ctrlKey: true, metaKey: false, altKey: false, shiftKey: false });
    }
    window.removeEventListener("keydown", onKey);
    expect(seen).toEqual(["ctrl+k"]);
  });
});

describe("the native view's place in the panel", () => {
  let frames: FrameRequestCallback[] = [];
  const flush = async () => {
    await act(async () => {
      const due = frames;
      frames = [];
      for (const f of due) f(0);
      await new Promise((r) => setTimeout(r, 0));
    });
  };
  let api: {
    show: ReturnType<typeof vi.fn>;
    hide: ReturnType<typeof vi.fn>;
    capture: ReturnType<typeof vi.fn>;
    inspect: ReturnType<typeof vi.fn>;
    onShortcut: () => () => void;
  };

  beforeEach(() => {
    frames = [];
    vi.stubGlobal("requestAnimationFrame", (f: FrameRequestCallback) => frames.push(f));
    vi.stubGlobal("cancelAnimationFrame", () => {});
    (HTMLElement.prototype as { checkVisibility?: () => boolean }).checkVisibility = () => true;
    api = {
      show: vi.fn(),
      hide: vi.fn(),
      capture: vi.fn(async () => "data:image/jpeg;base64,AAAA"),
      inspect: vi.fn(),
      onShortcut: () => () => {},
    };
    bridge.current = api as unknown as CodedenDesktopBrowserApi;
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    bridge.current = null;
    document.body.innerHTML = "";
  });

  it("follows the panel, hides under a menu with a still in its place, and hides on unmount", async () => {
    const root = document.createElement("div");
    root.id = "root";
    document.body.append(root);
    const view = render(<NativeBrowserView sessionId="s1" title="App" />, { container: root });
    const host = view.getByTestId("native-browser-view");
    place(host, { x: 1100, y: 80, width: 500, height: 820 });
    await flush();
    expect(api.show).toHaveBeenLastCalledWith("s1", { x: 1100, y: 80, width: 500, height: 820 });

    // A resize (a sidebar toggle, a panel drag): placed again; an unchanged frame sends nothing.
    place(host, { x: 900, y: 80, width: 700, height: 820 });
    await flush();
    await flush();
    expect(api.show).toHaveBeenCalledTimes(2);
    expect(api.show).toHaveBeenLastCalledWith("s1", { x: 900, y: 80, width: 700, height: 820 });

    // A dropdown opens over the page: capture, show the still, then hide the view.
    const menu = document.createElement("div");
    document.body.append(menu);
    place(menu, { x: 1400, y: 60, width: 200, height: 160 });
    await flush();
    await flush();
    await flush();
    expect(api.capture).toHaveBeenCalledWith("s1");
    expect(api.hide).toHaveBeenCalledWith("s1");
    expect(host.querySelector("img")?.getAttribute("src")).toBe("data:image/jpeg;base64,AAAA");

    // The menu closes: the view comes back at the same place.
    menu.remove();
    await flush();
    expect(api.show).toHaveBeenCalledTimes(3);

    view.unmount();
    expect(api.hide).toHaveBeenCalledTimes(2);
  });

  it("hides while the panel has no size (another tab, a closed panel)", async () => {
    const view = render(<NativeBrowserView sessionId="s2" title="App" />);
    const host = view.getByTestId("native-browser-view");
    place(host, { x: 0, y: 0, width: 0, height: 0 });
    await flush();
    expect(api.show).not.toHaveBeenCalled();
    place(host, { x: 10, y: 10, width: 300, height: 300 });
    await flush();
    expect(api.show).toHaveBeenCalledTimes(1);
    place(host, { x: 10, y: 10, width: 0, height: 300 });
    await flush();
    expect(api.hide).toHaveBeenCalledWith("s2");
    view.unmount();
  });
});

function createFakeChannel() {
  const messageListeners = new Set<(m: BrowserServerMessage) => void>();
  const connectionListeners = new Set<(s: BrowserConnection) => void>();
  const channel: BrowserChannel = {
    decision: () => false,
    onMessage: (listener) => {
      messageListeners.add(listener);
      return () => messageListeners.delete(listener);
    },
    onConnection: (listener) => {
      connectionListeners.add(listener);
      listener("open");
      return () => connectionListeners.delete(listener);
    },
    input: () => {},
    watch: () => {},
    unwatch: () => {},
    open: () => {},
    viewport: () => {},
    dialog: () => false,
    close: () => {
      messageListeners.clear();
      connectionListeners.clear();
    },
  };
  return {
    channel,
    emit: (msg: BrowserServerMessage) => {
      for (const listener of messageListeners) listener(msg);
    },
  };
}

function makeBrowserClient(
  openChannel: CodeDenClient["browser"]["openChannel"],
  close = vi.fn(async () => {}),
): CodeDenClient {
  const base = createMockClient();
  return {
    ...base,
    browser: {
      ...base.browser,
      openChannel,
      close,
    },
  };
}

function mountWithSnapshot(
  ui: ReactNode,
  client: CodeDenClient,
  capabilities?: Snapshot["capabilities"],
) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Number.POSITIVE_INFINITY } },
  });
  if (capabilities) {
    queryClient.setQueryData(snapshotKey, { capabilities } as unknown as Snapshot);
  }
  return render(
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider>{ui}</TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
}

describe("BrowserPanel and useSessionBrowser guards", () => {
  afterEach(() => {
    useConnectionStore.setState({ viewOnly: false, disconnected: false });
    vi.restoreAllMocks();
  });

  it("shows why the browser cannot open and avoids opening a channel when unavailable or view-only", () => {
    const openChannel = vi.fn(() => createFakeChannel().channel);
    const client = makeBrowserClient(openChannel);

    const unavailableView = mountWithSnapshot(<BrowserPanel sessionId="s-cap" />, client, {
      schema: CAPABILITIES_SCHEMA,
      items: { "workbench.browser": { state: "unavailable", reason: "missing_dependency" } },
    });
    expect(screen.getByTestId("browser-unavailable").textContent).toContain("Chromium");
    expect(openChannel).not.toHaveBeenCalled();
    unavailableView.unmount();

    useConnectionStore.setState({ viewOnly: true });
    mountWithSnapshot(<BrowserPanel sessionId="s-ro" />, client, {
      schema: CAPABILITIES_SCHEMA,
      items: { "workbench.browser": { state: "available" } },
    });
    expect(screen.getByTestId("browser-unavailable").textContent).toContain(
      VIEW_ONLY_CHANGE_REASON,
    );
    expect(openChannel).not.toHaveBeenCalled();
  });

  it("renders fatal errors and disables Open browser and Dev servers while disconnected", () => {
    const fake = createFakeChannel();
    const openChannel = vi.fn(() => fake.channel);
    const client = makeBrowserClient(openChannel);

    const view = mountWithSnapshot(<BrowserPanel sessionId="s-err" />, client);
    act(() => {
      fake.emit({
        type: "error",
        code: "capability_unavailable",
        message: "Browser missing on server",
      });
    });
    expect(screen.getByTestId("browser-unavailable").textContent).toContain(
      "Browser missing on server",
    );
    view.unmount();

    const closedFake = createFakeChannel();
    useConnectionStore.setState({ disconnected: true });
    mountWithSnapshot(
      <BrowserPanel sessionId="s-off" />,
      makeBrowserClient(() => closedFake.channel),
    );
    act(() => {
      closedFake.emit({ type: "state", viewerId: "v1", watching: false, open: false, tabs: [] });
    });
    expect(
      (screen.getByRole("button", { name: /Open browser/ }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByRole("button", { name: /Dev servers/ }) as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("does not reconnect inside closeBrowser until the server broadcasts tabs: []", async () => {
    const fakes: Array<ReturnType<typeof createFakeChannel>> = [];
    const openChannel = vi.fn(() => {
      const next = createFakeChannel();
      fakes.push(next);
      return next.channel;
    });
    const close = vi.fn(async () => {});
    const client = makeBrowserClient(openChannel, close);
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });

    const { result } = renderHook(() => useSessionBrowser("s-close"), {
      wrapper: ({ children }: { children: ReactNode }) => (
        <ClientProvider client={client}>
          <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
        </ClientProvider>
      ),
    });

    expect(openChannel).toHaveBeenCalledTimes(1);
    act(() => {
      fakes[0]?.emit({
        type: "state",
        viewerId: "v1",
        watching: true,
        open: true,
        engine: "runner",
        tabs: [{ tabId: "t1", url: "https://example.com", title: "Example", active: true }],
      });
    });

    await act(async () => {
      await result.current.closeBrowser();
    });
    expect(close).toHaveBeenCalledWith("s-close");
    expect(result.current.open).toBe(false);
    expect(result.current.tabs).toEqual([]);
    expect(openChannel).toHaveBeenCalledTimes(1);

    act(() => {
      fakes[0]?.emit({ type: "tabs", tabs: [] });
    });
    expect(openChannel).toHaveBeenCalledTimes(2);
  });

  it("shows a fatal error with reconnect for any stopped error code, keeps 401 sign-in title, and leaves transient errors as toasts", async () => {
    class FakeSocket {
      static instances: FakeSocket[] = [];
      static OPEN = 1;
      readyState = 0;
      onopen: (() => void) | null = null;
      onmessage: ((e: { data: string }) => void) | null = null;
      onclose: (() => void) | null = null;
      constructor(readonly url: string) {
        FakeSocket.instances.push(this);
      }
      send() {}
      close() {
        this.readyState = 3;
        this.onclose?.();
      }
    }

    const initialLanguage = useLocaleStore.getState().language;
    useLocaleStore.setState({ language: "ko" });
    FakeSocket.instances = [];
    const toastError = vi.spyOn(toast, "error").mockImplementation(() => "");
    const fetchSpy = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            error: { code: "sign_in_required", message: "Desktop attach session required" },
          }),
          { status: 401 },
        ),
      )
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            error: { code: "browser_disabled", message: "Disabled by host" },
          }),
          { status: 503 },
        ),
      );
    vi.stubGlobal("WebSocket", FakeSocket);
    vi.stubGlobal("fetch", fetchSpy);

    const flush = async () => {
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0));
      });
    };

    const available: Snapshot["capabilities"] = {
      schema: CAPABILITIES_SCHEMA,
      items: { "workbench.browser": { state: "available" } },
    };
    const client = makeBrowserClient((sessionId, opts) =>
      openBrowserSocket("ws://127.0.0.1:1", sessionId, opts),
    );

    try {
      const authView = mountWithSnapshot(<BrowserPanel sessionId="s-401" />, client, available);
      act(() => {
        FakeSocket.instances[0]?.close();
      });
      await flush();
      const authBox = screen.getByTestId("browser-unavailable");
      expect(authBox.textContent).toContain("다시 로그인한 뒤 브라우저 화면을 열어 주세요");
      expect(authBox.textContent).toContain("Desktop attach session required");
      expect(toastError).not.toHaveBeenCalled();
      fireEvent.click(screen.getByRole("button", { name: "다시 연결" }));
      expect(FakeSocket.instances).toHaveLength(2);
      authView.unmount();

      const disabledView = mountWithSnapshot(<BrowserPanel sessionId="s-503" />, client, available);
      act(() => {
        FakeSocket.instances[2]?.close();
      });
      await flush();
      const disabledBox = screen.getByTestId("browser-unavailable");
      expect(disabledBox.textContent).toContain("브라우저 화면을 열 수 없어요");
      expect(disabledBox.textContent).toContain("Disabled by host");
      expect(screen.getByRole("button", { name: "다시 연결" })).toBeTruthy();
      expect(toastError).not.toHaveBeenCalled();
      disabledView.unmount();

      const transientView = mountWithSnapshot(
        <BrowserPanel sessionId="s-transient" />,
        client,
        available,
      );
      const liveSocket = FakeSocket.instances[3];
      act(() => {
        if (!liveSocket) throw new Error("missing socket");
        liveSocket.readyState = FakeSocket.OPEN;
        liveSocket.onopen?.();
        liveSocket.onmessage?.({
          data: JSON.stringify({ type: "error", code: "rate_limited", message: "Try again" }),
        });
      });
      expect(screen.queryByTestId("browser-unavailable")).toBeNull();
      expect(toastError).toHaveBeenCalledWith("Browser", { description: "Try again" });
      transientView.unmount();
    } finally {
      useLocaleStore.setState({ language: initialLanguage });
      vi.unstubAllGlobals();
    }
  });
});
