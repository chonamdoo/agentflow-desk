import type { Context, MiddlewareHandler } from "hono";
import { getCookie, setCookie } from "hono/cookie";
import { isLoopbackAddress, normalizeAddress } from "./network/addresses";
import {
  type AuthenticatedMobileSession,
  getSocketIngress,
  setRequestMobileSession,
} from "./network/ingress";
import { isValidSshAttachHost, isValidSshAttachOrigin } from "./network/ssh-attach";
import { tokensEqual } from "./token";

const LOOPBACK_HOSTS = new Set(["127.0.0.1", "localhost", "[::1]", "::1", "10.0.2.2"]);
const MOBILE_TOKEN_PREFIX = "cds_";

const FORBIDDEN_LOCAL_PROXY_HEADERS = [
  "tailscale-user-login",
  "tailscale-user-name",
  "tailscale-user-profile-pic",
  "x-forwarded-for",
  "x-forwarded-host",
  "x-forwarded-proto",
] as const;

const TAILSCALE_DENIED_AF_OPS = new Set([
  "/api/af/project-add",
  "/api/af/project-remove",
  "/api/af/install",
]);

/** Files a browser fetches without cookies to install the app (manifest, icons). */
const PWA_FILES = new Set([
  "/manifest.webmanifest",
  "/favicon.svg",
  "/apple-touch-icon.png",
  "/icons/icon-192.png",
  "/icons/icon-512.png",
  "/icons/maskable-192.png",
  "/icons/maskable-512.png",
]);

/** Sign-in endpoints a signed-out remote device may call. */
const AUTH_PATHS = new Set(["/api/auth/status", "/api/auth/sign-in", "/api/auth/sign-out"]);

/** What the security middleware needs to know about network access (§15.1). */
export interface RemoteAuth {
  /** Network access is on (switched on, with a password). */
  enabled(): boolean;
  /** The machine's own LAN/VPN hosts, accepted in `Host` and `Origin` while enabled. */
  ownHosts(): ReadonlySet<string>;
  /** The server's port (Host/Origin for own addresses must name it). */
  port(): number;
  /** Cookie holding a remote session token. */
  sessionCookieName(): string;
  /** The live session for a token, if any. */
  verifySession(token: string | undefined): { id: string } | undefined;
  verifyBearerSession?(
    token: string | undefined,
    host: string,
  ): AuthenticatedMobileSession | undefined;
  consumeWsTicket?(
    ticket: string | undefined,
    host: string,
    scheme?: "http" | "https",
  ): AuthenticatedMobileSession | undefined;
}

export interface TailscaleIngressAuth {
  enabled(): boolean;
  probing?(): boolean;
  expectedHost(): string | null;
  expectedOrigin(): string | null;
  verifyBearerSession(
    token: string | undefined,
    host: string,
  ): AuthenticatedMobileSession | undefined;
  consumeWsTicket(ticket: string | undefined, host: string): AuthenticatedMobileSession | undefined;
}

export interface SshAttachIngressAuth {
  enabled(): boolean;
  cookieName(): string;
  verifyCookieSession(token: string | undefined): AuthenticatedMobileSession | undefined;
}

export interface SecurityOptions {
  /** The per-install token. */
  token: string;
  /** Cookie name; includes the port so side-by-side installs don't clash (cookies ignore ports). */
  cookieName: () => string;
  /** Exact origins allowed to call the API (scheme://host:port). */
  allowedOrigins: () => ReadonlySet<string>;
  /** Paths reachable without a token (still subject to Host/Origin checks). */
  publicPaths?: ReadonlySet<string>;
  /** Paths that only this machine may reach, even with network access on (404 to others). */
  loopbackOnlyPaths?: ReadonlySet<string>;
  /** Network access; omitted means loopback only. */
  remote?: RemoteAuth;
  tailscale?: TailscaleIngressAuth;
  sshAttach?: SshAttachIngressAuth;
}

export function formatHostPort(host: string, port: number): string {
  const normalized = host.trim().toLowerCase();
  const bracketed =
    normalized.includes(":") && !normalized.startsWith("[") ? `[${normalized}]` : normalized;
  return `${bracketed}:${port}`;
}

