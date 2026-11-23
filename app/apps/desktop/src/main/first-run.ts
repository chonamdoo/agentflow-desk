import { createHash } from "node:crypto";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  lstatSync,
  mkdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  symlinkSync,
} from "node:fs";
import { delimiter, dirname, isAbsolute, join, resolve } from "node:path";
import { runAfBootstrap } from "@codeden/server/af-bootstrap";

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
  platform?: NodeJS.Platform;
}

export interface EnsureBundledOptions {
  isPackaged?: boolean;
  resourcesPath?: string;
  platform?: NodeJS.Platform;
  env?: NodeJS.ProcessEnv;
  bundledBinary?: string;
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
  scopeInitPrompt: string;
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
  const env = opts.env ?? process.env;
  const candidate = opts.explicitPath ?? env.AFDESK_BUNDLED_AF;
  if (candidate?.trim()) {
    return resolve(candidate.trim());
  }
  if (!opts.isPackaged) return null;
  const resources = opts.resourcesPath ?? process.resourcesPath;
  if (!resources) return null;
  const { exeName } = binaryNames(platform);
  const bundled = join(resources, "bin", exeName);
  return existsSync(bundled) ? bundled : null;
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

function replaceSymlinkAtomic(target: string, linkPath: string): void {
  const tmpLink = join(dirname(linkPath), `.link-${process.pid}-${Date.now()}`);
  try {
    rmSync(tmpLink, { force: true });
    symlinkSync(target, tmpLink);
    renameSync(tmpLink, linkPath);
  } catch (error) {
    rmSync(tmpLink, { force: true });
    throw error;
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
  const digest = (opts.sha256 ?? sha256Hex(opts.bundledBinary)).toLowerCase();
  const paths = computeInstallPaths(opts.stateRoot, opts.version, digest, platform);
  mkdirSync(paths.versionDir, { recursive: true });

  const alreadyValid =
    existsSync(paths.targetBinary) &&
    !lstatSync(paths.targetBinary).isSymbolicLink() &&
    sha256Hex(paths.targetBinary) === digest;

  if (!alreadyValid) {
    const tmpFile = join(paths.versionDir, `.tmp-${process.pid}-${Date.now()}`);
    try {
      copyFileSync(opts.bundledBinary, tmpFile);
      if (platform !== "win32") chmodSync(tmpFile, 0o755);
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

  if (platform === "win32") {
    rmSync(paths.currentLink, { recursive: true, force: true });
    symlinkSync(paths.versionDir, paths.currentLink, "junction");
  } else {
    replaceSymlinkAtomic(paths.dirName, paths.currentLink);
  }

  return { paths, sha256: digest };
}

function isDirOnPath(dirPath: string, rawPath: string | undefined): boolean {
  if (!rawPath) return false;
  const expected = resolve(dirPath);
  return rawPath
    .split(delimiter)
    .map((entry) => entry.trim())
    .filter(Boolean)
    .some((entry) => resolve(entry) === expected);
}

function buildPathHint(currentLink: string, platform: NodeJS.Platform, env: NodeJS.ProcessEnv) {
  if (isDirOnPath(currentLink, env.PATH)) return null;
  const exportLine =
    platform === "win32" ? `set PATH=${currentLink};%PATH%` : `export PATH="${currentLink}:$PATH"`;
  return { dir: currentLink, exportLine };
}

export async function ensureBundledAfInstalled(
  opts: EnsureBundledOptions = {},
): Promise<FirstRunAfResult | null> {
  const platform = opts.platform ?? process.platform;
  const env = opts.env ?? process.env;
  const bundledBinary = resolveBundledAfBinary({
    isPackaged: opts.isPackaged ?? false,
    resourcesPath: opts.resourcesPath,
    platform,
    env,
    explicitPath: opts.bundledBinary,
  });
  if (!bundledBinary) return null;

  const explicitRoot = env.AGENT_FLOW_STATE_ROOT?.trim();
  if (explicitRoot && !isAbsolute(explicitRoot)) {
    throw new Error(`AGENT_FLOW_STATE_ROOT must be absolute: ${explicitRoot}`);
  }

  const stateRootResult = explicitRoot
    ? null
    : await runAfBootstrap({ executable: bundledBinary, argv: ["state-root"], env });
  if (stateRootResult && (stateRootResult.timedOut || stateRootResult.code !== 0)) {
    throw new Error(
      `Bundled state-root check failed (${stateRootResult.code}): ${stateRootResult.stderr || stateRootResult.stdout}`.trim(),
    );
  }
  const stateRoot = explicitRoot || parseStateRootOutput(stateRootResult?.stdout ?? "");

  const versionResult = await runAfBootstrap({
    executable: bundledBinary,
    argv: ["--version"],
    env,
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
    platform,
  });

  const childEnv: NodeJS.ProcessEnv = { ...env, AGENT_FLOW_STATE_ROOT: stateRoot };
  const resolveResult = await runAfBootstrap({
    executable: paths.targetBinary,
    argv: ["tools", "resolve", "--af", paths.targetBinary],
    env: childEnv,
  });

  const toolsResolveOk = !resolveResult.timedOut && resolveResult.code === 0;
  const toolsResolveMessage = toolsResolveOk
    ? null
    : (resolveResult.stderr || resolveResult.stdout || `exit ${resolveResult.code}`).trim();

  const pathHint = buildPathHint(paths.currentLink, platform, env);
  const scopeInitPrompt =
    "Run `af scope init` in a repository to enable workspace execution scope.";

  if (pathHint) {
    opts.log?.(`first-run: add ${pathHint.dir} to PATH (${pathHint.exportLine})`);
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
    scopeInitPrompt,
  };
}
