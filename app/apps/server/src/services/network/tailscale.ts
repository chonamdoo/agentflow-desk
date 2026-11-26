import { execFile } from "node:child_process";
import {
  CODEDEN_VERSION,
  type MobileScope,
  type NetworkAddress,
  type TailscaleStatus,
} from "@codeden/contracts";
import { isVpnRange } from "../../network/addresses";

export const DEFAULT_TAILSCALE_PROBE_TIMEOUT_MS = 2_000;
export const MOBILE_AG_UI_STREAM_TEMPLATE = "/api/ag-ui/bots/{botId}/stream";

const MAX_STATUS_BUFFER_BYTES = 512 * 1024;
const MAGIC_DNS_HOST_RE =
  /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)*\.ts\.net$/;

export interface TailscaleExecFileResult {
  readonly stdout: string;
  readonly stderr: string;
}

export type TailscaleExecFileFn = (
  file: string,
  args: readonly string[],
  options: {
    readonly timeout: number;
    readonly maxBuffer: number;
    readonly windowsHide: boolean;
  },
) => Promise<TailscaleExecFileResult>;

export interface TailscaleProbeOptions {
  readonly execFileFn?: TailscaleExecFileFn;
  readonly timeoutMs?: number;
  readonly now?: () => number;
}

export interface TailscaleProbeError {
  readonly code: string;
  readonly message: string;
}

export interface TailscaleProbeResult {
  readonly installed: boolean;
  readonly connected: boolean;
  readonly backendState: string;
  readonly magicDnsName: string | null;
  readonly tailscaleIpv4: string | null;
  readonly tailscaleIps: readonly string[];
  readonly tailnetName: string | null;
  readonly selfHostName: string | null;
  readonly selfOnline: boolean;
  readonly httpsServeEnabled: boolean;
  readonly peerCount: number;
  readonly onlinePeerCount: number;
  readonly peersReachable: boolean;
  readonly error: TailscaleProbeError | null;
  readonly probedAt: string;
}

export interface TailscaleOriginValidationOptions {
  readonly expectedOrigin?: string | null;
  readonly magicDnsName?: string | null;
  readonly servePort?: number;
  readonly tailscaleIps?: readonly string[];
  readonly serverPort?: number;
  readonly lanHosts?: readonly string[];
  readonly extraOrigins?: readonly string[];
}

export interface MobilePairCandidate {
  readonly kind: "tailscale_serve" | "tailscale_magicdns" | "tailscale_vpn" | "lan" | "local";
  readonly url: string;
  readonly host: string;
}

export interface MobilePairingUriInput {
  readonly host: string;
  readonly tailscaleHost?: string | null;
  readonly lanHost?: string | null;
  readonly token?: string | null;
  readonly version?: string;
  readonly agUiTemplate?: string;
  readonly code?: string | null;
  readonly env?: string | null;
  readonly scope?: MobileScope | null;
}

export interface MobilePairCredential {
  readonly mode: "exchange" | "token";
  readonly scope: MobileScope;
  readonly host: string;
  readonly expiresAt: string;
  readonly pairId?: string;
  readonly code?: string;
  readonly env?: string;
  readonly qrUri?: string;
  readonly sessionId?: string;
}

export interface MobilePairResponse {
  readonly version: string;
  readonly transport: "tailscale_serve" | "tailscale_vpn" | "lan" | "loopback";
  readonly recommendedBaseUrl: string;
  readonly tailscaleBaseUrl: string | null;
  readonly tailscaleVpnUrl: string | null;
  readonly lanBaseUrl: string | null;
  readonly candidates: readonly MobilePairCandidate[];
  readonly tailscale: TailscaleProbeResult;
  readonly serve: TailscaleStatus | null;
  readonly agUiTemplate: string;
  readonly wsPath: "/ws";
  readonly auth: {
    readonly scheme: "bearer";
    readonly header: "Authorization";
    readonly exchangePath: "/api/auth/pair/exchange";
    readonly wsTicketPath: "/api/auth/ws-ticket";
  };
  readonly pairUri: string;
  readonly pairing: MobilePairCredential | null;
}

