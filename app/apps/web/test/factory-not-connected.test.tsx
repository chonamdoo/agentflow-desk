import { FactoryLimits, FactoryStatus, type Project } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, screen } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FactoryPanel } from "@/components/factory/factory-panel";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { FactoryNotConnectedError, httpFactoryApi } from "@/lib/api/factory-api";
import { ApiRequestError, type Fetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { BUSY_REFRESH_MS, IDLE_REFRESH_MS, useFactoryStatus } from "@/lib/factory";
import { shouldRetryQuery } from "@/lib/query-retry";
import { FactoryViewPage } from "@/routes/factory-view";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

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

const LEGACY_STATUS = FactoryStatus.parse({
  projectId: "p-storefront",
  mode: "software_factory",
  experimental: true,
  loopState: "idle",
  pausedReason: null,
  killSwitch: false,
  globalKillSwitch: false,
  limits: FactoryLimits.parse({ dailyBudget: { usd: 20 } }),
  tuning: {},
  spendToday: { usd: 0, tokens: 0 },
  mergesToday: 0,
  consecutiveFailures: 0,
  activeSessions: 0,
  backlog: [],
  inProgress: [],
  mergeChecks: [],
  recent: [],
  visionExists: true,
  lastDigest: null,
  lastTickAt: null,
});

const EN_TITLE = "The factory isn't connected on this server yet";
const KO_TITLE = "이 서버에서는 공장이 아직 연결되지 않았어요";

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

async function factoryClient() {
  const client = createMockClient();
  const snapshot = await client.getSnapshot();
  const project = snapshot.projects.find((p) => p.id === "p-storefront") as Project;
  const factoryProject: Project = { ...project, autonomyMode: "software_factory" };
  vi.spyOn(client, "getSnapshot").mockResolvedValue({
    ...snapshot,
    projects: snapshot.projects.map((p) => (p.id === project.id ? factoryProject : p)),
  });
  const api = httpFactoryApi(fetcherReplying(RUST_FACTORY_STATE));
  vi.spyOn(client.factory, "status").mockImplementation((id) => api.status(id));
  return { client, project: factoryProject };
}

afterEach(() => {
  useLocaleStore.getState().setLanguage("en");
  vi.useRealTimers();
});

describe("factory screen on a server without an attached worker", () => {
  it("parses a valid factory status first, even when it also carries a detached worker", async () => {
    const plain = await httpFactoryApi(fetcherReplying(LEGACY_STATUS)).status("p-storefront");
    expect(plain.loopState).toBe("idle");
    const withWorker = await httpFactoryApi(
      fetcherReplying({ ...LEGACY_STATUS, worker: DETACHED_WORKER }),
    ).status("p-storefront");
    expect(withWorker.loopState).toBe("idle");
  });

  it("raises not-connected only for an invalid status with a detached worker", async () => {
    const api = httpFactoryApi(fetcherReplying(RUST_FACTORY_STATE));
    for (const call of [api.status, api.tick, api.runScout]) {
      const res = call("p-storefront");
      await expect(res).rejects.toBeInstanceOf(FactoryNotConnectedError);
      await expect(res).rejects.toMatchObject({ reason: "no_autonomous_worker_attached" });
    }
    const { worker: _worker, ...noWorker } = RUST_FACTORY_STATE;
    const invalid = httpFactoryApi(fetcherReplying(noWorker)).status("p-storefront");
    await expect(invalid).rejects.not.toBeInstanceOf(FactoryNotConnectedError);
    await expect(invalid).rejects.toBeInstanceOf(Error);
  });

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

  it("shows the not-connected notice in the factory panel in the active language", async () => {
    const { client, project } = await factoryClient();
    const first = renderWithClient(<FactoryPanel project={project} />, client, {
      withRouter: true,
    });
    const notice = await screen.findByTestId("factory-not-connected");
    expect(notice.textContent).toContain(EN_TITLE);
    expect(screen.queryByTestId("factory-panel")).toBeNull();
    first.unmount();

    useLocaleStore.getState().setLanguage("ko");
    renderWithClient(<FactoryPanel project={project} />, client, { withRouter: true });
    const koNotice = await screen.findByTestId("factory-not-connected");
    expect(koNotice.textContent).toContain(KO_TITLE);
  });

  it("shows the not-connected notice with a way back on the factory view page", async () => {
    const { client } = await factoryClient();
    renderWithClient(<FactoryViewPage projectId="p-storefront" />, client, { withRouter: true });

    const notice = await screen.findByTestId("factory-not-connected");
    expect(notice.textContent).toContain(EN_TITLE);
    expect(screen.queryByTestId("factory-view")).toBeNull();
    const back = screen.getByRole("link", { name: "Back to the project" });
    expect(back.getAttribute("href")).toBe("/projects/p-storefront");
  });
});
