import { randomBytes, randomUUID, timingSafeEqual } from "node:crypto";
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { monitorEventLoopDelay } from "node:perf_hooks";
import {
  CODEDEN_VERSION,
  RUNNER_PROTOCOL_VERSION,
  RUNNER_SHUTDOWN_GRACE_MS,
  type RunnerBackendId,
  type RunnerEvent,
  type RunnerLock,
  type RunnerStream,
} from "@codeden/contracts";
import {
  builtinProviders,
  configureClaudeSdk,
  FakeProvider,
  loadFixture,
  OpenCodeAdapter,
  type ProviderAdapter,
  ProviderRegistry,
  ReplayProvider,
  type ResolvedCommand,
  resolveExecutable,
} from "@codeden/providers";
import { serve, upgradeWebSocket } from "@hono/node-server";
import { Hono } from "hono";
import { WebSocketServer } from "ws";
import { BrowserManager, createBrowserCommandHandlers } from "./browser";
import type { RunnerCore } from "./commands";
import { connectionHandlers, type ServerConnection } from "./connection";
import { DeltaBatcher, type DeltaBatcherOptions } from "./delta-batcher";
import { Journal } from "./journal";
import { assertSingleInstance, readLock } from "./lock";
import { LinkMcpUpstream } from "./mcp/link-upstream";
import { HttpMcpUpstream, handleMcpRequest, type McpUpstream } from "./mcp/proxy";
import { ProcessSupervisor } from "./process/supervisor";
import { TerminalHost } from "./pty/terminal-host";
import { SessionHost } from "./session-host";
import { CheckRunner } from "./workspace/checks";
import { WorkspaceFsHost } from "./workspace/fs";
import { emptyTrash } from "./workspace/trash";

export interface StartRunnerOptions {
  /** CodeDen data directory; the runner uses `<home>/runner/` and `<home>/wt/`. */
  home: string;
  /** Where this runner runs, reported to the server in `welcome`. Default `local`. */
  backend?: RunnerBackendId;
  /** Load the scripted Fake provider (development and tests). */
  enableFakeProvider?: boolean;
  /** Extra adapters (tests). */
  adapters?: ProviderAdapter[];
  /** Load the real Claude Code, Codex and OpenCode adapters (the runner process does; tests opt in). */
  builtinProviders?: boolean;
  /**
   * Run OpenCode from this executable instead of looking for `opencode` (an install outside
   * PATH, or the fake OpenCode in tests). Loads OpenCode even without the built-ins.
   */
  openCodeExecutable?: string;
  /** Recorded fixtures to serve as Replay providers (tests), registered as `replay-<n>`. */
  replayFixtures?: string[];
  /** Port to listen on (127.0.0.1); 0 = random. */
  port?: number;
  /** Initial MCP proxy upstream (the server's `/mcp`); also set by `runner.configure`. */
  mcpUpstreamUrl?: string;
  /** Version reported in the handshake and lock file. Default `CODEDEN_VERSION` (tests override). */
  version?: string;
  /** On close, also kill leftover descendants of this process (the real runner process). */
  sweepDescendants?: boolean;
  /** Replace the browser engine (tests); by default one `BrowserManager` per runner. */
  browser?: BrowserManager;
  /** Called after `runner.shutdown` or a drain-and-exit closed everything (the CLI exits). */
  onShutdown?: (error?: Error) => void;
  /** How streamed deltas are batched before they are journaled (tests lengthen the window). */
  deltaBatching?: DeltaBatcherOptions;
  lockCheckMs?: number;
  closeGraceMs?: number;
  killAllGraceMs?: number;
  journalPersistMs?: number;
  log?: (message: string) => void;
}

export interface RunningRunner {
  port: number;
  token: string;
  lockFile: string;
  /** Agent-facing MCP proxy URL. */
  mcpUrl: string;
  close(): Promise<void>;
  journal?: Journal;
}