export function normalizeHostHeader(raw: string, scheme?: "http" | "https"): string {
  const trimmed = raw.trim().toLowerCase();
  if (!trimmed) return "";

  let hostPart: string;
  let portPart = "";

  if (trimmed.startsWith("[")) {
    const close = trimmed.indexOf("]");
    if (close === -1) return trimmed;
    hostPart = trimmed.slice(0, close + 1);
    const rest = trimmed.slice(close + 1);
    if (rest.startsWith(":")) {
      portPart = rest.slice(1);
    } else if (rest.length > 0) {
      return trimmed;
    }
  } else {
    const firstColon = trimmed.indexOf(":");
    const lastColon = trimmed.lastIndexOf(":");
    if (firstColon === -1) {
      hostPart = trimmed;
    } else if (firstColon !== lastColon) {
      hostPart = `[${trimmed}]`;
    } else {
      hostPart = trimmed.slice(0, firstColon);
      portPart = trimmed.slice(firstColon + 1);
    }
  }

  if ((scheme === "https" && portPart === "443") || (scheme === "http" && portPart === "80")) {
    portPart = "";
  }

  return portPart ? `${hostPart}:${portPart}` : hostPart;
}

/** Hostname part of a Host header (`127.0.0.1:4317` -> `127.0.0.1`, `[::1]:80` -> `[::1]`). */
export function hostnameOf(host: string): string {
  if (host.startsWith("[")) {
    const close = host.indexOf("]");
    return close === -1 ? host : host.slice(0, close + 1);
  }
  const firstColon = host.indexOf(":");
  const lastColon = host.lastIndexOf(":");
  if (firstColon === -1) return host;
  if (firstColon !== lastColon) return `[${host}]`;
  return host.slice(0, lastColon);
}

function portOf(host: string): string {
  if (host.startsWith("[")) {
    const close = host.indexOf("]");
    if (close === -1) return "";
    return host[close + 1] === ":" ? host.slice(close + 2) : "";
  }
  const firstColon = host.indexOf(":");
  const lastColon = host.lastIndexOf(":");
  if (firstColon === -1 || firstColon !== lastColon) return "";
  return host.slice(lastColon + 1);
}

/** Whether a bearer session's bound host matches `requestHost` (including loopback aliases on the same port). */
export function matchesBearerBoundHost(
  boundHost: string,
  requestHost: string,
  scheme?: "http" | "https",
): boolean {
  const bound = normalizeHostHeader(boundHost, scheme);
  const req = normalizeHostHeader(requestHost, scheme);
  if (!bound || !req) return false;
  if (bound === req) return true;
  return (
    LOOPBACK_HOSTS.has(hostnameOf(bound)) &&
    LOOPBACK_HOSTS.has(hostnameOf(req)) &&
    portOf(bound) === portOf(req)
  );
}

/** Origins for a server listening on `port`. */
export function loopbackOrigins(port: number): string[] {
  return [`http://127.0.0.1:${port}`, `http://localhost:${port}`, `http://[::1]:${port}`];
}

/**
 * The connection's peer address, from the socket itself. Headers such as `X-Forwarded-For`
 * are never consulted, so they can't make a request look local. Unknown counts as remote.
 */
export function peerAddress(c: Context): string {
  const env = c.env as { incoming?: { socket?: { remoteAddress?: string } } } | undefined;
  return normalizeAddress(env?.incoming?.socket?.remoteAddress);
}

export function isTailscaleIngress(c: Context): boolean {
  const env = c.env as { incoming?: { socket?: object } } | undefined;
  return getSocketIngress(env?.incoming?.socket) === "tailscale-remote";
}

export function isSshAttachIngress(c: Context): boolean {
  const env = c.env as { incoming?: { socket?: object } } | undefined;
  return getSocketIngress(env?.incoming?.socket) === "ssh-attach";
}

export function isLocalIngress(c: Context): boolean {
  const env = c.env as { incoming?: { socket?: object } } | undefined;
  return getSocketIngress(env?.incoming?.socket) === "local" && isLoopbackAddress(peerAddress(c));
}

/** Did this request come from another device? */
export function isRemoteRequest(c: Context): boolean {
  return isTailscaleIngress(c) || !isLoopbackAddress(peerAddress(c));
}

function hasForbiddenLocalProxyHeader(c: Context): boolean {
  for (const header of FORBIDDEN_LOCAL_PROXY_HEADERS) {
    if (c.req.header(header) !== undefined) return true;
  }
  return false;
}

function extractBearerToken(c: Context): string | undefined {
  const auth = c.req.header("authorization");
  return auth?.toLowerCase().startsWith("bearer ") ? auth.slice(7).trim() : undefined;
}

