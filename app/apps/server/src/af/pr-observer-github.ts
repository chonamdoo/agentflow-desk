import { addAbortListener } from "node:events";
import type { AfPrObserverDeps } from "./pr-observer-state";

export const GITHUB_API = "https://api.github.com";

interface PrApiRequest {
  url: URL;
  number: number;
}

export type PrObservation =
  | { type: "rateLimited"; waitMs: number }
  | { type: "notModified"; etag: string | null }
  | { type: "pr"; merged: boolean; etag: string | null };

interface PrReadOptions extends Pick<AfPrObserverDeps, "fetch" | "invalidateGithubToken"> {
  token: string | null | undefined;
  etag: string | undefined;
  secondaryLimitWaitMs: number;
  now: () => number;
}

export function parsePrUrl(url: string): { owner: string; repo: string; number: number } | null {
  if (/[\s\\?#]/.test(url)) return null;
  const match = url.match(
    /^https:\/\/(api\.github\.com\/repos\/([A-Za-z0-9-]+)\/([A-Za-z0-9_.-]+)\/pulls|github\.com\/([A-Za-z0-9-]+)\/([A-Za-z0-9_.-]+)\/pull)\/([1-9]\d*)\/?$/i,
  );
  if (!match) return null;
  const owner = match[2] ?? match[4];
  const repo = match[3] ?? match[5];
  const number = Number(match[6]);
  if (!owner || !repo || repo === "." || repo === ".." || !Number.isSafeInteger(number))
    return null;
  return { owner, repo, number };
}

export function prApiRequest(url: string, baseUrl = GITHUB_API): PrApiRequest | null {
  const pr = parsePrUrl(url);
  if (!pr || !URL.canParse(baseUrl)) return null;
  const base = new URL(baseUrl);
  const isLoopback =
    (base.protocol === "http:" || base.protocol === "https:") &&
    ["127.0.0.1", "[::1]", "localhost"].includes(base.hostname);
  if (
    (base.origin !== GITHUB_API && !isLoopback) ||
    base.username ||
    base.password ||
    base.pathname !== "/" ||
    base.search ||
    base.hash
  ) {
    return null;
  }
  return {
    url: new URL(`/repos/${pr.owner}/${pr.repo}/pulls/${pr.number}`, base),
    number: pr.number,
  };
}

export function resolvePrApiUrl(url: string, baseUrl?: string): string | null {
  return prApiRequest(url, baseUrl)?.url.href ?? null;
}

export async function withAbort<T>(
  signal: AbortSignal,
  operation: () => T | Promise<T>,
): Promise<T> {
  signal.throwIfAborted();
  let listener: ReturnType<typeof addAbortListener> | undefined;
  try {
    const cancelled = new Promise<never>((_, reject) => {
      listener = addAbortListener(signal, () => reject(signal.reason));
    });
    const pending = Promise.resolve().then(() => {
      signal.throwIfAborted();
      return operation();
    });
    return await Promise.race([cancelled, pending]);
  } finally {
    listener?.[Symbol.dispose]();
  }
}

export async function withDeadline<T>(
  signal: AbortSignal,
  timeoutMs: number,
  operation: (signal: AbortSignal) => T | Promise<T>,
): Promise<T> {
  const request = new AbortController();
  const timer = setTimeout(() => {
    request.abort(new DOMException("GitHub request timed out", "TimeoutError"));
  }, timeoutMs);
  try {
    const combined = AbortSignal.any([signal, request.signal]);
    return await withAbort(combined, () => operation(combined));
  } finally {
    clearTimeout(timer);
    request.abort();
  }
}

async function rateLimitWait(
  response: Response,
  fallbackMs: number,
  now: () => number,
): Promise<number | undefined> {
  if (response.status !== 403 && response.status !== 429) return undefined;
  const retry = response.headers.get("retry-after");
  const exhausted = response.headers.get("x-ratelimit-remaining") === "0";
  if (
    response.status === 403 &&
    retry === null &&
    !exhausted &&
    !/secondary rate limit|abuse detection/i.test(await response.text())
  ) {
    return undefined;
  }
  if (retry !== null && /^\d+$/.test(retry)) {
    const waitMs = Number(retry) * 1000;
    if (Number.isSafeInteger(waitMs)) return waitMs;
  }
  if (exhausted) {
    const reset = Number(response.headers.get("x-ratelimit-reset")) * 1000;
    const waitMs = reset - now();
    if (Number.isSafeInteger(waitMs) && waitMs > 0) return waitMs;
  }
  return fallbackMs;
}

function parseMerged(data: unknown, expectedNumber: number): boolean {
  if (
    !data ||
    typeof data !== "object" ||
    !("number" in data) ||
    data.number !== expectedNumber ||
    !("merged" in data) ||
    typeof data.merged !== "boolean" ||
    !("state" in data) ||
    (data.state !== "open" && data.state !== "closed") ||
    (data.merged && data.state !== "closed")
  ) {
    throw new Error("Invalid GitHub PR payload");
  }
  return data.merged;
}

export async function lookupGithubToken(
  lookup: AfPrObserverDeps["githubToken"],
  timeoutMs: number,
  signal: AbortSignal,
  log?: (message: string) => void,
): Promise<string | null | undefined> {
  if (typeof lookup !== "function") return lookup;
  return withDeadline(signal, timeoutMs, async () => {
    try {
      return await lookup();
    } catch {
      log?.("GitHub token lookup failed");
      return undefined;
    }
  });
}

export async function readGithubPr(
  request: PrApiRequest,
  options: PrReadOptions,
  signal: AbortSignal,
): Promise<PrObservation> {
  const headers = new Headers({
    Accept: "application/vnd.github+json",
    "User-Agent": "agentflow-desk",
  });
  if (options.etag) headers.set("If-None-Match", options.etag);
  if (options.token) headers.set("Authorization", `token ${options.token}`);
  const requestEtag = headers.get("If-None-Match");
  const fetchPr = options.fetch ?? globalThis.fetch;
  const response = await fetchPr(request.url.href, { headers, redirect: "error", signal });
  signal.throwIfAborted();
  if (response.status === 401 && options.token) options.invalidateGithubToken?.(options.token);
  const waitMs = await rateLimitWait(response, options.secondaryLimitWaitMs, options.now);
  signal.throwIfAborted();
  if (waitMs !== undefined) return { type: "rateLimited", waitMs };
  if (response.status === 304) {
    if (!requestEtag) throw new Error("GitHub returned 304 without a validated ETag");
    return { type: "notModified", etag: response.headers.get("etag")?.trim() || null };
  }
  if (response.status !== 200)
    throw new Error(`GitHub PR request returned HTTP ${response.status}`);

  const data: unknown = await response.json();
  signal.throwIfAborted();
  return {
    type: "pr",
    merged: parseMerged(data, request.number),
    etag: response.headers.get("etag")?.trim() || null,
  };
}
