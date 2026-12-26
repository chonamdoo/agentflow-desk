import { type BrowserClientMessage, BrowserServerMessage } from "@codeden/contracts";
import type {
  BrowserChannel,
  BrowserChannelOptions,
  BrowserConnection,
  BrowserFatalError,
} from "./feature-apis";

const RECONNECT_MS = [500, 1_000, 2_000, 4_000];
const MAX_REFUSED_CONNECTIONS = 3;
const PERMANENT_WS_ERROR_CODES = new Set([
  "unauthorized",
  "forbidden",
  "capability_unavailable",
  "browser_unavailable",
  "session_not_found",
  "invalid_session_id",
]);

function readErrorPayload(payload: unknown): { code?: string; message?: string } {
  if (!payload || typeof payload !== "object" || Array.isArray(payload)) return {};
  const err = (payload as { error?: unknown }).error;
  if (typeof err === "string") return { code: err, message: err };
  if (err && typeof err === "object" && !Array.isArray(err)) {
    const rec = err as { code?: unknown; message?: unknown };
    return {
      code: typeof rec.code === "string" ? rec.code : undefined,
      message: typeof rec.message === "string" ? rec.message : undefined,
    };
  }
  return {};
}

function defaultFatalMessage(status: number): string {
  if (status === 401) return "Sign in again to use the session browser.";
  if (status === 403) return "This session cannot open the session browser.";
  if (status === 404) return "Session not found.";
  return "The session browser is unavailable on this server.";
}

function defaultFatalCode(status: number): string {
  if (status === 401) return "unauthorized";
  if (status === 403) return "forbidden";
  if (status === 404) return "session_not_found";
  return "capability_unavailable";
}

/** `/ws/browser` query string from the channel options. */
export function browserSocketQuery(sessionId: string, opts: BrowserChannelOptions = {}): string {
  const params = new URLSearchParams({ sessionId });
  if (opts.open) params.set("open", "1");
  if (opts.native) params.set("native", "1");
  for (const key of ["quality", "maxWidth", "maxHeight", "maxFps"] as const) {
    const value = opts[key];
    if (value !== undefined) params.set(key, String(Math.round(value)));
  }
  return params.toString();
}

/**
 * One viewer of a session's browser over `/ws/browser` (§12.2). Server messages are validated
 * with the contract; control messages sent before the socket opens are queued (input is
 * dropped, it is only meaningful against the frame the user saw). Reconnects after drops.
 */
