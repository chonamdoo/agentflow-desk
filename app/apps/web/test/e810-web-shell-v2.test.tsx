import type { Session } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { useEffect, useRef, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppShell } from "@/components/shell/app-shell";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";

function createMatchMediaController(initialWidth: number) {
  let width = initialWidth;
  const listeners = new Map<string, Set<() => void>>();

  const evaluate = (query: string) =>
    (query.includes("767.98px") && width < 768) ||
    (query.includes("1023.98px") && width < 1024) ||
    (query.includes("1279.98px") && width < 1280);

  Object.defineProperty(window, "innerWidth", {
    configurable: true,
    writable: true,
    value: width,
  });

  vi.spyOn(window, "matchMedia").mockImplementation((query: string) => {
    const bucket = listeners.get(query) ?? new Set<() => void>();
    listeners.set(query, bucket);
    return {
      get matches() {
        return evaluate(query);
      },
      media: query,
      onchange: null,
      addListener: (cb: () => void) => bucket.add(cb),
      removeListener: (cb: () => void) => bucket.delete(cb),
      addEventListener: (_event: string, cb: () => void) => bucket.add(cb),
      removeEventListener: (_event: string, cb: () => void) => bucket.delete(cb),
      dispatchEvent: () => false,
    } as unknown as MediaQueryList;
  });

  return {
    setWidth(nextWidth: number) {
      width = nextWidth;
      Object.defineProperty(window, "innerWidth", {
        configurable: true,
        writable: true,
        value: nextWidth,
      });
      for (const bucket of listeners.values()) {
        for (const cb of bucket) cb();
      }
      window.dispatchEvent(new Event("resize"));
    },
  };
}

function makeClientWithOptions({
  sessions = [],
  emptyProjects = false,
  setupCompleted,
}: {
  sessions?: Session[];
  emptyProjects?: boolean;
  setupCompleted?: boolean;
} = {}): CodeDenClient {
  const base = createMockClient();
  return {
    ...base,
    getSnapshot: async () => {
      const snapshot = await base.getSnapshot();
      return {
        ...snapshot,
        settings: {
          ...snapshot.settings,
          setup: {
            ...snapshot.settings.setup,
            completed: setupCompleted ?? snapshot.settings.setup.completed,
          },
        },
        projects: emptyProjects ? [] : snapshot.projects,
        sessions: [...snapshot.sessions, ...sessions],
      };
    },
  };
}

let fixtureMountCount = 0;

function StatefulHomeFixture() {
  const [draft, setDraft] = useState("");
  const [composing, setComposing] = useState(false);
  const inputRef = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    fixtureMountCount += 1;
  }, []);

  return (
    <div>
      <MobileNavButton />
      <textarea
        ref={inputRef}
        data-testid="fixture-composer"
        data-composing={composing ? "true" : "false"}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onCompositionStart={() => setComposing(true)}
        onCompositionEnd={() => setComposing(false)}
      />
    </div>
  );
}

describe("AppShell single chrome owner & zero-remount viewport transitions", () => {
  beforeEach(() => {
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
      useUiStore.getState().setNavOpen(false);
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("preserves Outlet DOM instance, focus, draft, and Korean IME composition across 639/640/767/768px with zero simultaneous footer+bottom-nav", async () => {
    const media = createMatchMediaController(768);
    fixtureMountCount = 0;

    const root = createRootRoute({ component: AppShell });
    const homeRoute = createRoute({
      getParentRoute: () => root,
      path: "/",
      component: StatefulHomeFixture,
    });
    const router = createRouter({
      routeTree: root.addChildren([homeRoute]),
      history: createMemoryHistory({ initialEntries: ["/"] }),
    });

    const queries = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <ClientProvider client={makeClientWithOptions({ setupCompleted: true })}>
        <QueryClientProvider client={queries}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    const textarea = (await screen.findByTestId("fixture-composer")) as HTMLTextAreaElement;
    expect(fixtureMountCount).toBe(1);
    expect(screen.getByTestId("ambient-bar")).toBeTruthy();
    expect(screen.getByTestId("ambient-footer")).toBeTruthy();
    expect(screen.queryByTestId("mobile-bottom-nav")).toBeNull();

    textarea.focus();
    fireEvent.compositionStart(textarea, { data: "ㅎ" });
    fireEvent.change(textarea, { target: { value: "한글 초안 작성중" } });
    expect(document.activeElement).toBe(textarea);
    expect(textarea.getAttribute("data-composing")).toBe("true");

    let refresh: Promise<void> | undefined;
    act(() => {
      refresh = queries.refetchQueries({ queryKey: snapshotKey });
    });
    expect(queries.isFetching({ queryKey: snapshotKey })).toBe(1);
    expect(screen.queryByTestId("initial-connection")).toBeNull();
    expect(screen.getByTestId("fixture-composer")).toBe(textarea);
    expect(document.activeElement).toBe(textarea);
    await act(async () => {
      await refresh;
    });
    expect(router.state.location.pathname).toBe("/");
    expect(screen.queryByTestId("initial-connection")).toBeNull();

    for (const width of [767, 640, 639, 640, 767, 768, 360]) {
      act(() => {
        media.setWidth(width);
      });

      const currentTextarea = screen.getByTestId("fixture-composer");
      expect(currentTextarea).toBe(textarea);
      expect(fixtureMountCount).toBe(1);
      expect(document.activeElement).toBe(textarea);
      expect((currentTextarea as HTMLTextAreaElement).value).toBe("한글 초안 작성중");
      expect(currentTextarea.getAttribute("data-composing")).toBe("true");

      const hasFooter = screen.queryByTestId("ambient-footer") !== null;
      const hasBottomNav = screen.queryByTestId("mobile-bottom-nav") !== null;
      expect(hasFooter && hasBottomNav).toBe(false);

      if (width < 768) {
        expect(hasFooter).toBe(false);
        expect(hasBottomNav).toBe(true);
        expect(screen.queryByTestId("ambient-bar")).toBeNull();
        expect(screen.queryByTestId("mobile-tab-home")).toBeNull();
        expect(screen.getByTestId("mobile-tab-projects").getAttribute("aria-current")).toBe("page");
        expect(screen.queryByTestId("mobile-tab-settings")).toBeNull();
      } else {
        expect(hasFooter).toBe(true);
        expect(hasBottomNav).toBe(false);
        expect(screen.getByTestId("ambient-bar")).toBeTruthy();
      }
    }

    fireEvent.compositionEnd(textarea, { data: "한글 초안 작성중" });
    expect(textarea.getAttribute("data-composing")).toBe("false");
  });
});
