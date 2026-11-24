import { lookup as dnsLookup, type LookupAddress, type LookupOptions } from "node:dns";
import { lookup as dnsLookupPromise } from "node:dns/promises";
import { isIP } from "node:net";
import { ServiceError } from "../services/errors";

export const DEFAULT_RESERVED_PORTS: ReadonlySet<number> = new Set([4310, 6768]);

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
}

export interface ValidatedDestination {
  readonly url: URL;
  readonly hostname: string;
  readonly port: number;
  readonly addresses: readonly ResolvedDestinationAddress[];
}

function parseIpv4Part(part: string): number | null {
  if (part.length === 0) return null;
  if (/^0[xX][0-9a-fA-F]+$/.test(part)) {
    const val = Number.parseInt(part.slice(2), 16);
    return Number.isSafeInteger(val) && val >= 0 ? val : null;
  }
  if (/^0[0-7]+$/.test(part)) {
    const val = Number.parseInt(part, 8);
    return Number.isSafeInteger(val) && val >= 0 ? val : null;
  }
  if (/^(?:0|[1-9][0-9]*)$/.test(part)) {
    const val = Number.parseInt(part, 10);
    return Number.isSafeInteger(val) && val >= 0 ? val : null;
  }
  return null;
}

export function inetAtonIPv4(rawHost: string): number | null {
  const host = rawHost.trim();
  if (host.length === 0 || host.includes(":")) return null;
  const parts = host.split(".");
  if (parts.length < 1 || parts.length > 4) return null;
  const nums: number[] = [];
  for (const part of parts) {
    const parsed = parseIpv4Part(part);
    if (parsed === null) return null;
    nums.push(parsed);
  }
  if (nums.length === 1) {
    const [n0] = nums;
    if (n0 === undefined) return null;
    return n0 <= 0xffffffff ? n0 >>> 0 : null;
  }
  if (nums.length === 2) {
    const [a, b] = nums as [number, number];
    if (a > 0xff || b > 0xffffff) return null;
    return ((a << 24) | b) >>> 0;
  }
  if (nums.length === 3) {
    const [a, b, c] = nums as [number, number, number];
    if (a > 0xff || b > 0xff || c > 0xffff) return null;
    return ((a << 24) | (b << 16) | c) >>> 0;
  }
  const [a, b, c, d] = nums as [number, number, number, number];
  if (a > 0xff || b > 0xff || c > 0xff || d > 0xff) return null;
  return ((a << 24) | (b << 16) | (c << 8) | d) >>> 0;
}

export function ipv4IntToString(value: number): string {
  return `${(value >>> 24) & 0xff}.${(value >>> 16) & 0xff}.${(value >>> 8) & 0xff}.${value & 0xff}`;
}