function defaultExecTailscale(
  file: string,
  args: readonly string[],
  options: {
    readonly timeout: number;
    readonly maxBuffer: number;
    readonly windowsHide: boolean;
  },
): Promise<TailscaleExecFileResult> {
  return new Promise((resolve, reject) => {
    execFile(
      file,
      [...args],
      {
        timeout: options.timeout,
        maxBuffer: options.maxBuffer,
        windowsHide: options.windowsHide,
        encoding: "utf8",
      },
      (error, stdout, stderr) => {
        if (error) {
          const enriched = Object.assign(error, {
            stdout: typeof stdout === "string" ? stdout : "",
            stderr: typeof stderr === "string" ? stderr : "",
          });
          reject(enriched);
          return;
        }
        resolve({
          stdout: typeof stdout === "string" ? stdout : "",
          stderr: typeof stderr === "string" ? stderr : "",
        });
      },
    );
  });
}

function asRecord(value: unknown): Record<string, unknown> | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return undefined;
  return value as Record<string, unknown>;
}

function normalizeMagicDnsName(raw: unknown): string | null {
  if (typeof raw !== "string") return null;
  const cleaned = raw.trim().replace(/\.$/, "").toLowerCase();
  if (!cleaned) return null;
  return MAGIC_DNS_HOST_RE.test(cleaned) ? cleaned : null;
}

function inferTailnetName(
  rec: Record<string, unknown>,
  magicDnsName: string | null,
): string | null {
  const currentTailnet = asRecord(rec.CurrentTailnet);
  if (typeof currentTailnet?.Name === "string" && currentTailnet.Name.trim().length > 0) {
    return currentTailnet.Name.trim();
  }
  if (
    typeof currentTailnet?.MagicDNSSuffix === "string" &&
    currentTailnet.MagicDNSSuffix.trim().length > 0
  ) {
    return currentTailnet.MagicDNSSuffix.trim().replace(/\.$/, "").toLowerCase();
  }
  if (typeof rec.MagicDNSSuffix === "string" && rec.MagicDNSSuffix.trim().length > 0) {
    return rec.MagicDNSSuffix.trim().replace(/\.$/, "").toLowerCase();
  }
  if (!magicDnsName) return null;
  const dot = magicDnsName.indexOf(".");
  return dot > 0 ? magicDnsName.slice(dot + 1) : null;
}

function buildErrorProbe(
  opts: {
    readonly installed: boolean;
    readonly backendState: string;
    readonly code: string;
    readonly message: string;
  },
  nowMs: number,
): TailscaleProbeResult {
  return {
    installed: opts.installed,
    connected: false,
    backendState: opts.backendState,
    magicDnsName: null,
    tailscaleIpv4: null,
    tailscaleIps: [],
    tailnetName: null,
    selfHostName: null,
    selfOnline: false,
    httpsServeEnabled: false,
    peerCount: 0,
    onlinePeerCount: 0,
    peersReachable: false,
    error: { code: opts.code, message: opts.message },
    probedAt: new Date(nowMs).toISOString(),
  };
}

export function isTailscaleMagicDnsHost(host: string): boolean {
  const trimmed = host.trim().toLowerCase();
  if (!trimmed || /\s/.test(trimmed) || trimmed.includes("/") || trimmed.includes("@")) {
    return false;
  }
  const colonIdx = trimmed.lastIndexOf(":");
  let hostname = trimmed;
  if (colonIdx !== -1) {
    const portStr = trimmed.slice(colonIdx + 1);
    if (!/^\d{1,5}$/.test(portStr)) return false;
    const port = Number(portStr);
    if (!Number.isInteger(port) || port < 1 || port > 65535) return false;
    hostname = trimmed.slice(0, colonIdx);
  }
  const normalized = hostname.replace(/\.$/, "");
  return MAGIC_DNS_HOST_RE.test(normalized);
}

export function isTailscaleCgnatIp(ip: string): boolean {
  return isVpnRange(ip.trim());
}

