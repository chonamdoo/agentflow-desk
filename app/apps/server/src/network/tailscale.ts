import { spawn } from "node:child_process";
import { createConnection } from "node:net";
import { TailscaleEnvironmentInfo } from "@codeden/contracts";
import { isVpnRange } from "./addresses";

export type TailscaleStderrDiagnostic =
  | "no-existing-handler"
  | "not-logged-in"
  | "not-running"
  | "permission-denied"
  | "unsupported-target"
  | "unknown";

export type TailscaleRootHolder = "none" | "ours" | "dead" | "other" | "unreadable";

export interface TailscaleCommandResult {
  readonly code: number | null;
  readonly stdout: string;
  readonly stderr: string;
  readonly timedOut: boolean;
}

export type TailscaleCommandRunner = (
  args: readonly string[],
  opts: { timeoutMs: number },
) => Promise<TailscaleCommandResult>;

export type TailscaleEnvironmentProbe = (
  url: string,
  opts: { timeoutMs: number },
) => Promise<{ ok: boolean; body?: unknown }>;

export type TailscalePortProbe = (port: number, timeoutMs: number) => Promise<boolean>;

export interface TailscalePreflightInfo {
  readonly magicDnsName: string;
  readonly tailscaleIps: readonly string[];
  readonly httpsServeEnabled: boolean;
}

export interface TailscaleServeAdapterOptions {
  readonly runCommand?: TailscaleCommandRunner;
  readonly probeEnvironment?: TailscaleEnvironmentProbe;
  readonly probeLoopbackPort?: TailscalePortProbe;
  readonly commandTimeoutMs?: number;
  readonly probeTimeoutMs?: number;
}

const DEFAULT_COMMAND_TIMEOUT_MS = 3_500;
const KILL_GRACE_MS = 500;
const DEFAULT_PROBE_TIMEOUT_MS = 2_500;
const MAX_OUTPUT_BYTES = 512 * 1024;
const PORT_PROBE_TIMEOUT_MS = 300;

export function classifyTailscaleStderr(stderr: string): TailscaleStderrDiagnostic {
  const lower = stderr.toLowerCase();
  if (
    lower.includes("no handler") ||
    lower.includes("not found") ||
    lower.includes("does not exist")
  ) {
    return "no-existing-handler";
  }
  if (
    lower.includes("not logged in") ||
    lower.includes("needs login") ||
    lower.includes("logged out") ||
    lower.includes("login required")
  ) {
    return "not-logged-in";
  }
  if (
    lower.includes("failed to connect to local tailscaled") ||
    lower.includes("tailscaled") ||
    lower.includes("not running") ||
    lower.includes("stopped")
  ) {
    return "not-running";
  }
  if (
    lower.includes("permission denied") ||
    lower.includes("access denied") ||
    lower.includes("must be root") ||
    lower.includes("operator")
  ) {
    return "permission-denied";
  }
  if (lower.includes("unsupported") || lower.includes("invalid target")) {
    return "unsupported-target";
  }
  return "unknown";
}

export class TailscaleCliError extends Error {
  readonly code: string;
  readonly stderrDiagnostic: TailscaleStderrDiagnostic;
  readonly cleanupIncomplete: boolean;

  constructor(
    code: string,
    message: string,
    stderrDiagnostic: TailscaleStderrDiagnostic,
    cleanupIncomplete = false,
  ) {
    super(message);
    this.name = "TailscaleCliError";
    this.code = code;
    this.stderrDiagnostic = stderrDiagnostic;
    this.cleanupIncomplete = cleanupIncomplete;
  }
}

export class TailscaleServeHttpsDisabledError extends TailscaleCliError {
  constructor() {
    super(
      "tailscale_https_disabled",
      "Tailscale HTTPS certificates are disabled on this tailnet.",
      "unknown",
    );
    this.name = "TailscaleServeHttpsDisabledError";
  }
}

export class TailscaleServeCollisionError extends TailscaleCliError {
  readonly holder: "other" | "unreadable";

  constructor(holder: "other" | "unreadable", servePort: number) {
    super(
      holder === "other" ? "tailscale_route_in_use" : "tailscale_status_unreadable",
      holder === "other"
        ? `Tailscale Serve port ${servePort} is already owned by another live service.`
        : `Tailscale Serve status for port ${servePort} could not be parsed safely.`,
      "unknown",
    );
    this.name = "TailscaleServeCollisionError";
    this.holder = holder;
  }
}