const LOOPBACK = /^(127\.0\.0\.1|localhost|\[::1\])(:\d+)?$/i;
const DEFAULT_DRAIN_TIMEOUT = 5 * 60_000;
const LOCK_CHECK_MS = 5_000;
const CLOSE_GRACE_MS = 10_000;
const KILL_ALL_GRACE_MS = 35_000;
/**
 * A server attaching refreshes provider model lists confirmed longer ago than this (or by an
 * executable that has changed since). Each refresh starts a provider CLI, so not on every
 * reconnect; runner start-up, sessions and `provider.detect` refresh too.
 */
export const MODEL_LIST_MAX_AGE_MS = 10 * 60_000;

function asError(failure: unknown): Error {
  return failure instanceof Error ? failure : new Error(String(failure));
}

/** An `opencode` given by path: a JavaScript file runs with Node.js (a test stand-in). */
function openCodeCommand(file: string): ResolvedCommand | undefined {
  if (/\.[cm]?js$/i.test(file)) {
    return existsSync(file) ? { kind: "node-script", path: file, script: file } : undefined;
  }
  return resolveExecutable(file);
}

/**
 * Start the runner (§4.2): WebSocket server on 127.0.0.1, lock file with port/token/pid,
 * provider sessions, terminals, git/worktree operations, the local MCP proxy and a durable
 * journal. Survives server restarts.
 */
