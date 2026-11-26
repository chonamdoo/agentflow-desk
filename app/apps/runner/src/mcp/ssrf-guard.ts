import { lookup as dnsLookupPromise } from "node:dns/promises";
import { isIP } from "node:net";
import {
  checkEgressIp,
  isBlockedIpv4Int,
  isBlockedIpv6Bytes,
  isLoopbackIpv4Int,
  isLoopbackIpv6Bytes,
  parseIpv4Aton,
  parseIpv6Bytes,
} from "@codeden/providers";

const RESERVED_DESK_PORTS = new Set([4310, 6768]);
const BLOCKED_EXACT_HOSTS = new Set([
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
const BLOCKED_SUFFIXES = [".localhost", ".local", ".internal", ".arpa", ".home.arpa", ".ts.net"];
const LOOPBACK_EXACT_HOSTS = new Set([
  "localhost",
  "localhost.localdomain",
  "ip6-localhost",
  "ip6-loopback",
]);

const TOKEN_LEAK_PATTERNS: readonly RegExp[] = [
  /\bsk-(?:ant-|proj-)?[A-Za-z0-9_-]{8,}\b/g,
  /\bgh[pousr]_[A-Za-z0-9]{10,}\b/g,
  /\bgithub_pat_[A-Za-z0-9_]{16,}\b/g,
  /\bxox[baprs]-[A-Za-z0-9-]{10,}\b/g,
  /\bAIza[0-9A-Za-z_-]{16,}\b/g,
  /\bAKIA[0-9A-Z]{16}\b/g,
  /\bBearer\s+[A-Za-z0-9._~+/=-]{8,}/gi,
];

export interface RunnerMcpTestFaults {
  readonly disableSsrfGuard?: boolean;
  readonly disableSecretRedaction?: boolean;
}

let activeRunnerMcpFaults: RunnerMcpTestFaults | undefined;

export function withRunnerMcpFaultsForTest<T>(
  faults: RunnerMcpTestFaults,
  fn: () => Promise<T>,
): Promise<T> {
  if (process.env.VITEST !== "true") {
    throw new Error("Runner MCP test faults are forbidden outside VITEST");
  }
  const prev = activeRunnerMcpFaults;
  activeRunnerMcpFaults = Object.freeze({ ...faults });
  return fn().finally(() => {
    activeRunnerMcpFaults = prev;
  });
}

class McpEndpointBlockedError extends Error {
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.name = "McpEndpointBlockedError";
    this.code = code;
  }
}

export interface DnsAddressRecord {
  readonly address: string;
  readonly family: 4 | 6;
}

export interface ValidateMcpEndpointOptions {
  readonly blockLoopback?: boolean;
  readonly resolveAll?: (hostname: string) => Promise<readonly DnsAddressRecord[]>;
}

function normalizeHost(rawHostname: string): string {
  const lowered = rawHostname.trim().toLowerCase();
  const unbracketed =
    lowered.startsWith("[") && lowered.endsWith("]") ? lowered.slice(1, -1) : lowered;
  return unbracketed.replace(/\.+$/, "");
}

function hasControlBytes(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) return true;
  }
  return false;
}

