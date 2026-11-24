import { ChannelGatewayError } from "./pairing-store";

export const LOOPBACK_BIND_HOSTS: ReadonlySet<string> = new Set(["127.0.0.1", "::1", "localhost"]);
const ALLOWED_FETCH_SITES: ReadonlySet<string> = new Set(["none", "same-origin"]);

export function normalizeOrigin(raw: string): string | null {
  try {
    const parsed = new URL(raw);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return null;
    if (parsed.origin === "null") return null;
    return parsed.origin.toLowerCase();
  } catch {
    return null;
  }
}

export function parseHostHeader(
  rawHost: string,
): { readonly host: string; readonly port: number | null } | null {
  const trimmed = rawHost.trim().toLowerCase();
  if (trimmed.length === 0 || /[\s/\\@]/.test(trimmed)) return null;
  if (trimmed.startsWith("[")) {
    const closeIdx = trimmed.indexOf("]");
    if (closeIdx === -1) return null;
    const ipv6Host = trimmed.slice(1, closeIdx);
    const tail = trimmed.slice(closeIdx + 1);
    if (tail.length === 0) return { host: ipv6Host, port: null };
    if (!tail.startsWith(":")) return null;
    const portStr = tail.slice(1);
    if (!/^\d{1,5}$/.test(portStr)) return null;
    const port = Number(portStr);
    if (!Number.isInteger(port) || port < 1 || port > 65_535) return null;
    return { host: ipv6Host, port };
  }
  const colonIdx = trimmed.indexOf(":");
  if (colonIdx === -1) return { host: trimmed, port: null };
  if (trimmed.indexOf(":", colonIdx + 1) !== -1) return null;
  const host = trimmed.slice(0, colonIdx);
  const portStr = trimmed.slice(colonIdx + 1);
  if (!host || !/^\d{1,5}$/.test(portStr)) return null;
  const port = Number(portStr);
  if (!Number.isInteger(port) || port < 1 || port > 65_535) return null;
  return { host, port };
}

export function assertGatewayRequestHeaders(opts: {
  readonly headers?: Readonly<Record<string, string | undefined>>;
  readonly requirePresent: boolean;
  readonly remoteAccess: boolean;
  readonly expectedPort?: number;
  readonly allowedOrigins: ReadonlySet<string>;
}): void {
  if (!opts.headers) {
    if (opts.requirePresent) {
      throw new ChannelGatewayError(
        403,
        "missing_http_headers",
        "HTTP channel gateway requests must include validated Host and browser-origin headers",
      );
    }
    return;
  }

  const lowered = new Map<string, string>();
  for (const [key, value] of Object.entries(opts.headers)) {
    if (typeof value === "string") {
      lowered.set(key.toLowerCase(), value.trim());
    }
  }

  const secFetchSite = lowered.get("sec-fetch-site");
  if (secFetchSite !== undefined && !ALLOWED_FETCH_SITES.has(secFetchSite.toLowerCase())) {
    throw new ChannelGatewayError(
      403,
      "cross_site_forbidden",
      `Browser Sec-Fetch-Site (${secFetchSite}) is rejected by channel gateway`,
    );
  }

  const rawOrigin = lowered.get("origin");
  if (rawOrigin !== undefined) {
    const normalizedOrigin = normalizeOrigin(rawOrigin);
    if (!normalizedOrigin || !opts.allowedOrigins.has(normalizedOrigin)) {
      throw new ChannelGatewayError(
        403,
        "origin_not_allowed",
        `Origin header (${rawOrigin}) is not on the channel gateway allowlist`,
      );
    }
  }

  const rawHost = lowered.get("host");
  if (!rawHost) {
    throw new ChannelGatewayError(
      403,
      "invalid_host_header",
      "Channel gateway HTTP requests require a valid Host header",
    );
  }
  const parsedHost = parseHostHeader(rawHost);
  if (!parsedHost) {
    throw new ChannelGatewayError(403, "invalid_host_header", `Malformed Host header: ${rawHost}`);
  }
  if (!opts.remoteAccess && !LOOPBACK_BIND_HOSTS.has(parsedHost.host)) {
    throw new ChannelGatewayError(
      403,
      "invalid_host_header",
      `Refusing non-loopback Host header (${rawHost}) while remoteAccess is false`,
    );
  }
  if (opts.expectedPort !== undefined && parsedHost.port !== opts.expectedPort) {
    throw new ChannelGatewayError(
      403,
      "invalid_host_header",
      `Host header port (${parsedHost.port ?? "none"}) does not match expected port ${opts.expectedPort}`,
    );
  }
}
