import { createHash, timingSafeEqual } from "node:crypto";
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import { isAbsolute, join, posix } from "node:path";

export type JailPlatform = "darwin" | "linux" | "win32";

export interface PinnedExecutable {
  path: string;
  realpath: string;
  sha256: string;
}

export interface PinFsOps {
  realpathSync: (filePath: string) => string;
  readFileSync: (filePath: string) => Buffer;
  existsSync?: (filePath: string) => boolean;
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
  fsOps?: PinFsOps;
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
  webrtcIPHandlingPolicy: "disable_non_proxied_udp";
  webPreferences: {
    webSecurity: true;
    nodeIntegration: false;
    contextIsolation: true;
    sandbox: true;
  };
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
  "NODE_OPTIONS",
  "NODE_PATH",
  "PYTHONPATH",
  "PYTHONSTARTUP",
  "PERL5OPT",
  "PERL5LIB",
  "RUBYOPT",
  "ELECTRON_RUN_AS_NODE",
  "BASH_ENV",
  "ENV",
  "IFS",
  "GCONV_PATH",
  "SHELLOPTS",
  "PS4",
  "CDPATH",
]);
const DANGEROUS_ENV_PREFIXES = ["DYLD_", "LD_"];
const SEATBELT_SECRET_READ_DENY_REGEX =
  '#"/(?:\\.ssh|\\.aws|\\.gnupg|\\.kube|\\.config/gh|\\.config/gcloud|\\.docker|\\.npmrc|\\.pypirc|\\.netrc|\\.claude|\\.codex|\\.agent-flow|Library/Keychains)(/|$)"';

function assertSafeBotId(botId: string): string {
  const trimmed = botId.trim();
  if (!SAFE_BOT_ID_RE.test(trimmed)) {
    throw new JailProfileError("E_INVALID_WORKSPACE", `Invalid botId "${botId}"`);
  }
  return trimmed;
}

