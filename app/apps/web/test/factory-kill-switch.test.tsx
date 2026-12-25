import { FactoryLimits, FactoryStatus, type Project } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ViewHeader } from "@/components/factory-view/view-header";
import { GeneralSettings } from "@/components/settings/sections-core";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { factoryKeys } from "@/lib/factory";
import { t } from "@/lib/i18n";
import { renderWithClient } from "./utils";

/**
 * #286: the kill switch is a choice: "Finish current work, then stop" (a drain, offered first)
 * or "Stop now". While the factory drains, the header says how many items are in flight and
 * offers Resume and Stop now.
 */

const toast = vi.hoisted(() =>
  Object.assign(vi.fn(), { success: vi.fn(), error: vi.fn(), warning: vi.fn() }),
);
vi.mock("sonner", () => ({ toast }));

afterEach(() => vi.unstubAllGlobals());

const at = "2026-11-14T08:00:00.000Z";
const project = { id: "p-app", name: "app" } as Project;
const view = { available: false, mode: "board" as const, set: () => {} };

const status = (patch: Partial<FactoryStatus> = {}): FactoryStatus =>
  FactoryStatus.parse({
    projectId: "p-app",
    mode: "software_factory",
    experimental: true,
    loopState: "building",
    pausedReason: null,
    killSwitch: false,
    globalKillSwitch: false,
    limits: FactoryLimits.parse({ dailyBudget: { usd: 10 } }),
    tuning: {},
    spendToday: { usd: 1, tokens: 1000 },
    mergesToday: 0,
    consecutiveFailures: 0,
    activeSessions: 2,
    backlog: [],
    inProgress: [],
    mergeChecks: [],
    recent: [],
    visionExists: true,
    lastDigest: null,
    lastTickAt: at,
    ...patch,
  });

function renderHeader(f: FactoryStatus) {
  const client = createMockClient();
  const killSwitch = vi.fn(async () => ({
    on: false,
    stoppedSessions: [],
    draining: true,
    inFlight: 2,
  }));
  client.factory.killSwitch = killSwitch;
  const resume = vi.fn(async () => ({}) as never);
  client.factory.resume = resume;
  renderWithClient(
    <ViewHeader project={project} f={f} needsPerson={0} failed={0} view={view} />,
    client,
    { withRouter: true },
  );
  return Object.assign(killSwitch, { resume });
}

describe("the kill switch's two ways to stop (#286)", () => {
  it("offers finishing current work first, then Stop now, and starts a drain", async () => {
    const killSwitch = renderHeader(status());
    const trigger = await screen.findByRole("button", { name: /Kill switch/ });
    fireEvent.keyDown(trigger, { key: "Enter" });
    const items = await screen.findAllByRole("menuitem");
    expect(items.map((i) => i.textContent)).toEqual([
      expect.stringMatching(/^Finish current work, then stop/),
      expect.stringMatching(/^Stop now/),
    ]);
    fireEvent.click(items[0] as HTMLElement);
    expect(await screen.findByText("Finish current work, then stop?")).toBeTruthy();
    expect(screen.getByRole("combobox", { name: "Drain time limit" }).textContent).toBe(
      "No time limit",
    );
    fireEvent.click(screen.getByRole("button", { name: "Finish, then stop" }));
    await waitFor(() =>
      expect(killSwitch).toHaveBeenCalledWith({ projectId: "p-app" }, true, {
        mode: "drain",
        drainLimitMin: null,
      }),
    );
  });

  it("shows the draining count, with Resume and Stop now", async () => {
    const killSwitch = renderHeader(
      status({
        loopState: "draining",
        drain: { since: at, inFlight: 2, total: 3, deadline: null },
      }),
    );
    expect((await screen.findByTestId("factory-drain")).textContent).toContain(
      "Draining: 2 items in flight",
    );
    expect(screen.queryByRole("button", { name: /Kill switch/ })).toBeNull();
    expect(screen.getByRole("button", { name: /Stop now/ })).toBeTruthy();
    fireEvent.click(screen.getByTestId("factory-drain-resume"));
    await waitFor(() =>
      expect(killSwitch).toHaveBeenCalledWith({ projectId: "p-app" }, false, {
        mode: undefined,
        drainLimitMin: undefined,
      }),
    );
    expect(killSwitch.resume).not.toHaveBeenCalled();
  });

  it("resumes the paused loop too when Resume is pressed while paused and draining", async () => {
    const killSwitch = renderHeader(
      status({
        loopState: "paused",
        pausedReason: "daily budget reached",
        drain: { since: at, inFlight: 1, total: 1, deadline: null },
      }),
    );
    expect((await screen.findByTestId("factory-drain")).textContent).toContain(
      "paused: daily budget reached",
    );
    // One Resume only: the pause's own button stays hidden while draining.
    expect(screen.getAllByRole("button", { name: /Resume/ })).toHaveLength(1);
    const resume = screen.getByTestId("factory-drain-resume");
    expect(resume.getAttribute("title")).toMatch(/the drain and the pause/);
    fireEvent.click(resume);
    await waitFor(() => expect(killSwitch.resume).toHaveBeenCalledWith("p-app"));
    expect(killSwitch).not.toHaveBeenCalled();
  });
});

