import { createHash, timingSafeEqual } from "node:crypto";
import { existsSync, readdirSync, readFileSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import { isAbsolute, join, posix, relative } from "node:path";

export type JailPlatform = "darwin" | "linux" | "win32";

export interface PinnedExecutable {
  path: string;
  realpath: string;
  sha256: string;
}

export interface PinDirEntry {
  name: string;
  isDirectory: () => boolean;
  isSymbolicLink: () => boolean;
  isFile?: () => boolean;
}

export interface PinFsOps {
  realpathSync: (filePath: string) => string;
  readFileSync: (filePath: string) => Buffer;
  existsSync?: (filePath: string) => boolean;
  readdirSync?: (dirPath: string) => readonly PinDirEntry[];
}

export interface JailMountPlanData {
  readonly readOnlySubpaths?: readonly string[];
  readonly blockedSubpaths?: readonly string[];
}

export interface JailProfileOptions {
  platform: JailPlatform;
  botId: string;
  workspacesRoot: string;
  workspaceDir: string;
  proxyHost?: string;
  proxyPort: number;
  proxyUnixSocketPath?: string;
  proxyNamedPipePath?: string;
  executable: PinnedExecutable;
  args: readonly string[];
  allowedEnv?: Record<string, string>;
  fsOps?: PinFsOps;
  maxProtectedWalkDepth?: number;
  maxProtectedWalkEntries?: number;
  mountPlan?: JailMountPlanData;
}

export type GitIsolationScope = "recursive_regex" | "recursive_discovered_mounts" | "acl_subpath";

export interface SeatbeltJailSpec {
  platform: "darwin";
  launcher: "/usr/bin/sandbox-exec";
  args: readonly string[];
  env: Readonly<Record<string, string>>;
  profileText: string;
  gitIsolationScope: "recursive_regex";
}

export interface BwrapJailSpec {
  platform: "linux";
  launcher: "/usr/bin/bwrap";
  args: readonly string[];
  env: Readonly<Record<string, string>>;
  gitIsolationScope: "recursive_discovered_mounts";
}

export interface WindowsAppContainerSpec {
  platform: "win32";
  executablePath: string;
  args: readonly string[];
  env: Readonly<Record<string, string>>;
  gitIsolationScope: "acl_subpath";
  appContainer: {
    profileName: string;
    capabilities: readonly string[];
    internetClientEnabled: false;
    workspaceWritablePath: string;
    denySubpaths: readonly string[];
    readOnlySubpaths?: readonly string[];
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
const ALLOWED_ENV_EXACT_KEYS = new Set(["TZ", "TERM", "NO_COLOR", "COLORTERM", "LC_ALL", "LANG"]);
const ALLOWED_ENV_PREFIX_RE = /^BOT_[A-Z0-9_]{1,48}$/;
const FORBIDDEN_BOT_ENV_KEY_RE =
  /(?:^|_)(?:SECRET|TOKEN|KEY|PASSWORD|PASSWD|PASSPHRASE|CREDENTIAL|CREDENTIALS|AUTH|COOKIE|COOKIES|PRIVATE|SIGNING|VAULT|CERT)(?:$|_)/i;
const FORBIDDEN_ENV_SECRET_VALUE_PATTERNS: readonly RegExp[] = [
  /\bsk-(?:ant-|proj-|live-|test-)?[A-Za-z0-9_-]{16,}/,
  /\bsk_(?:live|test)_[A-Za-z0-9]{16,}/,
  /\bgh[pousr]_[A-Za-z0-9]{20,}/,
  /\bgithub_pat_[A-Za-z0-9_]{20,}/,
  /\b(?:AKIA|ASIA)[0-9A-Z]{16}\b/,
  /\bxox[baprs]-[A-Za-z0-9-]{10,}/,
  /\bAIza[0-9A-Za-z_-]{35}\b/,
  /\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}/,
  /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----/,
  /\b(?:[Bb]earer|[Bb]asic|BEARER|BASIC)\s+(?:(?=[A-Za-z0-9._~+/=-]*[0-9._~+/=-])|(?=[A-Za-z]*[a-z][A-Z])|(?=[A-Za-z]*[A-Z]{2}[a-z]))[A-Za-z0-9._~+/=-]{12,}/,
  /:\/\/[^/\s:@]+:[^/\s@]+@/,
  /\baf_(?:cap|tok)_[A-Za-z0-9._-]{8,}/,
];
const DEFAULT_PROTECTED_WALK_DEPTH = 16;
const DEFAULT_PROTECTED_WALK_ENTRIES = 100_000;
const MAX_ALLOWED_WALK_DEPTH = 32;
const MAX_ALLOWED_WALK_ENTRIES = 250_000;
const PROTECTED_DIR_NAMES = new Set([".git", ".agent-flow", "agent-flow"]);
const PROTECTED_PATH_SEGMENT_RE = /(?:^|\/)(?:\.git|\.agent-flow|agent-flow)(?:\/|$)/i;
const SENSITIVE_PATH_SEGMENTS_RE =
  /(^|\/)(?:\.agent-flow|\.git|\.ssh|\.aws|\.gnupg|\.kube|LaunchAgents|LaunchDaemons|Keychains)(\/|$)/i;

function assertSafeBotId(botId: string): string {
  const trimmed = botId.trim();
  if (!SAFE_BOT_ID_RE.test(trimmed)) {
    throw new JailProfileError("E_INVALID_WORKSPACE", `Invalid botId "${botId}"`);
  }
  return trimmed;
}

const WIN32_BROAD_OR_SYSTEM_DIR_RE =
  /^[a-z]:(?:$|\/(?:users|windows(?:\/.*)?|program files(?: \(x86\))?(?:\/.*)?|programdata(?:\/.*)?))$/i;

function normalizePathForContainment(raw: string, platform: JailPlatform, fsOps: PinFsOps): string {
  if (!raw || /[\0\r\n"]/.test(raw)) {
    throw new JailProfileError("E_INVALID_WORKSPACE", "Path contains illegal characters");
  }
  const existsCheck = fsOps.existsSync ?? existsSync;
  if (platform === "win32") {
    if (!/^[a-zA-Z]:[\\/]/.test(raw)) {
      throw new JailProfileError(
        "E_INVALID_WORKSPACE",
        "Windows path must be an absolute drive path",
      );
    }
    let resolved = raw;
    if (existsCheck(raw)) {
      try {
        resolved = fsOps.realpathSync(raw);
      } catch {
        resolved = raw;
      }
    }
    const norm = resolved.replace(/\\/g, "/").replace(/\/+$/, "");
    if (norm.split("/").includes("..")) {
      throw new JailProfileError("E_INVALID_WORKSPACE", "Path must not contain ..");
    }
    return norm;
  }
  if (!isAbsolute(raw)) {
    throw new JailProfileError("E_INVALID_WORKSPACE", "POSIX path must be absolute");
  }
  let resolved = raw;
  if (existsCheck(raw)) {
    try {
      resolved = fsOps.realpathSync(raw);
    } catch {
      resolved = raw;
    }
  }
  const norm = resolved.replace(/\/+$/, "") || "/";
  if (norm.split("/").includes("..")) {
    throw new JailProfileError("E_INVALID_WORKSPACE", "Path must not contain ..");
  }
  return norm;
}

function assertSafeWorkspace(
  workspacesRoot: string,
  workspaceDir: string,
  platform: JailPlatform,
  fsOps: PinFsOps,
): string {
  const normRoot = normalizePathForContainment(workspacesRoot, platform, fsOps);
  const normWs = normalizePathForContainment(workspaceDir, platform, fsOps);
  const home = homedir().replace(/\\/g, "/").replace(/\/+$/, "");

  for (const candidate of [normRoot, normWs]) {
    if (
      candidate === "/" ||
      candidate === "/Users" ||
      candidate === "/home" ||
      (platform === "win32" && WIN32_BROAD_OR_SYSTEM_DIR_RE.test(candidate))
    ) {
      throw new JailProfileError("E_INVALID_WORKSPACE", `Refusing broad directory "${candidate}"`);
    }
    if (
      home &&
      (platform === "win32" ? candidate.toLowerCase() === home.toLowerCase() : candidate === home)
    ) {
      throw new JailProfileError(
        "E_INVALID_WORKSPACE",
        "Workspace/root must not be user home directory",
      );
    }
    if (SENSITIVE_PATH_SEGMENTS_RE.test(candidate)) {
      throw new JailProfileError(
        "E_INVALID_WORKSPACE",
        `Workspace/root must not point inside sensitive directory "${candidate}"`,
      );
    }
  }

  const rootCmp = platform === "win32" ? normRoot.toLowerCase() : normRoot;
  const wsCmp = platform === "win32" ? normWs.toLowerCase() : normWs;
  if (wsCmp === rootCmp || !wsCmp.startsWith(`${rootCmp}/`)) {
    throw new JailProfileError(
      "E_INVALID_WORKSPACE",
      `Workspace "${normWs}" must be a strict subdirectory of workspacesRoot "${normRoot}"`,
    );
  }
  return platform === "win32" ? normWs.replace(/\//g, "\\") : normWs;
}

function assertExecutableOutsideWorkspace(
  executableRealpath: string,
  workspaceDir: string,
  platform: JailPlatform,
): void {
  const execNorm = executableRealpath.replace(/\\/g, "/").replace(/\/+$/, "");
  const wsNorm = workspaceDir.replace(/\\/g, "/").replace(/\/+$/, "");
  const a = platform === "win32" ? execNorm.toLowerCase() : execNorm;
  const b = platform === "win32" ? wsNorm.toLowerCase() : wsNorm;
  if (a === b || a.startsWith(`${b}/`)) {
    throw new JailProfileError(
      "E_INVALID_PIN",
      "Pinned executable must not reside inside the writable bot workspace",
    );
  }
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
    if (!ALLOWED_ENV_EXACT_KEYS.has(k) && !ALLOWED_ENV_PREFIX_RE.test(k)) {
      throw new JailProfileError(
        "E_INVALID_ENV",
        `Env key "${k}" is not in the strict jail allowlist (BOT_* or TZ/TERM/NO_COLOR/COLORTERM/LC_ALL/LANG)`,
      );
    }
    if (k.startsWith("BOT_") && FORBIDDEN_BOT_ENV_KEY_RE.test(k.slice(4))) {
      throw new JailProfileError(
        "E_INVALID_ENV",
        `Env key "${k}" matches forbidden secret-bearing BOT_* naming pattern`,
      );
    }
    if (/[\0\r\n]/.test(k) || /[\0]/.test(v)) {
      throw new JailProfileError("E_INVALID_ENV", `Invalid characters in env "${k}"`);
    }
    for (const pattern of FORBIDDEN_ENV_SECRET_VALUE_PATTERNS) {
      if (pattern.test(v)) {
        throw new JailProfileError(
          "E_INVALID_ENV",
          `Env value for "${k}" matches forbidden secret or credential pattern`,
        );
      }
    }
    out[k] = v;
  }
  return out;
}

function escapeSeatbeltString(raw: string): string {
  return raw.replace(/\\/g, "\\\\").replace(/"/g, '\\"');
}

function defaultFsOps(): PinFsOps {
  return {
    realpathSync,
    readFileSync,
    existsSync,
    readdirSync: (dirPath: string) => readdirSync(dirPath, { withFileTypes: true }),
  };
}

interface DiscoveredProtectedTarget {
  readonly path: string;
  readonly kind: "dir" | "file";
}

interface DiscoveredProtectedScan {
  readonly topLevelGitKind: "dir" | "file";
  readonly topLevelAfKind: "dir" | "file";
  readonly topLevelDotlessAfKind: "dir" | "file";
  readonly nested: readonly DiscoveredProtectedTarget[];
}

function discoverNestedProtectedTargets(
  workspaceDir: string,
  fsOps: PinFsOps,
  limits?: { maxDepth?: number; maxEntries?: number },
): DiscoveredProtectedScan {
  const rawMaxDepth = limits?.maxDepth ?? DEFAULT_PROTECTED_WALK_DEPTH;
  const rawMaxEntries = limits?.maxEntries ?? DEFAULT_PROTECTED_WALK_ENTRIES;
  if (!Number.isInteger(rawMaxDepth) || rawMaxDepth < 1 || rawMaxDepth > MAX_ALLOWED_WALK_DEPTH) {
    throw new JailProfileError(
      "E_INSECURE_PROFILE",
      `maxProtectedWalkDepth must be an integer between 1 and ${MAX_ALLOWED_WALK_DEPTH}`,
    );
  }
  if (
    !Number.isInteger(rawMaxEntries) ||
    rawMaxEntries < 1 ||
    rawMaxEntries > MAX_ALLOWED_WALK_ENTRIES
  ) {
    throw new JailProfileError(
      "E_INSECURE_PROFILE",
      `maxProtectedWalkEntries must be an integer between 1 and ${MAX_ALLOWED_WALK_ENTRIES}`,
    );
  }
  const maxDepth = rawMaxDepth;
  const maxEntries = rawMaxEntries;
  const existsCheck = fsOps.existsSync ?? existsSync;
  if (!existsCheck(workspaceDir)) {
    return {
      topLevelGitKind: "dir",
      topLevelAfKind: "dir",
      topLevelDotlessAfKind: "dir",
      nested: [],
    };
  }
  const readDir =
    fsOps.readdirSync ?? ((dirPath: string) => readdirSync(dirPath, { withFileTypes: true }));
  const discovered: DiscoveredProtectedTarget[] = [];
  let topLevelGitKind: "dir" | "file" = "dir";
  let topLevelAfKind: "dir" | "file" = "dir";
  let topLevelDotlessAfKind: "dir" | "file" = "dir";
  let visitedEntries = 0;

  const walk = (currentDir: string, depth: number): void => {
    if (depth > maxDepth) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        `Workspace directory depth exceeded ${maxDepth} during recursive .git/.agent-flow protection scan`,
      );
    }
    let entries: readonly PinDirEntry[];
    try {
      entries = readDir(currentDir);
    } catch (err) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        `Failed to scan workspace directory "${currentDir}" for protected paths: ${err instanceof Error ? err.message : String(err)}`,
      );
    }
    for (const entry of entries) {
      visitedEntries += 1;
      if (visitedEntries > maxEntries) {
        throw new JailProfileError(
          "E_INSECURE_PROFILE",
          `Workspace entry count exceeded ${maxEntries} during recursive .git/.agent-flow protection scan`,
        );
      }
      const childPath = posix.join(currentDir, entry.name);
      const lowerName = entry.name.toLowerCase();
      const isProtected = PROTECTED_DIR_NAMES.has(lowerName);
      if (entry.isSymbolicLink()) {
        if (isProtected) {
          throw new JailProfileError(
            "E_INSECURE_PROFILE",
            `Refusing symlinked protected path "${childPath}" inside Linux bwrap workspace`,
          );
        }
        continue;
      }
      if (isProtected) {
        const kind: "dir" | "file" = entry.isDirectory() ? "dir" : "file";
        if (depth === 0) {
          if (lowerName === ".git") {
            topLevelGitKind = kind;
          } else if (lowerName === ".agent-flow") {
            topLevelAfKind = kind;
          } else if (lowerName === "agent-flow") {
            topLevelDotlessAfKind = kind;
          }
        } else {
          discovered.push({ path: childPath, kind });
        }
        continue;
      }
      if (entry.isDirectory()) {
        walk(childPath, depth + 1);
      }
    }
  };

  walk(workspaceDir, 0);
  discovered.sort((a, b) => a.path.localeCompare(b.path));
  return { topLevelGitKind, topLevelAfKind, topLevelDotlessAfKind, nested: discovered };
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

function resolveContainedMountSubpath(
  rawPath: string,
  workspace: string,
  platform: JailPlatform,
  fsOps: PinFsOps,
): string {
  if (!rawPath || /[\0\r\n]/.test(rawPath)) {
    throw new JailProfileError("E_INVALID_WORKSPACE", `Invalid mountPlan path: "${rawPath}"`);
  }
  const normalizedWs =
    platform === "win32"
      ? workspace.replace(/\\/g, "/").replace(/\/+$/, "")
      : posix.resolve(workspace);
  let candidate =
    platform === "win32" ? rawPath.replace(/\\/g, "/").replace(/\/+$/, "") : posix.resolve(rawPath);
  if (platform !== "win32" && !isAbsolute(rawPath)) {
    throw new JailProfileError(
      "E_INVALID_WORKSPACE",
      `mountPlan subpath must be absolute: "${rawPath}"`,
    );
  }
  if (fsOps.existsSync?.(candidate)) {
    try {
      const real = fsOps.realpathSync(candidate);
      candidate =
        platform === "win32" ? real.replace(/\\/g, "/").replace(/\/+$/, "") : posix.resolve(real);
    } catch {
      throw new JailProfileError(
        "E_INVALID_WORKSPACE",
        `Failed to resolve mountPlan subpath: "${rawPath}"`,
      );
    }
  }
  const cmpWs = platform === "win32" ? normalizedWs.toLowerCase() : normalizedWs;
  const cmpCand = platform === "win32" ? candidate.toLowerCase() : candidate;
  if (cmpCand === cmpWs || !cmpCand.startsWith(`${cmpWs}/`)) {
    throw new JailProfileError(
      "E_INVALID_WORKSPACE",
      `mountPlan subpath escapes workspace "${workspace}": "${rawPath}"`,
    );
  }
  return candidate;
}

export function buildSeatbeltProfile(opts: JailProfileOptions): SeatbeltJailSpec {
  const fsOps = opts.fsOps ?? defaultFsOps();
  assertSafeBotId(opts.botId);
  const workspace = assertSafeWorkspace(opts.workspacesRoot, opts.workspaceDir, "darwin", fsOps);
  const { port } = assertLoopbackProxy(opts.proxyHost, opts.proxyPort);
  const env = buildCleanEnv(opts.allowedEnv);
  verifyPinnedExecutable(opts.executable, fsOps);
  assertExecutableOutsideWorkspace(opts.executable.realpath, workspace, "darwin");
  const safeReadOnlySubpaths = (opts.mountPlan?.readOnlySubpaths ?? []).map((sub) =>
    resolveContainedMountSubpath(sub, workspace, "darwin", fsOps),
  );
  const safeBlockedSubpaths = (opts.mountPlan?.blockedSubpaths ?? []).map((sub) =>
    resolveContainedMountSubpath(sub, workspace, "darwin", fsOps),
  );

  const escapedWorkspace = escapeSeatbeltString(workspace);
  const escapedExec = escapeSeatbeltString(opts.executable.realpath);
  const profileText = [
    "(version 1)",
    "(deny default)",
    "(allow process-fork)",
    `(allow process-exec (literal "${escapedExec}"))`,
    "(allow sysctl-read)",
    '(allow mach-lookup (global-name "com.apple.system.logger") (global-name "com.apple.system.opendirectoryd.libinfo"))',
    `(allow file-read-metadata (literal "/") (subpath "/System") (subpath "/usr") (subpath "/bin") (subpath "/Library/Frameworks") (subpath "/private/etc") (subpath "/dev") (subpath "${escapedWorkspace}") (literal "${escapedExec}"))`,
    `(allow file-map-executable (subpath "/System") (subpath "/usr") (subpath "/bin") (subpath "/Library/Frameworks") (literal "${escapedExec}"))`,
    `(allow file-read* (literal "/") (subpath "/System") (subpath "/usr") (subpath "/bin") (subpath "/Library/Frameworks") (subpath "/private/etc") (subpath "/dev") (subpath "${escapedWorkspace}") (literal "${escapedExec}"))`,
    '(deny file-read* (regex #"/\\.agent-flow(/|$)"))',
    '(deny file-read* (regex #"/agent-flow(/|$)"))',
    '(deny file-read* (regex #"/\\.git(/|$)"))',
    ...safeBlockedSubpaths.map(
      (sub) => `(deny file-read* (subpath "${escapeSeatbeltString(sub)}"))`,
    ),
    `(allow file-write* (subpath "${escapedWorkspace}"))`,
    '(deny file-write* (regex #"/\\.agent-flow(/|$)"))',
    '(deny file-write* (regex #"/agent-flow(/|$)"))',
    '(deny file-write* (regex #"/\\.git(/|$)"))',
    ...safeReadOnlySubpaths.map(
      (sub) => `(deny file-write* (subpath "${escapeSeatbeltString(sub)}"))`,
    ),
    ...safeBlockedSubpaths.map(
      (sub) => `(deny file-write* (subpath "${escapeSeatbeltString(sub)}"))`,
    ),
    "(deny network*)",
    `(allow network-outbound (remote ip "localhost:${port}"))`,
  ].join("\n");

  const spec: SeatbeltJailSpec = {
    platform: "darwin",
    launcher: "/usr/bin/sandbox-exec",
    args: ["-p", profileText, opts.executable.realpath, ...opts.args],
    env,
    profileText,
    gitIsolationScope: "recursive_regex",
  };
  validateJailProfileInvariants(spec);
  return spec;
}

export function buildBwrapCommand(opts: JailProfileOptions): BwrapJailSpec {
  const fsOps = opts.fsOps ?? defaultFsOps();
  assertSafeBotId(opts.botId);
  const workspace = assertSafeWorkspace(opts.workspacesRoot, opts.workspaceDir, "linux", fsOps);
  assertLoopbackProxy(opts.proxyHost, opts.proxyPort);
  const env = buildCleanEnv(opts.allowedEnv);
  verifyPinnedExecutable(opts.executable, fsOps);
  assertExecutableOutsideWorkspace(opts.executable.realpath, workspace, "linux");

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
  const protectedScan = discoverNestedProtectedTargets(workspace, fsOps, {
    maxDepth: opts.maxProtectedWalkDepth,
    maxEntries: opts.maxProtectedWalkEntries,
  });
  const topLevelAfMount =
    protectedScan.topLevelAfKind === "file"
      ? ["--ro-bind", "/dev/null", posix.join(workspace, ".agent-flow")]
      : ["--tmpfs", posix.join(workspace, ".agent-flow")];
  const topLevelDotlessAfMount =
    protectedScan.topLevelDotlessAfKind === "file"
      ? ["--ro-bind", "/dev/null", posix.join(workspace, "agent-flow")]
      : ["--tmpfs", posix.join(workspace, "agent-flow")];
  const topLevelGitMount =
    protectedScan.topLevelGitKind === "file"
      ? ["--ro-bind", "/dev/null", posix.join(workspace, ".git")]
      : ["--tmpfs", posix.join(workspace, ".git")];
  const nestedMountArgs: string[] = [];
  for (const target of protectedScan.nested) {
    if (target.kind === "dir") {
      nestedMountArgs.push("--tmpfs", target.path);
    } else {
      nestedMountArgs.push("--ro-bind", "/dev/null", target.path);
    }
  }
  const readOnlyMountArgs: string[] = [];
  for (const roPath of opts.mountPlan?.readOnlySubpaths ?? []) {
    const safeRo = resolveContainedMountSubpath(roPath, workspace, "linux", fsOps);
    if (PROTECTED_PATH_SEGMENT_RE.test(safeRo)) {
      throw new JailProfileError(
        "E_INVALID_WORKSPACE",
        `mountPlan readOnlySubpath must not target protected path: "${roPath}"`,
      );
    }
    readOnlyMountArgs.push("--ro-bind-try", safeRo, safeRo);
  }
  for (const blockedPath of opts.mountPlan?.blockedSubpaths ?? []) {
    const safeBlocked = resolveContainedMountSubpath(blockedPath, workspace, "linux", fsOps);
    nestedMountArgs.push("--tmpfs", safeBlocked);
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
    ...readOnlyMountArgs,
    ...topLevelAfMount,
    ...topLevelDotlessAfMount,
    ...topLevelGitMount,
    ...nestedMountArgs,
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
    gitIsolationScope: "recursive_discovered_mounts",
  };
  validateJailProfileInvariants(spec);
  return spec;
}

export function buildWindowsAppContainerSpec(opts: JailProfileOptions): WindowsAppContainerSpec {
  const fsOps = opts.fsOps ?? defaultFsOps();
  const botId = assertSafeBotId(opts.botId);
  const workspace = assertSafeWorkspace(opts.workspacesRoot, opts.workspaceDir, "win32", fsOps);
  assertLoopbackProxy(opts.proxyHost, opts.proxyPort);
  const env = buildCleanEnv(opts.allowedEnv);
  verifyPinnedExecutable(opts.executable, fsOps);
  assertExecutableOutsideWorkspace(opts.executable.realpath, workspace, "win32");

  const pipePath = opts.proxyNamedPipePath?.trim();
  if (!pipePath?.startsWith("\\\\.\\pipe\\")) {
    throw new JailProfileError(
      "E_INVALID_PROXY",
      "Windows AppContainer requires a \\\\.\\pipe\\ proxy path",
    );
  }
  const safeWinBlocked = (opts.mountPlan?.blockedSubpaths ?? []).map((sub) =>
    resolveContainedMountSubpath(sub, workspace, "win32", fsOps),
  );
  const safeWinReadOnly = (opts.mountPlan?.readOnlySubpaths ?? []).map((sub) =>
    resolveContainedMountSubpath(sub, workspace, "win32", fsOps),
  );
  const spec: WindowsAppContainerSpec = {
    platform: "win32",
    executablePath: opts.executable.realpath,
    args: [...opts.args],
    env,
    gitIsolationScope: "acl_subpath",
    appContainer: {
      profileName: `AgentFlow.Bot.${botId}`,
      capabilities: [],
      internetClientEnabled: false,
      workspaceWritablePath: workspace,
      denySubpaths: [".agent-flow", "agent-flow", ".git", ...safeWinBlocked],
      readOnlySubpaths: safeWinReadOnly,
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

export function buildBotWorkspaceJailSpec(opts: JailProfileOptions): Tier1JailSpec {
  const defaultReadOnly = [join(opts.workspaceDir, "skills")];
  const defaultBlocked = [join(opts.workspaceDir, ".vault")];
  return buildTier1JailSpec({
    ...opts,
    mountPlan: {
      readOnlySubpaths: opts.mountPlan?.readOnlySubpaths ?? defaultReadOnly,
      blockedSubpaths: opts.mountPlan?.blockedSubpaths ?? defaultBlocked,
    },
  });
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
    if (text.includes("(allow mach-lookup)")) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        "Seatbelt profile must not allow unrestricted mach-lookup",
      );
    }
    if (text.includes("(allow file-read*)")) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        "Seatbelt profile must use allowlisted file-read*, never unrestricted (allow file-read*)",
      );
    }
    if (text.includes("(allow file-read-metadata)")) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        "Seatbelt profile must use allowlisted file-read-metadata",
      );
    }
    const allowWriteIdx = text.indexOf("(allow file-write* (subpath ");
    const denyAfIdx = text.indexOf('(deny file-write* (regex #"/\\.agent-flow(/|$)"))');
    const denyGitIdx = text.indexOf('(deny file-write* (regex #"/\\.git(/|$)"))');
    if (denyAfIdx < 0 || denyGitIdx < 0) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        "Seatbelt profile missing .agent-flow or .git write deny",
      );
    }
    if (allowWriteIdx >= 0 && (denyAfIdx < allowWriteIdx || denyGitIdx < allowWriteIdx)) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        "Seatbelt write deny rules must appear after workspace allow rule (last-match-wins)",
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
    const bindFlags = new Set([
      "--bind",
      "--ro-bind",
      "--bind-try",
      "--ro-bind-try",
      "--dev-bind",
      "--dev-bind-try",
    ]);
    for (let i = 0; i < spec.args.length - 1; i += 1) {
      const flag = spec.args[i];
      if (flag && bindFlags.has(flag) && spec.args[i + 1] === "/") {
        throw new JailProfileError(
          "E_INSECURE_PROFILE",
          `bwrap must not bind entire host root (${flag} /)`,
        );
      }
    }
    let wsBindIdx = -1;
    let boundWorkspaceTarget: string | null = null;
    for (let i = 0; i < spec.args.length - 2; i += 1) {
      const flag = spec.args[i];
      if (flag === "--bind" || flag === "--bind-try") {
        wsBindIdx = i;
        boundWorkspaceTarget = (spec.args[i + 2] ?? "").replace(/\/+$/, "");
        break;
      }
    }
    if (wsBindIdx < 0 || !boundWorkspaceTarget) {
      throw new JailProfileError("E_INSECURE_PROFILE", "bwrap missing writable workspace --bind");
    }
    const expectedAf = posix.join(boundWorkspaceTarget, ".agent-flow");
    const expectedDotlessAf = posix.join(boundWorkspaceTarget, "agent-flow");
    const expectedGit = posix.join(boundWorkspaceTarget, ".git");
    let afMountIdx = -1;
    let dotlessAfMountIdx = -1;
    let gitMountIdx = -1;
    for (let i = 0; i < spec.args.length - 1; i += 1) {
      const flag = spec.args[i];
      if (flag && bindFlags.has(flag)) {
        const src = spec.args[i + 1] ?? "";
        if (PROTECTED_PATH_SEGMENT_RE.test(src)) {
          throw new JailProfileError(
            "E_INSECURE_PROFILE",
            `bwrap must not mount protected source path "${src}"`,
          );
        }
      }
      if (flag === "--tmpfs") {
        const target = (spec.args[i + 1] ?? "").replace(/\/+$/, "");
        if (target === expectedAf && afMountIdx < 0) {
          afMountIdx = i;
        }
        if (target === expectedDotlessAf && dotlessAfMountIdx < 0) {
          dotlessAfMountIdx = i;
        }
        if (target === expectedGit && gitMountIdx < 0) {
          gitMountIdx = i;
        }
      }
      if (flag === "--ro-bind" && spec.args[i + 1] === "/dev/null") {
        const target = (spec.args[i + 2] ?? "").replace(/\/+$/, "");
        if (target === expectedAf && afMountIdx < 0) {
          afMountIdx = i;
        }
        if (target === expectedDotlessAf && dotlessAfMountIdx < 0) {
          dotlessAfMountIdx = i;
        }
        if (target === expectedGit && gitMountIdx < 0) {
          gitMountIdx = i;
        }
      }
    }
    if (afMountIdx < 0 || afMountIdx < wsBindIdx) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        "bwrap missing top-level .agent-flow isolation mount after workspace --bind",
      );
    }
    if (dotlessAfMountIdx < 0 || dotlessAfMountIdx < wsBindIdx) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        "bwrap missing top-level agent-flow isolation mount after workspace --bind",
      );
    }
    if (gitMountIdx < 0 || gitMountIdx < wsBindIdx) {
      throw new JailProfileError(
        "E_INSECURE_PROFILE",
        "bwrap missing top-level .git isolation mount after workspace --bind",
      );
    }
    for (let i = wsBindIdx + 3; i < spec.args.length - 2; i += 1) {
      const flag = spec.args[i];
      if (!flag || !bindFlags.has(flag)) {
        continue;
      }
      const src = spec.args[i + 1] ?? "";
      const dst = (spec.args[i + 2] ?? "").replace(/\/+$/, "");
      if (
        flag === "--ro-bind" &&
        src === "/dev/null" &&
        (dst.endsWith("/.git") || dst.endsWith("/.agent-flow") || dst.endsWith("/agent-flow"))
      ) {
        continue;
      }
      if (
        flag === "--ro-bind-try" &&
        src === dst &&
        i < afMountIdx &&
        i < gitMountIdx &&
        dst.startsWith(`${boundWorkspaceTarget}/`) &&
        !PROTECTED_PATH_SEGMENT_RE.test(dst)
      ) {
        continue;
      }
      if (
        dst === boundWorkspaceTarget ||
        boundWorkspaceTarget.startsWith(`${dst}/`) ||
        dst.startsWith(`${boundWorkspaceTarget}/`)
      ) {
        throw new JailProfileError(
          "E_INSECURE_PROFILE",
          `bwrap must not bind workspace path "${dst}" after workspace --bind and protection mounts`,
        );
      }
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
  if (!spec.appContainer.denySubpaths.includes(".git")) {
    throw new JailProfileError(
      "E_INSECURE_PROFILE",
      "Windows AppContainer missing .git deny subpath",
    );
  }
  if (!spec.jobObject.killOnJobClose) {
    throw new JailProfileError(
      "E_INSECURE_PROFILE",
      "Windows JobObject must enable killOnJobClose",
    );
  }
}

