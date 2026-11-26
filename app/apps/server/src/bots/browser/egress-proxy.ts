import { randomBytes, timingSafeEqual } from "node:crypto";
import http, { type IncomingMessage, type ServerResponse } from "node:http";
import net, { type Socket } from "node:net";
import type { Duplex } from "node:stream";
import {
  assertDestinationAllowed,
  DEFAULT_RESERVED_PORTS,
  type DnsResolveAll,
  type ResolvedDestinationAddress,
  SsrfBlockedError,
} from "../../security/ssrf-policy";
import { isSolverBlockedHost } from "../box/egress-gate";

export interface BotBrowserEgressProxyOptions {
  readonly reservedPorts?: () => ReadonlySet<number> | readonly number[];
  readonly allowedOrigins?: () => readonly string[];
  readonly resolveAll?: DnsResolveAll;
  readonly connectTimeoutMs?: number;
  readonly onBlocked?: (info: {
    readonly target: string;
    readonly reason: string;
    readonly code: string;
  }) => void;
}

export interface ProxyValidatedTarget {
  readonly hostname: string;
  readonly port: number;
  readonly pinned: ResolvedDestinationAddress;
  readonly canonicalUrl: string;
}

const DEFAULT_CONNECT_TIMEOUT_MS = 10_000;

