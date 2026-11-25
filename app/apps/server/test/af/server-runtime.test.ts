import { existsSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { CODEDEN_VERSION, InboxItem, RUNNER_PROTOCOL_VERSION } from "@codeden/contracts";
import {
  FakeProvider,
  type ProviderAdapter,
  ProviderRegistry,
  type ProviderSession,
} from "@codeden/providers";
import { SessionHost } from "@codeden/runner";
import { afterEach, expect, it, vi } from "vitest";
import { type AfInvoker, createAfInvoker } from "../../src/af/invoke";
import { markLoginShellPathApplied, resetLoginShellPathApplied } from "../../src/af/tools";
import { HttpListener } from "../../src/network/listener";
import { createApi } from "../../src/routes/api";
import { inboxRoutes } from "../../src/routes/inbox";
import { findOrStartRunner, openLoopbackTransport } from "../../src/runner/transport-loopback";
import { type RunningServer, startServer } from "../../src/server";
import { removeTree } from "../support/remove-tree";
import { admitWorker } from "./attach-loop-fixture";

vi.mock("../../src/af/invoke", { spy: true });
vi.mock("../../src/runner/transport-loopback", { spy: true });

let home: string;
let server: RunningServer | undefined;
let sessionHost: SessionHost | undefined;
let statusDir: string | undefined;

afterEach(async () => {
  await server?.close();
  await sessionHost?.closeAll();
  if (statusDir) await removeTree(statusDir);
  await removeTree(home);
  resetLoginShellPathApplied();
  vi.restoreAllMocks();
});

function connectRunner(provider: FakeProvider) {
  const registry = new ProviderRegistry([provider]);
  const identity = {
    runnerId: "af-test-runner",
    pid: process.pid,
    protocolVersion: RUNNER_PROTOCOL_VERSION,
    startedAt: new Date().toISOString(),
  };
  vi.mocked(findOrStartRunner).mockResolvedValue({
    ...identity,
    port: 12345,
    token: "r".repeat(64),
    version: CODEDEN_VERSION,
    providers: [provider.id],
  });
  vi.mocked(openLoopbackTransport).mockImplementation(async (_lock, handlers) => {
    let seq = 0;
    let connected = true;
    const deliver = (message: unknown) => {
      if (connected) handlers.onMessage(message);
    };
    const runner = new SessionHost(registry, (event) => {
      deliver({ type: "event", seq: ++seq, ts: new Date().toISOString(), event });
    });
    sessionHost = runner;
    const status = () => ({
      sessions: runner.list(),
      journal: { lastSeq: seq, unacked: 0 },
      draining: false,
    });
    return {
      close: async () => {
        connected = false;
      },
      send(message) {
        if (message.type === "hello") {
          deliver({
            ...identity,
            ...status(),
            type: "welcome",
            runnerVersion: CODEDEN_VERSION,
            providers: registry.info(),
            capabilities: { pty: false, browser: false, git: false, mcpProxy: true },
          });
        }
        if (message.type !== "command") return;
        const { command, id } = message;
        const reply = (result: unknown) => deliver({ type: "result", id, ok: true, result });
        switch (command.name) {
          case "runner.configure":
            reply({ mcpProxyUrl: "http://127.0.0.1:12345/mcp" });
            break;
          case "runner.status":
            reply({ ...status(), ptys: [] });
            break;
          case "session.start":
            void runner.start(command).then(reply, (error: Error) => {
              deliver({
                type: "result",
                id,
                ok: false,
                error: { message: error.message },
              });
            });
            break;
          default:
            deliver({ type: "result", id, ok: false, error: { message: command.name } });
        }
      },
    };
  });
}

it("projects and attaches af workers at startup, forwards exits to the inbox, and stops on close", async () => {
  home = mkdtempSync(join(tmpdir(), "af-runtime-"));
  const host = "local-af-host";
  const project = "af-project";
  const key = "run:af-run";
  const run = "af-run";
  const token = "c".repeat(64);
  const board = {
    schema: "af-board/1",
    projects: [
      {
        id: project,
        path: home,
        board: {
          schema: "af-board/1",
          cards: [{ key, run, host, provider: "fake", card_state: "IDLE" }],
          runs: [
            {
              run,
              desired: "live",
              origin: null,
              card_state: "IDLE",
              worktree: home,
              attempt: { task: "implement", n: 1 },
            },
          ],
        },
      },
    ],
  };
  let watchSignal: AbortSignal | undefined;
  const invoke = vi.fn<AfInvoker["af"]>(async ({ argv, signal }) => {
    if (argv.includes("--watch")) {
      watchSignal = signal;
      await new Promise<void>((resolve) => {
        signal?.addEventListener("abort", () => resolve(), { once: true });
      });
    }
    const stdout = argv[0] === "status" ? JSON.stringify(board) : argv[0] === "host" ? host : "";
    return { code: 0, stdout, stderr: "", timedOut: false };
  });
  vi.mocked(createAfInvoker).mockReturnValue({ af: invoke, resolveStateRoot: async () => home });
  markLoginShellPathApplied();
  writeFileSync(
    join(home, "tools.lock.json"),
    JSON.stringify({ schema: 1, af: { path: "/bin/sh" } }),
  );

  const reply = vi.fn((prompt: string) => prompt);
  const provider = new FakeProvider({ reply });
  const opened: ProviderSession[] = [];
  const open = provider.openSession.bind(provider);
  vi.spyOn(provider as ProviderAdapter, "openSession").mockImplementation(
    async (options, onWorkerStarted) => {
      const scope = options.afScope;
      if (!scope) throw new Error("Missing AF scope for attached worker");
      admitWorker(scope);
      const session = await open(options);
      onWorkerStarted?.({ startedAtMs: Number(process.hrtime.bigint()) / 1e6 });
      opened.push(session);
      return session;
    },
  );
  connectRunner(provider);
  vi.spyOn(HttpListener.prototype, "listen").mockImplementation(async () => {
    expect(invoke.mock.calls.filter(([call]) => call.argv[0] === "host")).toMatchObject([
      [{ argv: ["host", "id"], kind: "read" }],
    ]);
    return 12346;
  });
  const running = await startServer({
    port: 0,
    dataDir: home,
    token,
    waitForRunner: true,
    enableFakeProvider: true,
    checkSetupOnStart: false,
    github: { sync: false },
    secrets: "memory",
  });
  server = running;

  const runtime = running.services.afRuntime;
  await vi.waitFor(() =>
    expect(runtime?.projectionDb.getCard(project, key)?.card_state).toBe("IDLE"),
  );
  expect(running.projectionDb).toBe(runtime?.projectionDb);
  expect(invoke.mock.calls.filter(([call]) => call.argv.includes("--watch"))).toHaveLength(1);
  expect(invoke.mock.calls.filter(([call]) => call.argv[0] === "host")).toHaveLength(1);
  await vi.waitFor(() => expect(reply).toHaveBeenCalledWith(expect.stringContaining("af status")), {
    timeout: 12_000,
  });
  const firstWorker = running.services.sessionRepo.list().find((session) => session.af_run === run);
  expect(firstWorker?.afScope?.task).toBe("implement");
  if (!firstWorker?.afScope || !runtime) throw new Error("Missing af worker or runtime");
  statusDir = dirname(firstWorker.afScope.statusFile);

  for (let attempt = 1; attempt <= 3; attempt += 1) {
    await vi.waitFor(() => expect(opened).toHaveLength(attempt));
    const worker = opened[attempt - 1];
    if (!worker) throw new Error("Missing worker to close");
    Object.assign(worker, {
      processExit: {
        exitCode: 7,
        error: { code: "provider_exited", message: "Exit", detail: "stderr tail" },
      },
    });
    await worker.close();
    await vi.waitFor(() =>
      expect(runtime.attachLoop.getBackoffStates()[0]?.consecutiveFastExits).toBe(attempt),
    );
    if (attempt < 3) await runtime.attachLoop.tick();
  }

  const response = await inboxRoutes(running.services).request("/");
  expect(response.status).toBe(200);
  expect(InboxItem.array().parse(await response.json())).toMatchObject([
    {
      kind: "attach_failed",
      projectId: project,
      attempts: 3,
      body: expect.stringContaining("exit code 7. Stderr: stderr tail"),
    },
  ]);
  const api = createApi({
    services: running.services,
    startedAt: Date.now(),
    runnerStatus: () => running.runners.status(),
    network: {
      network: running.network,
      sessionCookie: () => "session",
      tokenCookie: () => "token",
      token,
    },
    shutdown: () => {},
    projectionStatus: () => running.projector?.projectionStatus() ?? "unavailable",
  });
  expect(await (await api.request("/snapshot")).json()).toMatchObject({
    inbox: [{ kind: "attach_failed", projectId: project }],
  });
  expect(await (await api.request("/activity")).json()).toMatchObject({ inbox: 1 });
  const dismiss = await api.request("/inbox/dismiss", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ filter: { projectId: project, kinds: ["attach_failed"] } }),
  });
  expect(dismiss.status).toBe(200);
  expect(await dismiss.json()).toMatchObject({
    dismissed: 0,
    skippedAfIds: [`af:${project}:${key}:attach_failed`],
  });
  expect(watchSignal?.aborted).toBe(false);

  const opening = Promise.withResolvers<void>();
  const release = Promise.withResolvers<void>();
  vi.mocked(provider.openSession).mockImplementationOnce(async (options) => {
    opening.resolve();
    await release.promise;
    return open(options);
  });
  runtime.attachLoop.resetBackoff(project, key);
  const pendingTick = runtime.attachLoop.tick();
  await opening.promise;
  let closed = false;
  const closing = running.close().then(() => {
    closed = true;
  });
  try {
    await vi.waitFor(() => expect(closed).toBe(true), { timeout: 2_000 });
    expect(existsSync(statusDir)).toBe(true);
  } finally {
    release.resolve();
    await pendingTick;
    await closing;
  }
  expect(watchSignal?.aborted).toBe(true);
  expect(() => runtime.projectionDb.getCards()).toThrow("ProjectionDb is closed");
  const callCount = invoke.mock.calls.length;
  await runtime.attachLoop.tick();
  expect(invoke).toHaveBeenCalledTimes(callCount);
}, 15_000);
