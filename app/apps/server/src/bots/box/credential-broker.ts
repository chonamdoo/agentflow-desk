import { createHash, randomBytes, timingSafeEqual } from "node:crypto";
import { isIP } from "node:net";
import {
  isMetadataOrLocalHostname,
  isPrivateOrReservedIp,
  isSolverBlockedHost,
  normalizeHostname,
} from "./egress-gate";

const TURN_ID_RE = /^[A-Za-z0-9_-]{1,64}$/;
const TOKEN_RE = /^af_tok_([A-Za-z0-9_-]{1,64})_([0-9a-f]{32})$/;
const DEFAULT_TTL_MS = 60 * 60_000;
const MAX_TTL_MS = 24 * 60 * 60_000;
const MAX_GRANTS = 4096;

const ALLOWED_METHODS = new Set(["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"]);

const CLIENT_AUTH_HEADERS = new Set([
  "authorization",
  "proxy-authorization",
  "x-api-key",
  "x-goog-api-key",
  "api-key",
  "anthropic-api-key",
]);

const OVERRIDE_HEADERS = new Set(["host", "x-forwarded-host", "forwarded", ":authority"]);

export interface BrokerIssueInput {
  botId: string;
  runId: string;
  turnId: string;
  provider: string;
  upstreamHost: string;
  upstreamProtocol?: "https" | "http";
  authHeaderName?: string;
  authScheme?: string;
  secretValue: string;
  peerSocketId: string;
  ttlMs?: number;
}

export interface IssuedBrokerToken {
  token: string;
  tokenHash: string;
  turnId: string;
  provider: string;
  upstreamHost: string;
  expiresAt: number;
}

export interface BrokerForwardRequest {
  token: string;
  peerSocketId: string;
  method: string;
  path: string;
  headers?: Record<string, string>;
  body?: string;
}

export interface UpstreamFetchCall {
  url: string;
  method: string;
  headers: Record<string, string>;
  body?: string;
  redirect: "manual";
}

export interface UpstreamFetchResponse {
  status: number;
  headers?: Record<string, string>;
  body: string;
}

export type UpstreamFetcher = (call: UpstreamFetchCall) => Promise<UpstreamFetchResponse>;

export type BrokerForwardResult =
  | {
      ok: true;
      status: number;
      headers: Record<string, string>;
      body: string;
      leaksScrubbed: number;
      upstreamUrl: string;
    }
  | {
      ok: false;
      status: 400 | 401 | 403 | 502;
      code:
        | "estop_active"
        | "invalid_token"
        | "token_revoked"
        | "token_expired"
        | "peer_mismatch"
        | "invalid_method"
        | "invalid_path"
        | "upstream_override_rejected"
        | "redirect_blocked";
      message: string;
    };

export interface CredentialBrokerOptions {
  now?: () => number;
  disableSecretSwapForTest?: boolean;
  disableUpstreamPinForTest?: boolean;
}

interface BrokerGrant {
  tokenHashBuf: Buffer;
  botId: string;
  runId: string;
  turnId: string;
  provider: string;
  upstreamHost: string;
  upstreamProtocol: "https" | "http";
  authHeaderName: string;
  authScheme: string | null;
  secretBuf: Buffer;
  peerSocketBuf: Buffer;
  expiresAt: number;
  revokedAt: number | null;
}

function sha256Buf(value: string): Buffer {
  return createHash("sha256").update(value, "utf8").digest();
}

function safeEqualBuf(a: Buffer, b: Buffer): boolean {
  if (a.length !== b.length) return false;
  return timingSafeEqual(a, b);
}

function hasControlBytes(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const c = value.charCodeAt(i);
    if (c <= 0x1f || c === 0x7f) return true;
  }
  return false;
}

