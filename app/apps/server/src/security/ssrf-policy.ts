import { lookup as dnsLookup, type LookupAddress, type LookupOptions } from "node:dns";
import { lookup as dnsLookupPromise } from "node:dns/promises";
import { isIP } from "node:net";
import {
  checkEgressIp,
  EgressIpError,
  ipv4IntToString,
  isBlockedIpv4Int,
  isBlockedIpv6Bytes,
  isLoopbackIpv4Int,
  isLoopbackIpv6Bytes,
  parseIpv4Aton,
  parseIpv6Bytes,
} from "@codeden/providers";
import { ServiceError } from "../services/errors";

export const DEFAULT_RESERVED_PORTS: ReadonlySet<number> = new Set([4310, 4317, 4327, 6768]);

const BLOCKED_EXACT_HOSTS: ReadonlySet<string> = new Set([
  "localhost",
  "localhost.localdomain",
  "ip6-localhost",
  "ip6-loopback",
  "metadata",
  "metadata.google.internal",
  "metadata.goog",
  "metadata.azure.com",
  "metadata.tencentyun.com",
  "metadata.aliyuncs.com",
  "instance-data",
  "instance-data.ec2.internal",
]);

const BLOCKED_HOST_SUFFIXES: readonly string[] = [
  ".localhost",
  ".local",
  ".internal",
  ".arpa",
  ".home.arpa",
  ".ts.net",
];

export class SsrfBlockedError extends ServiceError {
  readonly reason: string;

  constructor(reason: string, message = `Destination blocked by SSRF policy (${reason})`) {
    super(403, "destination_blocked", message);
    this.name = "SsrfBlockedError";
    this.reason = reason;
  }
}

export interface ResolvedDestinationAddress {
  readonly address: string;
  readonly family: 4 | 6;
}

export type DnsResolveAll = (hostname: string) => Promise<readonly ResolvedDestinationAddress[]>;

export interface SsrfPolicyOptions {
  readonly reservedPorts?: ReadonlySet<number> | readonly number[];
  readonly resolveAll?: DnsResolveAll;
  readonly allowLoopbackNonReserved?: boolean;
  readonly allowedOrigins?: ReadonlySet<string> | readonly string[];
}

export interface ValidatedDestination {
  readonly url: URL;
  readonly hostname: string;
  readonly port: number;
  readonly addresses: readonly ResolvedDestinationAddress[];
}

function trimAsciiWhitespace(raw: string): string {
  return raw.replace(/^[ \t\n\r\f]+|[ \t\n\r\f]+$/g, "");
}

export function inetAtonIPv4(rawHost: string): number | null {
  return parseIpv4Aton(trimAsciiWhitespace(rawHost));
}

export { ipv4IntToString };

export function isBlockedIPv4Int(ip: number): boolean {
  return isBlockedIpv4Int(ip);
}

export function parseIPv6Bytes(raw: string): Uint8Array | null {
  return parseIpv6Bytes(trimAsciiWhitespace(raw));
}

export function isBlockedIPv6Bytes(bytes: Uint8Array): boolean {
  return isBlockedIpv6Bytes(bytes);
}

const LOOPBACK_EXACT_HOSTS: ReadonlySet<string> = new Set([
  "localhost",
  "localhost.localdomain",
  "ip6-localhost",
  "ip6-loopback",
]);

function isLoopbackIPv4Int(ip: number): boolean {
  return isLoopbackIpv4Int(ip);
}

function isLoopbackIPv6Bytes(bytes: Uint8Array): boolean {
  return isLoopbackIpv6Bytes(bytes);
}

function isTailscaleCgnatIpv4Int(ip: number): boolean {
  const u = ip >>> 0;
  const a = (u >>> 24) & 0xff;
  const b = (u >>> 16) & 0xff;
  return a === 100 && b >= 64 && b <= 127;
}

function isOriginAllowlisted(
  origin: string,
  allowedOrigins?: ReadonlySet<string> | readonly string[],
): boolean {
  if (!allowedOrigins) return false;
  const target = origin.toLowerCase();
  for (const item of allowedOrigins) {
    if (item.trim().toLowerCase() === target) return true;
  }
  return false;
}