export function openBrowserSocket(
  wsBase: string,
  sessionId: string,
  opts: BrowserChannelOptions = {},
): BrowserChannel {
  const url = `${wsBase}/ws/browser?${browserSocketQuery(sessionId, opts)}`;
  const httpBase = wsBase.replace(/^ws/, "http");
  const probeUrl = `${httpBase}/api/sessions/${encodeURIComponent(sessionId)}/browser/tabs`;
  const messages = new Set<(m: BrowserServerMessage) => void>();
  const fatalListeners = new Set<(error: BrowserFatalError) => void>();
  const states = new Set<(s: BrowserConnection) => void>();
  let pending: BrowserClientMessage[] = [];
  /** Latest panel size: the server forgets it with the socket, so it is sent on every open. */
  let viewport: Extract<BrowserClientMessage, { type: "viewport" }> | null = null;
  let ws: WebSocket | null = null;
  let closed = false;
  let attempt = 0;
  let refused = 0;
  let reconnectTimer: ReturnType<typeof setTimeout> | undefined;
  let probeAbort: AbortController | null = null;
  let state: BrowserConnection = "connecting";

  const setState = (next: BrowserConnection) => {
    state = next;
    for (const l of states) l(next);
  };

  const stopWithError = (code: string, message: string, status?: number) => {
    if (closed) return;
    closed = true;
    if (reconnectTimer !== undefined) {
      clearTimeout(reconnectTimer);
      reconnectTimer = undefined;
    }
    probeAbort?.abort();
    probeAbort = null;
    const fatal: BrowserFatalError =
      status === undefined ? { code, message } : { code, message, status };
    for (const l of fatalListeners) l(fatal);
    for (const l of messages) l({ type: "error", code, message });
    setState("closed");
  };

  const scheduleReconnect = () => {
    if (closed) return;
    const wait = RECONNECT_MS[Math.min(attempt, RECONNECT_MS.length - 1)] ?? 4_000;
    attempt += 1;
    reconnectTimer = setTimeout(() => {
      reconnectTimer = undefined;
      if (closed) return;
      setState("connecting");
      connect();
    }, wait);
  };

  const probePermanentFailure = async () => {
    if (closed || typeof fetch !== "function") {
      scheduleReconnect();
      return;
    }
    const controller = new AbortController();
    probeAbort = controller;
    try {
      const res = await fetch(probeUrl, {
        credentials: "include",
        headers: { accept: "application/json" },
        signal: controller.signal,
      });
      if (probeAbort === controller) probeAbort = null;
      if (closed) return;
      if (
        res.status === 401 ||
        res.status === 403 ||
        res.status === 404 ||
        res.status === 501 ||
        res.status === 503
      ) {
        const body = readErrorPayload(await res.json().catch(() => null));
        stopWithError(
          body.code ?? defaultFatalCode(res.status),
          body.message ?? defaultFatalMessage(res.status),
          res.status,
        );
        return;
      }
      refused = res.ok ? refused + 1 : 0;
      if (refused >= MAX_REFUSED_CONNECTIONS) {
        stopWithError("connection_refused", "The server refused the browser connection.");
        return;
      }
    } catch {
      refused = 0;
      if (probeAbort === controller) probeAbort = null;
      if (closed || controller.signal.aborted) return;
    }
    scheduleReconnect();
  };

  const connect = () => {
    const socket = new WebSocket(url);
    let opened = false;
    ws = socket;
    socket.onopen = () => {
      opened = true;
      attempt = 0;
      refused = 0;
      setState("open");
      // Without the claim: a reconnect is not the user picking this viewer.
      if (viewport) socket.send(JSON.stringify({ ...viewport, claim: undefined }));
      for (const msg of pending) socket.send(JSON.stringify(msg));
      pending = [];
    };
    socket.onmessage = (e) => {
      let parsed: BrowserServerMessage;
      try {
        parsed = BrowserServerMessage.parse(JSON.parse(String(e.data)));
      } catch {
        return;
      }
      if (parsed.type === "error" && PERMANENT_WS_ERROR_CODES.has(parsed.code)) {
        closed = true;
        if (reconnectTimer !== undefined) {
          clearTimeout(reconnectTimer);
          reconnectTimer = undefined;
        }
        probeAbort?.abort();
        probeAbort = null;
        const fatal: BrowserFatalError =
          parsed.code === "unauthorized"
            ? { code: parsed.code, message: parsed.message, status: 401 }
            : { code: parsed.code, message: parsed.message };
        for (const l of fatalListeners) l(fatal);
      }
      for (const l of messages) l(parsed);
    };
    socket.onclose = () => {
      if (ws !== socket) return;
      ws = null;
      setState("closed");
      if (closed) return;
      if (!opened) {
        void probePermanentFailure();
        return;
      }
      scheduleReconnect();
    };
  };
  connect();

  /** Send now (true), or queue it (when `queue`) or drop it while disconnected (false). */
  const send = (msg: BrowserClientMessage, queue: boolean): boolean => {
    if (ws && ws.readyState === WebSocket.OPEN) {
      ws.send(JSON.stringify(msg));
      return true;
    }
    if (queue) pending.push(msg);
    return false;
  };

  return {
    onMessage(listener) {
      messages.add(listener);
      return () => messages.delete(listener);
    },
    onFatalError(listener) {
      fatalListeners.add(listener);
      return () => fatalListeners.delete(listener);
    },
    onConnection(listener) {
      states.add(listener);
      listener(state);
      return () => states.delete(listener);
    },
    decision: (command) => send(command, false),
    input: (input) => send({ type: "input", input }, false),
    watch: (settings) => send({ type: "watch", settings }, true),
    unwatch: () => send({ type: "unwatch" }, true),
    open: (target) => send({ type: "open", url: target }, true),
    viewport(size, claim) {
      viewport = { type: "viewport", ...size, ...(claim ? { claim: true } : {}) };
      // Not queued: the open handler sends the latest one.
      send(viewport, false);
    },
    dialog: (dialogId, accept, promptText) =>
      send(
        { type: "dialog", dialogId, accept, ...(promptText !== undefined && { promptText }) },
        false,
      ),
    close() {
      closed = true;
      if (reconnectTimer !== undefined) {
        clearTimeout(reconnectTimer);
        reconnectTimer = undefined;
      }
      probeAbort?.abort();
      probeAbort = null;
      const socket = ws;
      ws = null;
      socket?.close(1000);
      messages.clear();
      fatalListeners.clear();
      states.clear();
    },
  };
}
