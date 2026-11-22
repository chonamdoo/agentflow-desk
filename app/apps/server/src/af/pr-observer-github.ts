import { addAbortListener } from "node:events";

export const GITHUB_API = "https://api.github.com";

function parsePrUrl(url: string): { owner: string; repo: string; number: number } | null {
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

export function prApiRequest(
  url: string,
  baseUrl = GITHUB_API,
): { url: URL; number: number } | null {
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

export async function rateLimitWait(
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

export function parseMerged(data: unknown, expectedNumber: number): boolean {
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
