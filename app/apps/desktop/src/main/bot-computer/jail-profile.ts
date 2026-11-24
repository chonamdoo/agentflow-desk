import { createHash, timingSafeEqual } from "node:crypto";
import { readFileSync, realpathSync } from "node:fs";
import { isAbsolute, join, posix } from "node:path";

export type JailPlatform = "darwin" | "linux" | "win32";

export interface PinnedExecutable {
  path: string;
  realpath: string;
  sha256: string;
}

export interface JailProfileOptions {
  platform: JailPlatform;
  botId: string;
  workspaceDir: string;
  proxyHost?: string;
  proxyPort: number;
  proxyUnixSocketPath?: string;
  proxyNamedPipePath?: string;
  executable: PinnedExecutable;
  args: readonly string[];
  allowedEnv?: Record<string, string>;
  emptyProfileForTest?: boolean;
}

export interface SeatbeltJailSpec {
  platform: "darwin";
  launcher: "/usr/bin/sandbox-exec";
  args: readonly string[];
  env: Readonly<Record<string, string>>;
  profileText: string;
}

export interface BwrapJailSpec {
  platform: "linux";
  launcher: "/usr/bin/bwrap";
  args: readonly string[];
  env: Readonly<Record<string, string>>;
}

export interface WindowsAppContainerSpec {
  platform: "win32";
  executablePath: string;
  args: readonly string[];
  env: Readonly<Record<string, string>>;
  appContainer: {
    profileName: string;
    capabilities: readonly string[];
    internetClientEnabled: false;
    workspaceWritablePath: string;
    denySubpaths: readonly string[];
    namedPipeProxy: string;
  };
  jobObject: {
    killOnJobClose: true;
    activeProcessLimit: number;
    memoryLimitBytes: number;
    uiRestrictions: true;
  };
}

export type Tier1JailSpec = SeatbeltJailSpec | BwrapJailSpec | WindowsAppContainerSpec;

export interface BotPartitionConfig {
  partition: string;
  proxyRules: string;
  proxyBypassRules: string;
  downloadsDir: string;
  denyAllPermissions: true;
  webPreferences: {
    webSecurity: true;
    nodeIntegration: false;
    contextIsolation: true;
    sandbox: true;
  };
}

export interface PinFsOps {
  realpathSync: (filePath: string) => string;
  readFileSync: (filePath: string) => Buffer;
}

export class JailProfileError extends Error {
  readonly code:
    | "E_INVALID_WORKSPACE"
    | "E_INVALID_PROXY"
    | "E_INVALID_ENV"
    | "E_INVALID_PIN"
    | "E_INSECURE_PROFILE";

  constructor(
    code:
      | "E_INVALID_WORKSPACE"
      | "E_INVALID_PROXY"
      | "E_INVALID_ENV"
      | "E_INVALID_PIN"
      | "E_INSECURE_PROFILE",
    message: string,
  ) {
    super(message);
    this.name = "JailProfileError";
    this.code = code;
  }
}

const SAFE_BOT_ID_RE = /^[a-zA-Z0-9_-]{1,64}$/;
const SHA256_HEX_RE = /^[0-9a-f]{64}$/;
const DANGEROUS_ENV_KEYS = new Set([
  "PATH",
  "LD_PRELOAD",
  "LD_LIBRARY_PATH",
  "DYLD_INSERT_LIBRARIES",
  "DYLD_LIBRARY_PATH",
  "DYLD_FRAMEWORK_PATH",
  "NODE_OPTIONS",
  "ELECTRON_RUN_AS_NODE",
  "BASH_ENV",
  "ENV",
  "IFS",
]);

function assertSafeBotId(botId: string): string {
  const trimmed = botId.trim();
  if (!SAFE_BOT_ID_RE.test(trimmed)) {
    throw new JailProfileError("E_INVALID_WORKSPACE", `Invalid botId "${botId}"`);
  }
  return trimmed;
}

