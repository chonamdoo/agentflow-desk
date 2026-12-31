import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  mkdirSync,
  readdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, relative, resolve, sep } from "node:path";

export const BUILD_STAMP_SCHEMA = 1;
export const BUILD_STAMP_FILENAME = ".e2e-build-stamp";
export const FORCE_BUILD_ENV = "AF_E2E_FORCE_BUILD";

export const WEB_BUILD_INPUT_PATHS = [
  "app/apps/web/src",
  "app/apps/web/public",
  "app/apps/web/index.html",
  "app/apps/web/package.json",
  "app/apps/web/vite.config.ts",
  "app/apps/web/vite-notices-plugin.ts",
  "app/apps/web/tsconfig.json",
  "app/packages/contracts/src",
  "app/packages/contracts/package.json",
  "app/packages/contracts/tsconfig.json",
  "app/package.json",
  "app/pnpm-lock.yaml",
  "app/pnpm-workspace.yaml",
  "app/tsconfig.base.json",
  "app/docs/factory-loop.md",
  "app/THIRD_PARTY_NOTICES.txt",
  "design/ui/agentflow/assets/profiles",
  "design/tokens/preview.json",
  "design/tokens/web-shell.json",
] as const;

export const WEB_OPTIONAL_BUILD_INPUT_PATHS = [
  "app/apps/web/.env",
  "app/apps/web/.env.local",
  "app/apps/web/.env.production",
  "app/apps/web/.env.production.local",
  "app/node_modules/.pnpm/lock.yaml",
] as const;

export type BuildStampReason =
  | "hash-match"
  | "force-build"
  | "missing-dist"
  | "missing-asset"
  | "missing-stamp"
  | "invalid-stamp"
  | "hash-mismatch";

export interface BuildStampStatus {
  status: "fresh" | "stale";
  reason: BuildStampReason;
  hash: string;
}

export interface BuildStampRecord {
  schema: number;
  hash: string;
  builtAt: string;
}

export interface ComputeWebBuildHashOptions {
  inputPaths?: readonly string[];
  optionalInputPaths?: readonly string[];
  env?: NodeJS.ProcessEnv;
}

export interface CheckWebBuildStampOptions extends ComputeWebBuildHashOptions {
  distDir: string;
  stampPath?: string;
}

export interface EnsureWebDistBuiltOptions extends ComputeWebBuildHashOptions {
  repoRoot: string;
  webRoot: string;
  distDir?: string;
  stampPath?: string;
  runBuild?: () => void;
}

export interface EnsureWebDistBuiltResult {
  built: boolean;
  reason: BuildStampReason;
  hash: string;
  durationMs: number;
}

function toPosixRelative(repoRoot: string, absolutePath: string): string {
  const rel = relative(repoRoot, absolutePath);
  return sep === "/" ? rel : rel.split(sep).join("/");
}

function isRegularFile(filePath: string): boolean {
  try {
    return statSync(filePath).isFile();
  } catch {
    return false;
  }
}

function isNonEmptyFile(filePath: string): boolean {
  try {
    const stat = statSync(filePath);
    return stat.isFile() && stat.size > 0;
  } catch {
    return false;
  }
}

