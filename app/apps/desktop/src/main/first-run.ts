import { createHash } from "node:crypto";
import {
  chmodSync,
  closeSync,
  copyFileSync,
  existsSync,
  fsyncSync,
  lstatSync,
  mkdirSync,
  openSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
} from "node:fs";
import { basename, delimiter, dirname, isAbsolute, join, relative, resolve } from "node:path";
import { mergeShellPath, readLoginShellPath, usesLoginShellPath } from "@codeden/providers";
import { resolveAfBootstrapStateRoot, runAfBootstrap } from "@codeden/server/af-bootstrap";
import {
  type ProcessInspector,
  type PruneOldVersionsResult,
  pruneOldAfVersions,
  replaceSymlinkAtomic,
  switchCurrentAfLink,
} from "./versions";

export interface ResolveBundledOptions {
  isPackaged: boolean;
  resourcesPath?: string;
  platform?: NodeJS.Platform;
  env?: NodeJS.ProcessEnv;
  explicitPath?: string;
}

export interface InstallPaths {
  installRoot: string;
  dirName: string;
  versionDir: string;
  targetBinary: string;
  linkPath: string;
  currentLink: string;
}

export interface InstallBinaryOptions {
  bundledBinary: string;
  stateRoot: string;
  version: string;
  sha256?: string;
  expectedSha256?: string;
  requireManifest?: boolean;
  updateCurrentLink?: boolean;
  platform?: NodeJS.Platform;
}

export interface EnsureBundledOptions {
  isPackaged?: boolean;
  resourcesPath?: string;
  platform?: NodeJS.Platform;
  env?: NodeJS.ProcessEnv;
  bundledBinary?: string;
  expectedSha256?: string;
  repoPaths?: readonly string[];
  inspectProcess?: ProcessInspector;
  readLoginShellPath?: (opts?: {
    env?: NodeJS.ProcessEnv;
    timeoutMs?: number;
    signal?: AbortSignal;
  }) => Promise<string | null>;
  log?: (message: string) => void;
}

export interface FirstRunAfResult {
  stateRoot: string;
  version: string;
  sha8: string;
  installedBinary: string;
  currentLink: string;
  toolsResolveOk: boolean;
  toolsResolveMessage: string | null;
  pathHint: { dir: string; exportLine: string } | null;
  mergedPath: string | null;
  scopeInitPrompt: string | null;
  pruneResult: PruneOldVersionsResult;
}

function binaryNames(platform: NodeJS.Platform) {
  return platform === "win32"
    ? { exeName: "af.exe", linkName: "afx.exe" }
    : { exeName: "af", linkName: "afx" };
}

function sha256Hex(filePath: string): string {
  return createHash("sha256").update(readFileSync(filePath)).digest("hex").toLowerCase();
}

export function resolveBundledAfBinary(opts: ResolveBundledOptions): string | null {
  const platform = opts.platform ?? process.platform;
  if (opts.isPackaged) {
    const resources = opts.resourcesPath ?? process.resourcesPath;
    if (!resources) return null;
    const { exeName } = binaryNames(platform);
    const bundled = join(resources, "bin", exeName);
    return existsSync(bundled) ? bundled : null;
  }
  const env = opts.env ?? process.env;
  const candidate = opts.explicitPath ?? env.AFDESK_BUNDLED_AF;
  if (candidate?.trim()) {
    return resolve(candidate.trim());
  }
  return null;
}

export function parseAfVersionOutput(stdout: string): string {
  const match = /\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?/.exec(stdout);
  if (!match?.[0]) {
    throw new Error(`Could not determine version from bundled binary output: ${stdout.trim()}`);
  }
  return match[0];
}

export function parseStateRootOutput(stdout: string): string {
  const trimmed = stdout.trim();
  if (trimmed.startsWith("{")) {
    const parsed = JSON.parse(trimmed) as {
      resolved?: unknown;
      state_root?: unknown;
      stateRoot?: unknown;
    };
    for (const candidate of [parsed.resolved, parsed.state_root, parsed.stateRoot]) {
      if (typeof candidate === "string" && isAbsolute(candidate.trim())) {
        return candidate.trim();
      }
    }
    throw new Error(`Invalid state-root JSON output: ${trimmed}`);
  }
  const firstLine = trimmed.split(/\r?\n/)[0]?.trim() ?? "";
  if (firstLine && isAbsolute(firstLine)) return firstLine;
  throw new Error(`Invalid state-root output: ${trimmed}`);
}

