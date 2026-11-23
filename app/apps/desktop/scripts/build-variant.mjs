import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  cpSync,
  existsSync,
  lstatSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  readlinkSync,
  rmSync,
} from "node:fs";
import { basename, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const SIGNING_ENV_KEYS = [
  "CSC_LINK",
  "CSC_NAME",
  "CSC_KEY_PASSWORD",
  "WIN_CSC_LINK",
  "WIN_CSC_KEY_PASSWORD",
  "APPLE_ID",
  "APPLE_APP_SPECIFIC_PASSWORD",
  "APPLE_TEAM_ID",
  "APPLE_API_KEY",
  "APPLE_API_KEY_ID",
  "APPLE_API_ISSUER",
  "NOTARY_PROFILE",
  "APPLE_KEYCHAIN_PROFILE",
];

const TEXT_BUNDLE_EXTENSIONS = [".js", ".cjs", ".mjs", ".html", ".css"];

export function parseVariantArgs(argv) {
  const { values } = parseArgs({
    args: argv,
    options: {
      variant: { type: "string", default: "release" },
      dir: { type: "boolean", default: false },
      "dist-only": { type: "boolean", default: false },
      publish: { type: "string", default: "never" },
      arch: { type: "string", multiple: true },
      "out-dir": { type: "string" },
    },
    strict: true,
  });

  if (values.variant !== "release" && values.variant !== "test") {
    throw new Error(`Unsupported --variant "${values.variant}" (expected "release" or "test")`);
  }

  return {
    variant: values.variant,
    dir: Boolean(values.dir),
    distOnly: Boolean(values["dist-only"]),
    publish: values.publish,
    arch: values.arch ?? [],
    outDir: values["out-dir"],
  };
}

export function variantArtifactSuffix(variant) {
  if (variant === "test") return "-test";
  if (variant === "release") return "";
  throw new Error(`Unsupported variant "${variant}"`);
}

export function buildVariantEnv(variant, baseEnv = process.env) {
  if (variant !== "release" && variant !== "test") {
    throw new Error(`Unsupported variant "${variant}"`);
  }
  const env = { ...baseEnv, AFDESK_BUILD_VARIANT: variant };
  if (variant === "test") {
    for (const key of SIGNING_ENV_KEYS) {
      delete env[key];
    }
    env.CSC_IDENTITY_AUTO_DISCOVERY = "false";
  }
  return env;
}

function hashBundleEntry(filePath) {
  if (lstatSync(filePath).isSymbolicLink()) {
    return `symlink:${readlinkSync(filePath)}`;
  }
  return `file:${createHash("sha256").update(readFileSync(filePath)).digest("hex")}`;
}

function listRelativeFiles(rootDir, currentDir = rootDir, out = []) {
  for (const entry of readdirSync(currentDir, { withFileTypes: true })) {
    const full = join(currentDir, entry.name);
    if (entry.isDirectory()) {
      listRelativeFiles(rootDir, full, out);
    } else if (entry.isFile() || entry.isSymbolicLink()) {
      const rel = relative(rootDir, full).replaceAll("\\", "/");
      if (rel.endsWith(".map")) continue;
      out.push(rel);
    }
  }
  return out.sort();
}

export function scanBundleForString(dir, needle) {
  const matches = [];
  for (const rel of listRelativeFiles(dir)) {
    const full = join(dir, rel);
    if (lstatSync(full).isSymbolicLink()) continue;
    if (!TEXT_BUNDLE_EXTENSIONS.some((ext) => rel.endsWith(ext))) continue;
    const text = readFileSync(full, "utf8");
    if (text.includes(needle)) {
      matches.push(rel);
    }
  }
  return matches;
}

export function isAllowedVariantDiffFile(relPath) {
  const norm = relPath.replaceAll("\\", "/");
  if (
    norm === "af" ||
    norm === "bin/af" ||
    norm.endsWith("/bin/af") ||
    norm.endsWith("/af") ||
    norm === "SHA256SUMS" ||
    norm.endsWith("/SHA256SUMS")
  ) {
    return true;
  }
  if (norm.startsWith("web/") || norm.includes("/web/")) {
    return false;
  }
  const base = basename(norm);
  if (
    (base.endsWith(".js") || base.endsWith(".cjs") || base.endsWith(".mjs")) &&
    !norm.includes("node_modules/")
  ) {
    return true;
  }
  return false;
}

export function diffBundleTrees(releaseDir, testDir) {
  const releaseFiles = listRelativeFiles(releaseDir);
  const testFiles = listRelativeFiles(testDir);
  const releaseSet = new Set(releaseFiles);
  const testSet = new Set(testFiles);

  const missingInTest = releaseFiles.filter((f) => !testSet.has(f));
  const missingInRelease = testFiles.filter((f) => !releaseSet.has(f));
  const common = releaseFiles.filter((f) => testSet.has(f));

  const differingFiles = [];
  for (const rel of common) {
    if (hashBundleEntry(join(releaseDir, rel)) !== hashBundleEntry(join(testDir, rel))) {
      differingFiles.push(rel);
    }
  }

  const unexpectedDiffs = differingFiles.filter((rel) => !isAllowedVariantDiffFile(rel));
  const ok =
    missingInTest.length === 0 &&
    missingInRelease.length === 0 &&
    differingFiles.length > 0 &&
    unexpectedDiffs.length === 0;

  return {
    releaseCount: releaseFiles.length,
    testCount: testFiles.length,
    missingInTest,
    missingInRelease,
    differingFiles,
    unexpectedDiffs,
    ok,
  };
}

export function checkBuildLogForMissingPaths(logText) {
  const patterns = [
    /ENOENT:\s+no such file or directory/i,
    /Missing\s+\//,
    /Cannot find module\s+['"]\//,
  ];
  return logText.split(/\r?\n/).filter((line) => patterns.some((pattern) => pattern.test(line)));
}

function runCommandChecked(cmd, args, cwd, env) {
  const res = spawnSync(cmd, args, { cwd, env, encoding: "utf8" });
  const combined = `${res.stdout ?? ""}\n${res.stderr ?? ""}`;
  if (res.stdout) process.stdout.write(res.stdout);
  if (res.stderr) process.stderr.write(res.stderr);
  if (res.status !== 0) {
    throw new Error(`${cmd} ${args.join(" ")} failed with exit code ${res.status ?? 1}`);
  }
  const missing = checkBuildLogForMissingPaths(combined);
  if (missing.length > 0) {
    throw new Error(`Build log contains missing absolute path errors:\n${missing.join("\n")}`);
  }
}

export function runVariantBuild(argv = process.argv.slice(2)) {
  const opts = parseVariantArgs(argv);
  const desktopRoot = resolve(import.meta.dirname, "..");
  const appRoot = resolve(desktopRoot, "../..");
  const env = buildVariantEnv(opts.variant, process.env);

  if (opts.distOnly) {
    if (opts.outDir) {
      env.AFDESK_TSDOWN_OUT_DIR = resolve(opts.outDir);
    }
    runCommandChecked("pnpm", ["--filter", "@codeden/desktop", "build"], appRoot, env);
    return;
  }

  runCommandChecked("pnpm", ["build"], appRoot, env);
  const pkgArgs = ["--filter", "@codeden/desktop", "package"];
  if (opts.dir) pkgArgs.push("--dir");
  if (opts.publish && opts.publish !== "never") pkgArgs.push("--publish", opts.publish);
  for (const arch of opts.arch) {
    pkgArgs.push("--arch", arch);
  }
  runCommandChecked("pnpm", pkgArgs, appRoot, env);

  if (opts.variant === "test") {
    const releaseDir = join(desktopRoot, "release");
    const testOutDir = opts.outDir ? resolve(opts.outDir) : join(desktopRoot, "release-test");
    if (existsSync(releaseDir)) {
      rmSync(testOutDir, { recursive: true, force: true });
      mkdirSync(testOutDir, { recursive: true });
      for (const entry of readdirSync(releaseDir)) {
        const src = join(releaseDir, entry);
        const dotIdx = entry.lastIndexOf(".");
        const targetName =
          dotIdx > 0 && !entry.endsWith("-unpacked")
            ? `${entry.slice(0, dotIdx)}-test${entry.slice(dotIdx)}`
            : `${entry}-test`;
        cpSync(src, join(testOutDir, targetName), { recursive: true, verbatimSymlinks: true });
      }
      rmSync(releaseDir, { recursive: true, force: true });
    }
  }
}

const isMain = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  runVariantBuild();
}
