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
import { dirname, join, relative, sep } from "node:path";

export const BUILD_STAMP_SCHEMA = 1;
export const BUILD_STAMP_FILENAME = ".e2e-build-stamp";
export const FORCE_BUILD_ENV = "AF_E2E_FORCE_BUILD";

export const WEB_BUILD_INPUT_PATHS = [
  "app/apps/web/src",
  "app/apps/web/public",
  "app/apps/web/index.html",
  "app/apps/web/package.json",
  "app/apps/web/vite.config.ts",
  "app/apps/web/tsconfig.json",
  "app/packages/contracts/src",
  "app/packages/contracts/package.json",
  "app/packages/contracts/tsconfig.json",
  "app/package.json",
  "app/pnpm-lock.yaml",
  "app/pnpm-workspace.yaml",
  "app/tsconfig.base.json",
  "app/docs/factory-loop.md",
  "design/ui/agentflow/assets/profiles",
  "design/tokens/preview.json",
  "design/tokens/web-shell.json",
] as const;

export type BuildStampReason =
  | "hash-match"
  | "force-build"
  | "missing-dist"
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

function isNonEmptyFile(filePath: string): boolean {
  try {
    const stat = statSync(filePath);
    return stat.isFile() && stat.size > 0;
  } catch {
    return false;
  }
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
  const pairs: Array<[string, string]> = [];
  for (const key of Object.keys(env).sort()) {
    if (key !== "NODE_ENV" && !key.startsWith("VITE_")) {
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
  const stampPath = options.stampPath ?? join(options.distDir, BUILD_STAMP_FILENAME);
  const hash = computeWebBuildHash(repoRoot, {
    inputPaths: options.inputPaths,
    env,
  });
  if (env[FORCE_BUILD_ENV] === "1") {
    return { status: "stale", reason: "force-build", hash };
  }
  if (!isNonEmptyFile(join(options.distDir, "index.html"))) {
    return { status: "stale", reason: "missing-dist", hash };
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
    stdio: "inherit",
  });
}

export function ensureWebDistBuilt(options: EnsureWebDistBuiltOptions): EnsureWebDistBuiltResult {
  const startedAt = Date.now();
  const env = options.env ?? process.env;
  const distDir = options.distDir ?? join(options.webRoot, "dist");
  const stampPath = options.stampPath ?? join(distDir, BUILD_STAMP_FILENAME);
  const check = checkWebBuildStamp(options.repoRoot, {
    distDir,
    stampPath,
    inputPaths: options.inputPaths,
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
  if (!isNonEmptyFile(join(distDir, "index.html"))) {
    throw new Error(`Web build completed without non-empty ${join(distDir, "index.html")}`);
  }
  writeWebBuildStamp(stampPath, check.hash);
  return {
    built: true,
    reason: check.reason,
    hash: check.hash,
    durationMs: Date.now() - startedAt,
  };
}