export class TailscaleProbeMismatchError extends TailscaleCliError {
  constructor(
    message = "Tailscale Serve self-probe did not reach this AgentFlow Desk instance.",
    cleanupIncomplete = false,
  ) {
    super("tailscale_probe_mismatch", message, "unknown", cleanupIncomplete);
    this.name = "TailscaleProbeMismatchError";
  }
}

export function formatTailscaleHost(magicDnsName: string, servePort: number): string {
  const host = magicDnsName.replace(/\.$/, "").toLowerCase();
  return servePort === 443 ? host : `${host}:${servePort}`;
}

export function formatTailscaleBaseUrl(magicDnsName: string, servePort: number): string {
  return `https://${formatTailscaleHost(magicDnsName, servePort)}`;
}

export function parseTailscaleStatus(jsonText: string): TailscalePreflightInfo {
  let parsed: unknown;
  try {
    parsed = JSON.parse(jsonText);
  } catch {
    throw new TailscaleCliError(
      "tailscale_status_invalid",
      "Tailscale status returned unreadable JSON.",
      "unknown",
    );
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new TailscaleCliError(
      "tailscale_status_invalid",
      "Tailscale status payload is malformed.",
      "unknown",
    );
  }
  const rec = parsed as Record<string, unknown>;
  if (rec.BackendState !== "Running") {
    throw new TailscaleCliError(
      "tailscale_not_running",
      "Tailscale daemon is not running.",
      "not-running",
    );
  }
  const self =
    rec.Self && typeof rec.Self === "object" && !Array.isArray(rec.Self)
      ? (rec.Self as Record<string, unknown>)
      : undefined;
  const rawDns = typeof self?.DNSName === "string" ? self.DNSName.trim().replace(/\.$/, "") : "";
  if (!rawDns) {
    throw new TailscaleCliError(
      "tailscale_magicdns_missing",
      "Tailscale MagicDNS name is unavailable.",
      "unknown",
    );
  }
  const rawIps = Array.isArray(self?.TailscaleIPs) ? self.TailscaleIPs : [];
  const tailscaleIps = rawIps
    .filter((ip): ip is string => typeof ip === "string")
    .filter((ip) => isVpnRange(ip));
  const capMap =
    self?.CapMap && typeof self.CapMap === "object" && !Array.isArray(self.CapMap)
      ? (self.CapMap as Record<string, unknown>)
      : {};
  return {
    magicDnsName: rawDns.toLowerCase(),
    tailscaleIps,
    httpsServeEnabled: Object.hasOwn(capMap, "https"),
  };
}

function parseLoopbackProxyPort(proxyTarget: string): number | null {
  try {
    const url = new URL(proxyTarget);
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    if (url.hostname !== "127.0.0.1" && url.hostname !== "localhost" && url.hostname !== "[::1]") {
      return null;
    }
    const port = Number(url.port);
    return Number.isInteger(port) && port >= 1 && port <= 65535 ? port : null;
  } catch {
    return null;
  }
}

export async function parseTailscaleServeRootHolder(
  jsonText: string,
  opts: {
    magicDnsName: string;
    servePort: number;
    targetPort: number;
    probeLoopbackPort: TailscalePortProbe;
  },
): Promise<TailscaleRootHolder> {
  const trimmed = jsonText.trim();
  if (!trimmed || trimmed === "{}") return "none";
  let parsed: unknown;
  try {
    parsed = JSON.parse(trimmed);
  } catch {
    return "unreadable";
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    return "unreadable";
  }
  const rec = parsed as Record<string, unknown>;
  const web =
    rec.Web && typeof rec.Web === "object" && !Array.isArray(rec.Web)
      ? (rec.Web as Record<string, unknown>)
      : undefined;
  const tcp =
    rec.TCP && typeof rec.TCP === "object" && !Array.isArray(rec.TCP)
      ? (rec.TCP as Record<string, unknown>)
      : undefined;
  if (!web && !tcp) return "none";

  const portKey = String(opts.servePort);
  const tcpEntry = tcp?.[portKey];
  if (tcpEntry && typeof tcpEntry === "object" && !Array.isArray(tcpEntry)) {
    const tcpRec = tcpEntry as Record<string, unknown>;
    if (tcpRec.TCPForward !== undefined || tcpRec.TerminateTLS !== undefined) {
      return "other";
    }
  }

  const hostPortKey = `${opts.magicDnsName.replace(/\.$/, "").toLowerCase()}:${opts.servePort}`;
  if (!web) return "none";
  const matchedEntry = Object.entries(web).find(([k]) => k.toLowerCase() === hostPortKey)?.[1];
  if (matchedEntry === undefined) return "none";
  if (!matchedEntry || typeof matchedEntry !== "object" || Array.isArray(matchedEntry)) {
    return "unreadable";
  }
  const handlers = (matchedEntry as Record<string, unknown>).Handlers;
  if (!handlers || typeof handlers !== "object" || Array.isArray(handlers)) {
    return "unreadable";
  }
  const rootHandler = (handlers as Record<string, unknown>)["/"];
  if (rootHandler === undefined) return "none";
  if (!rootHandler || typeof rootHandler !== "object" || Array.isArray(rootHandler)) {
    return "unreadable";
  }
  const proxy = (rootHandler as Record<string, unknown>).Proxy;
  if (typeof proxy !== "string" || proxy.length === 0) return "other";
  const proxyPort = parseLoopbackProxyPort(proxy);
  if (proxyPort === null) return "other";
  if (proxyPort === opts.targetPort) return "ours";
  const alive = await opts.probeLoopbackPort(proxyPort, PORT_PROBE_TIMEOUT_MS);
  return alive ? "other" : "dead";
}

