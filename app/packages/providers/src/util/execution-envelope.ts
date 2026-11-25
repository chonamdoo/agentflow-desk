import { type ChildProcess, execFileSync, type SpawnOptions, spawn } from "node:child_process";
import {
  accessSync,
  chmodSync,
  constants as fsConstants,
  mkdtempSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { isAbsolute, join, resolve } from "node:path";
import { ProviderSessionError } from "../adapter";
import { agentEnv } from "./agent-env";
import {
  logSpawn,
  markOwnedProcessGroup,
  ownNodeEnv,
  type ResolvedCommand,
  spawnResolved,
} from "./exec";
import { type AfScope, clearScopeStatus, wrapperScript } from "./scope";
import type { ScopedWorkerLaunch } from "./worker-launch";

export type ProviderScopeTier = "scoped" | "unscoped" | "external";

export const SCOPE_TIER_BY_PROVIDER: Record<string, ProviderScopeTier> = Object.freeze({
  claude: "scoped",
  codex: "scoped",
  gemini: "unscoped",
  cursor: "unscoped",
  grok: "unscoped",
  opencode: "unscoped",
  "generic-acp": "unscoped",
  agy: "external",
});

export interface ProviderEnvOptions {
  allowKeys?: readonly string[];
  stripKeys?: readonly string[];
  base?: NodeJS.ProcessEnv;
}

export interface ExecutionEnvelope {
  providerId: string;
  tier?: ProviderScopeTier;
  executable: ResolvedCommand;
  afScope?: AfScope;
  sessionId?: string;
  cwd?: string;
  env?: Record<string, string>;
  envAllowKeys?: readonly string[];
  envStripKeys?: readonly string[];
  baseEnv?: NodeJS.ProcessEnv;
  workerLaunch?: ScopedWorkerLaunch;
  ownedProcessGroup?: boolean;
  nativeExecPath?: string;
}

export interface ExecutablePathResult {
  path: string;
  runtime?: "node";
  wrapperDir?: string;
  pinnedPath: boolean;
  cleanup?: () => void;
}

export interface PreparedSpawnInput {
  command: string;
  args: readonly string[];
  cwd?: string;
  env: NodeJS.ProcessEnv;
  signal?: AbortSignal;
}

const NATIVE_HELPER_TIMEOUT_MS = 2_000;
const MAX_NATIVE_SCOPE_CACHE = 64;

interface NativeBinaryInfo {
  path: string;
  identity: string;
}

const nativeScopeCheckCache = new Map<string, ProviderSessionError | null>();

function executableFileInfo(filePath: string): NativeBinaryInfo | undefined {
  try {
    const stat = statSync(filePath);
    if (!stat.isFile()) return undefined;
    if (process.platform !== "win32") accessSync(filePath, fsConstants.X_OK);
    return {
      path: filePath,
      identity: `${stat.dev}:${stat.ino}:${stat.mtimeMs}:${stat.size}`,
    };
  } catch {
    return undefined;
  }
}

export interface ResolveNativeExecOptions {
  readonly moduleDir?: string;
  readonly resourcesPath?: string;
  readonly allowSourceFallback?: boolean;
}

function nativeExecBinaryName(): string {
  return process.platform === "win32" ? "af-provider-exec.exe" : "af-provider-exec";
}

function packagedBinaryCandidates(moduleDir: string, resourcesPath?: string): string[] {
  const binName = nativeExecBinaryName();
  const candidates = [
    resolve(moduleDir, "dist/bin", binName),
    resolve(moduleDir, "bin", binName),
    resolve(moduleDir, "../bin", binName),
  ];
  const resPath = resourcesPath?.trim();
  if (resPath) {
    candidates.push(resolve(resPath, "bin", binName));
    candidates.push(resolve(resPath, "app/dist/bin", binName));
  }
  return candidates;
}

export function resolveNativeProviderExecInfo(
  overridePath?: string,
  options?: ResolveNativeExecOptions,
): NativeBinaryInfo | undefined {
  const explicit = overridePath?.trim() || process.env.AF_PROVIDER_EXEC_PATH?.trim();
  if (explicit) {
    return executableFileInfo(explicit);
  }
  const moduleDir = options?.moduleDir ?? import.meta.dirname;
  const resourcesPath =
    options?.resourcesPath ??
    (process as NodeJS.Process & { resourcesPath?: string }).resourcesPath;
  for (const candidate of packagedBinaryCandidates(moduleDir, resourcesPath)) {
    const info = executableFileInfo(candidate);
    if (info) return info;
  }
  const allowSource = options?.allowSourceFallback ?? process.env.VITEST !== "true";
  if (!allowSource) return undefined;
  const candidate = resolve(moduleDir, "../../../../../target/release", nativeExecBinaryName());
  return executableFileInfo(candidate);
}

export function resolveNativeProviderExec(
  overridePath?: string,
  options?: ResolveNativeExecOptions,
): string | undefined {
  return resolveNativeProviderExecInfo(overridePath, options)?.path;
}

function runNativeScopeCheck(
  binary: string,
  providerId: string,
  scoped: boolean,
): ProviderSessionError | undefined {
  const args = ["check-scope", "--provider", providerId, ...(scoped ? ["--scoped"] : [])];
  try {
    execFileSync(binary, args, {
      encoding: "utf8",
      timeout: NATIVE_HELPER_TIMEOUT_MS,
      stdio: ["ignore", "pipe", "pipe"],
      windowsHide: true,
    });
    return undefined;
  } catch (error) {
    const err = error as {
      code?: string;
      stdout?: string | Buffer;
      stderr?: string | Buffer;
      status?: number | null;
    };
    if (err.code === "ENOENT" || err.code === "EACCES" || err.code === "ETIMEDOUT") {
      return undefined;
    }
    const raw = String(err.stdout ?? "") || String(err.stderr ?? "");
    try {
      const parsed = JSON.parse(raw.trim()) as { code?: unknown; message?: unknown };
      if (parsed.code === "unsupported" || (scoped && parsed.code === "unknown_provider")) {
        const message =
          typeof parsed.message === "string" && parsed.message.length > 0
            ? parsed.message
            : `Provider "${providerId}" does not support afScope execution.`;
        return new ProviderSessionError("unsupported", message, "setup");
      }
    } catch {
      return undefined;
    }
    return undefined;
  }
}

function tryNativeScopeCheck(
  binary: NativeBinaryInfo,
  providerId: string,
  scoped: boolean,
): ProviderSessionError | undefined {
  const key = `${binary.path}\0${binary.identity}\0${providerId}\0${scoped ? "1" : "0"}`;
  if (nativeScopeCheckCache.has(key)) {
    return nativeScopeCheckCache.get(key) ?? undefined;
  }
  const result = runNativeScopeCheck(binary.path, providerId, scoped);
  if (nativeScopeCheckCache.size >= MAX_NATIVE_SCOPE_CACHE) {
    const oldest = nativeScopeCheckCache.keys().next().value;
    if (oldest !== undefined) nativeScopeCheckCache.delete(oldest);
  }
  nativeScopeCheckCache.set(key, result ?? null);
  return result;
}

export function scopeTierForProvider(providerId: string): ProviderScopeTier {
  const normalized = providerId.trim().toLowerCase();
  return SCOPE_TIER_BY_PROVIDER[normalized] ?? "unscoped";
}

export function isPinnedAfPath(afScope?: AfScope): boolean {
  return Boolean(afScope?.afPath && isAbsolute(afScope.afPath));
}

export function stripPathIfPinned(env: NodeJS.ProcessEnv, afScope?: AfScope): NodeJS.ProcessEnv {
  if (!isPinnedAfPath(afScope)) return env;
  const rest = { ...env };
  delete rest.PATH;
  return rest;
}

export function assertScopeSupported(
  providerId: string,
  tier: ProviderScopeTier,
  afScope?: AfScope,
  options?: { nativeExecPath?: string },
): void {
  const registeredTier = scopeTierForProvider(providerId);
  if (registeredTier === "external" || tier === "external") {
    throw new ProviderSessionError(
      "unsupported",
      `Provider "${providerId}" is external-only and cannot be spawned.`,
      "setup",
    );
  }
  if (!afScope) return;
  const nativeBinary = resolveNativeProviderExecInfo(options?.nativeExecPath);
  if (nativeBinary) {
    const nativeError = tryNativeScopeCheck(nativeBinary, providerId, true);
    if (nativeError) throw nativeError;
  }
  if (tier !== "scoped" || registeredTier !== "scoped") {
    throw new ProviderSessionError(
      "unsupported",
      `Provider "${providerId}" (tier: ${registeredTier !== "scoped" ? registeredTier : tier}) does not support afScope execution; only scoped providers (claude, codex) may run under af scope.`,
      "setup",
    );
  }
}

export function buildProviderEnv(
  extra: Record<string, string> = {},
  options: ProviderEnvOptions = {},
): Record<string, string> {
  return agentEnv(extra, options.base ?? process.env, {
    allowKeys: options.allowKeys,
    stripKeys: options.stripKeys,
  });
}

export function asExecutablePath(envelope: ExecutionEnvelope): ExecutablePathResult {
  const tier = envelope.tier ?? scopeTierForProvider(envelope.providerId);
  assertScopeSupported(envelope.providerId, tier, envelope.afScope, {
    nativeExecPath: envelope.nativeExecPath,
  });
  const cmd = envelope.executable;
  if (envelope.afScope) {
    const scope = envelope.afScope;
    const script = wrapperScript(
      scope,
      cmd.kind === "node-script" ? cmd.script : cmd.path,
      scope.afPath,
      envelope.workerLaunch,
    );
    const scopeLabel = scope.run ?? `${scope.role ?? "role"}-${scope.project ?? "global"}`;
    const safeRun = scopeLabel.replace(/[^a-zA-Z0-9_-]/g, "_");
    const safeTask = (scope.task ?? "default").replace(/[^a-zA-Z0-9_-]/g, "_");
    const wrapperDir = mkdtempSync(
      join(tmpdir(), `af-wrap-${safeRun}-${safeTask}-${scope.attempt ?? 0}-`),
    );
    const wrapperPath = join(wrapperDir, "wrapper.sh");
    writeFileSync(wrapperPath, script, { mode: 0o755 });
    chmodSync(wrapperPath, 0o755);
    return {
      path: wrapperPath,
      wrapperDir,
      pinnedPath: isPinnedAfPath(scope),
      cleanup: () => rmSync(wrapperDir, { recursive: true, force: true }),
    };
  }
  if (cmd.kind === "native") {
    return { path: cmd.path, pinnedPath: false };
  }
  if (cmd.kind === "node-script") {
    return { path: cmd.script, runtime: "node", pinnedPath: false };
  }
  throw new Error(
    `Cannot launch ${cmd.path} directly. Install ${envelope.providerId} with its native installer or npm.`,
  );
}

export function spawnWithEnvelope(
  envelope: ExecutionEnvelope,
  args: readonly string[],
  options: SpawnOptions = {},
): ChildProcess {
  const tier = envelope.tier ?? scopeTierForProvider(envelope.providerId);
  assertScopeSupported(envelope.providerId, tier, envelope.afScope, {
    nativeExecPath: envelope.nativeExecPath,
  });
  if (envelope.afScope) {
    clearScopeStatus(envelope.afScope);
  }
  const env =
    options.env ??
    buildProviderEnv(envelope.env, {
      allowKeys: envelope.envAllowKeys,
      stripKeys: envelope.envStripKeys,
      base: envelope.baseEnv,
    });
  return spawnResolved(
    envelope.executable,
    args,
    {
      ...options,
      ...(envelope.cwd && !options.cwd ? { cwd: envelope.cwd } : {}),
      env,
    },
    {
      session: envelope.sessionId,
      scope: envelope.afScope,
      workerLaunch: envelope.workerLaunch,
      ownedProcessGroup: envelope.ownedProcessGroup,
    },
  );
}

export function spawnPreparedProcess(
  envelope: ExecutionEnvelope,
  input: PreparedSpawnInput,
  options: Pick<SpawnOptions, "stdio"> = {},
): ChildProcess {
  const tier = envelope.tier ?? scopeTierForProvider(envelope.providerId);
  assertScopeSupported(envelope.providerId, tier, envelope.afScope, {
    nativeExecPath: envelope.nativeExecPath,
  });
  if (envelope.afScope) {
    clearScopeStatus(envelope.afScope);
  }
  const pinnedEnv = stripPathIfPinned(input.env, envelope.afScope);
  const effectiveEnv = envelope.workerLaunch ? ownNodeEnv(pinnedEnv) : pinnedEnv;
  const useOwnedProcessGroup = Boolean(
    envelope.ownedProcessGroup && !envelope.afScope && process.platform !== "win32",
  );
  const child = spawn(input.command, [...input.args], {
    cwd: input.cwd ?? envelope.cwd,
    env: effectiveEnv,
    signal: input.signal,
    stdio: options.stdio ?? ["pipe", "pipe", "ignore"],
    windowsHide: true,
    ...(useOwnedProcessGroup ? { detached: true } : {}),
  });
  if (useOwnedProcessGroup) {
    markOwnedProcessGroup(child);
  }
  envelope.workerLaunch?.observe(child);
  logSpawn(child.pid, input.command, envelope.sessionId);
  return child;
}