export function parseTailscaleProbeJson(
  jsonText: string,
  nowMs = Date.now(),
): TailscaleProbeResult {
  let parsed: unknown;
  try {
    parsed = JSON.parse(jsonText);
  } catch {
    return buildErrorProbe(
      {
        installed: true,
        backendState: "Unavailable",
        code: "tailscale_status_invalid",
        message: "Tailscale status returned unreadable JSON.",
      },
      nowMs,
    );
  }
  const rec = asRecord(parsed);
  if (!rec) {
    return buildErrorProbe(
      {
        installed: true,
        backendState: "Unavailable",
        code: "tailscale_status_invalid",
        message: "Tailscale status payload is malformed.",
      },
      nowMs,
    );
  }

  const backendState =
    typeof rec.BackendState === "string" && rec.BackendState.trim().length > 0
      ? rec.BackendState.trim()
      : "Unknown";
  const self = asRecord(rec.Self);
  const magicDnsName = normalizeMagicDnsName(self?.DNSName);
  const rawIps = Array.isArray(self?.TailscaleIPs) ? self.TailscaleIPs : [];
  const tailscaleIps = rawIps
    .filter((entry): entry is string => typeof entry === "string")
    .map((entry) => entry.trim())
    .filter((entry) => isVpnRange(entry));
  const tailscaleIpv4 = tailscaleIps[0] ?? null;
  const tailnetName = inferTailnetName(rec, magicDnsName);
  const selfHostName =
    typeof self?.HostName === "string" && self.HostName.trim().length > 0
      ? self.HostName.trim()
      : null;
  const selfOnline = typeof self?.Online === "boolean" ? self.Online : backendState === "Running";
  const capMap = asRecord(self?.CapMap);
  const httpsServeEnabled = Boolean(capMap && Object.hasOwn(capMap, "https"));

  const peerRecord = asRecord(rec.Peer);
  let peerCount = 0;
  let onlinePeerCount = 0;
  if (peerRecord) {
    for (const rawPeer of Object.values(peerRecord)) {
      const peer = asRecord(rawPeer);
      if (!peer) continue;
      peerCount += 1;
      if (peer.Online === true) onlinePeerCount += 1;
    }
  }

  const running = backendState === "Running";
  const hasAddress = magicDnsName !== null || tailscaleIpv4 !== null;
  const connected = running && hasAddress;
  const peersReachable = connected && (onlinePeerCount > 0 || selfOnline);

  let error: TailscaleProbeError | null = null;
  if (!running) {
    error = {
      code: backendState === "NeedsLogin" ? "tailscale_needs_login" : "tailscale_not_running",
      message: `Tailscale backend state is ${backendState}.`,
    };
  } else if (!hasAddress) {
    error = {
      code: "tailscale_no_address",
      message: "Tailscale is running without a MagicDNS host or Tailscale IPv4 address.",
    };
  }

  return {
    installed: true,
    connected,
    backendState,
    magicDnsName,
    tailscaleIpv4,
    tailscaleIps,
    tailnetName,
    selfHostName,
    selfOnline,
    httpsServeEnabled,
    peerCount,
    onlinePeerCount,
    peersReachable,
    error,
    probedAt: new Date(nowMs).toISOString(),
  };
}

export async function probeTailscaleStatus(
  options: TailscaleProbeOptions = {},
): Promise<TailscaleProbeResult> {
  const execFileFn = options.execFileFn ?? defaultExecTailscale;
  const timeoutMs = options.timeoutMs ?? DEFAULT_TAILSCALE_PROBE_TIMEOUT_MS;
  const now = options.now ?? Date.now;
  const binary = process.platform === "win32" ? "tailscale.exe" : "tailscale";

  try {
    const { stdout } = await execFileFn(binary, ["status", "--json"], {
      timeout: timeoutMs,
      maxBuffer: MAX_STATUS_BUFFER_BYTES,
      windowsHide: true,
    });
    return parseTailscaleProbeJson(stdout, now());
  } catch (error) {
    const err = error as NodeJS.ErrnoException & {
      readonly killed?: boolean;
      readonly signal?: string | null;
      readonly stderr?: string;
    };
    if (err.code === "ENOENT") {
      return buildErrorProbe(
        {
          installed: false,
          backendState: "NotInstalled",
          code: "tailscale_not_installed",
          message: "Tailscale CLI is not installed on this machine.",
        },
        now(),
      );
    }
    if (err.killed === true || err.code === "ETIMEDOUT" || err.signal === "SIGTERM") {
      return buildErrorProbe(
        {
          installed: true,
          backendState: "Unavailable",
          code: "tailscale_probe_timeout",
          message: `Tailscale status probe timed out after ${timeoutMs}ms.`,
        },
        now(),
      );
    }
    const stderrLower = typeof err.stderr === "string" ? err.stderr.toLowerCase() : "";
    if (
      stderrLower.includes("not logged in") ||
      stderrLower.includes("needs login") ||
      stderrLower.includes("logged out")
    ) {
      return buildErrorProbe(
        {
          installed: true,
          backendState: "NeedsLogin",
          code: "tailscale_needs_login",
          message: "Tailscale requires sign-in on this machine.",
        },
        now(),
      );
    }
    if (
      stderrLower.includes("tailscaled") ||
      stderrLower.includes("not running") ||
      stderrLower.includes("stopped")
    ) {
      return buildErrorProbe(
        {
          installed: true,
          backendState: "Stopped",
          code: "tailscale_not_running",
          message: "Tailscale daemon is not running.",
        },
        now(),
      );
    }
    return buildErrorProbe(
      {
        installed: true,
        backendState: "Unavailable",
        code: "tailscale_probe_failed",
        message: "Failed to query Tailscale status.",
      },
      now(),
    );
  }
}