export function computeInstallPaths(
  stateRoot: string,
  version: string,
  sha256: string,
  platform: NodeJS.Platform = process.platform,
): InstallPaths {
  const cleanVersion = version.trim();
  if (
    !cleanVersion ||
    cleanVersion.includes("/") ||
    cleanVersion.includes("\\") ||
    cleanVersion.includes("..")
  ) {
    throw new Error(`Invalid bundled binary version: ${version}`);
  }
  const sha8 = sha256.slice(0, 8).toLowerCase();
  if (!/^[a-f0-9]{8}$/.test(sha8)) {
    throw new Error(`Invalid SHA-256 digest: ${sha256}`);
  }
  const { exeName, linkName } = binaryNames(platform);
  const installRoot = join(stateRoot, "install");
  const dirName = `${cleanVersion}-${sha8}`;
  const versionDir = join(installRoot, dirName);
  return {
    installRoot,
    dirName,
    versionDir,
    targetBinary: join(versionDir, exeName),
    linkPath: join(versionDir, linkName),
    currentLink: join(installRoot, "current"),
  };
}

function findBundledSumsFile(bundledBinary: string): string | null {
  const candidates = [
    join(dirname(bundledBinary), "SHA256SUMS"),
    join(dirname(dirname(bundledBinary)), "SHA256SUMS"),
  ];
  for (const candidate of candidates) {
    if (existsSync(candidate) && lstatSync(candidate).isFile()) {
      return candidate;
    }
  }
  return null;
}

