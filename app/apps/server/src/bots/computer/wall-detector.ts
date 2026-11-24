import { createHash } from "node:crypto";
import wallSignatures from "./wall-signatures.json";

export type WallKind = "interstitial" | "captcha" | "sign_in" | "two_factor";

export interface ObservedInputElement {
  type?: string;
  autocomplete?: string;
  name?: string;
  id?: string;
  maxLength?: number;
  visible?: boolean;
}

export interface RedirectHop {
  statusCode: number;
  location: string;
}

export interface WallObservation {
  url: string;
  statusCode?: number;
  responseHeaders?: Record<string, string | string[] | undefined>;
  frameUrls?: readonly string[];
  visibleInputs?: readonly ObservedInputElement[];
  redirectChain?: readonly RedirectHop[];
  connectedOrigins?: readonly string[];
}

export type WallDetectionResult =
  | { detected: false }
  | {
      detected: true;
      kind: WallKind;
      siteEtld1: string;
      signal: string;
      signatureVersion: number;
      signatureSha256: string;
    };

export const WALL_SIGNATURES_VERSION: number = wallSignatures.schemaVersion;

export const WALL_SIGNATURES_SHA256: string = createHash("sha256")
  .update(JSON.stringify(wallSignatures))
  .digest("hex");

export const FORBIDDEN_WALL_BYPASS_TOOLS = [
  "captcha.solve",
  "solve_captcha",
  "2captcha",
  "anticaptcha",
  "capsolver",
  "stealth.enable",
  "fingerprint.spoof",
  "ua.spoof",
  "proxy.rotate",
  "wall.bypass",
] as const;

const MULTI_PART_SUFFIXES = new Set(wallSignatures.multiPartPublicSuffixes);

function isIpLiteral(hostname: string): boolean {
  if (/^\d{1,3}(?:\.\d{1,3}){3}$/.test(hostname)) {
    return true;
  }
  return hostname.includes(":") || hostname.startsWith("[");
}