export function assertIpAllowed(
  rawIp: string,
  allowLoopback = false,
  allowTailscaleCgnat = false,
): ResolvedDestinationAddress {
  const trimmed = trimAsciiWhitespace(rawIp);
  if (trimmed.includes("%")) {
    throw new SsrfBlockedError("scoped_ipv6");
  }
  const stripped =
    trimmed.startsWith("[") && trimmed.endsWith("]") ? trimmed.slice(1, -1) : trimmed;
  if (isIP(stripped) === 0) {
    throw new SsrfBlockedError("invalid_ip");
  }
  if (allowTailscaleCgnat && isIP(stripped) === 4) {
    const v4 = inetAtonIPv4(stripped);
    if (v4 !== null && isTailscaleCgnatIpv4Int(v4)) {
      return { address: ipv4IntToString(v4), family: 4 };
    }
  }
  try {
    const verdict = checkEgressIp(stripped, allowLoopback);
    return {
      address: verdict.family === 6 ? stripped : verdict.address,
      family: verdict.family,
    };
  } catch (err) {
    const reason = err instanceof EgressIpError ? err.code : "invalid_ip";
    throw new SsrfBlockedError(reason);
  }
}

function normalizeHostname(rawHostname: string): string {
  const lowered = trimAsciiWhitespace(rawHostname).toLowerCase();
  const unbracketed =
    lowered.startsWith("[") && lowered.endsWith("]") ? lowered.slice(1, -1) : lowered;
  return unbracketed.replace(/\.+$/, "");
}

function isMalformedNumericHost(host: string): boolean {
  const parts = host.split(".");
  return (
    parts.length >= 1 &&
    parts.length <= 4 &&
    parts.every((p) => /^(?:0[xX][0-9a-fA-F]+|[0-9]+)$/.test(p))
  );
}

function buildReservedPorts(extra?: ReadonlySet<number> | readonly number[]): Set<number> {
  const ports = new Set<number>(DEFAULT_RESERVED_PORTS);
  if (extra) {
    for (const p of extra) {
      if (Number.isInteger(p) && p >= 1 && p <= 65535) ports.add(p);
    }
  }
  return ports;
}

