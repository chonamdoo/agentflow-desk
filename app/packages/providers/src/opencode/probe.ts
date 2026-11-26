import { tmpdir } from "node:os";
import type { ModelInfo } from "@codeden/contracts";
import type { ResolvedCommand } from "../util/exec";
import { openCodeModelList } from "./models";
import type { OcCredential, OcProvider } from "./protocol";
import {
  CATALOG_DEADLINE_MS,
  CATALOG_POLL_MS,
  type CatalogPolling,
  readProviderCatalog,
} from "./ready";
import { OpenCodeServer } from "./server";

/** How long a probe may take, server start-up included. */
export const OPENCODE_PROBE_TIMEOUT_MS = 20_000;

export interface OpenCodeProbeOptions {
  timeoutMs?: number;
  modelWaitMs?: number;
  modelPollIntervalMs?: number;
  catalog?: CatalogPolling;
  env?: Record<string, string>;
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
 * The provider and model lists are polled until they settle: OpenCode 2.4.x loads them after
 * printing its URL, and a single read at start-up sees an empty catalog (#651).
 * Rejects on failure or after `timeoutMs`; the server is stopped either way.
 */
export async function probeOpenCode(
  exe: ResolvedCommand,
  opts: OpenCodeProbeOptions = {},
): Promise<OpenCodeProbe> {
  const timeoutMs = opts.timeoutMs ?? OPENCODE_PROBE_TIMEOUT_MS;
  const budgetEnd = Date.now() + timeoutMs;
  const abort = new AbortController();
  let timer: NodeJS.Timeout | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(
      () => reject(new Error(`OpenCode did not answer within ${timeoutMs}ms`)),
      timeoutMs,
    );
  });
  try {
    return await Promise.race([run(exe, abort.signal, timeoutMs, budgetEnd, opts), timeout]);
  } finally {
    clearTimeout(timer);
    abort.abort();
  }
}

async function run(
  exe: ResolvedCommand,
  signal: AbortSignal,
  timeoutMs: number,
  budgetEnd: number,
  opts: OpenCodeProbeOptions,
): Promise<OpenCodeProbe> {
  const server = await OpenCodeServer.start(exe, {
    cwd: tmpdir(),
    ...(opts.env ? { env: opts.env } : {}),
    signal,
    startTimeoutMs: timeoutMs,
    requestTimeoutMs: timeoutMs,
  });
  try {
    const c = server.client;
    const remainingMs = Math.max(0, budgetEnd - Date.now() - 1_500);
    const requestedDeadlineMs = opts.catalog?.deadlineMs ?? opts.modelWaitMs ?? CATALOG_DEADLINE_MS;
    const deadlineMs = Math.min(Math.max(0, requestedDeadlineMs), remainingMs);
    const pollMs =
      opts.catalog?.pollMs ??
      (opts.modelPollIntervalMs !== undefined
        ? Math.max(1, opts.modelPollIntervalMs)
        : CATALOG_POLL_MS);
    const [info, credentials, catalog] = await Promise.all([
      c.get<{ version?: string }>("/api/info", signal).catch(() => undefined),
      c.get<{ data: OcCredential[] }>("/api/credential", signal).catch(() => ({ data: [] })),
      readProviderCatalog(c, signal, { ...opts.catalog, deadlineMs, pollMs }),
    ]);
    const connected = [
      ...new Set(
        (credentials.data ?? []).filter((x) => x.active !== false).map((x) => x.integrationID),
      ),
    ];
    return {
      version: typeof info?.version === "string" ? info.version : null,
      providers: catalog.providers,
      connected,
      models: openCodeModelList(catalog.models, catalog.providers, catalog.defaultModel),
    };
  } finally {
    await server.close();
  }
}