function parseConnectAuthority(rawAuthority: string): { hostname: string; port: number } | null {
  const trimmed = rawAuthority.trim();
  if (!trimmed || /[\s/?#@\\]/.test(trimmed)) return null;
  if (trimmed.startsWith("[")) {
    const closeIdx = trimmed.indexOf("]");
    if (closeIdx <= 1) return null;
    const host = trimmed.slice(1, closeIdx);
    const rest = trimmed.slice(closeIdx + 1);
    if (!rest.startsWith(":")) return null;
    const port = Number(rest.slice(1));
    if (!Number.isInteger(port) || port < 1 || port > 65535) return null;
    return { hostname: `[${host}]`, port };
  }
  const colonIdx = trimmed.lastIndexOf(":");
  if (colonIdx <= 0) return null;
  const host = trimmed.slice(0, colonIdx);
  const port = Number(trimmed.slice(colonIdx + 1));
  if (!host || !Number.isInteger(port) || port < 1 || port > 65535) return null;
  return { hostname: host, port };
}

function buildCombinedReservedPorts(
  dynamicFn?: () => ReadonlySet<number> | readonly number[],
): Set<number> {
  const ports = new Set<number>(DEFAULT_RESERVED_PORTS);
  if (dynamicFn) {
    for (const p of dynamicFn()) {
      if (Number.isInteger(p) && p >= 1 && p <= 65535) ports.add(p);
    }
  }
  return ports;
}

function constantTimeTokenMatch(provided: string, expected: string): boolean {
  const a = Buffer.from(provided, "utf8");
  const b = Buffer.from(expected, "utf8");
  return a.length === b.length && timingSafeEqual(a, b);
}

export class BotBrowserEgressProxy {
  private readonly username = `bb_${randomBytes(8).toString("hex")}`;
  private readonly password = randomBytes(24).toString("base64url");
  private readonly expectedHeader =
    `Basic ${Buffer.from(`${this.username}:${this.password}`, "utf8").toString("base64")}`;
  private readonly connectTimeoutMs: number;
  private server: http.Server | null = null;
  private listeningPort: number | null = null;
  private readonly activeSockets = new Set<Socket>();
  private guardDisabledForTest = false;

  constructor(private readonly opts: BotBrowserEgressProxyOptions = {}) {
    this.connectTimeoutMs = opts.connectTimeoutMs ?? DEFAULT_CONNECT_TIMEOUT_MS;
  }

  get port(): number {
    if (this.listeningPort === null) {
      throw new Error("BotBrowserEgressProxy is not started");
    }
    return this.listeningPort;
  }

  get isRunning(): boolean {
    return this.server !== null && this.listeningPort !== null;
  }

  get credentials(): { readonly username: string; readonly password: string } {
    return { username: this.username, password: this.password };
  }

  setGuardDisabledForTest(disabled: boolean): void {
    if (process.env.VITEST !== "true") {
      throw new Error("BotBrowserEgressProxy guard override is forbidden outside VITEST");
    }
    this.guardDisabledForTest = disabled;
  }

  chromiumArgs(): string[] {
    return [
      `--proxy-server=http://127.0.0.1:${this.port}`,
      "--proxy-bypass-list=<-loopback>",
      "--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1",
    ];
  }

  playwrightProxy(): {
    readonly server: string;
    readonly username: string;
    readonly password: string;
  } {
    return {
      server: `http://127.0.0.1:${this.port}`,
      username: this.username,
      password: this.password,
    };
  }

  async start(): Promise<{
    readonly port: number;
    readonly username: string;
    readonly password: string;
  }> {
    if (this.server && this.listeningPort !== null) {
      return { port: this.listeningPort, username: this.username, password: this.password };
    }
    const server = http.createServer((req, res) => {
      void this.handleHttpRequest(req, res);
    });
    server.on("connect", (req, clientSocket, head) => {
      void this.handleConnect(req, clientSocket, head);
    });
    server.on("connection", (socket) => {
      this.activeSockets.add(socket);
      socket.once("close", () => this.activeSockets.delete(socket));
    });

    await new Promise<void>((resolve, reject) => {
      server.once("error", reject);
      server.listen(0, "127.0.0.1", () => {
        server.off("error", reject);
        resolve();
      });
    });

    const address = server.address();
    if (!address || typeof address === "string") {
      server.close();
      throw new Error("Failed to bind BotBrowserEgressProxy to 127.0.0.1");
    }
    this.server = server;
    this.listeningPort = address.port;
    return { port: address.port, username: this.username, password: this.password };
  }

  async stop(): Promise<void> {
    const server = this.server;
    this.server = null;
    this.listeningPort = null;
    for (const sock of this.activeSockets) {
      sock.destroy();
    }
    this.activeSockets.clear();
    if (!server) return;
    await new Promise<void>((resolve) => {
      server.close(() => resolve());
    });
  }

  private verifyProxyAuth(req: IncomingMessage): boolean {
    const header = req.headers["proxy-authorization"];
    if (typeof header !== "string") return false;
    return constantTimeTokenMatch(header.trim(), this.expectedHeader);
  }

  async validateTarget(rawUrl: string): Promise<ProxyValidatedTarget> {
    const reservedPorts = buildCombinedReservedPorts(this.opts.reservedPorts);
    const allowedOrigins = this.opts.allowedOrigins?.() ?? [];
    if (this.guardDisabledForTest) {
      const parsed = new URL(rawUrl);
      const port = parsed.port ? Number(parsed.port) : parsed.protocol === "https:" ? 443 : 80;
      const host = parsed.hostname.replace(/^\[|\]$/g, "");
      if (net.isIP(host) !== 0) {
        return {
          hostname: parsed.hostname,
          port,
          pinned: { address: host, family: net.isIP(host) === 6 ? 6 : 4 },
          canonicalUrl: parsed.toString(),
        };
      }
      const records = this.opts.resolveAll ? await this.opts.resolveAll(host) : [];
      const first = records[0] ?? { address: "127.0.0.1", family: 4 as const };
      return {
        hostname: parsed.hostname,
        port,
        pinned: first,
        canonicalUrl: parsed.toString(),
      };
    }

    const validated = await assertDestinationAllowed(rawUrl, {
      allowLoopbackNonReserved: false,
      reservedPorts,
      allowedOrigins,
      ...(this.opts.resolveAll ? { resolveAll: this.opts.resolveAll } : {}),
    });

    if (isSolverBlockedHost(validated.hostname)) {
      throw new SsrfBlockedError("solver_domain_blocked", "CAPTCHA solver domain blocked");
    }

    const pinned = validated.addresses[0];
    if (!pinned) {
      throw new SsrfBlockedError("dns_empty");
    }

    return {
      hostname: validated.hostname,
      port: validated.port,
      pinned,
      canonicalUrl: validated.url.toString(),
    };
  }

  private async handleConnect(
    req: IncomingMessage,
    clientSocket: Duplex,
    head: Buffer,
  ): Promise<void> {
    const rawSocket = clientSocket as Socket;
    this.activeSockets.add(rawSocket);
    rawSocket.once("close", () => this.activeSockets.delete(rawSocket));

    if (!this.verifyProxyAuth(req)) {
      rawSocket.write(
        'HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm="bot-browser"\r\nConnection: close\r\n\r\n',
      );
      rawSocket.destroy();
      return;
    }

    const parsedAuth = parseConnectAuthority(req.url ?? "");
    if (!parsedAuth) {
      rawSocket.write("HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
      rawSocket.destroy();
      return;
    }

    const candidateUrl = `${parsedAuth.port === 80 ? "http" : "https"}://${parsedAuth.hostname}:${parsedAuth.port}/`;
    let target: ProxyValidatedTarget;
    try {
      target = await this.validateTarget(candidateUrl);
    } catch (err) {
      const reason = err instanceof SsrfBlockedError ? err.reason : "destination_blocked";
      this.opts.onBlocked?.({
        target: candidateUrl,
        reason,
        code: err instanceof SsrfBlockedError ? err.code : "destination_blocked",
      });
      rawSocket.write(
        `HTTP/1.1 403 Forbidden\r\nX-Bot-Browser-Block: ${reason}\r\nConnection: close\r\n\r\n`,
      );
      rawSocket.destroy();
      return;
    }

    const upstream = net.connect({
      host: target.pinned.address,
      port: target.port,
      family: target.pinned.family,
    });
    this.activeSockets.add(upstream);
    upstream.once("close", () => this.activeSockets.delete(upstream));
    upstream.setTimeout(this.connectTimeoutMs, () => {
      upstream.destroy(new Error("proxy_upstream_timeout"));
    });

    let established = false;
    upstream.once("connect", () => {
      established = true;
      upstream.setTimeout(0);
      if (rawSocket.destroyed) {
        upstream.destroy();
        return;
      }
      rawSocket.write("HTTP/1.1 200 Connection Established\r\n\r\n");
      if (head.length > 0) upstream.write(head);
      upstream.pipe(rawSocket);
      rawSocket.pipe(upstream);
    });

    upstream.once("error", () => {
      if (!established && !rawSocket.destroyed) {
        rawSocket.write("HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n");
      }
      rawSocket.destroy();
    });

    rawSocket.once("error", () => {
      upstream.destroy();
    });
  }

  private async handleHttpRequest(req: IncomingMessage, res: ServerResponse): Promise<void> {
    if (!this.verifyProxyAuth(req)) {
      res.writeHead(407, {
        "Proxy-Authenticate": 'Basic realm="bot-browser"',
        Connection: "close",
      });
      res.end("Proxy authentication required");
      return;
    }

    const rawUrl = req.url ?? "";
    let target: ProxyValidatedTarget;
    try {
      target = await this.validateTarget(rawUrl);
    } catch (err) {
      const reason = err instanceof SsrfBlockedError ? err.reason : "destination_blocked";
      this.opts.onBlocked?.({
        target: rawUrl,
        reason,
        code: err instanceof SsrfBlockedError ? err.code : "destination_blocked",
      });
      res.writeHead(403, { "X-Bot-Browser-Block": reason, Connection: "close" });
      res.end(`Blocked by bot browser egress policy (${reason})`);
      return;
    }

    const headers: Record<string, string | string[]> = {};
    for (const [k, v] of Object.entries(req.headers)) {
      if (!v) continue;
      const lower = k.toLowerCase();
      if (lower === "proxy-authorization" || lower === "proxy-connection") continue;
      headers[k] = v;
    }

    const parsed = new URL(target.canonicalUrl);
    const upstreamReq = http.request(
      {
        hostname: parsed.hostname,
        port: target.port,
        path: `${parsed.pathname}${parsed.search}`,
        method: req.method ?? "GET",
        headers,
        createConnection: () =>
          net.connect({
            host: target.pinned.address,
            port: target.port,
            family: target.pinned.family,
          }),
      },
      (upstreamRes) => {
        res.writeHead(upstreamRes.statusCode ?? 502, upstreamRes.headers);
        upstreamRes.pipe(res);
      },
    );

    upstreamReq.setTimeout(this.connectTimeoutMs, () => {
      upstreamReq.destroy(new Error("proxy_http_timeout"));
    });
    upstreamReq.on("error", () => {
      if (!res.headersSent) {
        res.writeHead(502, { Connection: "close" });
        res.end("Bad gateway");
      } else {
        res.destroy();
      }
    });
    req.pipe(upstreamReq);
  }
}
