import type { EventEnvelope, Session, UiServerMessage } from "@codeden/contracts";
import { FACTORY_EVENT_PAYLOADS, UsageReport } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { act, cleanup, renderHook, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Sidebar } from "@/components/shell/sidebar/sidebar";
import { projectSpend, projectSpendRange } from "@/components/usage/project-spend";
import { ProjectSpendCard } from "@/components/usage/project-spend-card";
import type { CodeDenClient } from "@/lib/api";
import { httpFactoryApi } from "@/lib/api/factory-api";
import { createFetcher } from "@/lib/api/http";
import { createHttpClient } from "@/lib/api/http-client";
import { httpOrchestrationApi } from "@/lib/api/http-orchestration";
import { createMockClient } from "@/lib/api/mock";
import { providerAccountsKey } from "@/lib/api/provider-accounts-api";
import { useProjectStatus } from "@/lib/orchestration";
import { snapshotKey } from "@/lib/queries";
import { onWorkflowLifecycleEvent, startRealtime } from "@/lib/realtime";
import { BotsPage } from "@/routes/bots";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import server from "./fixtures/server-answers.json";
import { liveClient, snapshotHookWrapper } from "./support/realtime";
import { renderWithClient } from "./utils";

const origin = "http://127.0.0.1:1";
let stop: (() => void) | undefined;

afterEach(() => {
  act(() => stop?.());
  stop = undefined;
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useConnectionStore.setState(useConnectionStore.getInitialState());
  useLocaleStore.setState(useLocaleStore.getInitialState());
});

function answer(body: unknown, status = 200) {
  const fetched = vi.fn(async (_url: string, _init?: RequestInit) =>
    Response.json(body, { status }),
  );
  vi.stubGlobal("fetch", fetched);
  return fetched;
}

function frame(event: object): UiServerMessage {
  return { type: "events", events: [event as EventEnvelope] };
}

async function startLive() {
  const { client, push } = await liveClient();
  const queryClient = new QueryClient();
  stop = startRealtime(client, queryClient);
  await vi.waitFor(() => expect(queryClient.getQueryData(snapshotKey)).toBeTruthy());
  return { queryClient, push: (event: object) => act(() => push(frame(event))) };
}

describe("bulk dismiss and restore", () => {
  it("reports how many notices the server dismissed and what it left", async () => {
    const fetched = answer(server.dismiss);
    const left = server.dismiss.skippedAfIds[0] as string;
    expect(await createHttpClient(origin).dismissInbox(["n1", "n2", left])).toEqual({
      dismissed: 2,
      ids: ["n1", "n2"],
      kept: 1,
    });
    expect(JSON.parse(String(fetched.mock.calls[0]?.[1]?.body))).toEqual({
      ids: ["n1", "n2", left],
    });
  });

  it("offers nothing to undo when the server dismissed nothing", async () => {
    answer({ ...server.dismiss, updated: 0 });
    expect(await createHttpClient(origin).dismissInbox(["n1"])).toEqual({
      dismissed: 0,
      ids: [],
      kept: 1,
    });
  });

  it("reports how many notices came back", async () => {
    answer(server.restore);
    expect(await createHttpClient(origin).restoreInbox(["n1", "n2"])).toEqual({
      restored: 2,
      ids: ["n1", "n2"],
    });
  });
});

describe("project status", () => {
  it("reads the project and its sessions as the server sends them", async () => {
    answer(server.projectStatus);
    const api = httpOrchestrationApi(createFetcher(origin, () => {}));
    const status = await api.projectStatus(server.projectStatus.project.id);
    expect(status.project.id).toBe(server.projectStatus.project.id);
    expect(status.sessions.map((s) => [s.id, s.status])).toEqual([
      ["s-idle", "idle"],
      ["s-run", "running"],
    ]);
  });

  it("lists running work, and trusts the live state over an older answer", async () => {
    const base = createMockClient();
    const snapshot = await base.getSnapshot();
    answer(server.projectStatus);
    const status = await httpOrchestrationApi(createFetcher(origin, () => {})).projectStatus("p");
    const running = status.sessions.find((s) => s.id === "s-run") as Session;
    const clientWith = (live: Session[]) =>
      ({
        ...base,
        getSnapshot: async () => ({ ...snapshot, sessions: live }),
        orchestration: { ...base.orchestration, projectStatus: async () => status },
      }) as CodeDenClient;
    const work = (live: Session[]) => {
      const queryClient = new QueryClient();
      queryClient.setQueryData(snapshotKey, { ...snapshot, sessions: live });
      return renderHook(() => useProjectStatus(running.projectId as string), {
        wrapper: snapshotHookWrapper(clientWith(live), queryClient),
      });
    };
    const unseen = work([]);
    await waitFor(() => expect(unseen.result.current.work.map((w) => w.id)).toEqual(["s-run"]));
    unseen.unmount();

    const finished = work([{ ...running, status: "completed" }]);
    await act(async () => {});
    expect(finished.result.current.work).toEqual([]);
  });
});