export function isBlockedIPv4Int(ip: number): boolean {
  const u = ip >>> 0;
  const a = (u >>> 24) & 0xff;
  const b = (u >>> 16) & 0xff;
  const c = (u >>> 8) & 0xff;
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

export function parseIPv6Bytes(raw: string): Uint8Array | null {
  const trimmed = raw.trim();
  if (trimmed.length === 0 || trimmed.includes("%")) return null;
  const stripped =
    trimmed.startsWith("[") && trimmed.endsWith("]") ? trimmed.slice(1, -1) : trimmed;
  if (!stripped.includes(":")) return null;
  const doubleColonParts = stripped.split("::");
  if (doubleColonParts.length > 2) return null;

  const parseSegmentList = (segment: string, allowTrailingIpv4: boolean): number[] | null => {
    if (segment === "") return [];
    const tokens = segment.split(":");
    const words: number[] = [];
    for (let i = 0; i < tokens.length; i += 1) {
      const token = tokens[i];
      if (token === undefined) return null;
      if (allowTrailingIpv4 && i === tokens.length - 1 && token.includes(".")) {
        const ipv4 = inetAtonIPv4(token);
        if (ipv4 === null) return null;
        words.push((ipv4 >>> 16) & 0xffff, ipv4 & 0xffff);
        continue;
      }
      if (!/^[0-9a-fA-F]{1,4}$/.test(token)) return null;
      words.push(Number.parseInt(token, 16));
    }
    return words;
  };

  let words: number[];
  if (doubleColonParts.length === 1) {
    const parsed = parseSegmentList(doubleColonParts[0] ?? "", true);
    if (parsed?.length !== 8) return null;
    words = parsed;
  } else {
    const left = parseSegmentList(doubleColonParts[0] ?? "", false);
    const right = parseSegmentList(doubleColonParts[1] ?? "", true);
    if (!left || !right) return null;
    const missing = 8 - (left.length + right.length);
    if (missing < 1) return null;
    words = [...left, ...new Array<number>(missing).fill(0), ...right];
  }

  const out = new Uint8Array(16);
  for (let i = 0; i < 8; i += 1) {
    const w = words[i] ?? 0;
    out[i * 2] = (w >>> 8) & 0xff;
    out[i * 2 + 1] = w & 0xff;
  }
  return out;
}

function readU32(bytes: Uint8Array, offset: number): number {
  const b0 = bytes[offset] ?? 0;
  const b1 = bytes[offset + 1] ?? 0;
  const b2 = bytes[offset + 2] ?? 0;
  const b3 = bytes[offset + 3] ?? 0;
  return ((b0 << 24) | (b1 << 16) | (b2 << 8) | b3) >>> 0;
}

function bytesPrefixZero(bytes: Uint8Array, count: number): boolean {
  for (let i = 0; i < count; i += 1) {
    if (bytes[i] !== 0) return false;
  }
  return true;
}

export function isBlockedIPv6Bytes(bytes: Uint8Array): boolean {
  if (bytes.length !== 16) return true;
  const b0 = bytes[0] ?? 0;
  const b1 = bytes[1] ?? 0;

  if (bytesPrefixZero(bytes, 16)) return true;
  if (bytesPrefixZero(bytes, 15) && bytes[15] === 1) return true;
  if (bytesPrefixZero(bytes, 12)) return true;
  if (bytesPrefixZero(bytes, 10) && bytes[10] === 0xff && bytes[11] === 0xff) {
    return isBlockedIPv4Int(readU32(bytes, 12));
  }
  if (
    bytesPrefixZero(bytes, 8) &&
    bytes[8] === 0xff &&
    bytes[9] === 0xff &&
    bytes[10] === 0 &&
    bytes[11] === 0
  ) {
    return isBlockedIPv4Int(readU32(bytes, 12));
  }
  if (b0 === 0x00 && b1 === 0x64 && bytes[2] === 0xff && bytes[3] === 0x9b) {
    return true;
  }
  const b2 = bytes[2] ?? 0;
  const b3 = bytes[3] ?? 0;
  if (b0 === 0x01 && b1 === 0x00 && bytes.slice(2, 8).every((v) => v === 0)) return true;
  if (b0 === 0x20 && b1 === 0x01 && b2 === 0x0d && b3 === 0xb8) return true;
  if (b0 === 0x20 && b1 === 0x01 && b2 === 0x00 && b3 === 0x00) return true;
  if (
    b0 === 0x20 &&
    b1 === 0x01 &&
    b2 === 0x00 &&
    b3 === 0x02 &&
    bytes[4] === 0x00 &&
    bytes[5] === 0x00
  ) {
    return true;
  }
  if (b0 === 0x20 && b1 === 0x01 && b2 === 0x00 && (b3 & 0xf0) === 0x10) return true;
  if (b0 === 0x20 && b1 === 0x01 && b2 === 0x00 && (b3 & 0xf0) === 0x20) return true;
  if (b0 === 0x20 && b1 === 0x02) return true;
  if (b0 === 0x3f && b1 === 0xff && (b2 & 0xf0) === 0x00) return true;
  if (b0 === 0x5f && b1 === 0x00) return true;
  if ((b0 & 0xfe) === 0xfc) return true;
  if (b0 === 0xfe && (b1 & 0xc0) === 0x80) return true;
  if (b0 === 0xfe && (b1 & 0xc0) === 0xc0) return true;
  if (b0 === 0xff) return true;
  return false;
}

const LOOPBACK_EXACT_HOSTS: ReadonlySet<string> = new Set([
  "localhost",
  "localhost.localdomain",
  "ip6-localhost",
  "ip6-loopback",
]);

function isLoopbackIPv4Int(ip: number): boolean {
  return ((ip >>> 24) & 0xff) === 127;
}

function isLoopbackIPv6Bytes(bytes: Uint8Array): boolean {
  if (bytes.length !== 16) return false;
  if (bytesPrefixZero(bytes, 15) && bytes[15] === 1) return true;
  if (bytesPrefixZero(bytes, 10) && bytes[10] === 0xff && bytes[11] === 0xff) {
    return isLoopbackIPv4Int(readU32(bytes, 12));
  }
  return false;
}

export function assertIpAllowed(rawIp: string, allowLoopback = false): ResolvedDestinationAddress {
  const trimmed = rawIp.trim();
  if (trimmed.includes("%")) {
    throw new SsrfBlockedError("scoped_ipv6");
  }
  const stripped =
    trimmed.startsWith("[") && trimmed.endsWith("]") ? trimmed.slice(1, -1) : trimmed;
  const family = isIP(stripped);
  if (family === 4) {
    const v4 = inetAtonIPv4(stripped);
    if (v4 === null || (isBlockedIPv4Int(v4) && !(allowLoopback && isLoopbackIPv4Int(v4)))) {
      throw new SsrfBlockedError("private_ipv4");
    }
    return { address: ipv4IntToString(v4), family: 4 };
  }
  if (family === 6) {
    const v6 = parseIPv6Bytes(stripped);
    if (v6 === null || (isBlockedIPv6Bytes(v6) && !(allowLoopback && isLoopbackIPv6Bytes(v6)))) {
      throw new SsrfBlockedError("private_ipv6");
    }
    return { address: stripped, family: 6 };
  }
  throw new SsrfBlockedError("invalid_ip");
}

function normalizeHostname(rawHostname: string): string {
  const lowered = rawHostname.trim().toLowerCase();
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
  const match = /^[a-zA-Z][a-zA-Z0-9+.-]*:\/\/([^/?#\\]*)/.exec(rawUrl.trim());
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
    if (isBlockedIPv4Int(v4) && !(allowLoopback && isLoopbackIPv4Int(v4))) {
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
  opts: SsrfPolicyOptions = {},
): Promise<readonly ResolvedDestinationAddress[]> {
  const allowLoopback = opts.allowLoopbackNonReserved === true;
  const literal = assertHostnamePolicy(rawHostname, allowLoopback);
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
    verified.push(assertIpAllowed(record.address, allowLoopback));
  }
  return verified;
}

export function assertLexicalDestinationAllowed(
  rawUrl: string,
  opts: SsrfPolicyOptions = {},
): { readonly url: URL; readonly hostname: string; readonly port: number } {
  const trimmed = rawUrl.trim();
  if (trimmed.length === 0 || /[\0\r\n]/.test(trimmed)) {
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
  const rawHost = extractRawAuthorityHost(trimmed);
  if (rawHost !== null) {
    assertHostnamePolicy(rawHost, allowLoopback);
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw new SsrfBlockedError("invalid_url");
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
  assertHostnamePolicy(parsed.hostname, allowLoopback);
  const hostname = normalizeHostname(parsed.hostname);
  return { url: parsed, hostname, port };
}

export async function assertDestinationAllowed(
  rawUrl: string,
  opts: SsrfPolicyOptions = {},
): Promise<ValidatedDestination> {
  const { url: parsed, hostname, port } = assertLexicalDestinationAllowed(rawUrl, opts);
  const addresses = await resolveSafeDestinationAddresses(parsed.hostname, opts);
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
  const trimmed = rawUrl.trim();
  if (trimmed.length === 0 || /[\0\r\n]/.test(trimmed)) {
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
