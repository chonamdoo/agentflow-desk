import type { OcModel, OcProvider } from "./protocol";

export const CATALOG_POLL_MS = 400;
export const CATALOG_SETTLE_POLLS = 5;
export const CATALOG_DEADLINE_MS = 12_000;

/** The provider list, model list and configured default of one OpenCode location. */
export interface OcCatalog {
  providers: OcProvider[];
  models: OcModel[];
  defaultModel: OcModel | null;
}

/** The slice of `OpenCodeClient` the catalog read uses. */
export interface CatalogReader {
  get<T>(path: string, signal?: AbortSignal): Promise<T>;
}

export interface CatalogPolling {
  pollMs?: number;
  settlePolls?: number;
  deadlineMs?: number;
}

/**
 * Read `GET /api/provider` + `GET /api/model` + `GET /api/model/default` until they settle.
 *
 * OpenCode 2.4.x populates provider and model lists asynchronously after printing its URL (#651).
 * Polls until the same non-empty snapshot arrives `settlePolls` times in a row, or `deadlineMs`
 * passes. Rejects if the initial read fails; subsequent transient failures carry the last good
 * snapshot forward within the deadline.
 */
export async function readProviderCatalog(
  client: CatalogReader,
  signal: AbortSignal,
  opts: CatalogPolling = {},
): Promise<OcCatalog> {
  const pollMs = opts.pollMs ?? CATALOG_POLL_MS;
  const settlePolls = Math.max(1, opts.settlePolls ?? CATALOG_SETTLE_POLLS);
  const deadlineMs = opts.deadlineMs ?? CATALOG_DEADLINE_MS;
  const startedAt = Date.now();

  let last: OcCatalog | undefined;
  let lastKey: string | undefined;
  let streak = 0;

  for (;;) {
    let snapshot: OcCatalog;
    try {
      const [providers, models, fallback] = await Promise.all([
        client.get<{ data?: OcProvider[] }>("/api/provider", signal),
        client.get<{ data?: OcModel[] }>("/api/model", signal),
        client
          .get<{ data?: OcModel | null }>("/api/model/default", signal)
          .catch(() => ({ data: null as OcModel | null })),
      ]);
      snapshot = {
        providers: providers.data ?? [],
        models: models.data ?? [],
        defaultModel: fallback.data ?? null,
      };
    } catch (error) {
      if (!last) throw error;
      snapshot = last;
    }
    const key = catalogKey(snapshot);
    const populated = snapshot.providers.length > 0 || snapshot.models.length > 0;
    streak = populated && key === lastKey ? streak + 1 : populated ? 1 : 0;
    last = snapshot;
    lastKey = key;
    if (streak >= settlePolls || Date.now() - startedAt >= deadlineMs) return snapshot;
    await sleep(pollMs, signal);
    if (signal.aborted) return snapshot;
  }
}

function catalogKey(c: OcCatalog): string {
  return [
    c.providers.map((p) => p.id).join(","),
    c.models
      .map(
        (m) =>
          `${m.providerID}/${m.id}${m.enabled === false ? "!" : ""}#${(m.variants ?? [])
            .map((v) => v.id)
            .join("+")}`,
      )
      .join(","),
    c.defaultModel ? `${c.defaultModel.providerID}/${c.defaultModel.id}` : "",
  ].join("|");
}

function sleep(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise<void>((resolve) => {
    if (signal.aborted) {
      resolve();
      return;
    }
    const finish = () => {
      clearTimeout(timer);
      signal.removeEventListener("abort", finish);
      resolve();
    };
    const timer = setTimeout(finish, ms);
    timer.unref?.();
    signal.addEventListener("abort", finish, { once: true });
  });
}
