import { type BrowserServerMessage, CAPABILITIES_SCHEMA, type Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, renderHook, screen } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { useSessionBrowser } from "@/components/workbench/browser/use-session-browser";
import { BrowserPanel } from "@/components/workbench/browser-panel";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import type { BrowserChannel, BrowserConnection } from "@/lib/api/feature-apis";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";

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
});