const SESSION_BROWSER_PATH_RE = /^\/api\/sessions\/[^/]+\/browser(?:\/|$)/;
const SESSION_AGENT_CONFIG_PATH_RE = /^\/api\/sessions\/[^/]+\/agent-config(?:\/|$)/;
const SESSION_FILES_PATH_RE = /^\/api\/sessions\/[^/]+\/files(?:\/|$)/;

function isLoopbackOnlyPath(path: string, loopbackOnlyPaths?: ReadonlySet<string>): boolean {
  if (path === "/mcp" || path.startsWith("/mcp/")) return true;
  if (path === "/runner" || path.startsWith("/runner/")) return true;
  if (path === "/api/browser" || path.startsWith("/api/browser/")) return true;
  if (path === "/ws/browser" || path.startsWith("/ws/browser/")) return true;
  if (SESSION_BROWSER_PATH_RE.test(path)) return true;
  return Boolean(loopbackOnlyPaths?.has(path));
}

function isSshAttachDeniedPath(method: string, path: string): boolean {
  if (path === "/mcp" || path.startsWith("/mcp/")) return true;
  if (path === "/runner" || path.startsWith("/runner/")) return true;
  if (path === "/api/shutdown" || path.startsWith("/api/shutdown/")) return true;
  if (path === "/api/secrets" || path.startsWith("/api/secrets/")) return true;
  if (method === "PUT" && path === "/api/network") return true;
  if (path === "/api/network/password" || path.startsWith("/api/network/password/")) return true;
  if (path === "/api/files" || path.startsWith("/api/files/")) return true;
  if (path === "/api/directories" || path.startsWith("/api/directories/")) return true;
  if (path === "/api/fs" || path.startsWith("/api/fs/")) return true;
  return false;
}

function isQaNodePath(path: string): boolean {
  return path === "/api/qa-node" || path.startsWith("/api/qa-node/");
}

function isTailscaleDeniedPath(method: string, path: string): boolean {
  if (path.startsWith("/ws/")) return true;
  if (path === "/api/shutdown" || path.startsWith("/api/shutdown/")) return true;
  if (path === "/api/secrets" || path.startsWith("/api/secrets/")) return true;
  if (path === "/api/files" || path.startsWith("/api/files/")) return true;
  if (path === "/api/directories" || path.startsWith("/api/directories/")) return true;
  if (path === "/api/agent-config" || path.startsWith("/api/agent-config/")) return true;
  if (SESSION_AGENT_CONFIG_PATH_RE.test(path)) return true;
  if (SESSION_FILES_PATH_RE.test(path)) return true;
  if (path === "/api/setup" || path.startsWith("/api/setup/")) return true;
  if (path === "/api/updates" || path.startsWith("/api/updates/")) return true;
  if (path === "/api/execution" || path.startsWith("/api/execution/")) return true;
  if (path === "/api/network" || path.startsWith("/api/network/")) return true;
  if (path === "/api/webhooks" || path.startsWith("/api/webhooks/")) return true;
  if (path === "/api/automations/precheck" || path.startsWith("/api/automations/precheck/")) {
    return true;
  }
  if (path === "/api/channels/pairings" || path.startsWith("/api/channels/pairings/")) return true;
  if (path === "/api/channels/tickets" || path.startsWith("/api/channels/tickets/")) return true;
  if (
    method !== "GET" &&
    method !== "HEAD" &&
    (path === "/api/projects" || path.startsWith("/api/projects/"))
  ) {
    return true;
  }
  if (TAILSCALE_DENIED_AF_OPS.has(path)) return true;
  if (method !== "GET" && method !== "HEAD" && path.startsWith("/api/af/incidents/")) return true;
  if (
    (path === "/api/mcp-marketplace" || path.startsWith("/api/mcp-marketplace/")) &&
    method !== "GET" &&
    method !== "HEAD" &&
    !(method === "PATCH" && /^\/api\/mcp-marketplace\/installs\/[^/]+$/.test(path))
  ) {
    return true;
  }
  return false;
}

function isReadOnlyAllowedPostPath(path: string): boolean {
  return (
    path === "/api/auth/ws-ticket" ||
    path === "/api/auth/sign-out" ||
    /^\/api\/sessions\/[^/]+\/diff$/.test(path)
  );
}