export async function validateMcpHttpEndpoint(
  rawUrl: string,
  opts: ValidateMcpEndpointOptions = {},
): Promise<URL> {
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    throw new McpEndpointBlockedError("invalid_url", `Not a valid URL: ${rawUrl}`);
  }

  if (activeRunnerMcpFaults?.disableSsrfGuard === true) {
    return parsed;
  }

  if (hasControlBytes(rawUrl)) {
    throw new McpEndpointBlockedError("invalid_url", "URL contains control characters");
  }

  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw new McpEndpointBlockedError(
      "scheme_not_allowed",
      `Unsupported MCP URL scheme: ${parsed.protocol}`,
    );
  }

  if (parsed.username !== "" || parsed.password !== "") {
    throw new McpEndpointBlockedError(
      "embedded_credentials",
      "Embedded URL credentials are forbidden",
    );
  }

  const host = normalizeHost(parsed.hostname);
  if (host.length === 0 || host.includes("%")) {
    throw new McpEndpointBlockedError("invalid_hostname", "URL hostname is invalid");
  }

  const defaultPort = parsed.protocol === "https:" ? 443 : 80;
  const port = parsed.port === "" ? defaultPort : Number(parsed.port);
  if (!Number.isInteger(port) || port < 1 || port > 65535 || RESERVED_DESK_PORTS.has(port)) {
    throw new McpEndpointBlockedError("reserved_port", "Destination port is blocked by policy");
  }

  const allowLoopback = opts.blockLoopback !== true;

  if (BLOCKED_EXACT_HOSTS.has(host)) {
    if (!(allowLoopback && LOOPBACK_EXACT_HOSTS.has(host))) {
      throw new McpEndpointBlockedError(
        "ssrf_blocked",
        `Destination host '${host}' blocked by SSRF policy`,
      );
    }
  }

  for (const suffix of BLOCKED_SUFFIXES) {
    if (host.endsWith(suffix)) {
      if (!(allowLoopback && suffix === ".localhost")) {
        throw new McpEndpointBlockedError(
          "ssrf_blocked",
          `Destination host '${host}' blocked by SSRF policy`,
        );
      }
    }
  }

  const v4 = !host.includes(":") ? parseIpv4Aton(host) : null;
  const v6 = host.includes(":") ? parseIpv6Bytes(host) : null;
  const isLiteralIp = v4 !== null || v6 !== null || isIP(host) !== 0;

  let isLoopbackTarget = LOOPBACK_EXACT_HOSTS.has(host) || host.endsWith(".localhost");
  if (v4 !== null) {
    if (isBlockedIpv4Int(v4) && !(allowLoopback && isLoopbackIpv4Int(v4))) {
      throw new McpEndpointBlockedError(
        "ssrf_blocked",
        "Private or reserved IPv4 endpoint blocked by SSRF policy",
      );
    }
    isLoopbackTarget = isLoopbackIpv4Int(v4);
  } else if (v6 !== null) {
    if (isBlockedIpv6Bytes(v6) && !(allowLoopback && isLoopbackIpv6Bytes(v6))) {
      throw new McpEndpointBlockedError(
        "ssrf_blocked",
        "Private or reserved IPv6 endpoint blocked by SSRF policy",
      );
    }
    isLoopbackTarget = isLoopbackIpv6Bytes(v6);
  } else if (isLiteralIp) {
    try {
      checkEgressIp(host, allowLoopback);
    } catch {
      throw new McpEndpointBlockedError("ssrf_blocked", "IP endpoint blocked by SSRF policy");
    }
  }

  if (!isLoopbackTarget && parsed.protocol !== "https:") {
    throw new McpEndpointBlockedError(
      "scheme_not_allowed",
      "Remote MCP endpoints must use https://",
    );
  }

  if (!isLiteralIp && !isLoopbackTarget) {
    const resolver =
      opts.resolveAll ??
      (async (hostname: string) => {
        const rows = await dnsLookupPromise(hostname, { all: true, verbatim: true });
        return rows.map((r) => ({ address: r.address, family: r.family === 6 ? 6 : 4 }) as const);
      });
    let records: readonly DnsAddressRecord[];
    try {
      records = await resolver(host);
    } catch {
      throw new McpEndpointBlockedError("dns_lookup_failed", "Destination DNS resolution failed");
    }
    if (records.length === 0) {
      throw new McpEndpointBlockedError("dns_lookup_failed", "Destination DNS returned no records");
    }
    for (const record of records) {
      try {
        checkEgressIp(record.address, allowLoopback);
      } catch {
        throw new McpEndpointBlockedError(
          "ssrf_blocked",
          "Destination resolved to private or loopback address blocked by SSRF policy",
        );
      }
    }
  }

  return parsed;
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function expandSecretVariants(raw: string): string[] {
  if (raw.length < 4) return [];
  const variants = new Set<string>([raw]);
  const jsonEscaped = JSON.stringify(raw).slice(1, -1);
  if (jsonEscaped !== raw) variants.add(jsonEscaped);
  const urlEncoded = encodeURIComponent(raw);
  if (urlEncoded !== raw) variants.add(urlEncoded);
  if (raw.length >= 6) {
    const buf = Buffer.from(raw, "utf8");
    variants.add(buf.toString("base64"));
    variants.add(buf.toString("base64url"));
    const hex = buf.toString("hex");
    variants.add(hex);
    variants.add(hex.toUpperCase());
  }
  return [...variants];
}

export function scrubMcpOutputText(text: string, secrets: readonly string[]): string {
  if (activeRunnerMcpFaults?.disableSecretRedaction === true) {
    return text;
  }
  let out = text;
  const variants = new Set<string>();
  for (const s of secrets) {
    if (typeof s !== "string") continue;
    for (const variant of expandSecretVariants(s)) {
      variants.add(variant);
    }
  }
  if (variants.size > 0) {
    const ordered = [...variants].sort((a, b) => b.length - a.length);
    const pattern = new RegExp(ordered.map(escapeRegExp).join("|"), "g");
    out = out.replace(pattern, "[vault-redacted]");
  }
  for (const tokenRe of TOKEN_LEAK_PATTERNS) {
    out = out.replace(tokenRe, (match) =>
      match.toLowerCase().startsWith("bearer ") ? "Bearer [vault-redacted]" : "[vault-redacted]",
    );
  }
  return out;
}
