import { createHash } from "node:crypto";
import { isIP } from "node:net";
import { scrubSecretsFromText } from "../bots/box/credential-broker";
import {
  isSolverBlockedHost,
  normalizeHostname as normalizeEgressHostname,
} from "../bots/box/egress-gate";
import { detectSecretLeaks } from "../bots/receipts/receipt-validators";
import {
  assertDestinationAllowed,
  assertLexicalDestinationAllowed,
  createSafeEgressGuard,
  createSafeLookup,
  type SafeEgressGuard,
  type SafeLookupFn,
  SsrfBlockedError,
  type SsrfPolicyOptions,
  type ValidatedDestination,
} from "./ssrf-policy";

export const REDACTED_UPSTREAM_ERROR_MESSAGE = "Upstream request failed (error body redacted)";
const MAX_SCRUBBED_ERROR_DETAIL_CHARS = 512;
const URL_IN_TEXT_RE = /\b[a-z][a-z0-9+.-]{1,15}:\/\/[^\s"'<>]+/gi;

const LOOPBACK_ALLOWED_HOSTS: ReadonlySet<string> = new Set(["127.0.0.1", "::1", "localhost"]);

const FORBIDDEN_OVERRIDE_HEADERS: ReadonlySet<string> = new Set([
  "host",
  ":authority",
  "x-forwarded-host",
  "forwarded",
]);

const SENSITIVE_AUTH_HEADERS: ReadonlySet<string> = new Set([
  "authorization",
  "proxy-authorization",
]);

export type HttpEndpointErrorCode =
  | "invalid_url"
  | "scheme_not_allowed"
  | "port_not_allowed"
  | "embedded_credentials"
  | "host_not_allowed"
  | "reserved_port"
  | "ssrf_blocked"
  | "solver_domain_blocked"
  | "dns_lookup_failed"
  | "vitest_live_network_blocked"
  | "redirect_blocked"
  | "upstream_http_error"
  | "upstream_error"
  | "size_limit_exceeded"
  | "json_size_limit_exceeded"
  | "invalid_json"
  | "transfer_timeout"
  | "transfer_aborted"
  | "forbidden_header";

export type HttpStatusClass =
  | "blocked"
  | "client"
  | "server"
  | "redirect"
  | "network"
  | "limit"
  | "aborted";

export interface StructuredHttpEndpointError {
  readonly code: HttpEndpointErrorCode;
  readonly statusClass: HttpStatusClass;
  readonly targetRef: string | null;
}

export class HttpEndpointGateError extends Error {
  readonly code: HttpEndpointErrorCode;
  readonly statusClass: HttpStatusClass;
  readonly targetRef: string | null;
  readonly upstreamStatus?: number;
  readonly scrubbedDetail?: string;

  constructor(
    code: HttpEndpointErrorCode,
    statusClass: HttpStatusClass,
    targetRef: string | null,
    opts?: {
      readonly message?: string;
      readonly upstreamStatus?: number;
      readonly scrubbedDetail?: string;
    },
  ) {
    super(opts?.message ?? `HTTP endpoint gate rejected request (${code})`);
    this.name = "HttpEndpointGateError";
    this.code = code;
    this.statusClass = statusClass;
    this.targetRef = targetRef;
    if (opts?.upstreamStatus !== undefined) {
      this.upstreamStatus = opts.upstreamStatus;
    }
    if (opts?.scrubbedDetail !== undefined) {
      this.scrubbedDetail = opts.scrubbedDetail;
    }
  }

  toStructured(): StructuredHttpEndpointError {
    return {
      code: this.code,
      statusClass: this.statusClass,
      targetRef: this.targetRef,
    };
  }
}

export type HttpEndpointKind = "loopback" | "remote";
export type HttpEndpointValidationMode = "api" | "external_download";

export interface HttpEndpointGateOptions {
  readonly mode?: HttpEndpointValidationMode;
  readonly allowedHosts?: readonly string[] | ReadonlySet<string>;
  readonly allowLoopback?: boolean;
  readonly apiHost?: string;
  readonly headers?: Readonly<Record<string, string>>;
  readonly authorization?: string;
  readonly ssrfOptions?: SsrfPolicyOptions;
  readonly hasMockTransport?: boolean;
}

export interface ValidatedHttpEndpoint {
  readonly kind: HttpEndpointKind;
  readonly url: URL;
  readonly hostname: string;
  readonly hostKey: string;
  readonly port: number;
  readonly targetRef: string;
  readonly lookup: SafeLookupFn;
  readonly egressGuard?: SafeEgressGuard;
  readonly destination: ValidatedDestination;
  readonly headers: Record<string, string>;
  readonly authorizationAttached: boolean;
}

function hasControlBytes(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) return true;
  }
  return false;
}