/**
 * A read-only phone may still manage itself: register or drop its push token and disconnect
 * itself. None of these touch bot, project or host state.
 */
function isReadOnlyAllowedMutation(method: string, path: string): boolean {
  if (method === "POST") {
    return isReadOnlyAllowedPostPath(path) || path === "/api/mobile/push-token";
  }
  return (
    method === "DELETE" &&
    (path === "/api/mobile/push-token" || path === "/api/mobile/devices/current")
  );
}

/** `Host` values for the machine's own addresses on `port`. */
function ownHostValues(remote: RemoteAuth): Set<string> {
  const port = remote.port();
  const values = new Set<string>();
  for (const host of remote.ownHosts()) {
    const hostPort = formatHostPort(host, port);
    values.add(hostPort);
    if (port === 80) values.add(normalizeHostHeader(hostPort, "http"));
    if (port === 443) values.add(normalizeHostHeader(hostPort, "https"));
  }
  return values;
}

/** Static UI files (served to signed-out remote devices so they can show the sign-in page). */
function isShellRequest(c: Context): boolean {
  const path = c.req.path;
  return (
    (c.req.method === "GET" || c.req.method === "HEAD") &&
    !path.startsWith("/api/") &&
    path !== "/ws" &&
    !path.startsWith("/ws/") &&
    path !== "/mcp"
  );
}

/**
 * Request checks (§15, §15.1):
 * 1. `Host` must be a loopback name, or, with network access on, one of this machine's own
 *    LAN/VPN addresses on the server port (blocks DNS rebinding).
 * 2. `Origin`, when present, must be one of ours (blocks other websites, including other
 *    ports on the same host, which count as same-site for cookies, and `null`).
 * 3. Loopback peers need the install token via `Authorization: Bearer`, the HttpOnly cookie,
 *    or `?token=` (exchanged for the cookie and stripped from the URL with a redirect).
 * 4. Remote peers need a remote session cookie (from the password sign-in); the install token
 *    is never accepted from them, and loopback-only paths answer 404.
 */
export function securityMiddleware(opts: SecurityOptions): MiddlewareHandler {
  return async (c, next) => {
    if (isTailscaleIngress(c)) {
      return tailscaleGate(c, next, opts);
    }
    if (isSshAttachIngress(c)) {
      return sshAttachGate(c, next, opts);
    }

    const remote = isRemoteRequest(c);
    const networkOn = opts.remote?.enabled() ?? false;
    if (remote && !networkOn) return c.text("Network access is off", 403);

    if (!remote && hasForbiddenLocalProxyHeader(c)) {
      return c.text("Forbidden proxy header", 403);
    }

    const scheme: "http" | "https" = c.req.url.startsWith("https:") ? "https" : "http";
    const rawHost = c.req.header("host");
    const host = rawHost ? normalizeHostHeader(rawHost, scheme) : "";
    const hostName = host ? hostnameOf(host) : "";
    const hostOk =
      Boolean(host) &&
      ((!remote && LOOPBACK_HOSTS.has(hostName)) ||
        (networkOn && opts.remote !== undefined && ownHostValues(opts.remote).has(host)));
    if (!hostOk) return c.text("Forbidden host", 403);

    const origin = c.req.header("origin");
    if (origin && !opts.allowedOrigins().has(origin)) {
      return c.text("Forbidden origin", 403);
    }

    if (remote) return remoteGate(c, next, opts, host, scheme);

    if (opts.publicPaths?.has(c.req.path) || PWA_FILES.has(c.req.path)) return next();
    if (AUTH_PATHS.has(c.req.path)) return next();

    if (c.req.path === "/ws") {
      const wsTicket = c.req.query("ticket");
      if (wsTicket !== undefined) {
        const wsSession = opts.remote?.consumeWsTicket?.(wsTicket, host, scheme);
        if (wsSession) {
          return enforceMobileSessionGate(c, next, opts, wsSession);
        }
        return c.json(
          { error: { code: "sign_in_required", message: "Missing or invalid WebSocket ticket." } },
          401,
        );
      }
    }

    const queryToken = c.req.query("token");
    if (queryToken !== undefined) {
      if (!tokensEqual(queryToken, opts.token)) return c.text("Invalid token", 401);
      setCookie(c, opts.cookieName(), opts.token, {
        httpOnly: true,
        sameSite: "Strict",
        path: "/",
      });
      if (c.req.method === "GET" && !c.req.path.startsWith("/api/") && c.req.path !== "/ws") {
        const url = new URL(c.req.url);
        url.searchParams.delete("token");
        return c.redirect(`${url.pathname}${url.search}${url.hash}`, 302);
      }
      return next();
    }

    const bearer = extractBearerToken(c);
    if (bearer !== undefined) {
      if (tokensEqual(bearer, opts.token)) {
        return next();
      }
      if (bearer.startsWith(MOBILE_TOKEN_PREFIX) && opts.remote?.verifyBearerSession) {
        const mobileSession = opts.remote.verifyBearerSession(bearer, host);
        if (mobileSession) {
          return enforceMobileSessionGate(c, next, opts, mobileSession);
        }
      }
    } else if (tokensEqual(getCookie(c, opts.cookieName()), opts.token)) {
      return next();
    }

    if (c.req.header("accept")?.includes("text/html")) {
      return c.html(UNAUTHORIZED_PAGE, 401);
    }
    return c.json({ error: { code: "unauthorized", message: "Missing or invalid token" } }, 401);
  };
}