export const BOT_PARTITION_PREFIX = "persist:bot-" as const;
export const BOT_PROXY_BYPASS_RULES = "<-loopback>" as const;
export const BOT_WEBRTC_IP_HANDLING_POLICY = "disable_non_proxied_udp" as const;

const BOT_PARTITION_RE = /^persist:bot-[a-zA-Z0-9_-]{1,64}$/;
const LOOPBACK_PROXY_RULES_RE = /^(?:127\.0\.0\.1|\[::1\]):([1-9][0-9]{0,4})$/;

export function isBotPartitionName(partition: string): boolean {
  return BOT_PARTITION_RE.test(partition);
}

export function validateBotPartitionConfig(config: BotPartitionConfig): void {
  if (!isBotPartitionName(config.partition)) {
    throw new JailProfileError(
      "E_INSECURE_PROFILE",
      `Bot partition must match persist:bot-<id>, got "${config.partition}"`,
    );
  }
  const proxyMatch = LOOPBACK_PROXY_RULES_RE.exec(config.proxyRules);
  const parsedPort = proxyMatch?.[1] ? Number(proxyMatch[1]) : NaN;
  if (!proxyMatch || !Number.isInteger(parsedPort) || parsedPort < 1 || parsedPort > 65535) {
    throw new JailProfileError(
      "E_INVALID_PROXY",
      `Bot partition proxyRules must target loopback host:port, got "${config.proxyRules}"`,
    );
  }
  if (config.proxyBypassRules !== BOT_PROXY_BYPASS_RULES) {
    throw new JailProfileError(
      "E_INSECURE_PROFILE",
      `Bot partition proxyBypassRules must equal "${BOT_PROXY_BYPASS_RULES}", got "${config.proxyBypassRules}"`,
    );
  }
  if (config.denyAllPermissions !== true) {
    throw new JailProfileError(
      "E_INSECURE_PROFILE",
      "Bot partition must enforce denyAllPermissions",
    );
  }
  if (config.webrtcIPHandlingPolicy !== BOT_WEBRTC_IP_HANDLING_POLICY) {
    throw new JailProfileError(
      "E_INSECURE_PROFILE",
      `Bot partition must enforce webrtcIPHandlingPolicy "${BOT_WEBRTC_IP_HANDLING_POLICY}"`,
    );
  }
  if (
    config.webPreferences.webSecurity !== true ||
    config.webPreferences.nodeIntegration !== false ||
    config.webPreferences.contextIsolation !== true ||
    config.webPreferences.sandbox !== true
  ) {
    throw new JailProfileError(
      "E_INSECURE_PROFILE",
      "Bot partition webPreferences must lock webSecurity, contextIsolation, sandbox, and disable nodeIntegration",
    );
  }
  const winAbs = /^[a-zA-Z]:[\\/]/.test(config.downloadsDir);
  if (
    !config.downloadsDir ||
    /[\0\r\n"]/.test(config.downloadsDir) ||
    (!isAbsolute(config.downloadsDir) && !winAbs)
  ) {
    throw new JailProfileError("E_INVALID_WORKSPACE", "Invalid downloadsDir for bot partition");
  }
  const normDownloads = config.downloadsDir.replace(/\\/g, "/").replace(/\/+$/, "") || "/";
  if (normDownloads.split("/").includes("..") || SENSITIVE_PATH_SEGMENTS_RE.test(normDownloads)) {
    throw new JailProfileError(
      "E_INVALID_WORKSPACE",
      `Unsafe downloadsDir "${config.downloadsDir}" for bot partition`,
    );
  }
}

export function buildBotPartitionConfig(
  botId: string,
  workspaceDir: string,
  proxyPort: number,
  proxyHost = "127.0.0.1",
  workspacesRoot?: string,
): BotPartitionConfig {
  const safeId = assertSafeBotId(botId);
  const { host, port } = assertLoopbackProxy(proxyHost, proxyPort);
  if (!workspaceDir || /[\0\r\n"]/.test(workspaceDir)) {
    throw new JailProfileError("E_INVALID_WORKSPACE", "Invalid workspaceDir for bot partition");
  }
  const winAbs = /^[a-zA-Z]:[\\/]/.test(workspaceDir);
  if (!isAbsolute(workspaceDir) && !winAbs) {
    throw new JailProfileError("E_INVALID_WORKSPACE", "Partition workspaceDir must be absolute");
  }
  const normWs = workspaceDir.replace(/\\/g, "/").replace(/\/+$/, "") || "/";
  if (
    normWs.split("/").includes("..") ||
    normWs === "/" ||
    normWs === "/Users" ||
    normWs === "/home" ||
    (winAbs && WIN32_BROAD_OR_SYSTEM_DIR_RE.test(normWs)) ||
    SENSITIVE_PATH_SEGMENTS_RE.test(normWs)
  ) {
    throw new JailProfileError(
      "E_INVALID_WORKSPACE",
      `Unsafe partition workspaceDir "${workspaceDir}"`,
    );
  }
  if (workspacesRoot !== undefined) {
    const plat: JailPlatform = winAbs ? "win32" : "darwin";
    assertSafeWorkspace(workspacesRoot, workspaceDir, plat, defaultFsOps());
  }
  const relCheck = relative("/", workspaceDir);
  if (relCheck.split("/").includes("..")) {
    throw new JailProfileError("E_INVALID_WORKSPACE", "Invalid workspaceDir traversal");
  }
  const formattedHost = host.includes(":") ? `[${host}]` : host;
  const config: BotPartitionConfig = {
    partition: `${BOT_PARTITION_PREFIX}${safeId}`,
    proxyRules: `${formattedHost}:${port}`,
    proxyBypassRules: BOT_PROXY_BYPASS_RULES,
    downloadsDir: join(workspaceDir, "_downloads"),
    denyAllPermissions: true,
    webrtcIPHandlingPolicy: BOT_WEBRTC_IP_HANDLING_POLICY,
    webPreferences: {
      webSecurity: true,
      nodeIntegration: false,
      contextIsolation: true,
      sandbox: true,
    },
  };
  validateBotPartitionConfig(config);
  return config;
}