function extractLocalHtmlAssets(html: string): string[] {
  const assets: string[] = [];
  const attrPattern = /\b(?:src|href)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))/gi;
  for (const match of html.matchAll(attrPattern)) {
    const raw = (match[1] ?? match[2] ?? match[3] ?? "").trim();
    if (!raw || raw.startsWith("#") || raw.startsWith("//")) {
      continue;
    }
    if (/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(raw)) {
      continue;
    }
    const clean = raw.split(/[?#]/, 1)[0] ?? "";
    if (!clean || clean === "/") {
      continue;
    }
    assets.push(clean);
  }
  return [...new Set(assets)];
}

export function verifyWebDist(
  distDir: string,
): { ok: true } | { ok: false; reason: "missing-dist" | "missing-asset"; missing?: string } {
  const indexPath = join(distDir, "index.html");
  if (!isNonEmptyFile(indexPath)) {
    return { ok: false, reason: "missing-dist" };
  }
  const html = readFileSync(indexPath, "utf8");
  const rootAbs = resolve(distDir);
  const rootPrefix = rootAbs.endsWith(sep) ? rootAbs : `${rootAbs}${sep}`;
  for (const assetUrl of extractLocalHtmlAssets(html)) {
    let decoded: string;
    try {
      decoded = decodeURIComponent(assetUrl);
    } catch {
      return { ok: false, reason: "missing-asset", missing: assetUrl };
    }
    const relativeAsset = decoded.replace(/^\/+/, "").replace(/^\.\//, "");
    if (!relativeAsset) {
      continue;
    }
    const resolvedAsset = resolve(rootAbs, relativeAsset);
    if (!resolvedAsset.startsWith(rootPrefix) || !isRegularFile(resolvedAsset)) {
      return { ok: false, reason: "missing-asset", missing: assetUrl };
    }
  }
  return { ok: true };
}

export function resolveDefaultStampPath(distDir: string): string {
  return join(dirname(resolve(distDir)), BUILD_STAMP_FILENAME);
}

function collectInputFiles(
  repoRoot: string,
  entryPath: string,
  visitedDirs: Set<string>,
  out: string[],
): number {
  const stat = statSync(entryPath);
  if (stat.isFile()) {
    out.push(entryPath);
    return 1;
  }
  if (!stat.isDirectory()) {
    throw new Error(`Unsupported build input type: ${toPosixRelative(repoRoot, entryPath)}`);
  }
  const realDir = realpathSync(entryPath);
  if (visitedDirs.has(realDir)) {
    return 0;
  }
  visitedDirs.add(realDir);
  let found = 0;
  const entries = readdirSync(entryPath).sort();
  for (const name of entries) {
    found += collectInputFiles(repoRoot, join(entryPath, name), visitedDirs, out);
  }
  return found;
}

function collectRelevantEnv(env: NodeJS.ProcessEnv): Array<[string, string]> {
  const pairs: Array<[string, string]> = [["NODE_ENV", env.NODE_ENV || "production"]];
  for (const key of Object.keys(env).sort()) {
    if (!key.startsWith("VITE_")) {
      continue;
    }
    const value = env[key];
    if (value !== undefined) {
      pairs.push([key, value]);
    }
  }
  return pairs;
}

function compareCodeUnits(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

export function computeWebBuildHash(
  repoRoot: string,
  options: ComputeWebBuildHashOptions = {},
): string {
  const inputPaths = options.inputPaths ?? WEB_BUILD_INPUT_PATHS;
  const optionalInputPaths = options.optionalInputPaths ?? WEB_OPTIONAL_BUILD_INPUT_PATHS;
  const env = options.env ?? process.env;
  if (inputPaths.length === 0) {
    throw new Error("Build input path list must not be empty");
  }
  const collected: string[] = [];
  for (const relPath of inputPaths) {
    const absPath = join(repoRoot, relPath);
    const stat = statSync(absPath);
    if (stat.isDirectory()) {
      const count = collectInputFiles(repoRoot, absPath, new Set<string>(), collected);
      if (count === 0) {
        throw new Error(`Build input directory is empty: ${relPath}`);
      }
      continue;
    }
    if (stat.isFile()) {
      collected.push(absPath);
      continue;
    }
    throw new Error(`Unsupported build input type: ${relPath}`);
  }
  const uniqueSorted = [...new Set(collected)].sort((a, b) =>
    compareCodeUnits(toPosixRelative(repoRoot, a), toPosixRelative(repoRoot, b)),
  );
  const hash = createHash("sha256");
  hash.update(`schema:${BUILD_STAMP_SCHEMA}\0`);
  for (const [key, value] of collectRelevantEnv(env)) {
    hash.update(`env:${key}=${value}\0`);
  }
  for (const relPath of [...optionalInputPaths].sort(compareCodeUnits)) {
    const absPath = join(repoRoot, relPath);
    let stat: ReturnType<typeof statSync> | null = null;
    try {
      stat = statSync(absPath);
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") {
        hash.update(`optional:${relPath}\0missing\0`);
        continue;
      }
      throw error;
    }
    if (!stat.isFile()) {
      throw new Error(`Unsupported optional build input type: ${relPath}`);
    }
    hash.update(`optional:${relPath}\0present\0`);
    hash.update(readFileSync(absPath));
    hash.update("\0");
  }
  for (const filePath of uniqueSorted) {
    hash.update(`file:${toPosixRelative(repoRoot, filePath)}\0`);
    hash.update(readFileSync(filePath));
    hash.update("\0");
  }
  return hash.digest("hex");
}

function readStampRecord(stampPath: string): BuildStampRecord | null {
  let raw: string;
  try {
    raw = readFileSync(stampPath, "utf8");
  } catch {
    return null;
  }
  try {
    const parsed = JSON.parse(raw) as Partial<BuildStampRecord>;
    if (
      parsed.schema !== BUILD_STAMP_SCHEMA ||
      typeof parsed.hash !== "string" ||
      !/^[0-9a-f]{64}$/.test(parsed.hash) ||
      typeof parsed.builtAt !== "string"
    ) {
      return null;
    }
    return {
      schema: parsed.schema,
      hash: parsed.hash,
      builtAt: parsed.builtAt,
    };
  } catch {
    return null;
  }
}

export function checkWebBuildStamp(
  repoRoot: string,
  options: CheckWebBuildStampOptions,
): BuildStampStatus {
  const env = options.env ?? process.env;
  const stampPath = options.stampPath ?? resolveDefaultStampPath(options.distDir);
  const hash = computeWebBuildHash(repoRoot, {
    inputPaths: options.inputPaths,
    optionalInputPaths: options.optionalInputPaths,
    env,
  });
  if (env[FORCE_BUILD_ENV] === "1") {
    return { status: "stale", reason: "force-build", hash };
  }
  const distCheck = verifyWebDist(options.distDir);
  if (!distCheck.ok) {
    return { status: "stale", reason: distCheck.reason, hash };
  }
  let stampExists = false;
  try {
    stampExists = statSync(stampPath).isFile();
  } catch {
    stampExists = false;
  }
  if (!stampExists) {
    return { status: "stale", reason: "missing-stamp", hash };
  }
  const stamp = readStampRecord(stampPath);
  if (!stamp) {
    return { status: "stale", reason: "invalid-stamp", hash };
  }
  if (stamp.hash !== hash) {
    return { status: "stale", reason: "hash-mismatch", hash };
  }
  return { status: "fresh", reason: "hash-match", hash };
}

export function writeWebBuildStamp(stampPath: string, hash: string): void {
  const record: BuildStampRecord = {
    schema: BUILD_STAMP_SCHEMA,
    hash,
    builtAt: new Date().toISOString(),
  };
  const tmpPath = `${stampPath}.${process.pid}.${Date.now()}.tmp`;
  mkdirSync(dirname(stampPath), { recursive: true });
  try {
    writeFileSync(tmpPath, `${JSON.stringify(record)}\n`, "utf8");
    renameSync(tmpPath, stampPath);
  } catch (error) {
    rmSync(tmpPath, { force: true });
    throw error;
  }
}

function runViteBuild(webRoot: string, env: NodeJS.ProcessEnv): void {
  const req = createRequire(join(webRoot, "package.json"));
  const vitePkgPath = req.resolve("vite/package.json");
  const vitePkg = JSON.parse(readFileSync(vitePkgPath, "utf8")) as {
    bin?: string | Record<string, string>;
  };
  const binRel = typeof vitePkg.bin === "string" ? vitePkg.bin : vitePkg.bin?.vite;
  if (!binRel) {
    throw new Error(`vite package.json is missing bin entry: ${vitePkgPath}`);
  }
  const viteBin = join(dirname(vitePkgPath), binRel);
  execFileSync(process.execPath, [viteBin, "build"], {
    cwd: webRoot,
    env,
    stdio: ["ignore", 2, 2],
  });
}

export function ensureWebDistBuilt(options: EnsureWebDistBuiltOptions): EnsureWebDistBuiltResult {
  const startedAt = Date.now();
  const env = options.env ?? process.env;
  const distDir = options.distDir ?? join(options.webRoot, "dist");
  const stampPath = options.stampPath ?? resolveDefaultStampPath(distDir);
  const check = checkWebBuildStamp(options.repoRoot, {
    distDir,
    stampPath,
    inputPaths: options.inputPaths,
    optionalInputPaths: options.optionalInputPaths,
    env,
  });
  if (check.status === "fresh") {
    return {
      built: false,
      reason: check.reason,
      hash: check.hash,
      durationMs: Date.now() - startedAt,
    };
  }
  if (options.runBuild) {
    options.runBuild();
  } else {
    runViteBuild(options.webRoot, env);
  }
  const postBuild = verifyWebDist(distDir);
  if (!postBuild.ok) {
    const detail =
      postBuild.reason === "missing-asset"
        ? `missing referenced asset ${postBuild.missing ?? ""}`
        : `missing non-empty ${join(distDir, "index.html")}`;
    throw new Error(`Web build completed invalid output: ${detail}`);
  }
  writeWebBuildStamp(stampPath, check.hash);
  return {
    built: true,
    reason: check.reason,
    hash: check.hash,
    durationMs: Date.now() - startedAt,
  };
}
