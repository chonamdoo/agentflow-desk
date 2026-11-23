import { CODEDEN_VERSION } from "@codeden/contracts";
import type { WorkerStarted } from "../adapter";
import { agentEnv } from "../util/agent-env";
import { type ResolvedCommand, spawnResolved } from "../util/exec";
import { type AfScope, clearScopeStatus, readScopeStatus } from "../util/scope";
import { ScopedWorkerLaunch } from "../util/worker-launch";
import type { InitializeParams, InitializeResponse } from "./protocol";
import { CodexRpc, type CodexRpcHandlers } from "./rpc";

/** Notifications CodeDen never uses; opting out keeps the stdio stream small. */
const OPT_OUT = [
  "rawResponseItem/completed",
  "rawResponse/completed",
  "remoteControl/status/changed",
  "fuzzyFileSearch/sessionUpdated",
  "fuzzyFileSearch/sessionCompleted",
];

/**
 * Spawn `codex app-server` (stdio) and complete the `initialize` handshake. Aborting `signal`
 * stops the process at any point, including during the handshake.
 */
export async function startAppServer(
  exe: ResolvedCommand,
  handlers: CodexRpcHandlers,
  opts: {
    env?: Record<string, string>;
    cwd?: string;
    signal?: AbortSignal;
    scope?: AfScope;
    session?: string;
    onWorkerStarted?: WorkerStarted;
  } = {},
): Promise<{ rpc: CodexRpc; info: InitializeResponse }> {
  const env = agentEnv(opts.env);
  if (opts.scope) clearScopeStatus(opts.scope);
  const workerLaunch =
    opts.scope && opts.onWorkerStarted ? new ScopedWorkerLaunch(opts.onWorkerStarted) : undefined;
  const child = spawnResolved(
    exe,
    [...(opts.scope?.execArgs ?? []), "app-server"],
    {
      stdio: ["pipe", "pipe", "pipe"],
      env,
      ...(opts.cwd ? { cwd: opts.cwd } : {}),
    },
    {
      session: opts.session,
      scope: opts.scope,
      workerLaunch,
    },
  );
  const rpc = new CodexRpc(child, handlers, workerLaunch?.finished);
  if (opts.signal) {
    if (opts.signal.aborted) void rpc.close();
    else opts.signal.addEventListener("abort", () => void rpc.close(), { once: true });
  }
  const params: InitializeParams = {
    clientInfo: { name: "codeden", title: "CodeDen", version: CODEDEN_VERSION },
    capabilities: {
      experimentalApi: false,
      requestAttestation: false,
      optOutNotificationMethods: OPT_OUT,
    },
  };
  try {
    const info = await rpc.request<InitializeResponse>("initialize", params);
    rpc.notify("initialized");
    return { rpc, info };
  } catch (error) {
    const closed = rpc.close();
    if (opts.scope) {
      await closed;
      const status = readScopeStatus(opts.scope.statusFile);
      if (status?.scope === "refused") {
        const err = new Error(status.code ?? "scope_refused");
        (err as { code?: string }).code = "scope_refused";
        throw err;
      }
    }
    throw error;
  }
}