it("releases only the revision shown when the global confirmation opened", async () => {
  const client = createMockClient();
  const change = vi
    .spyOn(client.factory, "setGlobalKillSwitch")
    .mockRejectedValue(new Error("The stop setting changed"));
  let current = { killSwitch: true, killSwitchRevision: 11 };
  vi.spyOn(client.factory, "getGlobalKillSwitch").mockImplementation(async () => current);
  const { queryClient } = renderWithClient(<GeneralSettings />, client, { withRouter: true });
  fireEvent.click(await screen.findByRole("button", { name: "Release global kill switch" }));
  const release = await screen.findByRole("button", { name: "Release" });
  current = { killSwitch: true, killSwitchRevision: 12 };
  await act(() => queryClient.invalidateQueries({ queryKey: factoryKeys.globalSwitch }));
  fireEvent.click(release);
  await waitFor(() =>
    expect(toast.error).toHaveBeenCalledWith("Check the global stop setting", {
      description: "The stop setting changed",
    }),
  );
  expect(change.mock.calls).toEqual([[{ active: false, expectedRevision: 11 }]]);
});

it("shows and releases an acknowledged desktop stop when the general snapshot cannot be parsed", async () => {
  const client = createHttpClient("http://desk");
  const delayedRead = Promise.withResolvers<Response>();
  const commands: unknown[] = [];
  let reads = 0;
  let snapshots = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      if (url.endsWith("/api/snapshot")) {
        snapshots++;
        return Response.json({ settings: { factory: { killSwitch: false } } });
      }
      if (!url.endsWith("/api/factory/kill-switch")) return new Response(null, { status: 404 });
      if (init?.method === "GET") {
        reads++;
        return reads === 1
          ? delayedRead.promise
          : Response.json({ ok: true, killSwitch: false, revision: 0 });
      }
      commands.push(JSON.parse(String(init?.body)));
      return Response.json({
        ok: true,
        killSwitch: commands.length === 1,
        revision: commands.length,
      });
    }),
  );
  const { queryClient } = renderWithClient(<GeneralSettings />, client, { withRouter: true });
  await waitFor(() => {
    expect(snapshots).toBeGreaterThan(0);
    expect(reads).toBe(1);
  });
  expect(screen.queryByText(t("settings.general.killSwitchUnknownHelp"))).not.toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Stop every factory" }));
  fireEvent.click(await screen.findByRole("button", { name: "Stop everything" }));
  await screen.findByRole("button", { name: "Release global kill switch" });
  await act(async () => {
    delayedRead.resolve(Response.json({ ok: true, killSwitch: false, revision: 0 }));
    await queryClient.refetchQueries({ queryKey: factoryKeys.globalSwitch });
  });
  expect(screen.queryByText(t("settings.general.killSwitchOnHelp"))).not.toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Release global kill switch" }));
  fireEvent.click(await screen.findByRole("button", { name: "Release" }));
  await screen.findByText(t("settings.general.killSwitchOffHelp"));
  expect(screen.queryByRole("button", { name: "Stop every factory" })).not.toBeNull();
  expect(commands).toEqual([
    { active: true, on: true },
    { active: false, expectedRevision: 1 },
  ]);
});

it("uses the legacy switch, not loop resume, to release a legacy project or global stop", async () => {
  let globalStop = true;
  const client = createHttpClient("http://desk");
  const writes: unknown[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const path = new URL(url).pathname;
      if (init?.method === "GET") {
        if (path === "/api/settings")
          return Response.json({ factory: { killSwitch: globalStop, killSwitchRevision: 9 } });
        return new Response(null, { status: 404 });
      }
      writes.push([path, JSON.parse(String(init?.body))]);
      if (path === "/api/factory/kill-switch") globalStop = false;
      return Response.json({ on: false, stoppedSessions: [] });
    }),
  );
  renderWithClient(<GeneralSettings />, client, { withRouter: true });
  fireEvent.click(await screen.findByRole("button", { name: "Release global kill switch" }));
  fireEvent.click(await screen.findByRole("button", { name: "Release" }));
  await screen.findByText(t("settings.general.killSwitchOffHelp"));
  await client.factory.killSwitch({ projectId: "alpha" }, false);
  expect(writes).toEqual([
    ["/api/factory/kill-switch", { on: false }],
    ["/api/projects/alpha/kill-switch", { on: false }],
  ]);
});

it("resumes only the named desktop project and rejects mismatched acknowledgements", async () => {
  const factory = createHttpClient("http://desk").factory;
  const writes: unknown[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      if (init?.method === "GET" && url.endsWith("/api/factory/kill-switch")) {
        return Response.json({ ok: true, killSwitch: true, revision: 18 });
      }
      writes.push([new URL(url).pathname, JSON.parse(String(init?.body))]);
      return Response.json({
        projectId: writes.length === 1 ? "alpha" : "beta",
        state: "running",
        updatedAt: at,
      });
    }),
  );
  await expect(factory.killSwitch({ projectId: "alpha" }, false)).resolves.toMatchObject({
    projectId: "alpha",
    state: "running",
  });
  await expect(factory.killSwitch({ projectId: "alpha" }, false)).rejects.toThrow();
  expect(writes).toEqual(Array(2).fill(["/api/projects/alpha/factory/resume", {}]));
});

it("does not downgrade unreadable desktop reads or retry a rejected revision as a legacy release", async () => {
  const factory = createHttpClient("http://desk").factory;
  const calls: unknown[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      calls.push([
        init?.method,
        new URL(url).pathname,
        init?.body && JSON.parse(String(init.body)),
      ]);
      if (init?.method === "GET") return Response.json({ ok: true, killSwitch: true });
      return Response.json({ error: "factory_revision_conflict" }, { status: 409 });
    }),
  );
  await expect(factory.getGlobalKillSwitch()).rejects.toThrow();
  await expect(
    factory.setGlobalKillSwitch({ active: false, expectedRevision: 7 }),
  ).rejects.toMatchObject({ status: 409 });
  expect(calls).toEqual([
    ["GET", "/api/factory/kill-switch", undefined],
    ["POST", "/api/factory/kill-switch", { active: false, expectedRevision: 7 }],
  ]);
});