export function defaultRunTailscaleCommand(
  args: readonly string[],
  opts: { timeoutMs: number },
): Promise<TailscaleCommandResult> {
  const bin = process.platform === "win32" ? "tailscale.exe" : "tailscale";
  return new Promise((resolve) => {
    const child = spawn(bin, [...args], { stdio: ["ignore", "pipe", "pipe"] });
    let stdout = "";
    let stderr = "";
    let timedOut = false;
    let settled = false;
    let killTimer: NodeJS.Timeout | undefined;

    const finish = (code: number | null) => {
      if (settled) return;
      settled = true;
      clearTimeout(timeoutTimer);
      if (killTimer) clearTimeout(killTimer);
      resolve({ code, stdout, stderr, timedOut });
    };

    const appendCapped = (current: string, chunk: Buffer): string => {
      const next = current + chunk.toString("utf8");
      return next.length > MAX_OUTPUT_BYTES ? next.slice(0, MAX_OUTPUT_BYTES) : next;
    };

    child.stdout?.on("data", (chunk: Buffer) => {
      stdout = appendCapped(stdout, chunk);
    });
    child.stderr?.on("data", (chunk: Buffer) => {
      stderr = appendCapped(stderr, chunk);
    });
    child.on("error", (err: NodeJS.ErrnoException) => {
      stderr = err.code === "ENOENT" ? "tailscaled not running" : "unknown";
      finish(1);
    });
    child.on("close", (code) => finish(code));

    const timeoutTimer = setTimeout(() => {
      timedOut = true;
      try {
        child.kill("SIGTERM");
      } catch {}
      killTimer = setTimeout(() => {
        try {
          child.kill("SIGKILL");
        } catch {}
        finish(null);
      }, KILL_GRACE_MS);
      killTimer.unref();
    }, opts.timeoutMs);
    timeoutTimer.unref();
  });
}

export async function defaultProbeEnvironment(
  url: string,
  opts: { timeoutMs: number },
): Promise<{ ok: boolean; body?: unknown }> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), opts.timeoutMs);
  timer.unref();
  try {
    const res = await fetch(url, { signal: controller.signal, redirect: "error" });
    if (!res.ok) return { ok: false };
    return { ok: true, body: await res.json() };
  } catch {
    return { ok: false };
  } finally {
    clearTimeout(timer);
  }
}

export function defaultProbeLoopbackPort(port: number, timeoutMs: number): Promise<boolean> {
  return new Promise((resolve) => {
    const socket = createConnection({ host: "127.0.0.1", port });
    const done = (alive: boolean) => {
      socket.removeAllListeners();
      socket.destroy();
      resolve(alive);
    };
    socket.setTimeout(timeoutMs);
    socket.once("connect", () => done(true));
    socket.once("timeout", () => done(false));
    socket.once("error", () => done(false));
  });
}

export class TailscaleServeAdapter {
  private readonly runCommand: TailscaleCommandRunner;
  private readonly probeEnvironment: TailscaleEnvironmentProbe;
  private readonly probeLoopbackPort: TailscalePortProbe;
  private readonly commandTimeoutMs: number;
  private readonly probeTimeoutMs: number;

  constructor(opts: TailscaleServeAdapterOptions = {}) {
    this.runCommand = opts.runCommand ?? defaultRunTailscaleCommand;
    this.probeEnvironment = opts.probeEnvironment ?? defaultProbeEnvironment;
    this.probeLoopbackPort = opts.probeLoopbackPort ?? defaultProbeLoopbackPort;
    this.commandTimeoutMs = opts.commandTimeoutMs ?? DEFAULT_COMMAND_TIMEOUT_MS;
    this.probeTimeoutMs = opts.probeTimeoutMs ?? DEFAULT_PROBE_TIMEOUT_MS;
  }

