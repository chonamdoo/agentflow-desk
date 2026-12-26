import {
  FactoryLimits,
  FactoryStatus,
  type FactoryWorkerRefusal,
  type InboxItem,
  type Project,
} from "@codeden/contracts";
import { screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { FactoryPanel } from "@/components/factory/factory-panel";
import { InboxEntry } from "@/components/inbox/inbox-entry";
import { FactoryNotConnectedError, httpFactoryApi } from "@/lib/api/factory-api";
import type { Fetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { projects } from "@/lib/api/mock/fixtures/world";
import { FactoryViewPage } from "@/routes/factory-view";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

vi.mock("@/components/factory-view/floor/floor-scene", () => ({
  FloorScene: () => <div data-testid="floor-scene" />,
}));

const storefront = projects.find((p) => p.id === "p-storefront") as Project;

const unseen: FactoryWorkerRefusal = {
  provider: "provider-from-the-future",
  code: "code_from_the_future",
  missing: "cell_from_the_future",
  message: "Future Coder은(는) 코딩 작업자로 쓸 수 없어요. 다른 프로바이더를 골라 주세요.",
};

function makeStatus(patch: Partial<FactoryStatus> = {}): FactoryStatus {
  return FactoryStatus.parse({
    projectId: storefront.id,
    mode: "software_factory",
    experimental: true,
    loopState: "idle",
    pausedReason: null,
    killSwitch: false,
    globalKillSwitch: false,
    limits: FactoryLimits.parse({ dailyBudget: { usd: 25 } }),
    tuning: {},
    spendToday: 0,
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
    ...patch,
  });
}

function serverState(workerRefusal: unknown, attached = true) {
  const worker = { attached, reason: attached ? "" : "detached" };
  return {
    projectId: storefront.id,
    loop: {
      projectId: storefront.id,
      state: "idle",
      loop: { mode: "software_factory", worker, pausedReason: null, spendToday: 0 },
      updatedAt: "2026-12-11T09:00:00Z",
    },
    items: [],
    worker,
    startThrottle: null,
    workerRefusal,
  };
}

function fetcherFor(body: unknown): Fetcher {
  return {
    get: async <T,>(path: string, parse?: (v: unknown) => T) => {
      const payload = path === "/snapshot" ? { projects: [] } : body;
      return (parse ? parse(payload) : payload) as T;
    },
    call: async <T,>(_m: string, _p: string, _b?: unknown, parse?: (v: unknown) => T) =>
      (parse ? parse(body) : body) as T,
    post: async <T,>(_p: string, _b?: unknown, parse?: (v: unknown) => T) =>
      (parse ? parse(body) : body) as T,
    raw: async () => new Response(null),
  };
}

const statusOf = (body: unknown) => httpFactoryApi(fetcherFor(body)).status(storefront.id);

function factoryMessage(id: string): InboxItem {
  return {
    id,
    kind: "message",
    status: "open",
    projectId: storefront.id,
    title: `Storefront: ${unseen.message}`,
    body: "공장이 새 작업을 시작하지 않아요.",
    createdAt: "2026-12-11T09:00:00Z",
  } as InboxItem;
}

describe("factory workerRefusal (CONTRACTS §7.7)", () => {
  beforeEach(() => {
    useLocaleStore.getState().setLanguage("en");
  });

  it("reads the refusal of a provider and a code it has never seen", async () => {
    expect((await statusOf(serverState(unseen))).workerRefusal).toEqual(unseen);
    expect((await statusOf(serverState(null))).workerRefusal).toBeNull();
    const { workerRefusal: _, ...older } = serverState(null);
    expect((await statusOf(older)).workerRefusal).toBeNull();
    await expect(statusOf(serverState({ code: "x" }))).rejects.toThrow();
    await expect(statusOf(serverState(unseen, false))).rejects.toMatchObject({
      reason: "detached",
      workerRefusal: unseen,
    });
  });

  it.each([
    ["ko", "새 작업을 시작하지 않아요", "프로젝트 설정 열기"],
    ["en", "New work isn't starting", "Open project settings"],
  ] as const)("shows the reason and the way to the setting in %s", async (lang, title, link) => {
    useLocaleStore.getState().setLanguage(lang);
    const client = createMockClient();
    const status = vi.spyOn(client.factory, "status");
    status.mockResolvedValue(
      makeStatus({ workerRefusal: unseen, loopState: "paused", pausedReason: "daily_budget" }),
    );
    renderWithClient(<FactoryPanel project={storefront} />, client, { withRouter: true });
    const notice = await screen.findByTestId("factory-worker-refusal");
    expect(notice.textContent).toContain(title);
    expect(notice.textContent).toContain(unseen.message);
    expect(notice.querySelector("a")?.textContent).toBe(link);
    expect(notice.querySelector("a")?.getAttribute("href")).toContain(
      `/projects/${storefront.id}?tab=settings`,
    );
    const pause = screen.getByText("Paused: daily_budget");
    expect(pause.compareDocumentPosition(notice) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("shows nothing when the worker can start", async () => {
    const client = createMockClient();
    vi.spyOn(client.factory, "status").mockResolvedValue(makeStatus({ workerRefusal: null }));
    renderWithClient(<FactoryPanel project={storefront} />, client, { withRouter: true });
    await screen.findByTestId("factory-panel");
    expect(screen.queryByTestId("factory-worker-refusal")).toBeNull();
  });

  it("shows the reason on the factory page, also while no worker is attached", async () => {
    const client = createMockClient();
    const status = vi.spyOn(client.factory, "status");
    status.mockResolvedValue(makeStatus({ workerRefusal: unseen }));
    const first = renderWithClient(<FactoryViewPage projectId={storefront.id} />, client, {
      withRouter: true,
    });
    expect((await screen.findByTestId("factory-view-worker-refusal")).textContent).toContain(
      unseen.message,
    );
    first.unmount();

    const detached = createMockClient();
    vi.spyOn(detached.factory, "status").mockRejectedValue(
      new FactoryNotConnectedError("detached", null, unseen),
    );
    renderWithClient(<FactoryViewPage projectId={storefront.id} />, detached, {
      withRouter: true,
    });
    expect((await screen.findByTestId("factory-worker-refusal")).textContent).toContain(
      unseen.message,
    );
  });

  it("does not label the factory's own message as an unverified agent report", async () => {
    const client = createMockClient();
    renderWithClient(
      <>
        <InboxEntry item={factoryMessage(`factory:${storefront.id}:worker:x:y`)} />
        <InboxEntry item={factoryMessage("bot-message")} />
      </>,
      client,
      { withRouter: true },
    );
    expect(await screen.findAllByText(`Storefront: ${unseen.message}`)).toHaveLength(2);
    expect(document.querySelectorAll('[data-slot="bot-prose"]')).toHaveLength(1);
  });
});
