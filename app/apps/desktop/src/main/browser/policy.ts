import { existsSync } from "node:fs";
import { isIP } from "node:net";
import { basename, extname, join } from "node:path";
import { isAllowedBrowserUrl } from "./urls";

const RESERVED_DESK_PORTS = new Set([4310, 6768]);

const BLOCKED_EGRESS_HOSTS = new Set([
  "metadata",
  "metadata.google.internal",
  "metadata.goog",
  "metadata.azure.com",
  "metadata.tencentyun.com",
  "metadata.aliyuncs.com",
  "instance-data",
  "instance-data.ec2.internal",
]);

const BLOCKED_EGRESS_SUFFIXES = [".local", ".internal", ".arpa", ".home.arpa", ".ts.net"] as const;

function parseIpv4Int(rawHost: string): number | null {
  const parts = rawHost.split(".");
  if (parts.length < 1 || parts.length > 4) return null;
  const nums: number[] = [];
  for (const part of parts) {
    if (part.length === 0) return null;
    let val: number;
    if (/^0[xX][0-9a-fA-F]+$/.test(part)) {
      val = Number.parseInt(part.slice(2), 16);
    } else if (/^0[0-7]+$/.test(part)) {
      val = Number.parseInt(part, 8);
    } else if (/^(?:0|[1-9][0-9]*)$/.test(part)) {
      val = Number.parseInt(part, 10);
    } else {
      return null;
    }
    if (!Number.isSafeInteger(val) || val < 0) return null;
    nums.push(val);
  }
  if (nums.length === 1) {
    const n0 = nums[0] ?? -1;
    return n0 >= 0 && n0 <= 0xffffffff ? n0 >>> 0 : null;
  }
  if (nums.length === 2) {
    const [a, b] = nums as [number, number];
    return a <= 0xff && b <= 0xffffff ? ((a << 24) | b) >>> 0 : null;
  }
  if (nums.length === 3) {
    const [a, b, c] = nums as [number, number, number];
    return a <= 0xff && b <= 0xff && c <= 0xffff ? ((a << 24) | (b << 16) | c) >>> 0 : null;
  }
  const [a, b, c, d] = nums as [number, number, number, number];
  return a <= 0xff && b <= 0xff && c <= 0xff && d <= 0xff
    ? ((a << 24) | (b << 16) | (c << 8) | d) >>> 0
    : null;
}

function isBlockedNonLoopbackIpv4(ip: number): boolean {
  const u = ip >>> 0;
  const a = (u >>> 24) & 0xff;
  const b = (u >>> 16) & 0xff;
  const c = (u >>> 8) & 0xff;
  if (a === 127) return false;
  if (a === 0 || a === 10) return true;
  if (a === 100 && b >= 64 && b <= 127) return true;
  if (a === 169 && b === 254) return true;
  if (a === 172 && b >= 16 && b <= 31) return true;
  if (a === 192 && b === 0 && (c === 0 || c === 2)) return true;
  if (a === 192 && b === 88 && c === 99) return true;
  if (a === 192 && b === 168) return true;
  if (a === 198 && (b === 18 || b === 19)) return true;
  if (a === 198 && b === 51 && c === 100) return true;
  if (a === 203 && b === 0 && c === 113) return true;
  return a >= 224;
}

