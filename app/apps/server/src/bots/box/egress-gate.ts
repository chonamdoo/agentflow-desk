import { isIP } from "node:net";

export const SOLVER_BLOCKED_DOMAINS = [
  "2captcha.com",
  "rucaptcha.com",
  "anti-captcha.com",
  "anticaptcha.net",
  "capsolver.com",
  "capmonster.cloud",
  "deathbycaptcha.com",
  "dbcapi.me",
  "endcaptcha.com",
  "azcaptcha.com",
  "imagetyperz.com",
  "bypasscaptcha.com",
  "bestcaptchasolver.com",
  "nopecha.com",
  "nextcaptcha.com",
  "yescaptcha.com",
  "solvecaptcha.com",
  "anycaptcha.com",
  "humancoder.com",
] as const;

const METADATA_HOSTS = new Set([
  "metadata.google.internal",
  "metadata.goog",
  "metadata",
  "instance-data",
  "metadata.azure.com",
  "metadata.packet.net",
  "localhost",
  "localhost.localdomain",
  "ip6-localhost",
  "ip6-loopback",
]);

const INTERNAL_TEST_GUARD_OFF = Symbol("egress_test_guard_off");

export type EgressDenyCode =
  | "invalid_url"
  | "unsupported_scheme"
  | "embedded_credentials"
  | "solver_domain_blocked"
  | "metadata_host_blocked"
  | "private_network_blocked"
  | "origin_not_allowed"
  | "dns_resolution_failed"
  | "redirect_limit_exceeded";

export type EgressDecision =
  | {
      allowed: true;
      canonicalOrigin: string;
      hostname: string;
      pinnedAddresses: string[];
    }
  | {
      allowed: false;
      code: EgressDenyCode;
      reason: string;
    };

export type DnsResolver = (hostname: string) => Promise<string[]>;

export interface EgressCheckOptions {
  allowedOrigins?: ReadonlySet<string> | readonly string[];
  allowHttp?: boolean;
  maxRedirects?: number;
}

interface InternalEgressCheckOptions extends EgressCheckOptions {
  [INTERNAL_TEST_GUARD_OFF]?: boolean;
}

function assertVitestOnly(): void {
  if (process.env.VITEST !== "true") {
    throw new Error("EgressGate test guard override is forbidden outside VITEST");
  }
}

function hasControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const c = value.charCodeAt(i);
    if (c <= 0x1f || c === 0x7f) return true;
  }
  return false;
}

function stripIpv6Zone(ip: string): string {
  const idx = ip.indexOf("%");
  return idx >= 0 ? ip.slice(0, idx) : ip;
}

function parseIpv4ToUint32(ip: string): number | null {
  const parts = ip.split(".");
  if (parts.length !== 4) return null;
  let value = 0;
  for (const part of parts) {
    if (!/^(?:0|[1-9][0-9]{0,2})$/.test(part)) return null;
    const n = Number(part);
    if (n < 0 || n > 255) return null;
    value = (value * 256 + n) >>> 0;
  }
  return value;
}

function isPrivateIpv4Uint32(ip: number): boolean {
  const a = (ip >>> 24) & 0xff;
  const b = (ip >>> 16) & 0xff;
  const c = (ip >>> 8) & 0xff;
  if (a === 0) return true;
  if (a === 10) return true;
  if (a === 100 && b >= 64 && b <= 127) return true;
  if (a === 127) return true;
  if (a === 169 && b === 254) return true;
  if (a === 172 && b >= 16 && b <= 31) return true;
  if (a === 192 && b === 0 && c === 0) return true;
  if (a === 192 && b === 0 && c === 2) return true;
  if (a === 192 && b === 88 && c === 99) return true;
  if (a === 192 && b === 168) return true;
  if (a === 198 && (b === 18 || b === 19)) return true;
  if (a === 198 && b === 51 && c === 100) return true;
  if (a === 203 && b === 0 && c === 113) return true;
  if (a >= 224) return true;
  return false;
}