function canonicalizeUpstreamHost(
  rawHost: string,
  protocol: "https" | "http",
): { host: string; hostname: string } {
  if (!rawHost || hasControlBytes(rawHost) || /[/@\\?\s#]/.test(rawHost)) {
    throw new Error(`Invalid upstreamHost: ${rawHost}`);
  }
  let parsed: URL;
  try {
    parsed = new URL(`${protocol}://${rawHost}/`);
  } catch {
    throw new Error(`Invalid upstreamHost: ${rawHost}`);
  }
  if (parsed.username || parsed.password || parsed.pathname !== "/") {
    throw new Error(`Invalid upstreamHost: ${rawHost}`);
  }
  const host = normalizeHostname(parsed.host);
  const hostname = normalizeHostname(parsed.hostname).replace(/^\[|\]$/g, "");
  if (!host || !hostname) {
    throw new Error(`Invalid upstreamHost: ${rawHost}`);
  }
  if (
    isMetadataOrLocalHostname(hostname) ||
    isSolverBlockedHost(hostname) ||
    (isIP(hostname) !== 0 && isPrivateOrReservedIp(hostname))
  ) {
    throw new Error(`Upstream host rejected by egress policy: ${rawHost}`);
  }
  return { host, hostname };
}

function secretVariants(secret: string): string[] {
  if (!secret || secret.length < 4) return [];
  const rawBuf = Buffer.from(secret, "utf8");
  const urlEnc = encodeURIComponent(secret);
  const jsonEsc = JSON.stringify(secret).slice(1, -1);
  const hexLower = rawBuf.toString("hex");
  const variants = new Set<string>([
    secret,
    rawBuf.toString("base64"),
    rawBuf.toString("base64url"),
    urlEnc,
    urlEnc.replace(/%[0-9A-F]{2}/g, (m) => m.toLowerCase()),
    jsonEsc,
    hexLower,
    hexLower.toUpperCase(),
  ]);
  if (rawBuf.length >= 9) {
    for (const prefixLen of [0, 1, 2]) {
      const padded = Buffer.concat([Buffer.alloc(prefixLen, 0x41), rawBuf]);
      const fullB64 = padded.toString("base64");
      const start = prefixLen === 0 ? 0 : 4;
      const end = fullB64.length - (fullB64.endsWith("==") ? 4 : fullB64.endsWith("=") ? 4 : 0);
      const core = fullB64.slice(start, end);
      if (core.length >= 8) {
        variants.add(core);
        variants.add(core.replaceAll("+", "-").replaceAll("/", "_"));
      }
    }
  }
  return [...variants].filter((v) => v.length >= 4);
}

export function scrubSecretsFromText(
  text: string,
  secrets: readonly string[],
): { text: string; count: number } {
  let out = text;
  let count = 0;
  for (const secret of secrets) {
    for (const variant of secretVariants(secret)) {
      if (!out.includes(variant)) continue;
      const parts = out.split(variant);
      count += parts.length - 1;
      out = parts.join("[REDACTED_SECRET]");
    }
  }
  return { text: out, count };
}

export function auditEnvironmentForSecrets(
  env: Record<string, string | undefined>,
  secrets: readonly string[],
): Array<{ envKey: string; leakCount: number }> {
  const findings: Array<{ envKey: string; leakCount: number }> = [];
  for (const [key, value] of Object.entries(env)) {
    if (!value) continue;
    const { count } = scrubSecretsFromText(value, secrets);
    if (count > 0) findings.push({ envKey: key, leakCount: count });
  }
  return findings;
}

export class CredentialBroker {
  private readonly grants = new Map<string, BrokerGrant>();
  private readonly now: () => number;
  private estopped = false;

  constructor(private readonly opts: CredentialBrokerOptions = {}) {
    this.now = opts.now ?? Date.now;
  }

  get isEstopped(): boolean {
    return this.estopped;
  }

  issueToken(input: BrokerIssueInput): IssuedBrokerToken {
    if (this.estopped) {
      throw new Error("CredentialBroker is estopped");
    }
    this.pruneInactiveGrants();
    if (!TURN_ID_RE.test(input.turnId)) {
      throw new Error("Invalid turnId");
    }
    if (!input.peerSocketId || hasControlBytes(input.peerSocketId)) {
      throw new Error("Invalid peerSocketId");
    }
    if (!input.secretValue) {
      throw new Error("Secret value is required");
    }
    const protocol = input.upstreamProtocol ?? "https";
    const { host: upstreamHost } = canonicalizeUpstreamHost(input.upstreamHost, protocol);

    const ttl = Math.max(1_000, Math.min(input.ttlMs ?? DEFAULT_TTL_MS, MAX_TTL_MS));
    const token = `af_tok_${input.turnId}_${randomBytes(16).toString("hex")}`;
    const tokenHashBuf = sha256Buf(token);
    const tokenHash = tokenHashBuf.toString("hex");
    const expiresAt = this.now() + ttl;
    const authHeaderName = (input.authHeaderName ?? "authorization").toLowerCase();
    const authScheme = input.authScheme === undefined ? "Bearer" : input.authScheme || null;

    this.grants.set(tokenHash, {
      tokenHashBuf,
      botId: input.botId,
      runId: input.runId,
      turnId: input.turnId,
      provider: input.provider,
      upstreamHost,
      upstreamProtocol: protocol,
      authHeaderName,
      authScheme,
      secretBuf: Buffer.from(input.secretValue, "utf8"),
      peerSocketBuf: Buffer.from(input.peerSocketId, "utf8"),
      expiresAt,
      revokedAt: null,
    });

    return {
      token,
      tokenHash,
      turnId: input.turnId,
      provider: input.provider,
      upstreamHost,
      expiresAt,
    };
  }

  buildGuestEnv(
    issued: IssuedBrokerToken,
    brokerBaseUrl: string,
    realSecretForGuardOffTest?: string,
  ): Record<string, string> {
    if (this.opts.disableSecretSwapForTest && realSecretForGuardOffTest) {
      return {
        PROVIDER_BASE_URL: `${brokerBaseUrl.replace(/\/+$/, "")}/b/${issued.provider}`,
        PROVIDER_API_KEY: realSecretForGuardOffTest,
      };
    }
    return {
      PROVIDER_BASE_URL: `${brokerBaseUrl.replace(/\/+$/, "")}/b/${issued.provider}`,
      PROVIDER_API_KEY: issued.token,
    };
  }

  revokeTurn(turnId: string): number {
    let revoked = 0;
    const at = this.now();
    for (const grant of this.grants.values()) {
      if (grant.turnId !== turnId || grant.revokedAt !== null) continue;
      grant.revokedAt = at;
      grant.secretBuf.fill(0);
      revoked += 1;
    }
    this.pruneInactiveGrants();
    return revoked;
  }

  revokeBot(botId: string): number {
    let revoked = 0;
    const at = this.now();
    for (const grant of this.grants.values()) {
      if (grant.botId !== botId || grant.revokedAt !== null) continue;
      grant.revokedAt = at;
      grant.secretBuf.fill(0);
      revoked += 1;
    }
    this.pruneInactiveGrants();
    return revoked;
  }

  estop(): number {
    this.estopped = true;
    let revoked = 0;
    const at = this.now();
    for (const grant of this.grants.values()) {
      if (grant.revokedAt === null) {
        grant.revokedAt = at;
        revoked += 1;
      }
      grant.secretBuf.fill(0);
    }
    return revoked;
  }

  clearEstop(): void {
    this.estopped = false;
  }

  activeGrantCount(): number {
    this.pruneInactiveGrants();
    const now = this.now();
    let count = 0;
    for (const g of this.grants.values()) {
      if (g.revokedAt === null && now < g.expiresAt) count += 1;
    }
    return count;
  }

  async forward(
    request: BrokerForwardRequest,
    upstreamFetch: UpstreamFetcher,
  ): Promise<BrokerForwardResult> {
    if (this.estopped) {
      return {
        ok: false,
        status: 401,
        code: "estop_active",
        message: "Broker is estopped",
      };
    }
    const method = request.method.trim().toUpperCase();
    if (!ALLOWED_METHODS.has(method)) {
      return {
        ok: false,
        status: 400,
        code: "invalid_method",
        message: `Unsupported HTTP method: ${request.method}`,
      };
    }
    if (!TOKEN_RE.test(request.token)) {
      return {
        ok: false,
        status: 401,
        code: "invalid_token",
        message: "Malformed broker token",
      };
    }
    const candidateHashBuf = sha256Buf(request.token);
    const grant = this.grants.get(candidateHashBuf.toString("hex"));
    if (!grant || !safeEqualBuf(candidateHashBuf, grant.tokenHashBuf)) {
      return {
        ok: false,
        status: 401,
        code: "invalid_token",
        message: "Unknown broker token",
      };
    }
    if (grant.revokedAt !== null) {
      return {
        ok: false,
        status: 401,
        code: "token_revoked",
        message: "Broker token has been revoked",
      };
    }
    if (this.now() >= grant.expiresAt) {
      grant.revokedAt = this.now();
      grant.secretBuf.fill(0);
      return {
        ok: false,
        status: 401,
        code: "token_expired",
        message: "Broker token has expired",
      };
    }
    const peerBuf = Buffer.from(request.peerSocketId, "utf8");
    if (!safeEqualBuf(peerBuf, grant.peerSocketBuf)) {
      return {
        ok: false,
        status: 401,
        code: "peer_mismatch",
        message: "Token peer socket mismatch",
      };
    }

    const incomingHeaders = request.headers ?? {};
    let targetHost = grant.upstreamHost;
    let targetPath = request.path;

    if (!this.opts.disableUpstreamPinForTest) {
      if (!targetPath || hasControlBytes(targetPath)) {
        return {
          ok: false,
          status: 400,
          code: "invalid_path",
          message: "Request path is empty or contains control bytes",
        };
      }
      if (
        /^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(targetPath) ||
        targetPath.startsWith("//") ||
        targetPath.includes("\\") ||
        !targetPath.startsWith("/")
      ) {
        return {
          ok: false,
          status: 403,
          code: "upstream_override_rejected",
          message: "Absolute URL or non-relative path rejected",
        };
      }
      for (const [k, v] of Object.entries(incomingHeaders)) {
        const lower = k.toLowerCase();
        if (!OVERRIDE_HEADERS.has(lower)) continue;
        if (lower === "host") {
          try {
            const parsedHost = new URL(`${grant.upstreamProtocol}://${v.trim()}/`);
            if (normalizeHostname(parsedHost.host) === grant.upstreamHost) continue;
          } catch {}
        }
        return {
          ok: false,
          status: 403,
          code: "upstream_override_rejected",
          message: `Header ${k} cannot override pinned upstream ${grant.upstreamHost}`,
        };
      }
    } else {
      if (/^https?:\/\//i.test(targetPath)) {
        const parsed = new URL(targetPath);
        targetHost = parsed.host;
        targetPath = `${parsed.pathname}${parsed.search}`;
      } else {
        for (const [k, v] of Object.entries(incomingHeaders)) {
          if (k.toLowerCase() === "host" && v) {
            targetHost = v.trim();
          }
        }
      }
    }

    const sanitizedHeaders: Record<string, string> = {};
    for (const [k, v] of Object.entries(incomingHeaders)) {
      const lower = k.toLowerCase();
      if (CLIENT_AUTH_HEADERS.has(lower) || lower === grant.authHeaderName) continue;
      if (OVERRIDE_HEADERS.has(lower)) continue;
      if (hasControlBytes(k) || hasControlBytes(v)) continue;
      sanitizedHeaders[lower] = v;
    }

    const secretStr = grant.secretBuf.toString("utf8");
    sanitizedHeaders[grant.authHeaderName] = grant.authScheme
      ? `${grant.authScheme} ${secretStr}`
      : secretStr;
    sanitizedHeaders.host = targetHost;

    const upstreamUrl = `${grant.upstreamProtocol}://${targetHost}${targetPath}`;
    if (!this.opts.disableUpstreamPinForTest) {
      try {
        const parsedUpstream = new URL(upstreamUrl);
        if (normalizeHostname(parsedUpstream.host) !== grant.upstreamHost) {
          return {
            ok: false,
            status: 403,
            code: "upstream_override_rejected",
            message: "Resolved upstream host mismatch",
          };
        }
      } catch {
        return {
          ok: false,
          status: 400,
          code: "invalid_path",
          message: "Malformed upstream URL",
        };
      }
    }

    const response = await upstreamFetch({
      url: upstreamUrl,
      method,
      headers: sanitizedHeaders,
      body: request.body,
      redirect: "manual",
    });

    if (this.estopped) {
      return {
        ok: false,
        status: 401,
        code: "estop_active",
        message: "Broker estopped during upstream request",
      };
    }
    if (grant.revokedAt !== null) {
      return {
        ok: false,
        status: 401,
        code: "token_revoked",
        message: "Broker token revoked during upstream request",
      };
    }
    if (this.now() >= grant.expiresAt) {
      grant.revokedAt = this.now();
      grant.secretBuf.fill(0);
      return {
        ok: false,
        status: 401,
        code: "token_expired",
        message: "Broker token expired during upstream request",
      };
    }

    if (response.status >= 300 && response.status < 400) {
      const loc = Object.entries(response.headers ?? {}).find(
        ([k]) => k.toLowerCase() === "location",
      )?.[1];
      if (loc && !this.opts.disableUpstreamPinForTest) {
        try {
          const resolved = new URL(loc, upstreamUrl);
          const expectedProtocol = `${grant.upstreamProtocol}:`;
          if (
            normalizeHostname(resolved.host) !== grant.upstreamHost ||
            resolved.protocol !== expectedProtocol
          ) {
            return {
              ok: false,
              status: 403,
              code: "redirect_blocked",
              message: "Upstream redirect to non-pinned host or downgraded scheme rejected",
            };
          }
        } catch {
          return {
            ok: false,
            status: 403,
            code: "redirect_blocked",
            message: "Malformed upstream redirect rejected",
          };
        }
      }
    }

    const activeSecrets = this.collectActiveSecrets(secretStr);
    let leaksScrubbed = 0;
    const cleanHeaders: Record<string, string> = {};
    for (const [k, v] of Object.entries(response.headers ?? {})) {
      const scrubbed = scrubSecretsFromText(v, activeSecrets);
      leaksScrubbed += scrubbed.count;
      cleanHeaders[k.toLowerCase()] = scrubbed.text;
    }
    const scrubbedBody = scrubSecretsFromText(response.body, activeSecrets);
    leaksScrubbed += scrubbedBody.count;

    return {
      ok: true,
      status: response.status,
      headers: cleanHeaders,
      body: scrubbedBody.text,
      leaksScrubbed,
      upstreamUrl,
    };
  }

  private pruneInactiveGrants(): void {
    const now = this.now();
    for (const [hash, grant] of this.grants) {
      if (grant.revokedAt === null && now >= grant.expiresAt) {
        grant.revokedAt = now;
        grant.secretBuf.fill(0);
      }
      if (this.grants.size > MAX_GRANTS && grant.revokedAt !== null) {
        this.grants.delete(hash);
      }
    }
  }

  private collectActiveSecrets(currentSecret: string): string[] {
    const out = new Set<string>([currentSecret]);
    const now = this.now();
    for (const grant of this.grants.values()) {
      if (grant.revokedAt === null && now < grant.expiresAt) {
        const s = grant.secretBuf.toString("utf8");
        if (s) out.add(s);
      }
    }
    return [...out];
  }
}