  async preflight(): Promise<TailscalePreflightInfo> {
    const res = await this.runCommand(["status", "--json"], {
      timeoutMs: this.commandTimeoutMs,
    });
    if (res.timedOut) {
      throw new TailscaleCliError(
        "tailscale_timeout",
        "Tailscale status check timed out.",
        "not-running",
      );
    }
    if (res.code !== 0) {
      const diag = classifyTailscaleStderr(res.stderr);
      throw new TailscaleCliError(
        "tailscale_status_failed",
        `Tailscale status failed (${diag}).`,
        diag,
      );
    }
    const info = parseTailscaleStatus(res.stdout);
    if (!info.httpsServeEnabled) {
      throw new TailscaleServeHttpsDisabledError();
    }
    return info;
  }

  async checkRootHolder(opts: {
    magicDnsName: string;
    servePort: number;
    targetPort: number;
  }): Promise<TailscaleRootHolder> {
    const res = await this.runCommand(["serve", "status", "--json"], {
      timeoutMs: this.commandTimeoutMs,
    });
    if (res.timedOut || res.code !== 0) {
      const diag = classifyTailscaleStderr(res.stderr);
      if (diag === "no-existing-handler") return "none";
      return "unreadable";
    }
    return parseTailscaleServeRootHolder(res.stdout, {
      ...opts,
      probeLoopbackPort: this.probeLoopbackPort,
    });
  }

  async configureAndProbeServe(opts: {
    magicDnsName: string;
    servePort: number;
    targetPort: number;
    expectedEnvironmentId: string;
  }): Promise<{ magicDnsName: string; baseUrl: string }> {
    const serveRes = await this.runCommand(
      ["serve", "--bg", `--https=${opts.servePort}`, `http://127.0.0.1:${opts.targetPort}`],
      { timeoutMs: this.commandTimeoutMs },
    );
    if (serveRes.timedOut || serveRes.code !== 0) {
      const diag = classifyTailscaleStderr(serveRes.stderr);
      let cleanupIncomplete = false;
      if (serveRes.timedOut) {
        const cleaned = await this.disableServe({
          magicDnsName: opts.magicDnsName,
          servePort: opts.servePort,
          targetPort: opts.targetPort,
        }).catch(() => false);
        cleanupIncomplete = !cleaned;
      }
      throw new TailscaleCliError(
        "tailscale_serve_failed",
        `Tailscale serve configuration failed (${diag}).`,
        diag,
        cleanupIncomplete,
      );
    }

    const baseUrl = formatTailscaleBaseUrl(opts.magicDnsName, opts.servePort);
    const probe = await this.probeEnvironment(`${baseUrl}/.well-known/afdesk/environment`, {
      timeoutMs: this.probeTimeoutMs,
    });
    const parsed = probe.ok ? TailscaleEnvironmentInfo.safeParse(probe.body) : undefined;
    if (!parsed?.success || parsed.data.environmentId !== opts.expectedEnvironmentId) {
      const cleaned = await this.disableServe({
        magicDnsName: opts.magicDnsName,
        servePort: opts.servePort,
        targetPort: opts.targetPort,
      }).catch(() => false);
      throw new TailscaleProbeMismatchError(undefined, !cleaned);
    }
    return { magicDnsName: opts.magicDnsName, baseUrl };
  }

  async enableServe(opts: {
    servePort: number;
    targetPort: number;
    expectedEnvironmentId: string;
  }): Promise<{ magicDnsName: string; baseUrl: string }> {
    const info = await this.preflight();
    const holder = await this.checkRootHolder({
      magicDnsName: info.magicDnsName,
      servePort: opts.servePort,
      targetPort: opts.targetPort,
    });
    if (holder === "other" || holder === "unreadable") {
      throw new TailscaleServeCollisionError(holder, opts.servePort);
    }
    return this.configureAndProbeServe({
      magicDnsName: info.magicDnsName,
      servePort: opts.servePort,
      targetPort: opts.targetPort,
      expectedEnvironmentId: opts.expectedEnvironmentId,
    });
  }

  async disableServe(opts: {
    magicDnsName: string;
    servePort: number;
    targetPort: number;
  }): Promise<boolean> {
    const holder = await this.checkRootHolder(opts);
    if (holder === "unreadable") return false;
    if (holder !== "ours") return true;
    const res = await this.runCommand(
      ["serve", `--https=${opts.servePort}`, "--set-path=/", "off"],
      { timeoutMs: this.commandTimeoutMs },
    );
    return !res.timedOut && res.code === 0;
  }
}