function stripControlBytes(value: string): string {
  let out = "";
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code === 0x09 || code === 0x0a || code === 0x0d || (code >= 0x20 && code !== 0x7f)) {
      out += value[i] ?? "";
    }
  }
  return out;
}

export function computeEndpointTargetRef(rawUrl: string | undefined): string | null {
  if (!rawUrl || rawUrl.trim().length === 0) return null;
  return createHash("sha256").update(rawUrl, "utf8").digest("hex").slice(0, 16);
}

export function normalizeEndpointHostname(rawHostname: string): string {
  const lowered = rawHostname.trim().toLowerCase();
  const unbracketed =
    lowered.startsWith("[") && lowered.endsWith("]") ? lowered.slice(1, -1) : lowered;
  return unbracketed.replace(/\.+$/, "");
}

export function isLoopbackEndpointHost(rawHostname: string): boolean {
  const normalized = normalizeEndpointHostname(rawHostname);
  return LOOPBACK_ALLOWED_HOSTS.has(normalized);
}

function normalizeHostKeyFromUrl(url: URL): string {
  const hostname = normalizeEndpointHostname(url.hostname);
  const formattedHost = hostname.includes(":") ? `[${hostname}]` : hostname;
  const isDefaultPort =
    url.port === "" ||
    (url.protocol === "https:" && url.port === "443") ||
    (url.protocol === "http:" && url.port === "80");
  return isDefaultPort ? formattedHost : `${formattedHost}:${url.port}`;
}