export function isAllowedTailscaleOrigin(
  origin: string,
  opts: TailscaleOriginValidationOptions,
): boolean {
  const trimmed = origin.trim();
  if (!trimmed || trimmed === "*" || trimmed === "null" || /\s/.test(trimmed)) {
    return false;
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return false;
  }
  if (parsed.protocol !== "https:" && parsed.protocol !== "http:") return false;
  if (parsed.username || parsed.password) return false;
  if (parsed.pathname !== "/" || parsed.search || parsed.hash) return false;
  if (parsed.origin !== trimmed) return false;

  const allowed = new Set<string>();
  const expectedOrigin = opts.expectedOrigin?.trim();
  if (expectedOrigin) allowed.add(expectedOrigin);

  const magicDnsName = normalizeMagicDnsName(opts.magicDnsName);
  if (magicDnsName) {
    const servePort = opts.servePort ?? 443;
    allowed.add(
      servePort === 443 ? `https://${magicDnsName}` : `https://${magicDnsName}:${servePort}`,
    );
    if (opts.serverPort && opts.serverPort > 0) {
      allowed.add(`http://${magicDnsName}:${opts.serverPort}`);
      allowed.add(`https://${magicDnsName}:${opts.serverPort}`);
    }
  }

  for (const rawIp of opts.tailscaleIps ?? []) {
    const ip = rawIp.trim();
    if (!isVpnRange(ip)) continue;
    allowed.add(`https://${ip}`);
    if (opts.serverPort && opts.serverPort > 0) {
      allowed.add(`http://${ip}:${opts.serverPort}`);
      allowed.add(`https://${ip}:${opts.serverPort}`);
    }
  }

  if (opts.serverPort && opts.serverPort > 0) {
    allowed.add(`http://127.0.0.1:${opts.serverPort}`);
    allowed.add(`http://localhost:${opts.serverPort}`);
    allowed.add(`http://[::1]:${opts.serverPort}`);
    for (const rawLan of opts.lanHosts ?? []) {
      const lan = rawLan.trim();
      if (lan) allowed.add(`http://${lan}:${opts.serverPort}`);
    }
  }

  for (const rawExtra of opts.extraOrigins ?? []) {
    const extra = rawExtra.trim();
    if (extra) allowed.add(extra);
  }

  return allowed.has(trimmed);
}

export function buildMobileSseHeaders(
  opts: { readonly origin?: string | null; readonly allowedOrigin?: string | null } = {},
): Record<string, string> {
  const headers: Record<string, string> = {
    "Content-Type": "text/event-stream; charset=utf-8",
    "Cache-Control": "no-cache, no-transform",
    Connection: "keep-alive",
    "X-Accel-Buffering": "no",
    Vary: "Origin",
  };
  const origin = opts.origin?.trim();
  const allowedOrigin = opts.allowedOrigin?.trim();
  if (origin && allowedOrigin && allowedOrigin !== "*" && origin === allowedOrigin) {
    headers["Access-Control-Allow-Origin"] = allowedOrigin;
    headers["Access-Control-Allow-Headers"] = "Authorization, Accept, Cache-Control";
    headers["Access-Control-Allow-Methods"] = "GET, OPTIONS";
  }
  return headers;
}

export function buildMobilePairingUri(input: MobilePairingUriInput): string {
  const params = new URLSearchParams();
  params.set("host", input.host);
  if (input.tailscaleHost) params.set("tailscaleHost", input.tailscaleHost);
  if (input.lanHost) params.set("lanHost", input.lanHost);
  if (input.token) params.set("token", input.token);
  if (input.code) params.set("code", input.code);
  if (input.env) params.set("env", input.env);
  if (input.scope) params.set("scope", input.scope);
  params.set("version", input.version ?? CODEDEN_VERSION);
  params.set("agUiTemplate", input.agUiTemplate ?? MOBILE_AG_UI_STREAM_TEMPLATE);
  return `agentflow://pair?${params.toString()}`;
}

