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

function isBlockedNonLoopbackIpv6(rawHost: string): boolean {
  const lower = rawHost.toLowerCase();
  if (lower === "::1" || lower === "0:0:0:0:0:0:0:1") return false;
  if (lower.includes("%")) return true;
  if (lower === "::" || lower === "0:0:0:0:0:0:0:0") return true;
  const mappedV4 = /^(?:::ffff:|0:0:0:0:0:ffff:)([0-9a-fx.]+)$/i.exec(lower);
  if (mappedV4?.[1]) {
    const v4 = parseIpv4Int(mappedV4[1]);
    return v4 === null || isBlockedNonLoopbackIpv4(v4);
  }
  const mappedHex = /^(?:::ffff:|0:0:0:0:0:ffff:)([0-9a-f]{1,4}):([0-9a-f]{1,4})$/i.exec(lower);
  if (mappedHex?.[1] && mappedHex[2]) {
    const hi = Number.parseInt(mappedHex[1], 16);
    const lo = Number.parseInt(mappedHex[2], 16);
    return isBlockedNonLoopbackIpv4(((hi << 16) | lo) >>> 0);
  }
  if (/^64:ff9b::/.test(lower)) return true;
  const firstWord = lower.split(":")[0] ?? "";
  if (/^[0-9a-f]{1,4}$/.test(firstWord)) {
    const val = Number.parseInt(firstWord, 16);
    if ((val & 0xfe00) === 0xfc00) return true;
    if ((val & 0xffc0) === 0xfe80) return true;
    if ((val & 0xff00) === 0xff00) return true;
  }
  return false;
}

export function isAllowedBrowserEgressUrl(rawUrl: string): boolean {
  if (!isAllowedBrowserUrl(rawUrl)) return false;
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return false;
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    return true;
  }
  if (parsed.username !== "" || parsed.password !== "") {
    return false;
  }
  const port = parsed.port ? Number(parsed.port) : parsed.protocol === "https:" ? 443 : 80;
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
