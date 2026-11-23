import { tmpdir } from "node:os";
import type { ModelInfo } from "@codeden/contracts";
import type { ResolvedCommand } from "../util/exec";
import { openCodeModelList } from "./models";
import type { OcCredential, OcModel, OcProvider } from "./protocol";
import { OpenCodeServer } from "./server";

/** How long a probe may take, server start-up included. */
export const OPENCODE_PROBE_TIMEOUT_MS = 20_000;
export const OPENCODE_MODEL_WAIT_MS = 5_000;
export const OPENCODE_MODEL_POLL_INTERVAL_MS = 200;

export interface OpenCodeProbeOptions {
  timeoutMs?: number;
  modelWaitMs?: number;
  modelPollIntervalMs?: number;
}

/** What a short-lived OpenCode server reports: version, providers, credentials and models. */
export interface OpenCodeProbe {
  version: string | null;
  /** Providers OpenCode can use (credentials, environment variables, config, free tier). */
  providers: OcProvider[];
  /** Integrations with a saved, active credential (`opencode auth login`). */
  connected: string[];
  models: ModelInfo[];
}

/**
 * Start a private `opencode serve` in the temp directory, read its providers, credentials and
 * models, and stop it. No session is created and no model is called, so nothing is billed.
 * Rejects on failure or after `timeoutMs`; the server is stopped either way.
 */
export async function probeOpenCode(
  exe: ResolvedCommand,
  opts: OpenCodeProbeOptions = {},
): Promise<OpenCodeProbe> {
  const timeoutMs = opts.timeoutMs ?? OPENCODE_PROBE_TIMEOUT_MS;
  const modelWaitMs = Math.max(0, opts.modelWaitMs ?? OPENCODE_MODEL_WAIT_MS);
  const modelPollIntervalMs = Math.max(
    1,
    opts.modelPollIntervalMs ?? OPENCODE_MODEL_POLL_INTERVAL_MS,
  );
  const deadline = Date.now() + timeoutMs;
  const abort = new AbortController();
  let timer: NodeJS.Timeout | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(
      () => reject(new Error(`OpenCode did not answer within ${timeoutMs}ms`)),
      timeoutMs,
    );
  });
  try {
    return await Promise.race([
      run(exe, abort.signal, timeoutMs, deadline, modelWaitMs, modelPollIntervalMs),
      timeout,
    ]);
  } finally {
    clearTimeout(timer);
    abort.abort();
  }
}

async function run(
  exe: ResolvedCommand,
  signal: AbortSignal,
  timeoutMs: number,
  deadline: number,
  modelWaitMs: number,
  modelPollIntervalMs: number,
): Promise<OpenCodeProbe> {
  const server = await OpenCodeServer.start(exe, {
    cwd: tmpdir(),
    signal,
    startTimeoutMs: timeoutMs,
    requestTimeoutMs: timeoutMs,
  });
  try {
    const c = server.client;
    let [info, providers, credentials, models, fallback] = await Promise.all([
      c.get<{ version?: string }>("/api/info", signal).catch(() => undefined),
      c.get<{ data: OcProvider[] }>("/api/provider", signal),
      c.get<{ data: OcCredential[] }>("/api/credential", signal).catch(() => ({ data: [] })),
      c.get<{ data: OcModel[] }>("/api/model", signal),
      c.get<{ data: OcModel | null }>("/api/model/default", signal).catch(() => ({ data: null })),
    ]);
    const connected = [
      ...new Set(
        (credentials.data ?? []).filter((x) => x.active !== false).map((x) => x.integrationID),
      ),
    ];
    if (
      (models.data ?? []).length === 0 &&
      ((providers.data ?? []).length > 0 || connected.length > 0) &&
      modelWaitMs > 0
    ) {
      const pollDeadline = Math.min(deadline, Date.now() + modelWaitMs);
      while (!signal.aborted && !server.exited) {
        const remaining = pollDeadline - Date.now();
        if (remaining <= 0) break;
        await waitForNextPoll(Math.min(modelPollIntervalMs, remaining), signal, server);
        if (signal.aborted || server.exited) break;
        models = await c.get<{ data: OcModel[] }>("/api/model", signal);
        if ((models.data ?? []).length > 0) {
          [providers, fallback] = await Promise.all([
            c.get<{ data: OcProvider[] }>("/api/provider", signal).catch(() => providers),
            c.get<{ data: OcModel | null }>("/api/model/default", signal).catch(() => fallback),
          ]);
          break;
        }
      }
    }
    return {
      version: typeof info?.version === "string" ? info.version : null,
      providers: providers.data ?? [],
      connected,
      models: openCodeModelList(models.data ?? [], providers.data ?? [], fallback.data),
    };
  } finally {
    await server.close();
  }
}

function waitForNextPoll(ms: number, signal: AbortSignal, server: OpenCodeServer): Promise<void> {
  if (signal.aborted || server.exited) return Promise.resolve();
  return new Promise((resolve) => {
    let settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      signal.removeEventListener("abort", finish);
      unsubExit();
      resolve();
    };
    const timer = setTimeout(finish, ms);
    const unsubExit = server.onExit(finish);
    signal.addEventListener("abort", finish, { once: true });
  });
}