function expandIpv6ToWords(raw: string): number[] | null {
  let addr = stripIpv6Zone(raw).toLowerCase();
  if (addr.startsWith("[") && addr.endsWith("]")) {
    addr = addr.slice(1, -1);
  }
  const lastColon = addr.lastIndexOf(":");
  if (lastColon >= 0 && addr.slice(lastColon + 1).includes(".")) {
    const v4 = parseIpv4ToUint32(addr.slice(lastColon + 1));
    if (v4 === null) return null;
    const hi = ((v4 >>> 16) & 0xffff).toString(16);
    const lo = (v4 & 0xffff).toString(16);
    addr = `${addr.slice(0, lastColon)}:${hi}:${lo}`;
  }
  const halves = addr.split("::");
  if (halves.length > 2) return null;
  const left = halves[0] ? halves[0].split(":") : [];
  const right = halves.length === 2 && halves[1] ? halves[1].split(":") : [];
  const missing = 8 - (left.length + right.length);
  if (halves.length === 1 && missing !== 0) return null;
  if (halves.length === 2 && missing < 1) return null;
  const groups = [...left, ...Array<string>(Math.max(0, missing)).fill("0"), ...right];
  if (groups.length !== 8) return null;
  const words: number[] = [];
  for (const g of groups) {
    if (!/^[0-9a-f]{1,4}$/.test(g)) return null;
    words.push(Number.parseInt(g, 16));
  }
  return words;
}

export function isPrivateOrReservedIp(rawIp: string): boolean {
  const cleaned = stripIpv6Zone(rawIp.trim()).replace(/^\[|\]$/g, "");
  const kind = isIP(cleaned);
  if (kind === 4) {
    const v4 = parseIpv4ToUint32(cleaned);
    return v4 === null ? true : isPrivateIpv4Uint32(v4);
  }
  if (kind === 6) {
    const w = expandIpv6ToWords(cleaned);
    if (!w) return true;
    const w0 = w[0] ?? 0;
    const w1 = w[1] ?? 0;
    const w2 = w[2] ?? 0;
    const w3 = w[3] ?? 0;
    const w4 = w[4] ?? 0;
    const w5 = w[5] ?? 0;
    const w6 = w[6] ?? 0;
    const w7 = w[7] ?? 0;
    const allZero = (w0 | w1 | w2 | w3 | w4 | w5 | w6 | w7) === 0;
    if (allZero) return true;
    if ((w0 | w1 | w2 | w3 | w4 | w5 | w6) === 0 && w7 === 1) return true;
    if ((w0 & 0xfe00) === 0xfc00) return true;
    if ((w0 & 0xffc0) === 0xfe80) return true;
    if ((w0 & 0xffc0) === 0xfec0) return true;
    if ((w0 & 0xff00) === 0xff00) return true;
    if (w0 === 0x0100 && w1 === 0 && w2 === 0 && w3 === 0) return true;
    if (w0 === 0x2001 && w1 === 0x0db8) return true;
    if ((w0 | w1 | w2 | w3 | w4) === 0 && (w5 === 0xffff || w5 === 0x0000)) {
      const embedded = ((w6 << 16) | w7) >>> 0;
      return isPrivateIpv4Uint32(embedded);
    }
    if ((w0 | w1 | w2 | w3) === 0 && w4 === 0xffff && w5 === 0x0000) {
      const embedded = ((w6 << 16) | w7) >>> 0;
      return isPrivateIpv4Uint32(embedded);
    }
    if (w0 === 0x0064 && w1 === 0xff9b && (w2 === 0 || w2 === 1)) {
      const embedded = ((w6 << 16) | w7) >>> 0;
      return isPrivateIpv4Uint32(embedded);
    }
    if (w0 === 0x2002) {
      const embedded = ((w1 << 16) | w2) >>> 0;
      return isPrivateIpv4Uint32(embedded);
    }
    if (w0 === 0x2001 && w1 === 0x0000) {
      const clientV4 = (((w6 ^ 0xffff) << 16) | (w7 ^ 0xffff)) >>> 0;
      return isPrivateIpv4Uint32(clientV4);
    }
    return false;
  }
  return true;
}