export function extractSiteEtld1(urlOrHost: string): string {
  let hostname = "";
  try {
    const parsed = urlOrHost.includes("://") ? new URL(urlOrHost) : new URL(`https://${urlOrHost}`);
    hostname = parsed.hostname.toLowerCase().replace(/\.+$/, "");
  } catch {
    hostname =
      urlOrHost
        .trim()
        .toLowerCase()
        .replace(/^https?:\/\//, "")
        .split(/[/?#:]/, 1)[0]
        ?.replace(/\.+$/, "") ?? "";
  }
  if (!hostname) {
    return "unknown";
  }
  if (isIpLiteral(hostname) || !hostname.includes(".")) {
    return hostname;
  }
  const labels = hostname.split(".").filter(Boolean);
  if (labels.length <= 2) {
    return labels.join(".");
  }
  if (labels.length >= 4) {
    const lastThree = `${labels[labels.length - 3]}.${labels[labels.length - 2]}.${labels[labels.length - 1]}`;
    if (MULTI_PART_SUFFIXES.has(lastThree)) {
      return `${labels[labels.length - 4]}.${lastThree}`;
    }
  }
  const lastTwo = `${labels[labels.length - 2]}.${labels[labels.length - 1]}`;
  if (MULTI_PART_SUFFIXES.has(lastTwo) && labels.length >= 3) {
    return `${labels[labels.length - 3]}.${lastTwo}`;
  }
  return lastTwo;
}

export function normalizeOrigin(rawUrl: string): string | null {
  try {
    const parsed = new URL(rawUrl);
    if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
      return null;
    }
    return parsed.origin.toLowerCase();
  } catch {
    return null;
  }
}

export function normalizeHttpsOrigin(rawUrl: string): string | null {
  try {
    const parsed = new URL(rawUrl);
    if (parsed.protocol !== "https:") {
      return null;
    }
    return parsed.origin.toLowerCase();
  } catch {
    return null;
  }
}

export function isSolverDomain(hostOrUrl: string): boolean {
  let hostname = "";
  try {
    const parsed = hostOrUrl.includes("://") ? new URL(hostOrUrl) : new URL(`https://${hostOrUrl}`);
    hostname = parsed.hostname.toLowerCase().replace(/\.+$/, "");
  } catch {
    hostname = hostOrUrl.trim().toLowerCase().replace(/\.+$/, "");
  }
  if (!hostname) {
    return false;
  }
  return wallSignatures.blockedSolverDomains.some(
    (domain) => hostname === domain || hostname.endsWith(`.${domain}`),
  );
}

export function assertNoWallBypassTools(toolNames: readonly string[]): void {
  const banned = new Set<string>(FORBIDDEN_WALL_BYPASS_TOOLS.map((t) => t.toLowerCase()));
  for (const name of toolNames) {
    const lower = name.trim().toLowerCase();
    if (
      banned.has(lower) ||
      lower.includes("captcha") ||
      lower.includes("stealth") ||
      lower.includes("spoof")
    ) {
      throw new Error(`Bot tool surface must not expose wall-bypass tool "${name}"`);
    }
  }
}

function readHeaderLower(
  headers: Record<string, string | string[] | undefined> | undefined,
  targetName: string,
): string | null {
  if (!headers) {
    return null;
  }
  const want = targetName.toLowerCase();
  for (const [k, v] of Object.entries(headers)) {
    if (k.toLowerCase() !== want || v === undefined) {
      continue;
    }
    return Array.isArray(v) ? v.join(", ").toLowerCase() : v.toLowerCase();
  }
  return null;
}

function matchesCaptchaFrame(frameUrl: string): string | null {
  let parsed: URL;
  try {
    parsed = new URL(frameUrl);
  } catch {
    return null;
  }
  const origin = parsed.origin.toLowerCase();
  if (wallSignatures.captchaExactOrigins.includes(origin)) {
    return `frame:${origin}`;
  }
  const hostname = parsed.hostname.toLowerCase().replace(/\.+$/, "");
  for (const suffix of wallSignatures.captchaHostSuffixes) {
    if (hostname === suffix || hostname.endsWith(`.${suffix}`)) {
      return `frame:${hostname}`;
    }
  }
  const pathname = parsed.pathname.toLowerCase();
  for (const rule of wallSignatures.captchaOriginPaths) {
    if (origin === rule.origin && pathname.startsWith(rule.pathPrefix)) {
      return `frame:${origin}${rule.pathPrefix}`;
    }
  }
  return null;
}

function isTwoFactorInput(input: ObservedInputElement): boolean {
  if (input.visible === false) {
    return false;
  }
  const ac = input.autocomplete?.trim().toLowerCase() ?? "";
  if (ac.split(/\s+/).some((token) => wallSignatures.twoFactorAutocomplete.includes(token))) {
    return true;
  }
  const hintTarget = `${input.name ?? ""} ${input.id ?? ""}`.toLowerCase();
  const hasOtpHint = wallSignatures.twoFactorNameHints.some((hint) => hintTarget.includes(hint));
  if (hasOtpHint && input.maxLength !== undefined && input.maxLength >= 4 && input.maxLength <= 8) {
    return true;
  }
  return false;
}

function isSignInLocation(location: string, connectedSet: ReadonlySet<string>): boolean {
  let parsed: URL;
  try {
    parsed = new URL(location);
  } catch {
    const lower = location.toLowerCase();
    return wallSignatures.signInPathSegments.some((seg) => lower.includes(seg));
  }
  const pathname = parsed.pathname.toLowerCase();
  if (wallSignatures.signInPathSegments.some((seg) => pathname.includes(seg))) {
    return true;
  }
  if (connectedSet.has(parsed.origin.toLowerCase()) && pathname.includes("auth")) {
    return true;
  }
  return false;
}

export function detectWall(obs: WallObservation): WallDetectionResult {
  const siteEtld1 = extractSiteEtld1(obs.url);
  const makeMatch = (kind: WallKind, signal: string): WallDetectionResult => ({
    detected: true,
    kind,
    siteEtld1,
    signal,
    signatureVersion: WALL_SIGNATURES_VERSION,
    signatureSha256: WALL_SIGNATURES_SHA256,
  });

  for (const frameUrl of obs.frameUrls ?? []) {
    const match = matchesCaptchaFrame(frameUrl);
    if (match) {
      return makeMatch("captcha", match);
    }
  }

  const visibleInputs = obs.visibleInputs ?? [];
  for (const input of visibleInputs) {
    if (isTwoFactorInput(input)) {
      return makeMatch("two_factor", "dom:two_factor_input");
    }
  }

  if (obs.statusCode !== undefined) {
    for (const rule of wallSignatures.interstitialHeaders) {
      if (!rule.statusCodes.includes(obs.statusCode)) {
        continue;
      }
      const val = readHeaderLower(obs.responseHeaders, rule.header);
      if (val?.includes(rule.valueContains)) {
        return makeMatch("interstitial", `http:${obs.statusCode}:${rule.header}`);
      }
    }
  }

  const connectedSet = new Set(
    (obs.connectedOrigins ?? [])
      .map((origin) => normalizeOrigin(origin))
      .filter((origin): origin is string => origin !== null),
  );
  const pageOrigin = normalizeOrigin(obs.url);
  if (
    pageOrigin !== null &&
    connectedSet.has(pageOrigin) &&
    visibleInputs.some(
      (input) => input.visible !== false && input.type?.trim().toLowerCase() === "password",
    )
  ) {
    return makeMatch("sign_in", "dom:password_connected_origin");
  }

  const signInRedirects = (obs.redirectChain ?? []).filter(
    (hop) =>
      hop.statusCode >= 300 && hop.statusCode < 400 && isSignInLocation(hop.location, connectedSet),
  );
  if (signInRedirects.length >= wallSignatures.signInRedirectThreshold) {
    return makeMatch("sign_in", `redirect:sign_in:${signInRedirects.length}`);
  }

  return { detected: false };
}