async function tailscaleGate(
  c: Context,
  next: () => Promise<void>,
  opts: SecurityOptions,
): Promise<Response | undefined> {
  const ts = opts.tailscale;
  const isEnabled = ts?.enabled() ?? false;
  const isProbing = ts?.probing?.() ?? false;
  if (!ts || (!isEnabled && !isProbing)) {
    return c.text("Tailscale mobile ingress is off", 403);
  }
  const rawExpectedHost = ts.expectedHost();
  const expectedHost = rawExpectedHost ? normalizeHostHeader(rawExpectedHost, "https") : "";
  const host = normalizeHostHeader(c.req.header("host") ?? "", "https");
  if (!expectedHost || host !== expectedHost) {
    return c.text("Forbidden host", 403);
  }
  const origin = c.req.header("origin");
  if (origin !== undefined) {
    const expectedOrigin = ts.expectedOrigin();
    if (!expectedOrigin || origin !== expectedOrigin) {
      return c.text("Forbidden origin", 403);
    }
  }

  const path = c.req.path;
  const method = c.req.method.toUpperCase();
  if (isProbing) {
    if (method === "GET" && path === "/.well-known/afdesk/environment") {
      await next();
      return;
    }
    return c.text("Tailscale mobile ingress is off", 403);
  }
  if (isLoopbackOnlyPath(path, opts.loopbackOnlyPaths)) {
    return c.text("Not found", 404);
  }
  if (path === "/api/auth/device/issue") {
    return c.json(
      {
        error: {
          code: "local_ingress_required",
          message: "Device code issuance is restricted to the local ingress.",
        },
      },
      403,
    );
  }
  if (path === "/api/auth/device/exchange") {
    return c.json(
      {
        error: {
          code: "ssh_attach_ingress_required",
          message: "Device code exchange is only accepted on the ssh-attach ingress.",
        },
      },
      403,
    );
  }
  if (
    (method === "GET" && (path === "/.well-known/afdesk/environment" || path === "/api/health")) ||
    (method === "POST" && path === "/api/auth/pair/exchange")
  ) {
    await next();
    return;
  }
  if (isTailscaleDeniedPath(method, path)) {
    return c.json(
      {
        error: {
          code: "mobile_scope_denied",
          message: "This endpoint is restricted to the local machine.",
        },
      },
      403,
    );
  }

  if (path !== "/ws" && c.req.header("upgrade")?.trim()) {
    return c.json(
      {
        error: {
          code: "mobile_scope_denied",
          message: "Only the primary event WebSocket is reachable over Tailscale.",
        },
      },
      403,
    );
  }

  if (path === "/ws") {
    if (c.req.query("token") !== undefined) {
      return c.json(
        { error: { code: "sign_in_required", message: "WebSocket requires a one-time ticket." } },
        401,
      );
    }
    const ticket = c.req.query("ticket");
    const session = ts.consumeWsTicket(ticket, host);
    if (!session) {
      return c.json(
        { error: { code: "sign_in_required", message: "Missing or invalid WebSocket ticket." } },
        401,
      );
    }
    if (session.scope !== "mobile:standard" && session.scope !== "mobile:readonly") {
      return c.json(
        {
          error: {
            code: "mobile_scope_denied",
            message: "This session scope cannot open the event WebSocket.",
          },
        },
        403,
      );
    }
    setRequestMobileSession(c.req.raw, session);
    await next();
    return;
  }

  const bearer = extractBearerToken(c);
  const session = ts.verifyBearerSession(bearer, host);
  if (!session) {
    return c.json({ error: { code: "sign_in_required", message: "Sign in to AgentFlow" } }, 401);
  }
  if (session.scope === "qa:node") {
    if (!isQaNodePath(path)) {
      return c.json(
        {
          error: {
            code: "mobile_scope_denied",
            message: "QA node session is restricted to /api/qa-node/*.",
          },
        },
        403,
      );
    }
    setRequestMobileSession(c.req.raw, session);
    await next();
    return;
  }
  if (session.scope !== "mobile:standard" && session.scope !== "mobile:readonly") {
    return c.json(
      {
        error: {
          code: "mobile_scope_denied",
          message: "Session scope is not permitted on Tailscale ingress.",
        },
      },
      403,
    );
  }
  if (isQaNodePath(path)) {
    return c.json(
      {
        error: {
          code: "mobile_scope_denied",
          message: "Mobile sessions cannot access QA node endpoints.",
        },
      },
      403,
    );
  }
  if (
    session.scope === "mobile:readonly" &&
    method !== "GET" &&
    method !== "HEAD" &&
    !isReadOnlyAllowedMutation(method, path)
  ) {
    return c.json(
      {
        error: {
          code: "mobile_scope_denied",
          message: "Read-only mobile session cannot perform mutations.",
        },
      },
      403,
    );
  }
  setRequestMobileSession(c.req.raw, session);
  await next();
  return;
}