function parseIpv6Bytes(rawHost: string): Uint8Array | null {
  const stripped =
    rawHost.startsWith("[") && rawHost.endsWith("]") ? rawHost.slice(1, -1) : rawHost;
  if (!stripped.includes(":") || stripped.includes("%")) return null;
  const doubleColonParts = stripped.split("::");
  if (doubleColonParts.length > 2) return null;

  const parseSegments = (segment: string, allowTrailingIpv4: boolean): number[] | null => {
    if (segment === "") return [];
    const tokens = segment.split(":");
    const words: number[] = [];
    for (let i = 0; i < tokens.length; i += 1) {
      const token = tokens[i];
      if (token === undefined) return null;
      if (allowTrailingIpv4 && i === tokens.length - 1 && token.includes(".")) {
        const ipv4 = parseIpv4Int(token);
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
    const parsed = parseSegments(doubleColonParts[0] ?? "", true);
    if (parsed?.length !== 8) return null;
    words = parsed;
  } else {
    const left = parseSegments(doubleColonParts[0] ?? "", false);
    const right = parseSegments(doubleColonParts[1] ?? "", true);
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

function bytesPrefixZero(bytes: Uint8Array, count: number): boolean {
  for (let i = 0; i < count; i += 1) {
    if (bytes[i] !== 0) return false;
  }
  return true;
}

function readU32(bytes: Uint8Array, offset: number): number {
  return (
    (((bytes[offset] ?? 0) << 24) |
      ((bytes[offset + 1] ?? 0) << 16) |
      ((bytes[offset + 2] ?? 0) << 8) |
      (bytes[offset + 3] ?? 0)) >>>
    0
  );
}

function isBlockedNonLoopbackIpv6(rawHost: string): boolean {
  const bytes = parseIpv6Bytes(rawHost);
  if (!bytes) return true;
  if (bytesPrefixZero(bytes, 15) && bytes[15] === 1) return false;
  if (bytesPrefixZero(bytes, 16)) return true;
  if (bytesPrefixZero(bytes, 12)) return true;
  if (bytesPrefixZero(bytes, 10) && bytes[10] === 0xff && bytes[11] === 0xff) {
    return isBlockedNonLoopbackIpv4(readU32(bytes, 12));
  }
  if (
    bytesPrefixZero(bytes, 8) &&
    bytes[8] === 0xff &&
    bytes[9] === 0xff &&
    bytes[10] === 0 &&
    bytes[11] === 0
  ) {
    return isBlockedNonLoopbackIpv4(readU32(bytes, 12));
  }
  const b0 = bytes[0] ?? 0;
  const b1 = bytes[1] ?? 0;
  const b2 = bytes[2] ?? 0;
  const b3 = bytes[3] ?? 0;
  if (b0 === 0x00 && b1 === 0x64 && b2 === 0xff && b3 === 0x9b) return true;
  if (b0 === 0x01 && b1 === 0x00 && bytes.slice(2, 8).every((v) => v === 0)) return true;
  if (b0 === 0x20 && b1 === 0x01 && b2 === 0x0d && b3 === 0xb8) return true;
  if (b0 === 0x20 && b1 === 0x01 && b2 === 0x00 && b3 === 0x00) return true;
  if (
    b0 === 0x20 &&
    b1 === 0x01 &&
    b2 === 0x00 &&
    b3 === 0x02 &&
    bytes[4] === 0 &&
    bytes[5] === 0
  ) {
    return true;
  }
  if (b0 === 0x20 && b1 === 0x01 && b2 === 0x00 && ((b3 & 0xf0) === 0x10 || (b3 & 0xf0) === 0x20)) {
    return true;
  }
  if (b0 === 0x20 && b1 === 0x02) return true;
  if (b0 === 0x3f && b1 === 0xff && (b2 & 0xf0) === 0x00) return true;
  if (b0 === 0x5f && b1 === 0x00) return true;
  if ((b0 & 0xfe) === 0xfc) return true;
  if (b0 === 0xfe && ((b1 & 0xc0) === 0x80 || (b1 & 0xc0) === 0xc0)) return true;
  return b0 === 0xff;
}

function isLoopbackHost(host: string): boolean {
  if (host === "localhost" || host === "localhost.localdomain" || host.endsWith(".localhost")) {
    return true;
  }
  if (host === "::1" || host === "0:0:0:0:0:0:0:1") return true;
  if (host.includes(":")) {
    const bytes = parseIpv6Bytes(host);
    if (!bytes) return false;
    if (bytesPrefixZero(bytes, 15) && bytes[15] === 1) return true;
    if (bytesPrefixZero(bytes, 10) && bytes[10] === 0xff && bytes[11] === 0xff) {
      return ((readU32(bytes, 12) >>> 24) & 0xff) === 127;
    }
    return false;
  }
  const v4 = parseIpv4Int(host);
  return v4 !== null && ((v4 >>> 24) & 0xff) === 127;
}

export function isAllowedBrowserEgressUrl(
  rawUrl: string,
  extraReservedPorts?: ReadonlySet<number> | readonly number[],
): boolean {
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return false;
  }
  if (parsed.protocol === "about:") {
    return (
      isAllowedBrowserUrl(rawUrl) && (parsed.pathname === "blank" || parsed.pathname === "srcdoc")
    );
  }
  if (parsed.protocol === "data:" || parsed.protocol === "blob:") {
    return isAllowedBrowserUrl(rawUrl);
  }
  if (
    parsed.protocol !== "http:" &&
    parsed.protocol !== "https:" &&
    parsed.protocol !== "ws:" &&
    parsed.protocol !== "wss:"
  ) {
    return false;
  }
  if (
    (parsed.protocol === "http:" || parsed.protocol === "https:") &&
    !isAllowedBrowserUrl(rawUrl)
  ) {
    return false;
  }
  if (parsed.username !== "" || parsed.password !== "") {
    return false;
  }
  const defaultPort = parsed.protocol === "https:" || parsed.protocol === "wss:" ? 443 : 80;
  const port = parsed.port ? Number(parsed.port) : defaultPort;
  if (!Number.isInteger(port) || port < 1 || port > 65535 || RESERVED_DESK_PORTS.has(port)) {
    return false;
  }
  const host = parsed.hostname
    .replace(/^\[|\]$/g, "")
    .replace(/\.+$/, "")
    .toLowerCase();
  if (!host || host.includes("%") || /[\s\0]/.test(host)) return false;
  if (BLOCKED_EGRESS_HOSTS.has(host)) return false;
  for (const suffix of BLOCKED_EGRESS_SUFFIXES) {
    if (host.endsWith(suffix)) return false;
  }
  if (extraReservedPorts && isLoopbackHost(host)) {
    for (const p of extraReservedPorts) {
      if (p === port) return false;
    }
  }
  if (host.includes(":")) {
    return isIP(host) === 6 && !isBlockedNonLoopbackIpv6(host);
  }
  const v4 = parseIpv4Int(host);
  if (v4 !== null) {
    return !isBlockedNonLoopbackIpv4(v4);
  }
  return true;
}

/**
 * Permissions a page in a native view may have: writing to the clipboard from a click (copy
 * buttons on docs sites). Everything else (camera, microphone, location, notifications,
 * devices, fullscreen, ...) is denied: these are dev servers and agent-driven pages, not the
 * user's daily browser.
 */
const ALLOWED_PERMISSIONS = new Set(["clipboard-sanitized-write"]);

export function allowViewPermission(permission: string): boolean {
  return ALLOWED_PERMISSIONS.has(permission);
}

/** The session partition for a CodeDen session: in memory, never the app's own session. */
export function partitionName(sessionId: string): string {
  return `codeden-browser:${sessionId}`;
}

/**
 * Electron's user agent names the app and Electron; some sites treat that as an embedded
 * browser (sign-in pages refuse it). Native views present the plain Chrome user agent.
 */
export function browserUserAgent(appUserAgent: string): string {
  return appUserAgent
    .replace(/\s+Electron\/\S+/i, "")
    .replace(/\s+codeden\/\S+/i, "")
    .replace(/\s+CodeDen\/\S+/i, "")
    .replace(/\s+AgentFlow(?:\s+|-)Desk\/\S+/i, "");
}

/** `report.pdf` -> `report (1).pdf` until the name is free. */
export function uniquePath(dir: string, filename: string): string {
  const safe = basename(filename).replace(/[<>:"/\\|?*]/g, "_") || "download";
  const ext = extname(safe);
  const stem = safe.slice(0, safe.length - ext.length);
  let candidate = join(dir, safe);
  for (let n = 1; existsSync(candidate) && n < 1_000; n++) {
    candidate = join(dir, `${stem} (${n})${ext}`);
  }
  return candidate;
}