function assertSafeWorkspace(workspaceDir: string, platform: JailPlatform): string {
  if (!workspaceDir || /[\0\r\n"]/.test(workspaceDir)) {
    throw new JailProfileError("E_INVALID_WORKSPACE", "Workspace path contains illegal characters");
  }
  const normalizedPosix = workspaceDir.replace(/\\/g, "/");
  if (platform === "win32") {
    if (!/^[a-zA-Z]:[\\/]/.test(workspaceDir)) {
      throw new JailProfileError(
        "E_INVALID_WORKSPACE",
        "Windows workspace must be an absolute drive path",
      );
    }
  } else if (!isAbsolute(workspaceDir)) {
    throw new JailProfileError("E_INVALID_WORKSPACE", "Workspace path must be absolute");
  }
  if (normalizedPosix.split("/").includes("..")) {
    throw new JailProfileError("E_INVALID_WORKSPACE", "Workspace path must not contain ..");
  }
  if (
    /(^|\/)\.agent-flow(\/|$)/.test(normalizedPosix) ||
    /(^|\/)\.git(\/|$)/.test(normalizedPosix)
  ) {
    throw new JailProfileError(
      "E_INVALID_WORKSPACE",
      "Workspace path must not point inside .agent-flow or .git",
    );
  }
  return workspaceDir;
}

function assertLoopbackProxy(
  proxyHost: string | undefined,
  proxyPort: number,
): { host: string; port: number } {
  const host = (proxyHost ?? "127.0.0.1").trim();
  if (host !== "127.0.0.1" && host !== "::1") {
    throw new JailProfileError("E_INVALID_PROXY", `Proxy host must be loopback, got "${host}"`);
  }
  if (!Number.isInteger(proxyPort) || proxyPort < 1 || proxyPort > 65535) {
    throw new JailProfileError("E_INVALID_PROXY", `Invalid proxy port ${proxyPort}`);
  }
  return { host, port: proxyPort };
}

function buildCleanEnv(allowedEnv?: Record<string, string>): Readonly<Record<string, string>> {
  const out: Record<string, string> = {
    LC_ALL: "C",
    LANG: "C",
  };
  for (const [k, v] of Object.entries(allowedEnv ?? {})) {
    const upper = k.toUpperCase();
    if (DANGEROUS_ENV_KEYS.has(upper)) {
      throw new JailProfileError("E_INVALID_ENV", `Forbidden jail env override "${k}"`);
    }
    if (/[\0\r\n]/.test(k) || /[\0]/.test(v)) {
      throw new JailProfileError("E_INVALID_ENV", `Invalid characters in env "${k}"`);
    }
    out[k] = v;
  }
  return out;
}

function escapeSeatbeltString(raw: string): string {
  return raw.replace(/\\/g, "\\\\").replace(/"/g, '\\"');
}

export function verifyPinnedExecutable(
  pin: PinnedExecutable,
  fsOps: PinFsOps = { realpathSync, readFileSync },
): void {
  if (!pin.path || !pin.realpath || !isAbsolute(pin.realpath)) {
    throw new JailProfileError("E_INVALID_PIN", "Pinned executable realpath must be absolute");
  }
  if (!SHA256_HEX_RE.test(pin.sha256)) {
    throw new JailProfileError(
      "E_INVALID_PIN",
      "Pinned executable sha256 must be 64 lowercase hex chars",
    );
  }
  let resolvedPath: string;
  try {
    resolvedPath = fsOps.realpathSync(pin.path);
  } catch (err) {
    throw new JailProfileError(
      "E_INVALID_PIN",
      `Failed to resolve executable realpath: ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  if (resolvedPath !== pin.realpath) {
    throw new JailProfileError(
      "E_INVALID_PIN",
      `Executable realpath mismatch: expected "${pin.realpath}", got "${resolvedPath}"`,
    );
  }
  let binaryBytes: Buffer;
  try {
    binaryBytes = fsOps.readFileSync(resolvedPath);
  } catch (err) {
    throw new JailProfileError(
      "E_INVALID_PIN",
      `Failed to read pinned executable: ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  const actualHex = createHash("sha256").update(binaryBytes).digest("hex");
  const expectedBuf = Buffer.from(pin.sha256, "hex");
  const actualBuf = Buffer.from(actualHex, "hex");
  if (expectedBuf.length !== actualBuf.length || !timingSafeEqual(expectedBuf, actualBuf)) {
    throw new JailProfileError("E_INVALID_PIN", "Executable SHA-256 digest mismatch");
  }
}

export function buildSeatbeltProfile(opts: JailProfileOptions): SeatbeltJailSpec {
  assertSafeBotId(opts.botId);
  const workspace = assertSafeWorkspace(opts.workspaceDir, "darwin");
  const { host, port } = assertLoopbackProxy(opts.proxyHost, opts.proxyPort);
  const env = buildCleanEnv(opts.allowedEnv);
  if (!isAbsolute(opts.executable.realpath) || !SHA256_HEX_RE.test(opts.executable.sha256)) {
    throw new JailProfileError("E_INVALID_PIN", "Seatbelt requires an absolute pinned executable");
  }
  const escapedWorkspace = escapeSeatbeltString(workspace);
  const profileText = opts.emptyProfileForTest
    ? "(version 1)\n(allow default)\n"
    : [
        "(version 1)",
        "(deny default)",
        "(allow process-exec*)",
        "(allow process-fork)",
        "(allow sysctl-read)",
        "(allow file-read*)",
        '(deny file-write* (regex #"/\\.agent-flow(/|$)"))',
        '(deny file-write* (regex #"/\\.git/hooks(/|$)"))',
        `(allow file-write* (subpath "${escapedWorkspace}"))`,
        "(deny network*)",
        `(allow network-outbound (remote ip "${host}:${port}"))`,
      ].join("\n");
  return {
    platform: "darwin",
    launcher: "/usr/bin/sandbox-exec",
    args: ["-p", profileText, opts.executable.realpath, ...opts.args],
    env,
    profileText,
  };
}

export function buildBwrapCommand(opts: JailProfileOptions): BwrapJailSpec {
  assertSafeBotId(opts.botId);
  const workspace = assertSafeWorkspace(opts.workspaceDir, "linux");
  assertLoopbackProxy(opts.proxyHost, opts.proxyPort);
  const env = buildCleanEnv(opts.allowedEnv);
  if (!isAbsolute(opts.executable.realpath) || !SHA256_HEX_RE.test(opts.executable.sha256)) {
    throw new JailProfileError("E_INVALID_PIN", "bwrap requires an absolute pinned executable");
  }
  const socketPath = opts.proxyUnixSocketPath?.trim();
  if (!socketPath || !isAbsolute(socketPath) || /[\0\r\n]/.test(socketPath)) {
    throw new JailProfileError(
      "E_INVALID_PROXY",
      "Linux bwrap requires an absolute proxyUnixSocketPath",
    );
  }
  const args: string[] = opts.emptyProfileForTest
    ? [opts.executable.realpath, ...opts.args]
    : [
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--bind",
        workspace,
        workspace,
        "--tmpfs",
        posix.join(workspace, ".agent-flow"),
        "--ro-bind",
        socketPath,
        socketPath,
        "--",
        opts.executable.realpath,
        ...opts.args,
      ];
  return {
    platform: "linux",
    launcher: "/usr/bin/bwrap",
    args,
    env,
  };
}

export function buildWindowsAppContainerSpec(opts: JailProfileOptions): WindowsAppContainerSpec {
  const botId = assertSafeBotId(opts.botId);
  const workspace = assertSafeWorkspace(opts.workspaceDir, "win32");
  assertLoopbackProxy(opts.proxyHost, opts.proxyPort);
  const env = buildCleanEnv(opts.allowedEnv);
  if (
    !SHA256_HEX_RE.test(opts.executable.sha256) ||
    !/^[a-zA-Z]:[\\/]/.test(opts.executable.realpath)
  ) {
    throw new JailProfileError(
      "E_INVALID_PIN",
      "Windows AppContainer requires an absolute pinned executable",
    );
  }
  const pipePath = opts.proxyNamedPipePath?.trim();
  if (!pipePath?.startsWith("\\\\.\\pipe\\")) {
    throw new JailProfileError(
      "E_INVALID_PROXY",
      "Windows AppContainer requires a \\\\.\\pipe\\ proxy path",
    );
  }
  return {
    platform: "win32",
    executablePath: opts.executable.realpath,
    args: [...opts.args],
    env,
    appContainer: {
      profileName: `AgentFlow.Bot.${botId}`,
      capabilities: [],
      internetClientEnabled: false,
      workspaceWritablePath: workspace,
      denySubpaths: opts.emptyProfileForTest ? [] : [".agent-flow", ".git/hooks"],
      namedPipeProxy: pipePath,
    },
    jobObject: {
      killOnJobClose: true,
      activeProcessLimit: 32,
      memoryLimitBytes: 1024 * 1024 * 1024,
      uiRestrictions: true,
    },
  };
}

export function buildTier1JailSpec(opts: JailProfileOptions): Tier1JailSpec {
  switch (opts.platform) {
    case "darwin":
      return buildSeatbeltProfile(opts);
    case "linux":
      return buildBwrapCommand(opts);
    case "win32":
      return buildWindowsAppContainerSpec(opts);
  }
}

export function validateJailProfileInvariants(spec: Tier1JailSpec): void {
  if (spec.platform === "darwin") {
    if (!spec.profileText.includes("(deny default)")) {
      throw new JailProfileError("E_INSECURE_PROFILE", "Seatbelt profile missing (deny default)");
    }
    if (!spec.profileText.includes('(deny file-write* (regex #"/\\.agent-flow(/|$)"))')) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        "Seatbelt profile missing .agent-flow write deny",
      );
    }
    if (!spec.profileText.includes("(deny network*)")) {
      throw new JailProfileError("E_INSECURE_PROFILE", "Seatbelt profile missing (deny network*)");
    }
    if (!spec.profileText.includes('(allow network-outbound (remote ip "127.0.0.1:')) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        "Seatbelt profile missing loopback proxy egress rule",
      );
    }
    return;
  }
  if (spec.platform === "linux") {
    for (const requiredFlag of [
      "--unshare-all",
      "--die-with-parent",
      "--new-session",
      "--clearenv",
    ]) {
      if (!spec.args.includes(requiredFlag)) {
        throw new JailProfileError(
          "E_INSECURE_PROFILE",
          `bwrap missing required flag ${requiredFlag}`,
        );
      }
    }
    if (!spec.args.some((arg) => arg.endsWith("/.agent-flow"))) {
      throw new JailProfileError("E_INSECURE_PROFILE", "bwrap missing .agent-flow mount isolation");
    }
    return;
  }
  if (spec.appContainer.internetClientEnabled !== false) {
    throw new JailProfileError(
      "E_INSECURE_PROFILE",
      "Windows AppContainer must disable internetClient",
    );
  }
  if (!spec.appContainer.denySubpaths.includes(".agent-flow")) {
    throw new JailProfileError(
      "E_INSECURE_PROFILE",
      "Windows AppContainer missing .agent-flow deny subpath",
    );
  }
  if (!spec.jobObject.killOnJobClose) {
    throw new JailProfileError(
      "E_INSECURE_PROFILE",
      "Windows JobObject must enable killOnJobClose",
    );
  }
}

export function buildBotPartitionConfig(
  botId: string,
  workspaceDir: string,
  proxyPort: number,
  proxyHost = "127.0.0.1",
): BotPartitionConfig {
  const safeId = assertSafeBotId(botId);
  const { host, port } = assertLoopbackProxy(proxyHost, proxyPort);
  if (!workspaceDir || /[\0\r\n]/.test(workspaceDir)) {
    throw new JailProfileError("E_INVALID_WORKSPACE", "Invalid workspaceDir for bot partition");
  }
  return {
    partition: `persist:bot-${safeId}`,
    proxyRules: `http=${host}:${port};https=${host}:${port}`,
    proxyBypassRules: "<-loopback>",
    downloadsDir: join(workspaceDir, "_downloads"),
    denyAllPermissions: true,
    webPreferences: {
      webSecurity: true,
      nodeIntegration: false,
      contextIsolation: true,
      sandbox: true,
    },
  };
}