function normalizeAuthorizedApiHost(rawApiHost: string | undefined): {
  readonly hostKey: string;
  readonly hostname: string;
  readonly hasExplicitPort: boolean;
} | null {
  if (!rawApiHost) return null;
  const trimmed = rawApiHost.trim();
  if (trimmed.length === 0 || hasControlBytes(trimmed) || /[/@\\?\s#]/.test(trimmed)) {
    return null;
  }
  let parsed: URL;
  try {
    parsed = new URL(`https://${trimmed}/`);
  } catch {
    return null;
  }
  if (parsed.username !== "" || parsed.password !== "" || parsed.pathname !== "/") {
    return null;
  }
  const hostname = normalizeEndpointHostname(parsed.hostname);
  const formattedHost = hostname.includes(":") ? `[${hostname}]` : hostname;
  const hasExplicitPort = parsed.port !== "" && parsed.port !== "443";
  const hostKey = hasExplicitPort ? `${formattedHost}:${parsed.port}` : formattedHost;
  return { hostKey, hostname, hasExplicitPort };
}

function buildStrictAllowedHostSet(
  allowedHosts: readonly string[] | ReadonlySet<string> | undefined,
): ReadonlySet<string> {
  const out = new Set<string>();
  if (!allowedHosts) return out;
  for (const raw of allowedHosts) {
    if (typeof raw !== "string") continue;
    const trimmed = raw.trim().toLowerCase().replace(/\.+$/, "");
    if (trimmed.length === 0) continue;
    if (trimmed.includes("*")) continue;
    if (hasControlBytes(trimmed) || /[/\\?#@:\s]/.test(trimmed)) continue;
    out.add(trimmed);
  }
  return out;
}

export function scopeEndpointHeaders(input: {
  readonly targetUrl: URL;
  readonly apiHost?: string;
  readonly headers?: Readonly<Record<string, string>>;
  readonly authorization?: string;
  readonly targetRef: string | null;
}): { readonly headers: Record<string, string>; readonly authorizationAttached: boolean } {
  const targetHostname = normalizeEndpointHostname(input.targetUrl.hostname);
  const targetHostKey = normalizeHostKeyFromUrl(input.targetUrl);
  const authorizedApi = normalizeAuthorizedApiHost(input.apiHost);
  const hostMatchesApi =
    authorizedApi !== null &&
    (authorizedApi.hasExplicitPort
      ? authorizedApi.hostKey === targetHostKey
      : authorizedApi.hostname === targetHostname);

  const sanitized: Record<string, string> = {};
  let authorizationAttached = false;

  if (input.headers) {
    for (const [rawKey, rawValue] of Object.entries(input.headers)) {
      const key = rawKey.trim().toLowerCase();
      if (key.length === 0 || hasControlBytes(key) || hasControlBytes(rawValue)) {
        throw new HttpEndpointGateError("forbidden_header", "blocked", input.targetRef, {
          message: "Request header contains invalid name or control bytes",
        });
      }
      if (FORBIDDEN_OVERRIDE_HEADERS.has(key)) {
        throw new HttpEndpointGateError("forbidden_header", "blocked", input.targetRef, {
          message: "Request header override is forbidden",
        });
      }
      if (SENSITIVE_AUTH_HEADERS.has(key)) {
        if (key === "authorization" && hostMatchesApi) {
          sanitized.authorization = rawValue;
          authorizationAttached = true;
        }
        continue;
      }
      sanitized[key] = rawValue;
    }
  }

  if (input.authorization !== undefined) {
    if (hasControlBytes(input.authorization)) {
      throw new HttpEndpointGateError("forbidden_header", "blocked", input.targetRef, {
        message: "Authorization header contains control bytes",
      });
    }
    if (hostMatchesApi && input.authorization.trim().length > 0) {
      sanitized.authorization = input.authorization;
      authorizationAttached = true;
    } else {
      delete sanitized.authorization;
      authorizationAttached = false;
    }
  }

  return { headers: sanitized, authorizationAttached };
}

export function scrubUpstreamErrorText(
  rawText: string,
  knownSecrets: readonly (string | Buffer)[] = [],
): string {
  const cleanedControl = stripControlBytes(rawText).trim();
  if (cleanedControl.length === 0) {
    return REDACTED_UPSTREAM_ERROR_MESSAGE;
  }
  const bounded =
    cleanedControl.length > MAX_SCRUBBED_ERROR_DETAIL_CHARS
      ? cleanedControl.slice(0, MAX_SCRUBBED_ERROR_DETAIL_CHARS)
      : cleanedControl;

  const withoutUrls = bounded.replace(URL_IN_TEXT_RE, "[REDACTED_URL]");
  const scrubbed =
    knownSecrets.length > 0 ? scrubSecretsFromText(withoutUrls, knownSecrets).text : withoutUrls;

  if (detectSecretLeaks(scrubbed).length > 0) {
    return REDACTED_UPSTREAM_ERROR_MESSAGE;
  }

  if (knownSecrets.length > 0) {
    const residual = scrubSecretsFromText(scrubbed, knownSecrets);
    if (residual.count > 0) {
      return REDACTED_UPSTREAM_ERROR_MESSAGE;
    }
  }

  return scrubbed;
}

export function assertVitestNetworkGuardrail(input: {
  readonly kind: HttpEndpointKind;
  readonly hasMockTransport: boolean;
  readonly targetRef: string | null;
}): void {
  if (process.env.VITEST !== "true") return;
  if (input.kind === "loopback") return;
  if (input.hasMockTransport) return;
  throw new HttpEndpointGateError("vitest_live_network_blocked", "blocked", input.targetRef, {
    message:
      "Live remote network calls are blocked under VITEST without an injected mock transport",
  });
}

function mapSsrfError(err: unknown, targetRef: string | null): HttpEndpointGateError {
  if (err instanceof HttpEndpointGateError) return err;
  if (err instanceof SsrfBlockedError) {
    if (err.reason === "reserved_port") {
      return new HttpEndpointGateError("reserved_port", "blocked", targetRef, {
        message: "Destination port is reserved",
      });
    }
    if (err.reason === "embedded_credentials") {
      return new HttpEndpointGateError("embedded_credentials", "blocked", targetRef, {
        message: "Embedded URL credentials are forbidden",
      });
    }
    if (err.reason === "dns_lookup_failed" || err.reason === "dns_empty") {
      return new HttpEndpointGateError("dns_lookup_failed", "network", targetRef, {
        message: "Destination DNS resolution failed",
      });
    }
    if (err.reason === "invalid_url") {
      return new HttpEndpointGateError("invalid_url", "blocked", targetRef, {
        message: "Destination URL is invalid",
      });
    }
    if (err.reason === "unsupported_protocol") {
      return new HttpEndpointGateError("scheme_not_allowed", "blocked", targetRef, {
        message: "Destination scheme is not allowed",
      });
    }
    return new HttpEndpointGateError("ssrf_blocked", "blocked", targetRef, {
      message: "Destination blocked by SSRF policy",
    });
  }
  return new HttpEndpointGateError("ssrf_blocked", "blocked", targetRef, {
    message: "Destination validation failed",
  });
}

export async function validateHttpEndpoint(
  rawUrl: string,
  opts: HttpEndpointGateOptions = {},
): Promise<ValidatedHttpEndpoint> {
  const trimmed = typeof rawUrl === "string" ? rawUrl.trim() : "";
  const targetRef = computeEndpointTargetRef(trimmed);
  if (trimmed.length === 0 || hasControlBytes(trimmed)) {
    throw new HttpEndpointGateError("invalid_url", "blocked", targetRef, {
      message: "Destination URL is empty or contains control bytes",
    });
  }

  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw new HttpEndpointGateError("invalid_url", "blocked", targetRef, {
      message: "Destination URL is malformed",
    });
  }

  if (parsed.username !== "" || parsed.password !== "") {
    throw new HttpEndpointGateError("embedded_credentials", "blocked", targetRef, {
      message: "Embedded URL credentials are forbidden",
    });
  }

  const normalizedHostname = normalizeEndpointHostname(parsed.hostname);
  const mode: HttpEndpointValidationMode = opts.mode ?? "api";
  const allowLoopback = opts.allowLoopback ?? mode === "api";
  const isLoopback = isLoopbackEndpointHost(normalizedHostname);

  if (isLoopback && allowLoopback) {
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
      throw new HttpEndpointGateError("scheme_not_allowed", "blocked", targetRef, {
        message: "Loopback endpoint requires http or https scheme",
      });
    }
    const loopbackSsrfOpts: SsrfPolicyOptions = {
      ...(opts.ssrfOptions ?? {}),
      allowLoopbackNonReserved: true,
    };
    let destination: ValidatedDestination;
    try {
      destination = await assertDestinationAllowed(trimmed, loopbackSsrfOpts);
    } catch (err) {
      throw mapSsrfError(err, targetRef);
    }
    const lookup = createSafeLookup(loopbackSsrfOpts);
    const scoped = scopeEndpointHeaders({
      targetUrl: destination.url,
      apiHost: opts.apiHost,
      headers: opts.headers,
      authorization: opts.authorization,
      targetRef,
    });
    return {
      kind: "loopback",
      url: destination.url,
      hostname: destination.hostname,
      hostKey: normalizeHostKeyFromUrl(destination.url),
      port: destination.port,
      targetRef: targetRef ?? "",
      lookup,
      destination,
      headers: scoped.headers,
      authorizationAttached: scoped.authorizationAttached,
    };
  }

  if (parsed.protocol !== "https:") {
    throw new HttpEndpointGateError("scheme_not_allowed", "blocked", targetRef, {
      message: "Remote endpoint requires https scheme",
    });
  }

  if (parsed.port !== "" && parsed.port !== "443") {
    throw new HttpEndpointGateError("port_not_allowed", "blocked", targetRef, {
      message: "Remote endpoint requires standard HTTPS port 443",
    });
  }

  if (isSolverBlockedHost(normalizeEgressHostname(normalizedHostname))) {
    throw new HttpEndpointGateError("solver_domain_blocked", "blocked", targetRef, {
      message: "Destination host is blocked by egress policy",
    });
  }

  const remoteSsrfOpts: SsrfPolicyOptions = {
    ...(opts.ssrfOptions ?? {}),
    allowLoopbackNonReserved: false,
  };

  try {
    assertLexicalDestinationAllowed(trimmed, remoteSsrfOpts);
  } catch (err) {
    throw mapSsrfError(err, targetRef);
  }

  const enforceAllowlist = mode === "api" || opts.allowedHosts !== undefined;
  if (enforceAllowlist) {
    const allowedSet = buildStrictAllowedHostSet(opts.allowedHosts);
    if (!allowedSet.has(normalizedHostname)) {
      throw new HttpEndpointGateError("host_not_allowed", "blocked", targetRef, {
        message: "Destination host is not in owner-configured allowedHosts",
      });
    }
  }

  if (
    process.env.VITEST === "true" &&
    remoteSsrfOpts.resolveAll === undefined &&
    isIP(normalizedHostname) === 0
  ) {
    throw new HttpEndpointGateError("vitest_live_network_blocked", "blocked", targetRef, {
      message: "Live remote DNS resolution is blocked under VITEST without an injected resolveAll",
    });
  }

  let destination: ValidatedDestination;
  let egressGuard: SafeEgressGuard;
  try {
    destination = await assertDestinationAllowed(trimmed, remoteSsrfOpts);
    egressGuard = createSafeEgressGuard([destination], remoteSsrfOpts);
  } catch (err) {
    throw mapSsrfError(err, targetRef);
  }

  const scoped = scopeEndpointHeaders({
    targetUrl: destination.url,
    apiHost: opts.apiHost,
    headers: opts.headers,
    authorization: opts.authorization,
    targetRef,
  });

  return {
    kind: "remote",
    url: destination.url,
    hostname: destination.hostname,
    hostKey: normalizeHostKeyFromUrl(destination.url),
    port: destination.port,
    targetRef: targetRef ?? "",
    lookup: egressGuard.lookup,
    egressGuard,
    destination,
    headers: scoped.headers,
    authorizationAttached: scoped.authorizationAttached,
  };
}