function verifyBundledDigest(
  bundledBinary: string,
  expectedSha256?: string,
  requireManifest = false,
): string {
  const actual = sha256Hex(bundledBinary);
  if (expectedSha256 && actual !== expectedSha256.trim().toLowerCase()) {
    throw new Error(
      `Bundled binary SHA-256 mismatch: expected ${expectedSha256.trim().toLowerCase()}, got ${actual}`,
    );
  }
  const sumsFile = findBundledSumsFile(bundledBinary);
  if (sumsFile) {
    const targetName = basename(bundledBinary);
    const relFromSums = relative(dirname(sumsFile), bundledBinary).replaceAll("\\", "/");
    const content = readFileSync(sumsFile, "utf8");
    let matched = false;
    for (const rawLine of content.split(/\r?\n/)) {
      const line = rawLine.trim();
      if (!line || line.startsWith("#")) continue;
      const match = /^([a-f0-9]{64})[ \t]+\*?(.+)$/i.exec(line);
      if (!match?.[1] || !match[2]) {
        throw new Error(`Invalid SHA256SUMS line in ${sumsFile}: ${rawLine}`);
      }
      const sumHex = match[1].toLowerCase();
      const rel = match[2].trim().replace(/^\.\//, "").replaceAll("\\", "/");
      if (rel === targetName || rel === relFromSums) {
        matched = true;
        if (sumHex !== actual) {
          throw new Error(
            `Bundled binary SHA-256 mismatch in ${sumsFile}: expected ${sumHex}, got ${actual}`,
          );
        }
      }
    }
    if (!matched) {
      throw new Error(`Missing ${relFromSums} entry in ${sumsFile}`);
    }
  } else if (requireManifest && !expectedSha256) {
    throw new Error(`Missing SHA256SUMS for bundled binary: ${bundledBinary}`);
  }
  return actual;
}

function fsyncFile(filePath: string): void {
  const fd = openSync(filePath, "r");
  try {
    fsyncSync(fd);
  } finally {
    closeSync(fd);
  }
}

export function installBundledAfBinary(opts: InstallBinaryOptions): {
  paths: InstallPaths;
  sha256: string;
} {
  const platform = opts.platform ?? process.platform;
  if (!existsSync(opts.bundledBinary) || !statSync(opts.bundledBinary).isFile()) {
    throw new Error(`Bundled binary is missing: ${opts.bundledBinary}`);
  }
  const verifiedDigest = verifyBundledDigest(
    opts.bundledBinary,
    opts.expectedSha256,
    opts.requireManifest ?? false,
  );
  const digest = (opts.sha256 ?? verifiedDigest).toLowerCase();
  if (digest !== verifiedDigest) {
    throw new Error(`Bundled binary SHA-256 mismatch: expected ${digest}, got ${verifiedDigest}`);
  }
  const paths = computeInstallPaths(opts.stateRoot, opts.version, digest, platform);
  mkdirSync(paths.versionDir, { recursive: true });

  let existingIsFile = false;
  let existingIsDir = false;
  try {
    const st = lstatSync(paths.targetBinary);
    existingIsFile = st.isFile();
    existingIsDir = st.isDirectory();
  } catch {
    existingIsFile = false;
  }
  const alreadyValid = existingIsFile && sha256Hex(paths.targetBinary) === digest;

  if (!alreadyValid) {
    const tmpFile = join(paths.versionDir, `.tmp-${process.pid}-${Date.now()}`);
    try {
      copyFileSync(opts.bundledBinary, tmpFile);
      if (platform !== "win32") chmodSync(tmpFile, 0o755);
      const copiedDigest = sha256Hex(tmpFile);
      if (copiedDigest !== digest) {
        throw new Error(`Staged binary SHA-256 mismatch: expected ${digest}, got ${copiedDigest}`);
      }
      fsyncFile(tmpFile);
      if (existingIsDir) {
        rmSync(paths.targetBinary, { recursive: true, force: true });
      }
      renameSync(tmpFile, paths.targetBinary);
    } catch (error) {
      rmSync(tmpFile, { force: true });
      throw error;
    }
  } else if (platform !== "win32") {
    chmodSync(paths.targetBinary, 0o755);
  }

  const { exeName } = binaryNames(platform);
  if (platform === "win32") {
    copyFileSync(paths.targetBinary, paths.linkPath);
  } else {
    replaceSymlinkAtomic(exeName, paths.linkPath);
  }

  if (opts.updateCurrentLink !== false) {
    switchCurrentAfLink(opts.stateRoot, paths.dirName, platform);
  }

  return { paths, sha256: digest };
}

function isDirOnPath(dirPath: string, rawPath: string | undefined): boolean {
  if (!rawPath) return false;
  const expected = resolve(dirPath);
  return rawPath
    .split(delimiter)
    .map((entry) => entry.trim())
    .filter((entry) => Boolean(entry) && (delimiter === ";" || entry.startsWith("/")))
    .some((entry) => resolve(entry) === expected);
}

function buildPathHint(currentLink: string, platform: NodeJS.Platform, env: NodeJS.ProcessEnv) {
  if (isDirOnPath(currentLink, env.PATH)) return null;
  const exportLine =
    platform === "win32" ? `set PATH=${currentLink};%PATH%` : `export PATH="${currentLink}:$PATH"`;
  return { dir: currentLink, exportLine };
}

async function resolveChildPath(
  platform: NodeJS.Platform,
  env: NodeJS.ProcessEnv,
  reader?: EnsureBundledOptions["readLoginShellPath"],
): Promise<string | undefined> {
  const current = env.PATH ?? "";
  if (!usesLoginShellPath(platform) || env.CODEDEN_LOGIN_SHELL === "0") {
    return current || undefined;
  }
  const read = reader ?? readLoginShellPath;
  const fromShell = await read({ env, timeoutMs: 5_000 }).catch(() => null);
  const merged = fromShell ? mergeShellPath(current, fromShell) : current;
  return merged || undefined;
}

function isToolsLockCurrent(stateRoot: string, targetBinary: string, sha256: string): boolean {
  const lockPath = join(stateRoot, "tools.lock.json");
  if (!existsSync(lockPath)) return false;
  try {
    const parsed = JSON.parse(readFileSync(lockPath, "utf8")) as {
      af?: { path?: unknown; sha256?: unknown };
    };
    if (parsed?.af?.path !== targetBinary) return false;
    if (typeof parsed.af.sha256 === "string" && parsed.af.sha256.toLowerCase() !== sha256) {
      return false;
    }
    return true;
  } catch {
    return false;
  }
}

export async function ensureBundledAfInstalled(
  opts: EnsureBundledOptions = {},
): Promise<FirstRunAfResult | null> {
  const platform = opts.platform ?? process.platform;
  const env = opts.env ?? process.env;
  const isPackaged = opts.isPackaged ?? false;
  const bundledBinary = resolveBundledAfBinary({
    isPackaged,
    resourcesPath: opts.resourcesPath,
    platform,
    env,
    explicitPath: opts.bundledBinary,
  });
  if (!bundledBinary) return null;

  const preverifiedSha256 = verifyBundledDigest(bundledBinary, opts.expectedSha256, isPackaged);

  const explicitRoot = env.AGENT_FLOW_STATE_ROOT?.trim();
  if (explicitRoot && !isAbsolute(explicitRoot)) {
    throw new Error(`AGENT_FLOW_STATE_ROOT must be absolute: ${explicitRoot}`);
  }

  const mergedPath = await resolveChildPath(platform, env, opts.readLoginShellPath);
  const bootstrapEnv: NodeJS.ProcessEnv = {
    ...env,
    ...(mergedPath ? { PATH: mergedPath } : {}),
  };

  const stateRoot =
    explicitRoot ||
    (await resolveAfBootstrapStateRoot({
      executable: bundledBinary,
      env: bootstrapEnv,
      platform,
    }));

  const versionResult = await runAfBootstrap({
    executable: bundledBinary,
    argv: ["--version"],
    env: bootstrapEnv,
  });
  if (versionResult.timedOut || versionResult.code !== 0) {
    throw new Error(
      `Bundled --version check failed (${versionResult.code}): ${versionResult.stderr || versionResult.stdout}`.trim(),
    );
  }
  const version = parseAfVersionOutput(versionResult.stdout);

  const { paths, sha256 } = installBundledAfBinary({
    bundledBinary,
    stateRoot,
    version,
    sha256: preverifiedSha256,
    expectedSha256: opts.expectedSha256,
    requireManifest: isPackaged,
    updateCurrentLink: false,
    platform,
  });

  const childEnv: NodeJS.ProcessEnv = { ...bootstrapEnv, AGENT_FLOW_STATE_ROOT: stateRoot };
  let toolsResolveOk = true;
  let toolsResolveMessage: string | null = null;
  if (!isToolsLockCurrent(stateRoot, paths.targetBinary, sha256)) {
    const resolveResult = await runAfBootstrap({
      executable: paths.targetBinary,
      argv: ["tools", "resolve", "--af", paths.targetBinary],
      env: childEnv,
    });
    toolsResolveOk = !resolveResult.timedOut && resolveResult.code === 0;
    toolsResolveMessage = toolsResolveOk
      ? null
      : (resolveResult.stderr || resolveResult.stdout || `exit ${resolveResult.code}`).trim();
  }

  if (toolsResolveOk || !existsSync(paths.currentLink)) {
    switchCurrentAfLink(stateRoot, paths.dirName, platform);
  }

  if (platform === "darwin" && !existsSync(join(stateRoot, "scope.json"))) {
    const scopeResult = await runAfBootstrap({
      executable: paths.targetBinary,
      argv: ["scope", "init"],
      env: childEnv,
      cwd: stateRoot,
    });
    if (scopeResult.timedOut || scopeResult.code !== 0) {
      const msg = (scopeResult.stderr || scopeResult.stdout || `exit ${scopeResult.code}`).trim();
      opts.log?.(`first-run: af scope init failed: ${msg}`);
    }
  }

  const pruneResult = toolsResolveOk
    ? pruneOldAfVersions({
        stateRoot,
        currentDirName: paths.dirName,
        repoPaths: opts.repoPaths,
        platform,
        inspectProcess: opts.inspectProcess,
        log: opts.log,
      })
    : { kept: [], removed: [], errors: [] };

  const pathHint = buildPathHint(paths.currentLink, platform, childEnv);
  const scopeInitPrompt = existsSync(join(stateRoot, "scope.json"))
    ? null
    : "안전한 작업 격리를 위해 터미널에서 af scope init을 한 번 실행해 주세요.";

  if (pathHint) {
    opts.log?.(`first-run: add ${pathHint.dir} to PATH (${pathHint.exportLine})`);
  }
  if (scopeInitPrompt) {
    opts.log?.(`first-run: ${scopeInitPrompt}`);
  }
  if (!toolsResolveOk && toolsResolveMessage) {
    opts.log?.(`first-run: tools resolve failed: ${toolsResolveMessage}`);
  }

  return {
    stateRoot,
    version,
    sha8: sha256.slice(0, 8),
    installedBinary: paths.targetBinary,
    currentLink: paths.currentLink,
    toolsResolveOk,
    toolsResolveMessage,
    pathHint,
    mergedPath: mergedPath ?? null,
    scopeInitPrompt,
    pruneResult,
  };
}