async function sshAttachGate(
  c: Context,
  next: () => Promise<void>,
  opts: SecurityOptions,
): Promise<Response | undefined> {
  const attach = opts.sshAttach;
  if (!attach?.enabled()) {
    return c.text("SSH attach ingress is off", 403);
  }
  if (hasForbiddenLocalProxyHeader(c)) {
    return c.text("Forbidden proxy header", 403);
  }

  const host = c.req.header("host")?.trim() ?? "";
  if (!isValidSshAttachHost(host)) {
    return c.text("Forbidden host", 403);
  }

  const path = c.req.path;
  const method = c.req.method.toUpperCase();

  if (isSshAttachDeniedPath(method, path)) {
    return c.text("Not found", 404);
  }
  if (path === "/api/auth/device/issue") {
    return c.json(
      {
        error: {
          code: "local_ingress_required",
          message: "Device code issuance is restricted to the local ingress.",
        },
      },
      403,
    );
  }

  const origin = c.req.header("origin")?.trim();

  if (method === "GET" && path === "/api/health") {
    if (origin !== undefined && !isValidSshAttachOrigin(origin)) {
      return c.json({ error: { code: "forbidden_origin", message: "Forbidden origin" } }, 403);
    }
    await next();
    return;
  }

  if (method === "POST" && path === "/api/auth/device/exchange") {
    if (!origin || !isValidSshAttachOrigin(origin)) {
      return c.json(
        {
          error: {
            code: "forbidden_origin",
            message: "Valid loopback Origin is required for desktop attach exchange.",
          },
        },
        403,
      );
    }
    await next();
    return;
  }

  const session = attach.verifyCookieSession(getCookie(c, attach.cookieName()));
  if (!session?.boundOrigin) {
    return c.json(
      { error: { code: "sign_in_required", message: "Desktop attach session required" } },
      401,
    );
  }

  const isWs =
    path === "/ws" || path.startsWith("/ws/") || Boolean(c.req.header("upgrade")?.trim());
  const isMutating = method !== "GET" && method !== "HEAD";
  if (origin !== undefined) {
    if (origin !== session.boundOrigin) {
      return c.json(
        {
          error: {
            code: "forbidden_origin",
            message: "Origin does not match session bound origin.",
          },
        },
        403,
      );
    }
  } else if (isWs || isMutating || host !== session.boundHost) {
    return c.json(
      {
        error: {
          code: "forbidden_origin",
          message: "Origin does not match session bound origin.",
        },
      },
      403,
    );
  }

  setRequestMobileSession(c.req.raw, session);
  await next();
  return;
}

