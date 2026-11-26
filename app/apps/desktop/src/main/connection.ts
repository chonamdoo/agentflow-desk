import { join, resolve } from "node:path";
import type { DesktopUpdateCommand } from "@codeden/contracts";
import type { LaunchArgs } from "./args";
import { DEFAULT_PORT } from "./args";
import type { RemoteAttachConnection } from "./remote-attach";
import {
  clearDesktopBackendRecord,
  homeFiles,
  type ProcessIdentity,
  planServer,
  type RecoverBackendOptions,
  readToken,
  recordDesktopBackend,
  recoverOrphanedBackend,
} from "./server-plan";
import {
  type ServerExit,
  ServerProcess,
  type ServerReady,
  ServerStartError,
} from "./server-process";

/** How the app reached its server. */
export interface Connection {
  url: string;
  token: string;
  version: string;
  /** The server the app started (null when it attached to one started by `codeden` or a remote host). */
  server: ServerProcess | null;
  mode?: "local" | "remote";
  remote?: RemoteAttachConnection;
}

export interface ConnectOptions {
  args: LaunchArgs;
  /** `dist/server.js`. */
  serverEntry: string;
  onServerCreated?: (server: ServerProcess) => void;
  onUpdateCommand: (id: string, command: DesktopUpdateCommand) => void;
  onExit?: (exit: ServerExit) => void;
  onUnexpectedExit: (code: number | null) => void;
  log: (message: string) => void;
  signal?: AbortSignal;
  recovery?: Omit<RecoverBackendOptions, "log" | "signal">;
  inspectProcess?: (pid: number) => ProcessIdentity | null;
}

/**
 * Attach to the server already running for this home, or start one (§17). A server the app
 * starts listens on `--port`, else 4317, else any free port when 4317 is taken.
 */
export async function connect(opts: ConnectOptions): Promise<Connection> {
  const { args, log } = opts;
  const plan = await planServer(args.home);
  if (opts.signal?.aborted) throw new ServerStartError("Server start cancelled", null);
  const token = plan.kind === "attach" ? readToken(args.home) : null;
  if (plan.kind === "attach" && token) {
    log(`server: attaching to pid ${plan.lock.pid} on port ${plan.lock.port}`);
    return {
      url: `http://127.0.0.1:${plan.lock.port}`,
      token,
      version: plan.lock.version,
      server: null,
    };
  }
  const recovery = await recoverOrphanedBackend(args.home, {
    ...opts.recovery,
    log,
    signal: opts.signal,
  });
  if (opts.signal?.aborted) throw new ServerStartError("Server start cancelled", null);
  if (recovery.outcome === "healthy") {
    const replan = await planServer(args.home);
    if (opts.signal?.aborted) throw new ServerStartError("Server start cancelled", null);
    const retryToken = replan.kind === "attach" ? readToken(args.home) : null;
    if (replan.kind === "attach" && retryToken) {
      log(`server: attaching to pid ${replan.lock.pid} on port ${replan.lock.port}`);
      return {
        url: `http://127.0.0.1:${replan.lock.port}`,
        token: retryToken,
        version: replan.lock.version,
        server: null,
      };
    }
  }
  const resolvedHome = resolve(args.home);
  const resolvedEntry = resolve(opts.serverEntry);
  const ports = args.port !== null ? [args.port] : [DEFAULT_PORT, 0];
  let lastError: unknown;
  for (const port of ports) {
    if (opts.signal?.aborted) throw new ServerStartError("Server start cancelled", null);
    let ownedPid: number | undefined;
    const server = new ServerProcess({
      entry: resolvedEntry,
      home: resolvedHome,
      port,
      fake: args.fake,
      logFile: join(homeFiles(resolvedHome).logs, "desktop-server.log"),
      onUpdateCommand: opts.onUpdateCommand,
      onExit: (exit) => {
        if (ownedPid !== undefined) clearDesktopBackendRecord(resolvedHome, ownedPid);
        opts.onExit?.(exit);
      },
      onUnexpectedExit: opts.onUnexpectedExit,
      log,
    });
    opts.onServerCreated?.(server);
    try {
      const ready: ServerReady = await server.start(opts.signal);
      if (opts.signal?.aborted) {
        await server.stop({ stopRunner: false });
        throw new ServerStartError("Server start cancelled", null);
      }
      const started = readToken(resolvedHome);
      if (!started) throw new Error("The server started without an install token");
      const pid = server.pid;
      if (pid !== undefined) {
        ownedPid = pid;
        try {
          recordDesktopBackend(
            resolvedHome,
            { pid, port: ready.port, entry: resolvedEntry },
            opts.inspectProcess,
          );
        } catch (error) {
          log(`server: could not record backend identity: ${String(error)}`);
        }
      }
      return { url: ready.url, token: started, version: ready.version, server };
    } catch (error) {
      if (
        opts.signal?.aborted ||
        (error instanceof ServerStartError && error.message === "Server start cancelled")
      ) {
        throw new ServerStartError("Server start cancelled", null);
      }
      lastError = error;
      const inUse = error instanceof ServerStartError && error.code === "EADDRINUSE";
      log(`server: could not start on port ${port}: ${String(error)}`);
      if (!inUse) break;
    }
  }
  throw lastError instanceof Error ? lastError : new Error(String(lastError));
}

/** The window URL for a UI route: local mode exchanges the token for a cookie; remote mode relies on the memory-only session cookie. */
export function launchUrl(conn: Pick<Connection, "url" | "token" | "mode">, path = "/"): string {
  const url = new URL(path, conn.url);
  if (conn.mode !== "remote" && conn.token) {
    url.searchParams.set("token", conn.token);
  }
  return url.href;
}
