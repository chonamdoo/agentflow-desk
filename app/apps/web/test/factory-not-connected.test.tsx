import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { FactoryNotConnectedError, httpFactoryApi } from "@/lib/api/factory-api";
import { ApiRequestError, type Fetcher } from "@/lib/api/http";
import { BUSY_REFRESH_MS, IDLE_REFRESH_MS, useFactoryStatus } from "@/lib/factory";
import { shouldRetryQuery } from "@/lib/query-retry";
import { useLocaleStore } from "@/stores/locale";

const DETACHED_WORKER = { attached: false, reason: "no_autonomous_worker_attached" };

const RUST_FACTORY_STATE = {
  projectId: "p-storefront",
  loop: null,
  items: [],
  held: [],
  digests: [],
  lessons: [],
  worker: DETACHED_WORKER,
};

function fetcherReplying(body: unknown): Fetcher {
  const reply = async <T,>(_path: string, parse?: (v: unknown) => T) =>
    (parse ? parse(body) : body) as T;
  return {
    get: reply,
    call: async (_method, path, _body, parse) => reply(path, parse),
    post: async (path, _body, parse) => reply(path, parse),
    raw: async () => new Response(null),
  };
}

afterEach(() => {
  useLocaleStore.getState().setLanguage("en");
  vi.useRealTimers();
});

describe("factory screen on a server without an attached worker", () => {
  it("neither retries nor polls the not-connected state under the production retry config", async () => {
    vi.useFakeTimers();
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: shouldRetryQuery } },
    });
    const api = httpFactoryApi(fetcherReplying(RUST_FACTORY_STATE));
    const status = vi.fn((id: string) => api.status(id));
    const client = { factory: { status } } as unknown as CodeDenClient;
    const wrapper = ({ children }: { children: ReactNode }) => (
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
      </ClientProvider>
    );
    const hook = renderHook(() => useFactoryStatus("p-storefront"), { wrapper });
    const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
    await advance(0);
    await advance(10_000);
    expect(hook.result.current.error).toBeInstanceOf(FactoryNotConnectedError);
    expect(status).toHaveBeenCalledTimes(1);
    await advance(BUSY_REFRESH_MS * 3);
    await advance(IDLE_REFRESH_MS);
    expect(status).toHaveBeenCalledTimes(1);
    hook.unmount();
    queryClient.clear();

    expect(shouldRetryQuery(0, new Error("network down"))).toBe(true);
    expect(shouldRetryQuery(2, new Error("network down"))).toBe(false);
    expect(shouldRetryQuery(0, new ApiRequestError(404, "not_found", "missing"))).toBe(false);
  });
});
