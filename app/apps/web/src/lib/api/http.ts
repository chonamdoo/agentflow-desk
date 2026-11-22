/** A failed API call, with the server's error code when it sent one. */
export class ApiRequestError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "ApiRequestError";
  }
}

export interface Fetcher {
  call<T>(method: string, path: string, body?: unknown, parse?: (v: unknown) => T): Promise<T>;
  get<T>(path: string, parse?: (v: unknown) => T): Promise<T>;
  post<T = void>(path: string, body?: unknown, parse?: (v: unknown) => T): Promise<T>;
  /** Non-JSON request (audio in or out); errors are raised like `call`. */
  raw(
    method: string,
    path: string,
    init?: { body?: BodyInit; contentType?: string },
  ): Promise<Response>;
}

/**
 * JSON fetch against `<origin>/api`. Auth rides on the HttpOnly cookie set by the launch URL
 * (§15); a 401 calls `onUnauthorized` so the app can show the "open from the terminal" screen.
 */
export function createFetcher(origin: string, onUnauthorized: (code: string) => void): Fetcher {
  const base = `${origin}/api`;
  async function send(
    method: string,
    path: string,
    headers: Record<string, string>,
    body: BodyInit | undefined,
  ): Promise<Response> {
    let res: Response;
    try {
      res = await fetch(`${base}${path}`, { method, credentials: "include", headers, body });
    } catch {
      throw new ApiRequestError(0, "network", "Can't reach the AgentFlow Desk server");
    }
    if (!res.ok) {
      const payload = (await res.json().catch(() => null)) as {
        error?: string | { code?: string; message?: string };
        feature?: string;
        code?: number;
        stdout?: string;
        stderr?: string;
        timedOut?: boolean;
      } | null;
      const errCode = typeof payload?.error === "string" ? payload.error : payload?.error?.code;
      const errMessage =
        typeof payload?.error === "string"
          ? payload.error === "feature_disabled" && payload.feature
            ? `Feature "${payload.feature}" is disabled`
            : payload.error
          : payload?.error?.message;
      const hasAfResult =
        typeof payload?.code === "number" && typeof payload?.timedOut === "boolean";
      const fallbackCode = hasAfResult
        ? payload.timedOut
          ? "af_timeout"
          : "af_failed"
        : res.status === 404
          ? "not_found"
          : "http_error";
      const afDetail = hasAfResult ? (payload.stderr || payload.stdout || "").trim() : "";
      const fallbackMessage = hasAfResult
        ? payload.timedOut
          ? `${method} ${path} timed out`
          : afDetail
            ? `${method} ${path} failed (exit ${payload.code}): ${afDetail}`
            : `${method} ${path} failed (exit ${payload.code})`
        : `${method} ${path} failed (${res.status})`;
      if (res.status === 401) onUnauthorized(errCode ?? "unauthorized");
      throw new ApiRequestError(res.status, errCode ?? fallbackCode, errMessage ?? fallbackMessage);
    }
    return res;
  }
  async function call<T>(
    method: string,
    path: string,
    body?: unknown,
    parse?: (v: unknown) => T,
  ): Promise<T> {
    const res = await send(
      method,
      path,
      body === undefined
        ? { accept: "application/json" }
        : { accept: "application/json", "content-type": "application/json" },
      body === undefined ? undefined : JSON.stringify(body),
    );
    if (res.status === 204) return undefined as T;
    const json: unknown = await res.json();
    return parse ? parse(json) : (json as T);
  }
  return {
    call,
    get: (path, parse) => call("GET", path, undefined, parse),
    post: (path, body, parse) => call("POST", path, body ?? {}, parse),
    raw: (method, path, init) =>
      send(method, path, init?.contentType ? { "content-type": init.contentType } : {}, init?.body),
  };
}

/** `ws://` / `wss://` URL for a path on the server. */
export function socketUrl(origin: string, path: string): string {
  return `${origin.replace(/^http/, "ws")}${path}`;
}
