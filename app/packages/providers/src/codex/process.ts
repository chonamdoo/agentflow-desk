import { CODEDEN_VERSION } from "@codeden/contracts";
import type { WorkerStarted } from "../adapter";
import type { ResolvedCommand } from "../util/exec";
import { spawnWithEnvelope } from "../util/execution-envelope";
import { type AfScope, readScopeStatus } from "../util/scope";
import { ScopedWorkerLaunch } from "../util/worker-launch";
import type { InitializeParams, InitializeResponse } from "./protocol";
import { CodexRpc, type CodexRpcHandlers } from "./rpc";

const MAX_STDERR_TAIL_CHARS = 4_000;

const OPT_OUT = [
  "rawResponseItem/completed",
  "rawResponse/completed",
  "remoteControl/status/changed",
  "fuzzyFileSearch/sessionUpdated",
  "fuzzyFileSearch/sessionCompleted",
];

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
  const workerLaunch =
    opts.scope && opts.onWorkerStarted ? new ScopedWorkerLaunch(opts.onWorkerStarted) : undefined;
  const child = spawnWithEnvelope(
    {
      providerId: "codex",
      tier: "scoped",
      executable: exe,
      afScope: opts.scope,
      sessionId: opts.session,
      cwd: opts.cwd,
      env: opts.env,
      workerLaunch,
      ownedProcessGroup: !opts.scope,
    },
    [...(opts.scope?.execArgs ?? []), "app-server"],
    {
      stdio: ["pipe", "pipe", "pipe"],
    },
  );
  let rpcRef: CodexRpc | undefined;
  const onAbort = () => {
    void rpcRef?.close();
  };
  const rpc = new CodexRpc(
    child,
    {
      ...handlers,
      onExit: (code, stderrTail) => {
        opts.signal?.removeEventListener("abort", onAbort);
        handlers.onExit(code, stderrTail.slice(-MAX_STDERR_TAIL_CHARS));
      },
    },
    workerLaunch?.finished,
  );
  rpcRef = rpc;
  if (opts.signal) {
    if (opts.signal.aborted) void rpc.close();
    else opts.signal.addEventListener("abort", onAbort, { once: true });
  }
  const params: InitializeParams = {
    clientInfo: { name: "agentflow", title: "AgentFlow", version: CODEDEN_VERSION },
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
    opts.signal?.removeEventListener("abort", onAbort);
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