export async function startRunner(opts: StartRunnerOptions): Promise<RunningRunner> {
  const log = opts.log ?? (() => {});
  const version = opts.version ?? CODEDEN_VERSION;
  const dir = join(opts.home, "runner");
  mkdirSync(dir, { recursive: true });
  const lockFile = join(dir, "runner.json");
  const claim = await assertSingleInstance(lockFile, opts.home, log);

  const wss = new WebSocketServer({ noServer: true });
  let app: Hono;
  let server: ReturnType<typeof serve> | undefined;
  let diagnostics: ReturnType<typeof setInterval> | undefined;
  let loopDelay: ReturnType<typeof monitorEventLoopDelay> | undefined;

  try {
    server = await new Promise<ReturnType<typeof serve>>((resolve, reject) => {
      const s = serve(
        {
          fetch: (req: Request, ...rest: unknown[]) =>
            (
              app as unknown as {
                fetch: (r: Request, ...args: unknown[]) => Response | Promise<Response>;
              }
            ).fetch(req, ...rest),
          port: opts.port ?? 0,
          hostname: "127.0.0.1",
          websocket: { server: wss },
        },
        () => resolve(s),
      );
      s.once("error", reject);
    });
    const port = (server.address() as AddressInfo).port;
    const stateFile = join(dir, "state.json");
    let runnerId: string;
    try {
      const raw = JSON.parse(readFileSync(stateFile, "utf8")) as { runnerId?: string };
      runnerId = typeof raw.runnerId === "string" ? raw.runnerId : randomUUID();
    } catch {
      runnerId = randomUUID();
    }

    let superseded = false;
    let attached: ServerConnection | undefined;
    let stopped = false;
    let shuttingDown = false;
    let closing: Promise<void> | undefined;
    const finish = (error?: Error) =>
      void close().then(
        () => opts.onShutdown?.(error),
        (failure: unknown) => opts.onShutdown?.(error ?? asError(failure)),
      );
    const token = randomBytes(32).toString("hex");
    const startedAt = new Date().toISOString();
    // Claude Code support is installed on demand into `<home>/deps` in the published package.
    configureClaudeSdk({
      depsDir: join(opts.home, "deps"),
      onProgress: (line) => log(`claude sdk: ${line}`),
    });
    const registry = new ProviderRegistry(opts.adapters ?? []);
    if (opts.enableFakeProvider && !registry.get("fake"))
      registry.register(new FakeProvider({ delayMs: 15 }));
    if (opts.openCodeExecutable && !registry.get("opencode")) {
      const executable = openCodeCommand(opts.openCodeExecutable);
      if (executable) registry.register(new OpenCodeAdapter({ executable }));
      else log(`opencode: ${opts.openCodeExecutable} not found; looking for it on PATH`);
    }
    if (opts.builtinProviders) {
      for (const adapter of builtinProviders())
        if (!registry.get(adapter.id)) registry.register(adapter);
    }
    opts.replayFixtures?.forEach((file, i) => {
      registry.register(
        new ReplayProvider(loadFixture(file), { id: i === 0 ? "replay" : `replay-${i}` }),
      );
    });

    const ownLock: RunnerLock = {
      pid: process.pid,
      port,
      token,
      version,
      protocolVersion: RUNNER_PROTOCOL_VERSION,
      runnerId,
      startedAt,
      providers: registry.list().map((adapter) => adapter.id),
    };
    const stopOnJournalError = (operation: string, failure: unknown) => {
      if (superseded || stopped) return;
      const error = asError(failure);
      log(`journal: ${operation} failed, stopping runner for recovery: ${error.message}`);
      shuttingDown = true;
      draining = true;
      stopped = true;
      journal.disable();
      setImmediate(finish, error);
    };
    const journal = claim.publish(
      ownLock,
      () =>
        new Journal(dir, {
          runnerId,
          persistMs: opts.journalPersistMs,
          isLockHeld: () => !superseded && readLock(lockFile)?.token === token,
          withLock: (write) => !superseded && claim.withOwner(write),
          onAppend: (message) => {
            if (!superseded && !stopped) attached?.deliver(message);
          },
          onAppendError: (error) => stopOnJournalError("append", error),
          onPersistError: (error) => stopOnJournalError("persist", error),
        }),
    );

    const connections = new Set<ServerConnection>();
    let draining = false;
    let drainExit: Promise<void> | undefined;
    let mcpUpstream: McpUpstream | undefined = opts.mcpUpstreamUrl
      ? new HttpMcpUpstream(opts.mcpUpstreamUrl)
      : undefined;
    // MCP over the server connection, for a runner that can't reach the server's loopback (§11).
    const mcpLink = new LinkMcpUpstream({ channel: () => attached });

    const journalEvent = (event: RunnerEvent) => {
      if (stopped || superseded) return; // late callbacks after close (killed processes)
      try {
        if (event.kind === "agent" && event.event.type === "item.delta") journal.queueDelta(event);
        else journal.append(event);
      } catch (error) {
        if (superseded || stopped || journal.isDisabled()) return;
        throw error;
      }
    };
    // Every durable event goes through the batcher: streamed deltas wait briefly to be merged,
    // and any other event journals the batches it follows first, so order is kept.
    const deltas = new DeltaBatcher(journalEvent, opts.deltaBatching);
    const emit = (event: RunnerEvent) => {
      if (!stopped) deltas.push(event);
    };
    const stream = (data: RunnerStream) => {
      attached?.deliver({ type: "stream", ts: new Date().toISOString(), stream: data });
    };
    // Model lists change after the handshake (discovery, sessions): keep the server current.
    const stopProviderUpdates = registry.onChange(() => {
      if (!stopped) attached?.deliver({ type: "providers", providers: registry.info() });
    });
    const supervisor = new ProcessSupervisor();
    const host = new SessionHost(registry, emit, { log });
    const terminals = new TerminalHost({
      supervisor,
      emit,
      stream,
      isAfWorktree: (cwd) => host.isAfWorktree(cwd),
      isAfSession: (id) => host.isAfSession(id),
    });
    // Chromium launches lazily on the first `browser.*` command (§12.2).
    const browserManager =
      opts.browser ??
      new BrowserManager({ stream, log, isAfSession: (id) => host.isAfSession(id) });
    const browser = createBrowserCommandHandlers({ manager: browserManager });
    const files = new WorkspaceFsHost(opts.home);

    const core: RunnerCore = {
      home: opts.home,
      backend: opts.backend ?? "local",
      version,
      journal,
      host,
      terminals,
      supervisor,
      registry,
      browser,
      files,
      checks: new CheckRunner(supervisor),
      startedAt,
      emit,
      log,
      isDraining: () => draining || shuttingDown,
      isShuttingDown: () => shuttingDown,
      drain: ({ reason, timeoutMs, exitWhenDrained }) => {
        if (!draining) {
          draining = true;
          log(`draining: ${reason}`);
          emit({ kind: "runner.draining", reason });
        }
        if (exitWhenDrained && !drainExit) {
          drainExit = host.drain(timeoutMs ?? DEFAULT_DRAIN_TIMEOUT).then(() => finish());
        }
      },
      configureMcp: ({ url, link }) => {
        mcpUpstream = link ? mcpLink : url ? new HttpMcpUpstream(url) : undefined;
        return mcpUpstream ? `http://127.0.0.1:${port}/mcp` : null;
      },
      mcpResponse: (from, frame) => mcpLink.receive(from, frame),
      shutdown: () => finish(),
    };

    app = new Hono();
    app.use("*", async (c, next) => {
      if (!LOOPBACK.test(c.req.header("host") ?? "")) return c.text("Forbidden host", 403);
      // Only the server and agents' MCP clients call the runner; a browser page never may.
      if (c.req.header("origin") !== undefined) return c.text("Forbidden origin", 403);
      return next();
    });
    // Agents authenticate with their session-scoped token, validated by the server.
    app.all("/mcp", (c) => handleMcpRequest(c.req.raw, mcpUpstream));
    app.use("*", async (c, next) => {
      const auth = c.req.header("authorization") ?? "";
      const given = Buffer.from(auth.replace(/^Bearer\s+/i, ""));
      const expected = Buffer.from(token);
      if (given.length !== expected.length || !timingSafeEqual(given, expected)) {
        return c.text("Unauthorized", 401);
      }
      return next();
    });
    app.get("/health", (c) => {
      if (shuttingDown) {
        return c.json({ ok: false, shuttingDown: true, version, runnerId: journal.runnerId });
      }
      return c.json({ ok: true, version, runnerId: journal.runnerId });
    });
    app.use("/runner", async (c, next) => {
      if (shuttingDown) return c.text("Runner is shutting down", 503);
      return next();
    });
    app.get(
      "/runner",
      upgradeWebSocket(() =>
        connectionHandlers(
          core,
          (conn) => {
            if (shuttingDown) {
              conn.close(superseded ? "superseded" : "runner stopping", superseded ? 4001 : 1001);
              return;
            }
            connections.add(conn);
          },
          (conn) => {
            connections.delete(conn);
            if (attached === conn) attached = undefined;
            // Agents' MCP requests that went out on it get no answer now: fail them.
            mcpLink.closed(conn);
          },
          (conn) => {
            if (shuttingDown) {
              conn.close(superseded ? "superseded" : "runner stopping", superseded ? 4001 : 1001);
              return;
            }
            // A newer server connection replaces the previous one.
            if (attached && attached !== conn) attached.close("replaced by a new connection");
            attached = conn;
            log("server attached");
            // The runner outlives app restarts, and a model release changes a provider's list
            // without any local change: a (re)starting app gets a fresh list unless it is recent.
            void registry.refreshModels(undefined, { maxAgeMs: MODEL_LIST_MAX_AGE_MS });
          },
        ),
      ),
    );

    log(`runner ${journal.runnerId} listening on 127.0.0.1:${port}`);
    loopDelay = monitorEventLoopDelay({ resolution: 20 });
    loopDelay.enable();
    diagnostics = setInterval(() => {
      if (!loopDelay) return;
      const eventLoopMaxMs = Math.round(loopDelay.max / 1e6);
      loopDelay.reset();
      const { appendCount, appendMaxMs, journalQueuedBytes } = journal.takeAppendDiagnostics();
      const { replayMaxMs = 0, socketQueuedBytes = 0 } = attached?.takeDiagnostics() ?? {};
      if (
        appendCount ||
        replayMaxMs ||
        journalQueuedBytes ||
        socketQueuedBytes ||
        eventLoopMaxMs >= 100
      ) {
        log(
          `runner diagnostics: eventLoopMaxMs=${eventLoopMaxMs} appendCount=${appendCount} appendMaxMs=${appendMaxMs.toFixed(1)} replayMaxMs=${replayMaxMs.toFixed(1)} journalQueuedBytes=${journalQueuedBytes} socketQueuedBytes=${socketQueuedBytes}`,
        );
      }
    }, 60_000).unref();
    // Ask providers for their models now, so pickers are right before the first session.
    // Spawns provider CLIs, so it runs in the background; it never throws.
    void registry.refreshModels();
    // Finish deleting worktrees a previous run moved to the trash; it never throws.
    void emptyTrash(opts.home, { log });

    const removeLock = () => claim.release();
    process.once("exit", removeLock);
    const lockWatch = setInterval(() => {
      const current = readLock(lockFile);
      if (!current || current.token === token || closing) return;
      log(`runner pid ${current.pid} took over this home; shutting down`);
      shuttingDown = true;
      draining = true;
      superseded = true;
      journal.disable();
      for (const conn of connections) conn.close("superseded", 4001);
      stopped = true;
      finish();
    }, opts.lockCheckMs ?? LOCK_CHECK_MS);
    lockWatch.unref();

    async function close(): Promise<void> {
      shuttingDown = true;
      draining = true;
      closing ??= (async () => {
        try {
          claim.markShuttingDown(ownLock, Date.now() + RUNNER_SHUTDOWN_GRACE_MS);
        } catch (error) {
          log(`publishing shutdown deadline: ${String(error)}`);
        }
        // Stop advertising first so a new server spawns a fresh runner instead of reconnecting.
        clearInterval(lockWatch);
        if (diagnostics) clearInterval(diagnostics);
        loopDelay?.disable();
        stopProviderUpdates();
        const graceful = (async () => {
          files.closeAll();
          await Promise.allSettled([
            host.closeAll(),
            terminals.closeAll(),
            browserManager.shutdown().catch((error: unknown) => log(`browser: ${String(error)}`)),
          ]);
        })();
        const graceMs = opts.closeGraceMs ?? CLOSE_GRACE_MS;
        let timer: NodeJS.Timeout | undefined;
        const late = await Promise.race([
          graceful.then(
            () => false,
            (error: unknown) => {
              log(`closing sessions: ${String(error)}`);
              return false;
            },
          ),
          new Promise<boolean>((resolve) => {
            timer = setTimeout(() => resolve(true), graceMs);
          }),
        ]);
        clearTimeout(timer);
        if (late) {
          log(`sessions did not close within ${graceMs} ms; ending their processes`);
          files.closeAll();
        }
        const killGraceMs = opts.killAllGraceMs ?? KILL_ALL_GRACE_MS;
        let killTimer: NodeJS.Timeout | undefined;
        const killLate = await Promise.race([
          supervisor.killAll(opts.sweepDescendants ?? false).then(
            () => false,
            (error: unknown) => {
              log(`stopping processes: ${String(error)}`);
              return false;
            },
          ),
          new Promise<boolean>((resolve) => {
            killTimer = setTimeout(() => resolve(true), killGraceMs);
          }),
        ]);
        clearTimeout(killTimer);
        if (killLate) {
          log(`processes did not stop within ${killGraceMs} ms; continuing shutdown`);
        }
        for (const conn of connections) conn.close("runner stopping");
        wss.close();
        try {
          deltas.flush();
          stopped = true;
          if (!superseded) journal.close();
          else journal.disable();
        } catch (error) {
          stopped = true;
          log(`journal: ${String(error)}`);
          throw error;
        } finally {
          process.off("exit", removeLock);
          removeLock();
          if (server) {
            const runningServer = server;
            await new Promise<void>((resolve) => {
              runningServer.close(() => resolve());
              if ("closeAllConnections" in runningServer) runningServer.closeAllConnections();
            });
          }
        }
        log("runner stopped");
      })();
      return closing;
    }

    return { port, token, lockFile, mcpUrl: `http://127.0.0.1:${port}/mcp`, close, journal };
  } catch (error) {
    if (diagnostics) clearInterval(diagnostics);
    loopDelay?.disable();
    try {
      claim.release();
    } finally {
      wss.close();
      server?.close();
      if (server && "closeAllConnections" in server)
        (server as { closeAllConnections?: () => void }).closeAllConnections?.();
    }
    throw error;
  }
}