export function normalizeHostname(raw: string): string {
  return raw.trim().toLowerCase().replace(/\.+$/, "");
}

export function isSolverBlockedHost(hostname: string): boolean {
  const host = normalizeHostname(hostname);
  for (const blocked of SOLVER_BLOCKED_DOMAINS) {
    if (host === blocked || host.endsWith(`.${blocked}`)) return true;
  }
  return false;
}

export function isMetadataOrLocalHostname(hostname: string): boolean {
  const host = normalizeHostname(hostname);
  if (!host) return true;
  if (METADATA_HOSTS.has(host)) return true;
  if (
    host.endsWith(".localhost") ||
    host.endsWith(".local") ||
    host.endsWith(".internal") ||
    host.endsWith(".flycast") ||
    host.endsWith(".home.arpa")
  ) {
    return true;
  }
  return false;
}

function evaluateHostnameAndAddressesInternal(
  rawUrl: string,
  resolvedAddresses: readonly string[],
  opts: InternalEgressCheckOptions = {},
): EgressDecision {
  if (!rawUrl || hasControlChars(rawUrl)) {
    return {
      allowed: false,
      code: "invalid_url",
      reason: "URL is empty or contains control bytes",
    };
  }
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return { allowed: false, code: "invalid_url", reason: "Malformed URL" };
  }
  const allowHttp = opts.allowHttp ?? true;
  if (parsed.protocol !== "https:" && (!allowHttp || parsed.protocol !== "http:")) {
    return {
      allowed: false,
      code: "unsupported_scheme",
      reason: `Scheme ${parsed.protocol} is not allowed`,
    };
  }
  if (parsed.username || parsed.password) {
    return {
      allowed: false,
      code: "embedded_credentials",
      reason: "Embedded URL credentials are forbidden",
    };
  }
  const hostname = normalizeHostname(parsed.hostname);
  const canonicalOrigin = parsed.origin.toLowerCase();

  if (opts[INTERNAL_TEST_GUARD_OFF] === true) {
    return {
      allowed: true,
      canonicalOrigin,
      hostname,
      pinnedAddresses: [...resolvedAddresses],
    };
  }

  if (isSolverBlockedHost(hostname)) {
    return {
      allowed: false,
      code: "solver_domain_blocked",
      reason: `CAPTCHA/anti-bot solver domain blocked: ${hostname}`,
    };
  }
  if (isMetadataOrLocalHostname(hostname)) {
    return {
      allowed: false,
      code: "metadata_host_blocked",
      reason: `Local or metadata host blocked: ${hostname}`,
    };
  }

  const unbracketed = hostname.replace(/^\[|\]$/g, "");
  if (isIP(unbracketed) !== 0) {
    if (isPrivateOrReservedIp(unbracketed)) {
      return {
        allowed: false,
        code: "private_network_blocked",
        reason: `Private or reserved IP blocked: ${unbracketed}`,
      };
    }
    if (!matchesAllowedOrigins(canonicalOrigin, opts.allowedOrigins)) {
      return {
        allowed: false,
        code: "origin_not_allowed",
        reason: `Origin ${canonicalOrigin} not in allowlist`,
      };
    }
    return { allowed: true, canonicalOrigin, hostname, pinnedAddresses: [unbracketed] };
  }

  if (resolvedAddresses.length === 0) {
    return {
      allowed: false,
      code: "dns_resolution_failed",
      reason: `No DNS addresses resolved for ${hostname}`,
    };
  }
  const pinned: string[] = [];
  for (const addr of resolvedAddresses) {
    const cleaned = stripIpv6Zone(addr.trim()).replace(/^\[|\]$/g, "");
    if (isIP(cleaned) === 0 || isPrivateOrReservedIp(cleaned)) {
      return {
        allowed: false,
        code: "private_network_blocked",
        reason: `Resolved address ${addr} for ${hostname} is private or invalid`,
      };
    }
    pinned.push(cleaned);
  }
  if (!matchesAllowedOrigins(canonicalOrigin, opts.allowedOrigins)) {
    return {
      allowed: false,
      code: "origin_not_allowed",
      reason: `Origin ${canonicalOrigin} not in allowlist`,
    };
  }
  return { allowed: true, canonicalOrigin, hostname, pinnedAddresses: pinned };
}

