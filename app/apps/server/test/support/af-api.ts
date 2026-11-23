import { createServer } from "node:http";
import { join } from "node:path";
import { Hono } from "hono";
import { vi } from "vitest";
import type { ProjectionDb } from "../../src/af/projection-db";
import type { AfInvokeFn } from "../../src/af/routes-table";
import { wireAfServer } from "../../src/af/server-wiring";
import type { Database } from "../../src/db/client";
import { EventStore } from "../../src/events/store";
import { NetworkAccess } from "../../src/network/access";
import { HttpListener } from "../../src/network/listener";
import { RemoteAccessStore } from "../../src/network/store";
import { ensureHome } from "../../src/paths";
import { mountTerminalSocket } from "../../src/realtime/terminal-routes";
import { TerminalBridge } from "../../src/realtime/terminals";
import { createApi } from "../../src/routes/api";
import { RunnerHub } from "../../src/runner/hub";
import { type AppServices, createServices } from "../../src/services/container";
import type { Exec } from "../../src/services/exec";
import { afProjectView } from "../../src/services/projects/af-projects";
import { MemorySecretStore } from "../../src/services/secrets";
import { SettingsStore } from "../../src/settings-store";

export function mountAfApi(
  {
    home,
    db,
    projection,
    exec,
    bootstrapHost = false,
  }: { home: string; db: Database; projection: ProjectionDb; exec?: Exec; bootstrapHost?: boolean },
  invoke: AfInvokeFn,
  resolveStateRoot = async () => join(home, "machine"),
) {
  const paths = ensureHome(home);
  const store = new EventStore(db.db);
  const runners = new RunnerHub({ db: db.db, store, mcpUpstreamUrl: () => "" });
  let services: AppServices;
  const log = vi.fn();
  const onProjectionUpdated = vi.fn();
  const wiring = wireAfServer(
    {
      projectionDb: projection,
      afInvoker: { af: invoke, resolveStateRoot },
      hostId: bootstrapHost ? undefined : "test-host",
    },
    home,
    {
      log,
      detectRegisteredProjectGit: (path) => services.projects.detectRegisteredProjectGit(path),
      projectView: (current) =>
        afProjectView(services.projects.list({ includeArchived: true }), current, db.db, store),
      onProjectionUpdated,
      workerIsActive: async () => false,
    },
  );
  services = createServices({
    db: db.db,
    store,
    paths,
    settings: new SettingsStore(paths.settings),
    runner: runners.home(),
    secrets: new MemorySecretStore(),
    exec,
    projectsDir: join(home, "clones"),
    afLegacyGuard: wiring.afGuard,
    projectionDb: projection,
    afInvoker: wiring.afInvoker,
  });
  const api = createApi({
    services,
    runnerStatus: () => runners.status(),
    startedAt: Date.now(),
    shutdown: () => {},
    network: {
      network: new NetworkAccess({
        listener: new HttpListener(createServer()),
        store: new RemoteAccessStore(paths.remoteAccess),
      }),
      token: "test-token",
      sessionCookie: () => "session-cookie",
      tokenCookie: () => "token-cookie",
    },
    getMachineStateRoot: wiring.getMachineStateRoot,
    hostId: wiring.hostId,
    projectionStatus: wiring.projectionStatus,
    inboxState: wiring.inboxState,
    refreshProjectDisplay: wiring.refreshProjectDisplay,
    prepareProjectGit: wiring.prepareProjectGit,
    getContainment: wiring.getContainment,
    getDoctorScope: wiring.getDoctorScope,
    log,
  });
  const app = new Hono().route("/api", api);
  const terminals = new TerminalBridge({
    runner: services.runner,
    cwdFor: () => home,
    legacyGuard: wiring.afGuard,
  });
  mountTerminalSocket(app, terminals, services, wiring.afGuard);
  return { app, wiring, services, log, onProjectionUpdated };
}