function assertSafeWorkspace(
  workspaceDir: string,
  platform: JailPlatform,
  fsOps: PinFsOps,
): string {
  if (!workspaceDir || /[\0\r\n"]/.test(workspaceDir)) {
    throw new JailProfileError("E_INVALID_WORKSPACE", "Workspace path contains illegal characters");
  }
  let resolved = workspaceDir;
  if (platform !== "win32") {
    if (!isAbsolute(workspaceDir)) {
      throw new JailProfileError("E_INVALID_WORKSPACE", "Workspace path must be absolute");
    }
    const existsCheck = fsOps.existsSync ?? existsSync;
    if (existsCheck(workspaceDir)) {
      try {
        resolved = fsOps.realpathSync(workspaceDir);
      } catch {
        resolved = workspaceDir;
      }
    }
  } else if (!/^[a-zA-Z]:[\\/]/.test(workspaceDir)) {
    throw new JailProfileError(
      "E_INVALID_WORKSPACE",
      "Windows workspace must be an absolute drive path",
    );
  }
  const normalizedPosix = resolved.replace(/\\/g, "/").replace(/\/+$/, "") || "/";
  if (normalizedPosix === "/" || /^[a-zA-Z]:$/.test(normalizedPosix)) {
    throw new JailProfileError("E_INVALID_WORKSPACE", "Workspace path must not be filesystem root");
  }
  const home = homedir().replace(/\\/g, "/").replace(/\/+$/, "");
  if (home && normalizedPosix === home) {
    throw new JailProfileError(
      "E_INVALID_WORKSPACE",
      "Workspace path must not be user home directory",
    );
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
  return resolved;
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
    if (
      DANGEROUS_ENV_KEYS.has(upper) ||
      DANGEROUS_ENV_PREFIXES.some((prefix) => upper.startsWith(prefix)) ||
      upper === "NO_PROXY" ||
      upper.endsWith("_PROXY")
    ) {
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

function defaultFsOps(): PinFsOps {
  return { realpathSync, readFileSync, existsSync };
}

export function verifyPinnedExecutable(
  pin: PinnedExecutable,
  fsOps: PinFsOps = defaultFsOps(),
): void {
  const winAbs = /^[a-zA-Z]:[\\/]/.test(pin.realpath);
  if (!pin.path || !pin.realpath || (!isAbsolute(pin.realpath) && !winAbs)) {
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
  const fsOps = opts.fsOps ?? defaultFsOps();
  assertSafeBotId(opts.botId);
  const workspace = assertSafeWorkspace(opts.workspaceDir, "darwin", fsOps);
  const { port } = assertLoopbackProxy(opts.proxyHost, opts.proxyPort);
  const env = buildCleanEnv(opts.allowedEnv);
  verifyPinnedExecutable(opts.executable, fsOps);

  const escapedWorkspace = escapeSeatbeltString(workspace);
  const escapedExec = escapeSeatbeltString(opts.executable.realpath);
  const profileText = [
    "(version 1)",
    "(deny default)",
    "(allow process-fork)",
    `(allow process-exec (literal "${escapedExec}"))`,
    "(allow sysctl-read)",
    "(allow mach-lookup)",
    "(allow file-read*)",
    `(deny file-read* (regex ${SEATBELT_SECRET_READ_DENY_REGEX}))`,
    `(allow file-write* (subpath "${escapedWorkspace}"))`,
    '(deny file-write* (regex #"/\\.agent-flow(/|$)"))',
    '(deny file-write* (regex #"/\\.git/hooks(/|$)"))',
    "(deny network*)",
    `(allow network-outbound (remote ip "localhost:${port}"))`,
  ].join("\n");

  const spec: SeatbeltJailSpec = {
    platform: "darwin",
    launcher: "/usr/bin/sandbox-exec",
    args: ["-p", profileText, opts.executable.realpath, ...opts.args],
    env,
    profileText,
  };
  validateJailProfileInvariants(spec);
  return spec;
}

export function buildBwrapCommand(opts: JailProfileOptions): BwrapJailSpec {
  const fsOps = opts.fsOps ?? defaultFsOps();
  assertSafeBotId(opts.botId);
  const workspace = assertSafeWorkspace(opts.workspaceDir, "linux", fsOps);
  assertLoopbackProxy(opts.proxyHost, opts.proxyPort);
  const env = buildCleanEnv(opts.allowedEnv);
  verifyPinnedExecutable(opts.executable, fsOps);

  const socketPath = opts.proxyUnixSocketPath?.trim();
  if (!socketPath || !isAbsolute(socketPath) || /[\0\r\n]/.test(socketPath)) {
    throw new JailProfileError(
      "E_INVALID_PROXY",
      "Linux bwrap requires an absolute proxyUnixSocketPath",
    );
  }
  const envArgs: string[] = [];
  for (const [k, v] of Object.entries(env)) {
    envArgs.push("--setenv", k, v);
  }
  const args: string[] = [
    "--unshare-all",
    "--die-with-parent",
    "--new-session",
    "--clearenv",
    ...envArgs,
    "--ro-bind",
    "/usr",
    "/usr",
    "--ro-bind",
    "/lib",
    "/lib",
    "--ro-bind-try",
    "/lib64",
    "/lib64",
    "--ro-bind",
    "/bin",
    "/bin",
    "--ro-bind-try",
    "/etc/ssl",
    "/etc/ssl",
    "--dev",
    "/dev",
    "--proc",
    "/proc",
    "--tmpfs",
    "/tmp",
    "--bind",
    workspace,
    workspace,
    "--tmpfs",
    posix.join(workspace, ".agent-flow"),
    "--tmpfs",
    posix.join(workspace, ".git/hooks"),
    "--ro-bind",
    opts.executable.realpath,
    opts.executable.realpath,
    "--ro-bind",
    socketPath,
    socketPath,
    "--",
    opts.executable.realpath,
    ...opts.args,
  ];
  const spec: BwrapJailSpec = {
    platform: "linux",
    launcher: "/usr/bin/bwrap",
    args,
    env,
  };
  validateJailProfileInvariants(spec);
  return spec;
}

export function buildWindowsAppContainerSpec(opts: JailProfileOptions): WindowsAppContainerSpec {
  const fsOps = opts.fsOps ?? defaultFsOps();
  const botId = assertSafeBotId(opts.botId);
  const workspace = assertSafeWorkspace(opts.workspaceDir, "win32", fsOps);
  assertLoopbackProxy(opts.proxyHost, opts.proxyPort);
  const env = buildCleanEnv(opts.allowedEnv);
  verifyPinnedExecutable(opts.executable, fsOps);

  const pipePath = opts.proxyNamedPipePath?.trim();
  if (!pipePath?.startsWith("\\\\.\\pipe\\")) {
    throw new JailProfileError(
      "E_INVALID_PROXY",
      "Windows AppContainer requires a \\\\.\\pipe\\ proxy path",
    );
  }
  const spec: WindowsAppContainerSpec = {
    platform: "win32",
    executablePath: opts.executable.realpath,
    args: [...opts.args],
    env,
    appContainer: {
      profileName: `AgentFlow.Bot.${botId}`,
      capabilities: [],
      internetClientEnabled: false,
      workspaceWritablePath: workspace,
      denySubpaths: [".agent-flow", ".git/hooks"],
      namedPipeProxy: pipePath,
    },
    jobObject: {
      killOnJobClose: true,
      activeProcessLimit: 32,
      memoryLimitBytes: 1024 * 1024 * 1024,
      uiRestrictions: true,
    },
  };
  validateJailProfileInvariants(spec);
  return spec;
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
    const text = spec.profileText;
    if (!text.includes("(deny default)")) {
      throw new JailProfileError("E_INSECURE_PROFILE", "Seatbelt profile missing (deny default)");
    }
    if (text.includes("(allow process-exec*)")) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        "Seatbelt profile must not allow unrestricted process-exec*",
      );
    }
    const allowWriteIdx = text.indexOf("(allow file-write* (subpath ");
    const denyAfIdx = text.indexOf('(deny file-write* (regex #"/\\.agent-flow(/|$)"))');
    const denyHooksIdx = text.indexOf('(deny file-write* (regex #"/\\.git/hooks(/|$)"))');
    if (denyAfIdx < 0 || denyHooksIdx < 0) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        "Seatbelt profile missing .agent-flow or .git/hooks write deny",
      );
    }
    if (allowWriteIdx >= 0 && (denyAfIdx < allowWriteIdx || denyHooksIdx < allowWriteIdx)) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        "Seatbelt write deny rules must appear after workspace allow rule (last-match-wins)",
      );
    }
    const allowReadIdx = text.indexOf("(allow file-read*)");
    const denySecretIdx = text.indexOf("(deny file-read* (regex ");
    if (allowReadIdx >= 0 && (denySecretIdx < 0 || denySecretIdx < allowReadIdx)) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        "Seatbelt profile must deny secret directory reads after file-read*",
      );
    }
    const denyNetIdx = text.indexOf("(deny network*)");
    const allowProxyIdx = text.indexOf('(allow network-outbound (remote ip "localhost:');
    if (denyNetIdx < 0 || allowProxyIdx < 0 || allowProxyIdx < denyNetIdx) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        "Seatbelt profile missing (deny network*) followed by localhost proxy egress rule",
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
    for (let i = 0; i < spec.args.length - 2; i += 1) {
      const flag = spec.args[i];
      if ((flag === "--bind" || flag === "--ro-bind") && spec.args[i + 1] === "/") {
        throw new JailProfileError(
          "E_INSECURE_PROFILE",
          `bwrap must not bind entire host root (${flag} /)`,
        );
      }
    }
    if (!spec.args.some((arg) => arg.endsWith("/.agent-flow"))) {
      throw new JailProfileError("E_INSECURE_PROFILE", "bwrap missing .agent-flow mount isolation");
    }
    if (!spec.args.some((arg) => arg.endsWith("/.git/hooks"))) {
      throw new JailProfileError("E_INSECURE_PROFILE", "bwrap missing .git/hooks mount isolation");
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
  if (!spec.appContainer.denySubpaths.includes(".git/hooks")) {
    throw new JailProfileError(
      "E_INSECURE_PROFILE",
      "Windows AppContainer missing .git/hooks deny subpath",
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
  const formattedHost = host.includes(":") ? `[${host}]` : host;
  return {
    partition: `persist:bot-${safeId}`,
    proxyRules: `${formattedHost}:${port}`,
    proxyBypassRules: "<-loopback>",
    downloadsDir: join(workspaceDir, "_downloads"),
    denyAllPermissions: true,
    webrtcIPHandlingPolicy: "disable_non_proxied_udp",
    webPreferences: {
      webSecurity: true,
      nodeIntegration: false,
      contextIsolation: true,
      sandbox: true,
    },
  };
}