async function enforceMobileSessionGate(
  c: Context,
  next: () => Promise<void>,
  opts: SecurityOptions,
  mobileSession: AuthenticatedMobileSession,
): Promise<Response | undefined> {
  const path = c.req.path;
  const method = c.req.method.toUpperCase();
  if (isLoopbackOnlyPath(path, opts.loopbackOnlyPaths)) {
    return c.text("Not found", 404);
  }
  if (mobileSession.scope === "qa:node") {
    if (!isQaNodePath(path)) {
      return c.json(
        {
          error: {
            code: "mobile_scope_denied",
            message: "QA node session is restricted to /api/qa-node/*.",
          },
        },
        403,
      );
    }
    setRequestMobileSession(c.req.raw, mobileSession);
    await next();
    return;
  }
  if (mobileSession.scope !== "mobile:standard" && mobileSession.scope !== "mobile:readonly") {
    return c.json(
      {
        error: {
          code: "mobile_scope_denied",
          message: "Session scope is not permitted on remote ingress.",
        },
      },
      403,
    );
  }
  if (isQaNodePath(path)) {
    return c.json(
      {
        error: {
          code: "mobile_scope_denied",
          message: "Mobile sessions cannot access QA node endpoints.",
        },
      },
      403,
    );
  }
  if (isTailscaleDeniedPath(method, path)) {
    return c.json(
      {
        error: {
          code: "mobile_scope_denied",
          message: "This endpoint is restricted to the local machine.",
        },
      },
      403,
    );
  }
  if (path !== "/ws" && c.req.header("upgrade")?.trim()) {
    return c.json(
      {
        error: {
          code: "mobile_scope_denied",
          message: "Only the primary event WebSocket is reachable for mobile sessions.",
        },
      },
      403,
    );
  }
  if (
    mobileSession.scope === "mobile:readonly" &&
    method !== "GET" &&
    method !== "HEAD" &&
    !isReadOnlyAllowedMutation(method, path)
  ) {
    return c.json(
      {
        error: {
          code: "mobile_scope_denied",
          message: "Read-only mobile session cannot perform mutations.",
        },
      },
      403,
    );
  }
  setRequestMobileSession(c.req.raw, mobileSession);
  await next();
  return;
}

/** Remote peers: loopback-only paths are hidden, everything else needs a session. */
async function remoteGate(
  c: Context,
  next: () => Promise<void>,
  opts: SecurityOptions,
  normalizedHost: string,
  scheme: "http" | "https",
): Promise<Response | undefined> {
  const path = c.req.path;
  if (opts.loopbackOnlyPaths?.has(path)) return c.text("Not found", 404);
  if (path === "/api/health" || AUTH_PATHS.has(path) || PWA_FILES.has(path)) {
    await next();
    return;
  }
  if (path === "/ws") {
    const wsTicket = c.req.query("ticket");
    if (wsTicket !== undefined && opts.remote?.consumeWsTicket) {
      const wsSession = opts.remote.consumeWsTicket(wsTicket, normalizedHost, scheme);
      if (wsSession) {
        return enforceMobileSessionGate(c, next, opts, wsSession);
      }
      return c.json(
        { error: { code: "sign_in_required", message: "Missing or invalid WebSocket ticket." } },
        401,
      );
    }
  }
  const session = opts.remote?.verifySession(getCookie(c, opts.remote.sessionCookieName()));
  if (session) {
    await next();
    return;
  }
  const bearer = extractBearerToken(c);
  if (bearer && opts.remote?.verifyBearerSession) {
    const mobileSession = opts.remote.verifyBearerSession(bearer, normalizedHost);
    if (mobileSession) {
      return enforceMobileSessionGate(c, next, opts, mobileSession);
    }
  }
  // The UI itself is public (it is the open-source bundle): it shows the sign-in page.
  if (isShellRequest(c)) {
    await next();
    return;
  }
  return c.json({ error: { code: "sign_in_required", message: "Sign in to AgentFlow" } }, 401);
}

const UNAUTHORIZED_PAGE = `<!doctype html><html><head><meta charset="utf-8"><title>AgentFlow</title>
<style>body{font-family:system-ui,sans-serif;background:#0b0d10;color:#e6e8eb;display:grid;place-items:center;height:100vh;margin:0}
main{max-width:28rem;text-align:center}code{background:#1b1f24;padding:.15rem .4rem;border-radius:.3rem}</style></head>
<body><main><h1>AgentFlow is locked</h1><p>Open AgentFlow from the desktop app or run <code>npx agentflow</code> to get an authenticated link.</p></main></body></html>`;
