import { type Snapshot, TranscriptSearchResponse } from "@codeden/contracts";
import { focusManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, renderHook, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import {
  hitKindLabel,
  hitLinkSearch,
  type TranscriptSearchFilters,
  useTranscriptSearch,
  useTranscriptSearchPages,
} from "@/lib/search";
import { SearchPage } from "@/routes/search";
import { SessionPage } from "@/routes/session";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { renderWithClient } from "./utils";

/**
 * A transcript search match inside a subagent's thread opens that thread at the item, beside
 * the session scrolled to the subagent card that started it (#166).
 */

afterEach(() => {
  vi.useRealTimers();
  focusManager.setFocused(undefined);
  useConnectionStore.setState({ auth: "unknown", disconnected: false });
  useLayoutStore.setState({ childThread: null });
});

describe("opening a transcript search hit", () => {
  it.each(["constructor", "__proto__", "toString", "unknown-provider-tool"])(
    "renders an unfamiliar tool kind %s as text",
    (toolKind) => {
      expect(hitKindLabel({ kind: "tool_call", toolKind })).toBe("Tool");
    },
  );

  it("links a match in a subagent's thread to its card and to the item in the thread", async () => {
    vi.useFakeTimers();
    const client = createMockClient();
    const pending = client.searchTranscripts({ q: "request-id guard" });
    await vi.advanceTimersByTimeAsync(500);
    const [hit] = TranscriptSearchResponse.parse(await pending).hits;
    expect(hit).toMatchObject({
      sessionId: "s-checkout",
      threadId: "t-checkout-review",
      itemId: "rv-5",
      anchorItemId: "ck-sub",
    });
    expect(hit && hitLinkSearch(hit)).toEqual({
      item: "ck-sub",
      thread: "t-checkout-review",
      threadItem: "rv-5",
    });
    // A match in the session's own thread only scrolls to the item.
    expect(
      hitLinkSearch({ itemId: "ck-u2", threadId: "t-checkout", anchorItemId: "ck-u2" }),
    ).toEqual({ item: "ck-u2" });
  });

  it("opens the subagent's thread in the side panel at the item", async () => {
    renderWithClient(
      <SessionPage
        sessionId="s-checkout"
        focusItemId="ck-sub"
        focusThread={{ threadId: "t-checkout-review", itemId: "rv-5" }}
      />,
      createMockClient(),
      { withRouter: true },
    );
    await waitFor(() =>
      expect(useLayoutStore.getState()).toMatchObject({
        childThread: {
          sessionId: "s-checkout",
          threadId: "t-checkout-review",
          focusItemId: "rv-5",
        },
        rightTab: "thread",
        rightOpen: true,
      }),
    );
  });
});

function renderSearch(q: string) {
  const client = createMockClient();
  const search = vi.spyOn(client, "searchTranscripts");
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const view = renderHook(
    ({ q, projectId }) => ({
      palette: useTranscriptSearch(q, { limit: 5, debounceMs: 0, projectId }),
      page: useTranscriptSearchPages(q, { limit: 50, projectId }),
    }),
    {
      initialProps: { q, projectId: "p1" },
      wrapper: ({ children }) => (
        <ClientProvider client={client}>
          <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
        </ClientProvider>
      ),
    },
  );
  const visible = () => {
    const { palette, page } = view.result.current;
    return [palette.data?.query, page.hits && page.query];
  };
  return { ...view, search, visible };
}

function SearchFilterHarness({
  onReady,
}: {
  onReady: (setFilters: (next: TranscriptSearchFilters) => void) => void;
}) {
  const [filters, setFilters] = useState<TranscriptSearchFilters>({});
  onReady(setFilters);
  return <SearchPage q="match" filters={filters} />;
}

describe("transcript search access", () => {
  it("sends a single character to both searches and ignores whitespace", async () => {
    const { search, rerender, visible } = renderSearch("   ");
    expect(search).not.toHaveBeenCalled();
    rerender({ q: " 가 ", projectId: "p1" });
    await waitFor(() => expect(visible()).toEqual(["가", "가"]));
    expect(search).toHaveBeenCalledTimes(2);
    expect(search).toHaveBeenCalledWith(expect.objectContaining({ q: "가", limit: 5 }));
    expect(search).toHaveBeenCalledWith(expect.objectContaining({ q: "가", limit: 50 }));
  });

  it("hides the old query and project while the next search is pending", async () => {
    const { search, rerender, visible } = renderSearch("검색");
    await waitFor(() => expect(visible()).toEqual(["검색", "검색"]));
    for (const q of ["검색", "오류"]) {
      const next = Promise.withResolvers<TranscriptSearchResponse>();
      search.mockReturnValue(next.promise);
      rerender({ q, projectId: "p2" });
      expect(visible()).toEqual([undefined, undefined]);
      next.resolve({ query: q, hits: [], nextCursor: null });
      await waitFor(() => expect(visible()).toEqual([q, q]));
    }
  });

  it("keeps results during focus refresh and hides them on disconnect or revocation", async () => {
    const { search, result, visible } = renderSearch("pr");
    await waitFor(() => expect(visible()).toEqual(["pr", "pr"]));
    const deferred = Promise.withResolvers<TranscriptSearchResponse>();
    search.mockReturnValue(deferred.promise);
    act(() => {
      focusManager.setFocused(false);
      focusManager.setFocused(true);
    });
    await waitFor(() =>
      expect(result.current).toMatchObject({
        page: { searching: true },
        palette: { searching: true },
      }),
    );
    expect(visible()).toEqual(["pr", "pr"]);
    act(() => useConnectionStore.setState({ disconnected: true }));
    expect(visible()).toEqual([undefined, undefined]);
    for (const state of Object.values(result.current))
      expect(state).toMatchObject({ offline: true, unauthorized: false });
    act(() => useConnectionStore.setState({ disconnected: false }));
    expect(visible()).toEqual([undefined, undefined]);
    act(() => useConnectionStore.setState({ auth: "unauthorized" }));
    await act(async () => deferred.resolve({ query: "pr", hits: [], nextCursor: null }));
    expect(visible()).toEqual([undefined, undefined]);
    for (const state of Object.values(result.current))
      expect(state).toMatchObject({ offline: false, unauthorized: true });
  });

  it("resets the selected location chip when project, role, or archive filters change", async () => {
    const client = createMockClient();
    const hits = [
      {
        sessionId: "s-checkout",
        threadId: "t-checkout",
        itemId: "i-prompt",
        anchorItemId: "i-prompt",
        kind: "user_message" as const,
        snippet: "prompt match",
        createdAt: "2026-12-13T00:02:00.000Z",
      },
      {
        sessionId: "s-checkout",
        threadId: "t-checkout",
        itemId: "i-reply",
        anchorItemId: "i-reply",
        kind: "assistant_message" as const,
        snippet: "reply match",
        createdAt: "2026-12-13T00:01:00.000Z",
      },
    ];
    vi.spyOn(client, "searchTranscripts").mockResolvedValue({
      query: "match",
      hits,
      nextCursor: null,
    });
    let setFiltersRef: ((next: TranscriptSearchFilters) => void) | undefined;
    renderWithClient(
      <SearchFilterHarness
        onReady={(setFilters) => {
          setFiltersRef = setFilters;
        }}
      />,
      client,
      { withRouter: true },
    );
    const list = await screen.findByTestId("search-results-list");
    expect(within(list).getAllByRole("link")).toHaveLength(2);
    const chips = screen.getByTestId("search-location-chips");
    fireEvent.click(within(chips).getByRole("button", { name: /Prompt/ }));
    expect(within(list).getAllByRole("link")).toHaveLength(1);
    for (const next of [
      { projectId: "p-storefront" },
      { projectId: "p-storefront", role: "agent" as const },
      { projectId: "p-storefront", role: "agent" as const, includeArchived: false },
    ]) {
      act(() => setFiltersRef?.(next));
      await waitFor(() =>
        expect(within(screen.getByTestId("search-results-list")).getAllByRole("link")).toHaveLength(
          2,
        ),
      );
      fireEvent.click(
        within(screen.getByTestId("search-location-chips")).getByRole("button", { name: /Prompt/ }),
      );
      expect(within(screen.getByTestId("search-results-list")).getAllByRole("link")).toHaveLength(
        1,
      );
    }
  });

  it("refreshes snapshot and out-of-snapshot session metadata on focus return without live events", async () => {
    const client = createMockClient();
    const base = await client.getSnapshot();
    const target = base.sessions.find((s) => s.id === "s-checkout");
    const outside = base.sessions.find((s) => s.id === "s-deps");
    const project = base.projects.find((p) => p.id === target?.projectId);
    if (!target || !outside || !project) throw new Error("missing mock fixtures");
    let currentSnapshot: Snapshot = {
      ...base,
      seq: base.seq + 1,
      projects: base.projects.map((p) => (p.id === project.id ? { ...p, pinned: false } : p)),
      sessions: base.sessions
        .filter((s) => s.id !== outside.id)
        .map((s) => (s.id === target.id ? { ...s, title: "Before focus", archivedAt: null } : s)),
    };
    let currentOutside = {
      ...outside,
      title: "Old archived",
      archivedAt: "2026-10-01T00:00:00.000Z",
    };
    vi.spyOn(client, "getSnapshot").mockImplementation(async () => currentSnapshot);
    vi.spyOn(client, "getSessions").mockImplementation(async (ids) =>
      ids.includes(outside.id) ? [currentOutside] : [],
    );
    vi.spyOn(client, "searchTranscripts").mockResolvedValue({
      query: "focus986",
      hits: [
        {
          sessionId: target.id,
          threadId: "t-checkout",
          itemId: "i-1",
          anchorItemId: "i-1",
          kind: "assistant_message",
          snippet: "focus986 inside",
          createdAt: "2026-12-13T00:02:00.000Z",
        },
        {
          sessionId: outside.id,
          threadId: "t-deps",
          itemId: "i-2",
          anchorItemId: "i-2",
          kind: "assistant_message",
          snippet: "focus986 outside",
          createdAt: "2026-12-13T00:01:00.000Z",
        },
      ],
      nextCursor: null,
    });
    const { queryClient } = renderWithClient(<SearchPage q="focus986" filters={{}} />, client, {
      withRouter: true,
    });
    expect(await screen.findByText("Before focus")).toBeTruthy();
    expect(await screen.findByText("Old archived")).toBeTruthy();
    currentSnapshot = {
      ...currentSnapshot,
      seq: currentSnapshot.seq + 1,
      projects: currentSnapshot.projects.map((p) =>
        p.id === project.id ? { ...p, pinned: true } : p,
      ),
      sessions: currentSnapshot.sessions.map((s) =>
        s.id === target.id
          ? { ...s, title: "After focus", archivedAt: "2026-12-13T01:00:00.000Z" }
          : s,
      ),
    };
    currentOutside = { ...currentOutside, title: "Renamed archived" };
    act(() => {
      focusManager.setFocused(false);
      focusManager.setFocused(true);
    });
    expect(await screen.findByText("After focus")).toBeTruthy();
    expect(await screen.findByText("Renamed archived")).toBeTruthy();
    await waitFor(() =>
      expect(
        queryClient.getQueryData<Snapshot>(snapshotKey)?.projects.find((p) => p.id === project.id)
          ?.pinned,
      ).toBe(true),
    );
  });
});
