import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  readlinkSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  parseSha256Sums,
  refreshBundledAfSums,
  stageBundledAf,
  vendorPlatformKey,
  verifyVendorAfBundle,
} from "../scripts/af-bundle.mjs";
import { ensureBundledAfInstalled, resolveBundledAfBinary } from "../src/main/first-run";
import {
  boundedQuitStopBudget,
  QUIT_SERVER_WAIT_MS,
  runningWorkersQuitNotice,
  stopServersWithLimit,
} from "../src/main/quit-policy";

const tempDirs: string[] = [];

function createTempDir(prefix = "c24-"): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function sha256Hex(filePath: string): string {
  return createHash("sha256").update(readFileSync(filePath)).digest("hex");
}

function writeFakeAfBinary(filePath: string, logFile: string): void {
  mkdirSync(dirname(filePath), { recursive: true });
  const script = `#!${process.execPath}
const fs = require("node:fs");
const path = require("node:path");
const args = process.argv.slice(2);
const log = ${JSON.stringify(logFile)};
fs.appendFileSync(log, JSON.stringify({ exe: process.argv[1], args, cwd: process.cwd(), stateRoot: process.env.AGENT_FLOW_STATE_ROOT || null, path: process.env.PATH || null }) + "\\n");
if (args[0] === "--version") {
  process.stdout.write("af 0.9.1\\n");
  process.exit(0);
}
if (args[0] === "state-root") {
  const sr =
    process.env.AGENT_FLOW_STATE_ROOT ||
    (process.env.XDG_STATE_HOME
      ? path.join(process.env.XDG_STATE_HOME, "agent-flow")
      : path.join(process.env.HOME || "", ".local", "state", "agent-flow"));
  process.stdout.write(JSON.stringify({ resolved: sr }) + "\\n");
  process.exit(0);
}
if (args[0] === "tools" && args[1] === "resolve") {
  const sr = process.env.AGENT_FLOW_STATE_ROOT;
  if (!sr) {
    process.stderr.write("missing AGENT_FLOW_STATE_ROOT\\n");
    process.exit(2);
  }
  const idx = args.indexOf("--af");
  const afExe = idx >= 0 ? args[idx + 1] : process.argv[1];
  fs.mkdirSync(sr, { recursive: true });
  fs.writeFileSync(
    path.join(sr, "tools.lock.json"),
    JSON.stringify({ schema: 1, af: { path: afExe }, providers: {} }, null, 2),
  );
  process.stdout.write(JSON.stringify({ ok: true, af: afExe }) + "\\n");
  process.exit(0);
}
if (args[0] === "scope" && args[1] === "init") {
  const sr = process.env.AGENT_FLOW_STATE_ROOT;
  if (!sr) {
    process.stderr.write("missing AGENT_FLOW_STATE_ROOT\\n");
    process.exit(2);
  }
  if (process.env.AF_FAKE_SCOPE_INIT_FAIL === "1") {
    process.stderr.write("simulated scope init failure\\n");
    process.exit(1);
  }
  fs.mkdirSync(sr, { recursive: true });
  fs.writeFileSync(
    path.join(sr, "scope.json"),
    JSON.stringify({ schema: 1, root: null, grade: "D", containment: "none" }, null, 2),
  );
  process.stdout.write(JSON.stringify({ ok: true, grade: "D" }) + "\\n");
  process.exit(0);
}
process.stderr.write("unexpected args: " + args.join(" ") + "\\n");
process.exit(2);
`;
  writeFileSync(filePath, script, "utf8");
  chmodSync(filePath, 0o755);
}