describe("factory digest", () => {
  it("reads a digest that carries no spend, pull request or reason", async () => {
    answer(server.digest, 201);
    const api = httpFactoryApi(createFetcher(origin, () => {}));
    const digest = await api.digest(server.digest.projectId);
    expect(digest.id).toBe(server.digest.digest.id);
    expect(digest.shipped).toHaveLength(1);
    expect(digest.rejected).toHaveLength(1);
    expect(digest.waiting).toHaveLength(1);
    expect(digest.spend).toBeUndefined();
  });

  it("keeps the newest digest with the factory status", async () => {
    answer(server.factory);
    const api = httpFactoryApi(createFetcher(origin, () => {}));
    const status = await api.status(server.factory.projectId);
    expect(status.lastDigest?.text).toBe(server.factory.digests[0]?.digest.text);
  });

  it("accepts the digest event the server sends", () => {
    const payload = FACTORY_EVENT_PAYLOADS["factory.digest.created"].parse(
      server.digestEvent.payload,
    );
    expect(payload).toEqual(server.digestEvent.payload);
  });
});

describe("project spend", () => {
  const report = UsageReport.parse(server.usageReport);

  it("asks for this month and for the 14 days of the chart, whichever starts earlier", () => {
    expect(projectSpendRange("2026-12-23")).toEqual({ from: "2026-12-01", to: "2026-12-23" });
    expect(projectSpendRange("2026-12-05")).toEqual({ from: "2026-11-22", to: "2026-12-05" });
  });

  it("adds up today, 7 days, the month and each day without losing unknown costs", () => {
    const spend = projectSpend(report, "2026-12-23");
    const part = ({ costUsd, unpricedTurns, turns }: typeof spend.today) => [
      costUsd,
      unpricedTurns,
      turns,
    ];
    expect(part(spend.today)).toEqual([0.5, 1, 2]);
    expect(part(spend.last7Days)).toEqual([2.5, 2, 4]);
    expect(part(spend.month)).toEqual([6.5, 2, 5]);
    expect(spend.days).toHaveLength(14);
    expect(spend.days[0]?.day).toBe("2026-12-10");
    expect(spend.days.filter((d) => d.totals.turns > 0).map((d) => d.day)).toEqual([
      "2026-12-13",
      "2026-12-18",
      "2026-12-20",
      "2026-12-23",
    ]);
    expect(spend.topModel).toBeNull();
  });

  it("leaves last month out of this month, and names the top model when every cost is known", () => {
    const priced = report.byModel.filter((m) => m.totals.unpricedTurns === 0);
    const known = { ...report, byModel: priced, totals: { ...report.totals, unpricedTurns: 0 } };
    const spend = projectSpend(known, "2027-01-02");
    expect(spend.month.costUsd).toBe(0);
    expect(spend.days.reduce((sum, d) => sum + d.totals.costUsd, 0)).toBe(2.5);
    expect(spend.topModel).toBe("gpt-5.3-codex");
  });

  it("shows unknown and partly known costs as such, and only this project's budgets", async () => {
    vi.useFakeTimers({ toFake: ["Date"], now: new Date(2026, 11, 23, 15) });
    const projectId = server.usageReport.query.projectId;
    const fetched = vi.fn(async (input: string) =>
      Response.json(input.includes("/usage/budgets") ? server.budgets : server.usageReport),
    );
    vi.stubGlobal("fetch", fetched);
    const live = { ...createMockClient(), kind: "http" } as CodeDenClient;
    renderWithClient(<ProjectSpendCard projectId={projectId} />, live, { withRouter: true });
    const card = await screen.findByTestId("project-spend");
    const cost = (label: string) => within(card).getByText(label).parentElement?.textContent;
    expect(cost("Today")).toBe("TodayPartial $0.50");
    expect(cost("7 days")).toBe("7 daysPartial $2.50");
    expect(cost("This month")).toBe("This monthPartial $6.50");
    const chart = within(card).getByRole("img", { name: "Daily spend over the last 14 days" });
    expect(
      Array.from(chart.querySelectorAll("i"), (bar) => bar.getAttribute("data-cost-status")),
    ).toEqual(["reported", "unknown", "reported", "partial"]);
    expect(card.textContent).not.toContain("$0.00");
    await waitFor(() => expect(card.textContent).toContain("Partial $0.50 / $1.00"));
    expect(card.textContent).toContain("Partial $6.50 / $5.00");
    expect(card.textContent).not.toContain("$500");
    const asked = fetched.mock.calls.map(([url]) => url).find((url) => url.includes("/report"));
    const query = new URL(String(asked)).searchParams;
    expect([query.get("projectId"), query.get("from"), query.get("to")]).toEqual([
      projectId,
      "2026-12-01",
      "2026-12-23",
    ]);
  });
});

