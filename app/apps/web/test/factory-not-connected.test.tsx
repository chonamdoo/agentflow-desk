import { FactoryLimits, FactoryStatus, type Project } from "@codeden/contracts";
import { screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { FACTORY_NOT_CONNECTED_TITLE } from "@/components/factory/factory-not-connected";
import { FactoryPanel } from "@/components/factory/factory-panel";
import { FactoryNotConnectedError, httpFactoryApi } from "@/lib/api/factory-api";
import type { Fetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { FactoryViewPage } from "@/routes/factory-view";
import { renderWithClient } from "./utils";

const RUST_FACTORY_STATE = {
  projectId: "p-storefront",
  loop: null,
  items: [],
  held: [],
  digests: [],
  lessons: [],
  worker: { attached: false, reason: "no_autonomous_worker_attached" },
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

describe("factory screen on a server without an attached worker", () => {
  it("rejects the server's detached worker state instead of parsing it as a factory status", async () => {
    const detached = httpFactoryApi(fetcherReplying(RUST_FACTORY_STATE)).status("p-storefront");
    await expect(detached).rejects.toBeInstanceOf(FactoryNotConnectedError);
    await expect(detached).rejects.toMatchObject({ reason: "no_autonomous_worker_attached" });

    const legacy = await httpFactoryApi(fetcherReplying(LEGACY_STATUS)).status("p-storefront");
    expect(legacy.loopState).toBe("idle");
  });

  it("shows the not-connected notice in the factory panel", async () => {
    const { client, project } = await factoryClient();
    renderWithClient(<FactoryPanel project={project} />, client, { withRouter: true });

    const notice = await screen.findByTestId("factory-not-connected");
    expect(notice.textContent).toContain(FACTORY_NOT_CONNECTED_TITLE);
    expect(FACTORY_NOT_CONNECTED_TITLE).toBe("이 서버에서는 공장이 아직 연결되지 않았어요");
    expect(screen.queryByTestId("factory-panel")).toBeNull();
  });

  it("shows the not-connected notice on the factory view page", async () => {
    const { client } = await factoryClient();
    renderWithClient(<FactoryViewPage projectId="p-storefront" />, client, { withRouter: true });

    const notice = await screen.findByTestId("factory-not-connected");
    expect(notice.textContent).toContain(FACTORY_NOT_CONNECTED_TITLE);
    expect(screen.queryByTestId("factory-view")).toBeNull();
  });
});