export function evaluateHostnameAndAddresses(
  rawUrl: string,
  resolvedAddresses: readonly string[],
  opts: EgressCheckOptions = {},
): EgressDecision {
  return evaluateHostnameAndAddressesInternal(rawUrl, resolvedAddresses, opts);
}

function matchesAllowedOrigins(
  origin: string,
  allowedOrigins?: ReadonlySet<string> | readonly string[],
): boolean {
  if (!allowedOrigins) return true;
  if (Array.isArray(allowedOrigins)) {
    for (const item of allowedOrigins) {
      if (item.toLowerCase() === origin) return true;
    }
    return false;
  }
  for (const item of allowedOrigins as ReadonlySet<string>) {
    if (item.toLowerCase() === origin) return true;
  }
  return false;
}

export class EgressGate {
  constructor(private readonly resolver: DnsResolver) {}

  async checkUrl(rawUrl: string, opts: EgressCheckOptions = {}): Promise<EgressDecision> {
    return this.checkUrlInternal(rawUrl, opts);
  }

  async checkRedirectChain(
    urls: readonly string[],
    opts: EgressCheckOptions = {},
  ): Promise<EgressDecision> {
    const maxRedirects = opts.maxRedirects ?? 5;
    if (urls.length === 0) {
      return { allowed: false, code: "invalid_url", reason: "Empty redirect chain" };
    }
    if (urls.length - 1 > maxRedirects) {
      return {
        allowed: false,
        code: "redirect_limit_exceeded",
        reason: `Redirect count ${urls.length - 1} exceeds limit ${maxRedirects}`,
      };
    }
    let last: EgressDecision = { allowed: false, code: "invalid_url", reason: "Empty chain" };
    for (const url of urls) {
      last = await this.checkUrl(url, opts);
      if (!last.allowed) return last;
    }
    return last;
  }

  private async checkUrlInternal(
    rawUrl: string,
    opts: InternalEgressCheckOptions,
  ): Promise<EgressDecision> {
    if (!rawUrl || hasControlChars(rawUrl)) {
      return { allowed: false, code: "invalid_url", reason: "Invalid URL" };
    }
    let parsed: URL;
    try {
      parsed = new URL(rawUrl);
    } catch {
      return { allowed: false, code: "invalid_url", reason: "Malformed URL" };
    }
    const hostname = normalizeHostname(parsed.hostname);
    const unbracketed = hostname.replace(/^\[|\]$/g, "");
    if (isIP(unbracketed) !== 0) {
      return evaluateHostnameAndAddressesInternal(rawUrl, [unbracketed], opts);
    }
    if (opts[INTERNAL_TEST_GUARD_OFF] !== true) {
      if (isSolverBlockedHost(hostname)) {
        return {
          allowed: false,
          code: "solver_domain_blocked",
          reason: `CAPTCHA/anti-bot solver domain blocked: ${hostname}`,
        };
      }
      if (isMetadataOrLocalHostname(hostname)) {
        return {
          allowed: false,
          code: "metadata_host_blocked",
          reason: `Local or metadata host blocked: ${hostname}`,
        };
      }
    }
    let addresses: string[];
    try {
      addresses = await this.resolver(hostname);
    } catch {
      return {
        allowed: false,
        code: "dns_resolution_failed",
        reason: `DNS lookup failed for ${hostname}`,
      };
    }
    return evaluateHostnameAndAddressesInternal(rawUrl, addresses, opts);
  }
}

export async function checkEgressUrlGuardOffForTest(
  gate: EgressGate,
  rawUrl: string,
  opts: EgressCheckOptions = {},
): Promise<EgressDecision> {
  assertVitestOnly();
  const internalGate = gate as unknown as {
    checkUrlInternal: (u: string, o: InternalEgressCheckOptions) => Promise<EgressDecision>;
  };
  return internalGate.checkUrlInternal(rawUrl, { ...opts, [INTERNAL_TEST_GUARD_OFF]: true });
}