function hostOfUrl(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

export function buildMobilePairPayload(opts: {
  readonly probe: TailscaleProbeResult;
  readonly serveStatus: TailscaleStatus | null;
  readonly networkCandidates: readonly NetworkAddress[];
  readonly serverPort: number;
  readonly token?: string | null;
  readonly pairing?: MobilePairCredential | null;
  readonly version?: string;
}): MobilePairResponse {
  const candidates: MobilePairCandidate[] = [];
  const seenUrls = new Set<string>();
  const pushCandidate = (kind: MobilePairCandidate["kind"], url: string) => {
    if (seenUrls.has(url)) return;
    seenUrls.add(url);
    candidates.push({ kind, url, host: hostOfUrl(url) });
  };

  if (opts.serveStatus?.enabled && opts.serveStatus.baseUrl) {
    pushCandidate("tailscale_serve", opts.serveStatus.baseUrl);
  } else if (opts.probe.connected && opts.probe.magicDnsName) {
    const magicUrl = opts.probe.httpsServeEnabled
      ? `https://${opts.probe.magicDnsName}`
      : `http://${opts.probe.magicDnsName}:${opts.serverPort}`;
    pushCandidate("tailscale_magicdns", magicUrl);
  }

  if (opts.probe.connected && opts.probe.tailscaleIpv4) {
    pushCandidate("tailscale_vpn", `http://${opts.probe.tailscaleIpv4}:${opts.serverPort}`);
  } else {
    const fallbackVpn = opts.networkCandidates.find(
      (entry) => entry.kind === "vpn" && isVpnRange(entry.host),
    );
    if (fallbackVpn) {
      pushCandidate("tailscale_vpn", fallbackVpn.url);
    }
  }

  for (const entry of opts.networkCandidates) {
    if (entry.kind === "lan") {
      pushCandidate("lan", entry.url);
    }
  }

  const localUrl = `http://127.0.0.1:${opts.serverPort}`;
  pushCandidate("local", localUrl);

  const primary = candidates[0] ?? {
    kind: "local" as const,
    url: localUrl,
    host: `127.0.0.1:${opts.serverPort}`,
  };
  const tailscaleCandidate =
    candidates.find(
      (entry) =>
        entry.kind === "tailscale_serve" ||
        entry.kind === "tailscale_magicdns" ||
        entry.kind === "tailscale_vpn",
    ) ?? null;
  const tailscaleVpnCandidate = candidates.find((entry) => entry.kind === "tailscale_vpn") ?? null;
  const lanCandidate = candidates.find((entry) => entry.kind === "lan") ?? null;

  const transport: MobilePairResponse["transport"] =
    primary.kind === "tailscale_serve"
      ? "tailscale_serve"
      : primary.kind === "tailscale_magicdns" || primary.kind === "tailscale_vpn"
        ? "tailscale_vpn"
        : primary.kind === "lan"
          ? "lan"
          : "loopback";

  const version = opts.version ?? CODEDEN_VERSION;
  const pairUri = buildMobilePairingUri({
    host: primary.url,
    tailscaleHost: tailscaleCandidate?.url ?? null,
    lanHost: lanCandidate?.url ?? null,
    token: opts.token ?? null,
    code: opts.pairing?.code ?? null,
    env: opts.pairing?.env ?? null,
    scope: opts.pairing?.scope ?? null,
    version,
    agUiTemplate: MOBILE_AG_UI_STREAM_TEMPLATE,
  });

  return {
    version,
    transport,
    recommendedBaseUrl: primary.url,
    tailscaleBaseUrl: tailscaleCandidate?.url ?? null,
    tailscaleVpnUrl: tailscaleVpnCandidate?.url ?? null,
    lanBaseUrl: lanCandidate?.url ?? null,
    candidates,
    tailscale: opts.probe,
    serve: opts.serveStatus,
    agUiTemplate: MOBILE_AG_UI_STREAM_TEMPLATE,
    wsPath: "/ws",
    auth: {
      scheme: "bearer",
      header: "Authorization",
      exchangePath: "/api/auth/pair/exchange",
      wsTicketPath: "/api/auth/ws-ticket",
    },
    pairUri,
    pairing: opts.pairing ?? null,
  };
}