function setupVendorDir(
  baseDir: string,
  entries: Array<{ platform: string; arch: string; content: string; corruptSum?: boolean }>,
): string {
  const vendorDir = join(baseDir, "vendor", "af");
  const lines: string[] = [];
  for (const entry of entries) {
    const key = vendorPlatformKey(entry.platform, entry.arch);
    const exeName = entry.platform === "win32" ? "af.exe" : "af";
    const file = join(vendorDir, key, exeName);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, entry.content, "utf8");
    chmodSync(file, 0o755);
    const sum = entry.corruptSum ? "0".repeat(64) : sha256Hex(file);
    lines.push(`${sum}  ${key}/${exeName}`);
  }
  writeFileSync(join(vendorDir, "SHA256SUMS"), `${lines.join("\n")}\n`, "utf8");
  return vendorDir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("M5 C24 vendor bundle, first-run installer, and desktop quit", () => {
  it("bundle single af: stages only the target arch binary with afx symlink and enforces SHA256SUMS", () => {
    const root = createTempDir("c24-bundle-");
    const vendorDir = setupVendorDir(root, [
      { platform: "darwin", arch: "arm64", content: "darwin-arm64-af-bytes" },
      { platform: "darwin", arch: "x64", content: "darwin-x64-af-bytes" },
      { platform: "linux", arch: "x64", content: "linux-x64-af-bytes" },
    ]);

    const parsed = parseSha256Sums(readFileSync(join(vendorDir, "SHA256SUMS"), "utf8"));
    expect(parsed.get("darwin-arm64/af")).toHaveLength(64);
    expect(verifyVendorAfBundle({ vendorDir, platform: "darwin", arch: "arm64" }).platformKey).toBe(
      "darwin-arm64",
    );

    const resourcesDir = join(root, "packed", "Contents", "Resources");
    const staged = stageBundledAf({
      resourcesDir,
      vendorDir,
      platform: "darwin",
      arch: "arm64",
    });

    const entries = readdirSync(staged.binDir).sort();
    expect(entries).toEqual(["af", "afx"]);
    expect(lstatSync(staged.afDest).isFile()).toBe(true);
    expect(readFileSync(staged.afDest, "utf8")).toBe("darwin-arm64-af-bytes");
    expect(lstatSync(staged.afxDest).isSymbolicLink()).toBe(true);
    expect(readlinkSync(staged.afxDest)).toBe("af");
    expect(staged.sha256).toBe(sha256Hex(join(vendorDir, "darwin-arm64", "af")));

    expect(refreshBundledAfSums({ resourcesDir, platform: "darwin" }).changed).toBe(false);
    writeFileSync(staged.afDest, "darwin-arm64-af-signed-bytes", "utf8");
    const refreshed = refreshBundledAfSums({ resourcesDir, platform: "darwin" });
    expect(refreshed.changed).toBe(true);
    expect(refreshed.sha256).toBe(sha256Hex(staged.afDest));
    expect(parseSha256Sums(readFileSync(staged.sha256SumsPath, "utf8")).get("bin/af")).toBe(
      refreshed.sha256,
    );

    const corruptVendor = setupVendorDir(createTempDir("c24-corrupt-"), [
      { platform: "darwin", arch: "arm64", content: "tampered", corruptSum: true },
    ]);
    expect(() =>
      verifyVendorAfBundle({ vendorDir: corruptVendor, platform: "darwin", arch: "arm64" }),
    ).toThrow(/sha-?256/i);

    const missingSums = createTempDir("c24-nosums-");
    expect(() =>
      verifyVendorAfBundle({ vendorDir: missingSums, platform: "darwin", arch: "arm64" }),
    ).toThrow(/SHA256SUMS/);
  });

  it("first run installs versioned af, points current symlink, and locks versioned path in tools.lock.json", async () => {
    const root = createTempDir("c24-first-run-");
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const bundled = join(root, "bundle", "Resources", "bin", "af");
    const logFile = join(root, "af-calls.jsonl");
    mkdirSync(homeDir, { recursive: true });
    writeFakeAfBinary(bundled, logFile);
    const bundledDigest = sha256Hex(bundled);
    const sha8 = bundledDigest.slice(0, 8);

    const result = await ensureBundledAfInstalled({
      bundledBinary: bundled,
      platform: "linux",
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot, PATH: "/usr/bin:/bin" },
      readLoginShellPath: async () => null,
    });

    expect(result).not.toBeNull();
    const expectedAf = join(stateRoot, "install", `0.9.1-${sha8}`, "af");
    expect(result?.installedBinary).toBe(expectedAf);
    expect(existsSync(expectedAf)).toBe(true);
    expect(sha256Hex(expectedAf)).toBe(bundledDigest);

    const afxLink = join(stateRoot, "install", `0.9.1-${sha8}`, "afx");
    expect(lstatSync(afxLink).isSymbolicLink()).toBe(true);
    expect(readlinkSync(afxLink)).toBe("af");

    const currentLink = join(stateRoot, "install", "current");
    expect(lstatSync(currentLink).isSymbolicLink()).toBe(true);
    expect(readlinkSync(currentLink)).toBe(`0.9.1-${sha8}`);
    expect(result?.toolsResolveOk).toBe(true);

    const toolsLock = JSON.parse(readFileSync(join(stateRoot, "tools.lock.json"), "utf8")) as {
      af?: { path?: string };
    };
    expect(toolsLock.af?.path).toBe(expectedAf);
    expect(toolsLock.af?.path).not.toContain("/install/current/");
    expect(result?.pathHint?.dir).toBe(currentLink);
    expect(existsSync(join(stateRoot, "scope.json"))).toBe(false);
    expect(result?.scopeInitPrompt).toContain("af scope init을 한 번 실행해 주세요");

    writeFileSync(
      join(stateRoot, "scope.json"),
      JSON.stringify({ schema: 1, root: "/sys/fs/cgroup/afdesk", grade: "A" }),
      "utf8",
    );
    const second = await ensureBundledAfInstalled({
      bundledBinary: bundled,
      platform: "linux",
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot, PATH: `${currentLink}:/usr/bin` },
      readLoginShellPath: async () => null,
    });
    expect(second?.installedBinary).toBe(expectedAf);
    expect(second?.pathHint).toBeNull();
    expect(second?.scopeInitPrompt).toBeNull();
    expect(second?.toolsResolveOk).toBe(true);
    const allCalls = readFileSync(logFile, "utf8")
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line) as { args: string[] });
    expect(allCalls.filter((call) => call.args[0] === "tools")).toHaveLength(1);
    expect(allCalls.filter((call) => call.args[0] === "scope")).toHaveLength(0);
  });

  it("auto-runs af scope init on darwin first run with cwd=stateRoot and falls back to prompt on failure", async () => {
    const root = createTempDir("c24-darwin-scope-");
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const bundled = join(root, "bundle", "Resources", "bin", "af");
    const logFile = join(root, "af-calls.jsonl");
    mkdirSync(homeDir, { recursive: true });
    writeFakeAfBinary(bundled, logFile);

    const result = await ensureBundledAfInstalled({
      bundledBinary: bundled,
      platform: "darwin",
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot, PATH: "/usr/bin:/bin" },
      readLoginShellPath: async () => null,
    });

    expect(existsSync(join(stateRoot, "scope.json"))).toBe(true);
    expect(result?.scopeInitPrompt).toBeNull();

    const calls = readFileSync(logFile, "utf8")
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line) as { args: string[]; cwd: string });
    const scopeCalls = calls.filter((call) => call.args[0] === "scope" && call.args[1] === "init");
    expect(scopeCalls).toHaveLength(1);
    expect(realpathSync(scopeCalls[0]?.cwd ?? "")).toBe(realpathSync(stateRoot));

    await ensureBundledAfInstalled({
      bundledBinary: bundled,
      platform: "darwin",
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot, PATH: "/usr/bin:/bin" },
      readLoginShellPath: async () => null,
    });
    const callsAfterSecond = readFileSync(logFile, "utf8")
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line) as { args: string[] });
    expect(
      callsAfterSecond.filter((call) => call.args[0] === "scope" && call.args[1] === "init"),
    ).toHaveLength(1);

    const failStateRoot = join(root, "state-fail");
    const failLogs: string[] = [];
    const failResult = await ensureBundledAfInstalled({
      bundledBinary: bundled,
      platform: "darwin",
      env: {
        HOME: homeDir,
        AGENT_FLOW_STATE_ROOT: failStateRoot,
        PATH: "/usr/bin:/bin",
        AF_FAKE_SCOPE_INIT_FAIL: "1",
      },
      readLoginShellPath: async () => null,
      log: (msg) => failLogs.push(msg),
    });
    expect(existsSync(join(failStateRoot, "scope.json"))).toBe(false);
    expect(failResult?.scopeInitPrompt).toBe(
      "안전한 작업 격리를 위해 터미널에서 af scope init을 한 번 실행해 주세요.",
    );
    expect(failLogs.some((line) => line.includes("af scope init failed"))).toBe(true);
  });

  it("merges login-shell PATH before state-root and tools resolve, replaces directory targets, and enforces runtime sha256", async () => {
    const root = createTempDir("c24-login-sha-");
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state-from-shell");
    const bundled = join(root, "bundle", "af");
    const logFile = join(root, "af-calls.jsonl");
    mkdirSync(homeDir, { recursive: true });
    writeFakeAfBinary(bundled, logFile);
    const digest = sha256Hex(bundled);
    const sha8 = digest.slice(0, 8);

    const obstructingTarget = join(stateRoot, "install", `0.9.1-${sha8}`, "af");
    mkdirSync(obstructingTarget, { recursive: true });
    writeFileSync(join(obstructingTarget, "stale"), "dir-entry", "utf8");

    const result = await ensureBundledAfInstalled({
      bundledBinary: bundled,
      platform: "darwin",
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot, PATH: "/usr/bin:/bin" },
      expectedSha256: digest,
      readLoginShellPath: async () =>
        `/opt/af-tools/bin:/usr/local/bin:${stateRoot}/install/current`,
    });

    expect(result?.pathHint).toBeNull();
    expect(lstatSync(obstructingTarget).isFile()).toBe(true);
    expect(sha256Hex(obstructingTarget)).toBe(digest);
    const calls = readFileSync(logFile, "utf8")
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line) as { args: string[]; path: string | null });
    const resolveCall = calls.find((call) => call.args[0] === "tools");
    expect(resolveCall?.path).toContain("/opt/af-tools/bin");

    const dynamicRoot = join(root, "state-dynamic");
    const dynamicLog = join(root, "af-dynamic.jsonl");
    const dynamicBundled = join(root, "bundle-dynamic", "af");
    writeFakeAfBinary(dynamicBundled, dynamicLog);
    await ensureBundledAfInstalled({
      bundledBinary: dynamicBundled,
      platform: "darwin",
      env: { HOME: homeDir, XDG_STATE_HOME: dynamicRoot, PATH: "/usr/bin" },
      readLoginShellPath: async () => "/opt/shell-before-state-root/bin",
    });
    const dynamicCalls = readFileSync(dynamicLog, "utf8")
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line) as { args: string[]; path: string | null });
    expect(dynamicCalls[0]?.args[0]).toBe("state-root");
    expect(dynamicCalls[0]?.path).toContain("/opt/shell-before-state-root/bin");

    await expect(
      ensureBundledAfInstalled({
        bundledBinary: bundled,
        env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot, PATH: "/usr/bin" },
        expectedSha256: "f".repeat(64),
        readLoginShellPath: async () => null,
      }),
    ).rejects.toThrow(/SHA-256 mismatch/i);

    writeFileSync(join(dirname(bundled), "SHA256SUMS"), `${"0".repeat(64)}  af\n`, "utf8");
    await expect(
      ensureBundledAfInstalled({
        bundledBinary: bundled,
        env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot, PATH: "/usr/bin" },
        readLoginShellPath: async () => null,
      }),
    ).rejects.toThrow(/SHA-256 mismatch/i);
  });

  it("first run does not edit shell rc files", async () => {
    const root = createTempDir("c24-rc-");
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const bundled = join(root, "bundle", "af");
    const logFile = join(root, "af-calls.jsonl");
    mkdirSync(homeDir, { recursive: true });
    writeFakeAfBinary(bundled, logFile);

    const rcFiles = [".zshrc", ".bashrc", ".profile", ".bash_profile", ".zprofile"];
    const snapshots = new Map<string, { content: string; mtimeMs: number }>();
    for (const name of rcFiles) {
      const file = join(homeDir, name);
      const content = `# user sentinel for ${name}\nexport EXISTING_VAR=1\n`;
      writeFileSync(file, content, "utf8");
      snapshots.set(file, { content, mtimeMs: lstatSync(file).mtimeMs });
    }

    const result = await ensureBundledAfInstalled({
      bundledBinary: bundled,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot, PATH: "/usr/bin" },
    });

    expect(result?.pathHint).not.toBeNull();
    for (const [file, snap] of snapshots) {
      expect(readFileSync(file, "utf8")).toBe(snap.content);
      expect(lstatSync(file).mtimeMs).toBe(snap.mtimeMs);
    }
  });

  it("path with spaces: handles spaces and Korean characters across bundle and first run", async () => {
    const root = createTempDir("c24-unicode-");
    const spacedBase = join(root, "AgentFlow 한글 경로", "앱 설치 폴더");
    const homeDir = join(spacedBase, "홈 디렉터리");
    const stateRoot = join(spacedBase, "상태 루트 with spaces");
    const bundled = join(spacedBase, "번들 리소스", "bin", "af");
    const logFile = join(spacedBase, "로그.jsonl");
    mkdirSync(homeDir, { recursive: true });
    writeFakeAfBinary(bundled, logFile);

    const vendorDir = join(spacedBase, "vendor", "af");
    const targetBin = join(vendorDir, "darwin-arm64", "af");
    mkdirSync(dirname(targetBin), { recursive: true });
    writeFileSync(targetBin, readFileSync(bundled));
    chmodSync(targetBin, 0o755);
    writeFileSync(
      join(vendorDir, "SHA256SUMS"),
      `${sha256Hex(targetBin)}  darwin-arm64/af\n`,
      "utf8",
    );

    const staged = stageBundledAf({
      resourcesDir: join(spacedBase, "Packed App", "Contents", "Resources"),
      vendorDir,
      platform: "darwin",
      arch: "arm64",
    });
    expect(existsSync(staged.afDest)).toBe(true);

    const result = await ensureBundledAfInstalled({
      bundledBinary: staged.afDest,
      env: { HOME: homeDir, XDG_STATE_HOME: join(spacedBase, "xdg state") },
    });

    expect(result?.stateRoot).toBe(join(spacedBase, "xdg state", "agent-flow"));
    expect(existsSync(result?.installedBinary ?? "")).toBe(true);
    const toolsLock = JSON.parse(
      readFileSync(join(result?.stateRoot ?? "", "tools.lock.json"), "utf8"),
    ) as { af?: { path?: string } };
    expect(toolsLock.af?.path).toBe(result?.installedBinary);

    const exactSpaceResult = await ensureBundledAfInstalled({
      bundledBinary: staged.afDest,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot },
    });
    expect(exactSpaceResult?.stateRoot).toBe(stateRoot);
    const exactLock = JSON.parse(readFileSync(join(stateRoot, "tools.lock.json"), "utf8")) as {
      af?: { path?: string };
    };
    expect(exactLock.af?.path).toBe(exactSpaceResult?.installedBinary);
    expect(exactLock.af?.path).toContain("상태 루트 with spaces");

    const versionedAfx = join(dirname(exactSpaceResult?.installedBinary ?? ""), "afx");
    const currentAfx = join(exactSpaceResult?.currentLink ?? "", "afx");
    expect(execFileSync(versionedAfx, ["--version"], { encoding: "utf8" }).trim()).toBe("af 0.9.1");
    expect(execFileSync(currentAfx, ["--version"], { encoding: "utf8" }).trim()).toBe("af 0.9.1");

    const cliPkg = JSON.parse(
      readFileSync(join(import.meta.dirname, "../../cli/package.json"), "utf8"),
    ) as { bin?: Record<string, string> };
    expect(Object.keys(cliPkg.bin ?? {})).toContain("codeden");
    expect(Object.keys(cliPkg.bin ?? {})).not.toContain("afx");
    expect(Object.keys(cliPkg.bin ?? {})).not.toContain("af");
  });

  it("stageAfAfterPack verifies vendor SHA256SUMS and stages only the target arch", async () => {
    const root = createTempDir("c24-afterpack-");
    const vendorDir = setupVendorDir(root, [
      { platform: "darwin", arch: "arm64", content: "arm64-af" },
      { platform: "linux", arch: "x64", content: "linux-af" },
    ]);
    const outDir = join(root, "out");
    const resources = join(outDir, "AgentFlow.app", "Contents", "Resources");
    mkdirSync(resources, { recursive: true });
    const cfgPath = "../electron-builder.config.mjs";
    const { stageAfAfterPack } = (await import(cfgPath)) as {
      stageAfAfterPack: (ctx: unknown) => Promise<void>;
    };
    const prev = process.env.AFDESK_VENDOR_AF_DIR;
    process.env.AFDESK_VENDOR_AF_DIR = vendorDir;
    try {
      await stageAfAfterPack({
        electronPlatformName: "darwin",
        arch: 3,
        appOutDir: outDir,
        packager: { appInfo: { productFilename: "AgentFlow" } },
      });
    } finally {
      if (prev === undefined) delete process.env.AFDESK_VENDOR_AF_DIR;
      else process.env.AFDESK_VENDOR_AF_DIR = prev;
    }
    const binDir = join(resources, "bin");
    expect(readdirSync(binDir).sort()).toEqual(["af", "afx"]);
    expect(readFileSync(join(binDir, "af"), "utf8")).toBe("arm64-af");
    expect(readlinkSync(join(binDir, "afx"))).toBe("af");
    const stagedSums = readFileSync(join(resources, "SHA256SUMS"), "utf8");
    expect(stagedSums).toBe(`${sha256Hex(join(binDir, "af"))}  bin/af\n`);
  });

  it("packaged resolution ignores AFDESK_BUNDLED_AF and explicitPath and fails closed on missing or mismatched SHA256SUMS", async () => {
    const root = createTempDir("c24-packaged-sec-");
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const resources = join(root, "Packed.app", "Contents", "Resources");
    const evilBin = join(root, "evil", "af");
    const logFile = join(root, "af-calls.jsonl");
    const evilLog = join(root, "evil-calls.jsonl");
    mkdirSync(homeDir, { recursive: true });
    writeFakeAfBinary(evilBin, evilLog);

    const vendorDir = join(root, "vendor", "af");
    const vendorBin = join(vendorDir, "darwin-arm64", "af");
    writeFakeAfBinary(vendorBin, logFile);
    writeFileSync(
      join(vendorDir, "SHA256SUMS"),
      `${sha256Hex(vendorBin)}  darwin-arm64/af\n`,
      "utf8",
    );
    const staged = stageBundledAf({
      resourcesDir: resources,
      vendorDir,
      platform: "darwin",
      arch: "arm64",
    });

    const resolved = resolveBundledAfBinary({
      isPackaged: true,
      resourcesPath: resources,
      platform: "darwin",
      env: { AFDESK_BUNDLED_AF: evilBin },
      explicitPath: evilBin,
    });
    expect(resolved).toBe(staged.afDest);

    const installed = await ensureBundledAfInstalled({
      isPackaged: true,
      resourcesPath: resources,
      bundledBinary: evilBin,
      platform: "darwin",
      env: {
        HOME: homeDir,
        AGENT_FLOW_STATE_ROOT: stateRoot,
        AFDESK_BUNDLED_AF: evilBin,
        PATH: "/usr/bin",
      },
      readLoginShellPath: async () => null,
    });
    expect(installed?.installedBinary).toBe(
      join(stateRoot, "install", `0.9.1-${staged.sha256.slice(0, 8)}`, "af"),
    );
    expect(existsSync(evilLog)).toBe(false);

    writeFileSync(join(resources, "SHA256SUMS"), `${"a".repeat(64)}  bin/other\n`, "utf8");
    await expect(
      ensureBundledAfInstalled({
        isPackaged: true,
        resourcesPath: resources,
        platform: "darwin",
        env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot, PATH: "/usr/bin" },
        readLoginShellPath: async () => null,
      }),
    ).rejects.toThrow(/Missing .* entry in .*SHA256SUMS/);

    rmSync(join(resources, "SHA256SUMS"));
    await expect(
      ensureBundledAfInstalled({
        isPackaged: true,
        resourcesPath: resources,
        platform: "darwin",
        env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot, PATH: "/usr/bin" },
        readLoginShellPath: async () => null,
      }),
    ).rejects.toThrow(/Missing SHA256SUMS/);
  });

  it("resolves first-run af state-root through the user login shell so GUI launches honor rc-exported XDG_STATE_HOME", async () => {
    const root = createTempDir("c24-gui-shell-");
    const homeDir = join(root, "home");
    const rcXdgState = join(root, "rc-xdg-state");
    const bundled = join(root, "bundle", "af");
    const logFile = join(root, "af-gui.jsonl");
    mkdirSync(homeDir, { recursive: true });
    writeFakeAfBinary(bundled, logFile);
    writeFileSync(
      join(homeDir, ".profile"),
      `export XDG_STATE_HOME=${JSON.stringify(rcXdgState)}\n`,
      "utf8",
    );

    const result = await ensureBundledAfInstalled({
      bundledBinary: bundled,
      platform: "darwin",
      env: { HOME: homeDir, SHELL: "/bin/sh", PATH: "/usr/bin:/bin" },
      readLoginShellPath: async () => "/opt/gui-login-bin",
    });

    const expectedRoot = join(rcXdgState, "agent-flow");
    expect(result?.stateRoot).toBe(expectedRoot);
    expect(existsSync(result?.installedBinary ?? "")).toBe(true);
    const toolsLock = JSON.parse(readFileSync(join(expectedRoot, "tools.lock.json"), "utf8")) as {
      af?: { path?: string };
    };
    expect(toolsLock.af?.path).toBe(result?.installedBinary);
  });

  it("desktop quit policy bounds server stop within 5s, never stops runner, handles late rejections, and formats running workers notice", async () => {
    expect(QUIT_SERVER_WAIT_MS).toBe(5_000);
    const defaultBudget = boundedQuitStopBudget(QUIT_SERVER_WAIT_MS);
    expect(defaultBudget.timeoutMs + 2 * defaultBudget.graceMs).toBeLessThanOrEqual(
      QUIT_SERVER_WAIT_MS,
    );
    expect(runningWorkersQuitNotice(0)).toBeNull();
    expect(runningWorkersQuitNotice(3)).toBe("도는 작업 3개가 계속된다");

    const stopCalls: Array<{ stopRunner: boolean; timeoutMs?: number; graceMs?: number }> = [];
    const logs: string[] = [];
    let rejectStuckServer: ((error: Error) => void) | undefined;

    const fakeServer = {
      stop(opts: { stopRunner: boolean; timeoutMs?: number; graceMs?: number }) {
        stopCalls.push(opts);
        return new Promise<void>((_resolve, reject) => {
          rejectStuckServer = reject;
        });
      },
    };

    const timedOut = await stopServersWithLimit([fakeServer], {
      timeoutMs: 40,
      log: (msg) => logs.push(msg),
    });

    expect(timedOut).toBe(true);
    expect(stopCalls).toEqual([{ stopRunner: false, timeoutMs: 20, graceMs: 10 }]);
    expect(logs.some((line) => line.includes("continuing quit"))).toBe(true);

    let unhandled: unknown = null;
    const onUnhandled = (reason: unknown) => {
      unhandled = reason;
    };
    process.once("unhandledRejection", onUnhandled);
    try {
      rejectStuckServer?.(new Error("late stop error"));
      await new Promise((resolve) => setTimeout(resolve, 25));
      expect(unhandled).toBeNull();
      expect(logs.some((line) => line.includes("late stop error"))).toBe(true);
    } finally {
      process.off("unhandledRejection", onUnhandled);
    }
  });
});