function extractRawAuthorityHost(rawUrl: string): string | null {
  const match = /^[a-zA-Z][a-zA-Z0-9+.-]*:\/\/([^/?#\\]*)/.exec(trimAsciiWhitespace(rawUrl));
  const authority = match?.[1];
  if (authority === undefined) return null;
  const atIdx = authority.lastIndexOf("@");
  const hostPort = atIdx >= 0 ? authority.slice(atIdx + 1) : authority;
  if (hostPort.startsWith("[")) {
    const closeIdx = hostPort.indexOf("]");
    return closeIdx > 0 ? hostPort.slice(1, closeIdx) : null;
  }
  const colonIdx = hostPort.indexOf(":");
  return colonIdx >= 0 ? hostPort.slice(0, colonIdx) : hostPort;
}

function assertHostnamePolicy(
  rawHost: string,
  allowLoopback = false,
  allowTailscaleOrigin = false,
): ResolvedDestinationAddress | null {
  if (rawHost.includes("%")) {
    throw new SsrfBlockedError(rawHost.includes(":") ? "scoped_ipv6" : "percent_encoded_hostname");
  }
  const host = normalizeHostname(rawHost);
  if (host.length === 0 || /[\s\0]/.test(host)) {
    throw new SsrfBlockedError("invalid_hostname");
  }
  if (BLOCKED_EXACT_HOSTS.has(host)) {
    if (allowLoopback && LOOPBACK_EXACT_HOSTS.has(host)) {
      return { address: "127.0.0.1", family: 4 };
    }
    throw new SsrfBlockedError("blocked_hostname");
  }
  for (const suffix of BLOCKED_HOST_SUFFIXES) {
    if (host.endsWith(suffix)) {
      if (allowLoopback && suffix === ".localhost") {
        return { address: "127.0.0.1", family: 4 };
      }
      if (allowTailscaleOrigin && suffix === ".ts.net") {
        continue;
      }
      throw new SsrfBlockedError("blocked_hostname_suffix");
    }
  }
  if (host.includes(":")) {
    const v6 = parseIPv6Bytes(host);
    if (v6 === null || (isBlockedIPv6Bytes(v6) && !(allowLoopback && isLoopbackIPv6Bytes(v6)))) {
      throw new SsrfBlockedError("private_ipv6");
    }
    return { address: host, family: 6 };
  }
  const v4 = inetAtonIPv4(host);
  if (v4 !== null) {
    const allowedTailscaleIp = allowTailscaleOrigin && isTailscaleCgnatIpv4Int(v4);
    if (isBlockedIPv4Int(v4) && !(allowLoopback && isLoopbackIPv4Int(v4)) && !allowedTailscaleIp) {
      throw new SsrfBlockedError("private_ipv4");
    }
    return { address: ipv4IntToString(v4), family: 4 };
  }
  if (isMalformedNumericHost(host)) {
    throw new SsrfBlockedError("malformed_numeric_ip");
  }
  return null;
}

async function defaultResolveAll(hostname: string): Promise<readonly ResolvedDestinationAddress[]> {
  const records = await dnsLookupPromise(hostname, { all: true, verbatim: true });
  return records.map((r) => ({
    address: r.address,
    family: r.family === 6 ? 6 : 4,
  }));
}

export async function resolveSafeDestinationAddresses(
  rawHostname: string,
  opts: SsrfPolicyOptions & { readonly allowTailscaleOrigin?: boolean } = {},
): Promise<readonly ResolvedDestinationAddress[]> {
  const allowLoopback = opts.allowLoopbackNonReserved === true;
  const allowTailscale = opts.allowTailscaleOrigin === true;
  const literal = assertHostnamePolicy(rawHostname, allowLoopback, allowTailscale);
  if (literal !== null) return [literal];
  const host = normalizeHostname(rawHostname);
  const resolver = opts.resolveAll ?? defaultResolveAll;
  let records: readonly ResolvedDestinationAddress[];
  try {
    records = await resolver(host);
  } catch (error) {
    if (error instanceof SsrfBlockedError) throw error;
    throw new SsrfBlockedError("dns_lookup_failed");
  }
  if (records.length === 0) {
    throw new SsrfBlockedError("dns_empty");
  }
  const verified: ResolvedDestinationAddress[] = [];
  for (const record of records) {
    verified.push(assertIpAllowed(record.address, allowLoopback, allowTailscale));
  }
  return verified;
}

export function assertLexicalDestinationAllowed(
  rawUrl: string,
  opts: SsrfPolicyOptions = {},
): { readonly url: URL; readonly hostname: string; readonly port: number } {
  const trimmed = trimAsciiWhitespace(rawUrl);
  if (trimmed.length === 0 || /[\0\r\n\uFEFF]/.test(trimmed)) {
    throw new SsrfBlockedError("invalid_url");
  }
  const schemeMatch = /^([a-zA-Z][a-zA-Z0-9+.-]*):/.exec(trimmed);
  if (schemeMatch) {
    const scheme = schemeMatch[1]?.toLowerCase();
    if (scheme !== "http" && scheme !== "https") {
      throw new SsrfBlockedError("unsupported_protocol");
    }
  }
  const allowLoopback = opts.allowLoopbackNonReserved === true;
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw new SsrfBlockedError("invalid_url");
  }
  const allowTailscaleOrigin = isOriginAllowlisted(parsed.origin, opts.allowedOrigins);
  const rawHost = extractRawAuthorityHost(trimmed);
  if (rawHost !== null) {
    assertHostnamePolicy(rawHost, allowLoopback, allowTailscaleOrigin);
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw new SsrfBlockedError("unsupported_protocol");
  }
  if (parsed.username !== "" || parsed.password !== "") {
    throw new SsrfBlockedError("embedded_credentials");
  }
  const port = parsed.port ? Number(parsed.port) : parsed.protocol === "https:" ? 443 : 80;
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    throw new SsrfBlockedError("invalid_port");
  }
  const reservedPorts = buildReservedPorts(opts.reservedPorts);
  if (reservedPorts.has(port)) {
    throw new SsrfBlockedError("reserved_port");
  }
  assertHostnamePolicy(parsed.hostname, allowLoopback, allowTailscaleOrigin);
  const hostname = normalizeHostname(parsed.hostname);
  return { url: parsed, hostname, port };
}

export async function assertDestinationAllowed(
  rawUrl: string,
  opts: SsrfPolicyOptions = {},
): Promise<ValidatedDestination> {
  const { url: parsed, hostname, port } = assertLexicalDestinationAllowed(rawUrl, opts);
  const allowTailscaleOrigin = isOriginAllowlisted(parsed.origin, opts.allowedOrigins);
  const addresses = await resolveSafeDestinationAddresses(parsed.hostname, {
    ...opts,
    allowTailscaleOrigin,
  });
  return { url: parsed, hostname, port, addresses };
}