describe("live events", () => {
  it("reads the model list again when the server says it changed", async () => {
    const { queryClient, push } = await startLive();
    const refreshed = vi.spyOn(queryClient, "invalidateQueries");
    push(server.frames.providersUpdated);
    expect(refreshed).toHaveBeenCalledWith({ queryKey: snapshotKey });
    expect(refreshed).toHaveBeenCalledWith({ queryKey: providerAccountsKey });
  });

  it("tells open workflow lists which bot started a run", async () => {
    const { push } = await startLive();
    const heard = vi.fn();
    const off = onWorkflowLifecycleEvent(heard);
    push(server.frames.workflowRunCreated);
    off();
    expect(heard).toHaveBeenCalledWith({
      type: "workflow.run.created",
      workflowRunId: server.frames.workflowRunCreated.payload.workflowRunId,
      botId: "alpha",
    });
  });
});

describe("who is answering in a room", () => {
  const chainId = server.frames.roomProgress.payload.chainId;
  const room = {
    roomId: "launch",
    name: "launch",
    mode: "coordinator",
    coordinatorBotId: "alpha",
    members: ["alpha", "beta"],
    activeChainId: chainId,
    activeChainStatus: "running",
    state: "TURN_ACTIVE",
  };
  const bots = ["alpha", "beta"].map((botId) => ({
    botId,
    slug: botId,
    displayName: botId,
    kind: "specialist",
    role: "writer",
    state: "active",
  }));

  async function openRoom() {
    useLocaleStore.setState({ language: "ko" });
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const path = new URL(url, "http://localhost").pathname;
      if (path === "/api/bots/rooms") return Response.json({ rooms: [room] });
      if (path === "/api/bots/rooms/launch") return Response.json({ ...room, messages: [] });
      if (path === "/api/bots") return Response.json({ bots });
      return Response.json({});
    });
    const live = await startLive();
    renderWithClient(<BotsPage routeRoomId="launch" />, createMockClient(), { withRouter: true });
    await screen.findByTestId("working-room-item-beta");
    const status = (botId: string) =>
      screen.getByTestId(`working-room-item-${botId}`).getAttribute("data-status");
    return { ...live, status, panel: () => screen.getByTestId("room-working-panel").textContent };
  }

  it("names nobody until the server says who is answering", async () => {
    const { status, panel } = await openRoom();
    expect([status("alpha"), status("beta")]).toEqual(["waiting", "waiting"]);
    expect(panel()).toContain("상태 확인 중");
    expect(panel()).not.toContain("답하는 중");
  });

  it("names the bot in the progress event, and stops when its answer arrives", async () => {
    const { status, panel, push } = await openRoom();
    push(server.frames.roomProgress);
    expect([status("alpha"), status("beta")]).toEqual(["waiting", "running"]);
    expect(panel()).toContain("1명이 답하는 중");
    expect(panel()).toContain(server.frames.roomProgress.payload.label);
    expect(panel()).not.toContain("무엇을 할지 고르는 중");
    push(server.frames.ownerMessage);
    expect(status("beta")).toBe("running");
    push(server.frames.botMessage);
    expect(status("beta")).not.toBe("running");
  });

  it("clears the name when the round ends", async () => {
    const { status, push } = await openRoom();
    push(server.frames.roomProgress);
    expect(status("beta")).toBe("running");
    push(server.frames.roomCompleted);
    expect(screen.queryByTestId("working-room-item-beta")?.getAttribute("data-status")).not.toBe(
      "running",
    );
  });
});

describe("bots in the sidebar", () => {
  it("marks an active bot that waits for approval, and keeps the mark of a stopped one", async () => {
    useLocaleStore.setState({ language: "ko" });
    const bot = (botId: string, state: string) => ({
      botId,
      slug: botId,
      displayName: botId,
      state,
    });
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const path = new URL(String(input), origin).pathname;
      if (path === "/api/bots")
        return Response.json({
          bots: [
            bot("asks", "active"),
            bot("quiet", "active"),
            bot("paused", "paused"),
            bot("stopped", "estopped"),
          ],
        });
      if (path === "/api/bots/approvals")
        return Response.json({
          cards: ["asks", "paused", "stopped"].map((botId) => ({ botId })),
        });
      return Response.json({});
    });
    renderWithClient(<Sidebar width={260} enableLiveBots />, createMockClient(), {
      withRouter: true,
    });
    const row = async (name: string) => (await screen.findByText(name)).closest("a")?.textContent;
    await waitFor(async () => expect(await row("asks")).toBe("asks⚠ 확인"));
    expect(await row("quiet")).toBe("quiet");
    expect(await row("paused")).not.toContain("확인");
    expect(await row("stopped")).not.toContain("확인");
  });
});
