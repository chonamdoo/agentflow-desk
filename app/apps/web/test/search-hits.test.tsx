import type { TranscriptSearchResponse } from "@codeden/contracts";
import { focusManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { useTranscriptSearch, useTranscriptSearchPages } from "@/lib/search";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";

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

describe("transcript search access", () => {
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
});