type NodeLookupCallback = (
  err: NodeJS.ErrnoException | null,
  address: string | LookupAddress[],
  family?: number,
) => void;

export type SafeLookupFn = (
  hostname: string,
  optionsOrCb: LookupOptions | number | NodeLookupCallback,
  maybeCb?: NodeLookupCallback,
) => void;

export interface SafeEgressGuard {
  readonly pinnedHosts: ReadonlyMap<string, readonly ResolvedDestinationAddress[]>;
  readonly lookup: SafeLookupFn;
  readonly assertUrlAllowed: (rawUrl: string, baseUrl?: URL) => Promise<ValidatedDestination>;
}

export function resolveDestinationCandidate(rawUrl: string, baseUrl?: URL): string {
  const trimmed = trimAsciiWhitespace(rawUrl);
  if (trimmed.length === 0 || /[\0\r\n\uFEFF]/.test(trimmed)) {
    throw new SsrfBlockedError("invalid_url");
  }
  if (!baseUrl || /^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(trimmed)) {
    return trimmed;
  }
  try {
    return new URL(trimmed, baseUrl).toString();
  } catch {
    throw new SsrfBlockedError("invalid_url");
  }
}

export function createSafeLookup(opts: SsrfPolicyOptions = {}): SafeLookupFn {
  return (
    hostname: string,
    optionsOrCb: LookupOptions | number | NodeLookupCallback,
    maybeCb?: NodeLookupCallback,
  ): void => {
    const cb = typeof optionsOrCb === "function" ? optionsOrCb : maybeCb;
    if (!cb) return;
    const options: LookupOptions =
      typeof optionsOrCb === "number"
        ? { family: optionsOrCb }
        : typeof optionsOrCb === "object" && optionsOrCb !== null
          ? optionsOrCb
          : {};
    void resolveSafeDestinationAddresses(hostname, opts).then(
      (addresses) => {
        const filtered =
          options.family === 4 || options.family === 6
            ? addresses.filter((a) => a.family === options.family)
            : addresses;
        if (filtered.length === 0) {
          cb(new SsrfBlockedError("dns_family_empty") as unknown as NodeJS.ErrnoException, "");
          return;
        }
        if (options.all) {
          cb(
            null,
            filtered.map((a) => ({ address: a.address, family: a.family })),
          );
          return;
        }
        const first = filtered[0];
        if (!first) {
          cb(new SsrfBlockedError("dns_family_empty") as unknown as NodeJS.ErrnoException, "");
          return;
        }
        cb(null, first.address, first.family);
      },
      (err: unknown) => {
        const blocked =
          err instanceof SsrfBlockedError ? err : new SsrfBlockedError("dns_lookup_failed");
        cb(blocked as unknown as NodeJS.ErrnoException, "");
      },
    );
  };
}

export function createSafeEgressGuard(
  destinations: readonly ValidatedDestination[],
  opts: SsrfPolicyOptions = {},
): SafeEgressGuard {
  const pinnedHosts = new Map<string, readonly ResolvedDestinationAddress[]>();
  const recordValidated = (dest: ValidatedDestination): void => {
    const host = normalizeHostname(dest.hostname);
    assertHostnamePolicy(host);
    if (dest.addresses.length === 0) {
      throw new SsrfBlockedError("dns_empty");
    }
    const verified = dest.addresses.map((addr) => assertIpAllowed(addr.address));
    pinnedHosts.set(host, verified);
  };
  for (const dest of destinations) {
    recordValidated(dest);
  }
  const pinnedResolveAll: DnsResolveAll = async (hostname) => {
    const host = normalizeHostname(hostname);
    const pinned = pinnedHosts.get(host);
    if (pinned) return pinned;
    const baseResolver = opts.resolveAll ?? defaultResolveAll;
    return baseResolver(host);
  };
  const lookup = createSafeLookup({
    ...opts,
    resolveAll: pinnedResolveAll,
  });
  const assertUrlAllowed = async (rawUrl: string, baseUrl?: URL): Promise<ValidatedDestination> => {
    const candidate = resolveDestinationCandidate(rawUrl, baseUrl);
    const validated = await assertDestinationAllowed(candidate, opts);
    recordValidated(validated);
    return validated;
  };
  return {
    pinnedHosts,
    lookup,
    assertUrlAllowed,
  };
}

export const SYSTEM_DNS_LOOKUP = dnsLookup;
