import { type ChildProcess, execFileSync, fork } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";
import {
  buildVariantEnv,
  checkBuildLogForMissingPaths,
  diffBundleTrees,
  parseVariantArgs,
  runVariantBuild,
  scanBundleForString,
  variantArtifactSuffix,
} from "../scripts/build-variant.mjs";
import {
  verifyHooklessCheck1DoctorAndHash,
  verifyHooklessCheck2Paths,
  verifyHooklessCheck3NoHooks,
  verifyHooklessCheck4RealFlow,
  verifyHooklessCheck5TwoBundleDiff,
} from "./support/installed-conformance";

const desktopRoot = resolve(import.meta.dirname, "..");
const appRoot = resolve(desktopRoot, "../..");
const conformanceAfSource = resolve(appRoot, "apps/server/test/af/conformance/conformance-af.mjs");

function sha256File(filePath: string): string {
  return createHash("sha256").update(readFileSync(filePath)).digest("hex");
}

function initGitRepo(repoDir: string): void {
  mkdirSync(repoDir, { recursive: true });
  const git = (...args: string[]) =>
    execFileSync("git", ["-C", repoDir, ...args], { stdio: "pipe" });
  git("init", "-q", "-b", "main");
  git("config", "user.email", "c27@example.com");
  git("config", "user.name", "C27");
  writeFileSync(join(repoDir, "README.md"), "# c27\n");
  git("add", ".");
  git("commit", "-q", "-m", "init");
}

function writeWrappedAf(targetPath: string, mode: "release" | "test"): void {
  const source = readFileSync(conformanceAfSource, "utf8");
  const lines = source.split("\n");
  const shebang = lines[0] ?? "#!/usr/bin/env node";
  const body = lines.slice(1).join("\n");
  const prelude =
    mode === "release"
      ? [
          'if (process.argv.includes("--seam-selftest")) {',
          '  process.stderr.write("af: unsupported flag --seam-selftest in release build\\n");',
          "  process.exit(2);",
          "}",
          "delete process.env.AF_TEST_FAULT;",
          "delete process.env.AF_TEST_DISABLE;",
          "delete process.env.AF_TEST_CLOCK;",
          "delete process.env.AF_TEST_ID_SEED;",
          "delete process.env.AF_TEST_IDENTITY;",
        ].join("\n")
      : [
          'if (process.argv.includes("--seam-selftest") && process.env.AF_TEST_FAULT === "seams.selftest:kill") {',
          '  process.kill(process.pid, "SIGKILL");',
          "}",
        ].join("\n");
  mkdirSync(dirname(targetPath), { recursive: true });
  writeFileSync(targetPath, `${shebang}\n${prelude}\n${body}`, { mode: 0o755 });
  chmodSync(targetPath, 0o755);
}

function installVersionedAf(opts: {
  stateRoot: string;
  mode: "release" | "test";
  version?: string;
  pinnedPathEnv?: string;
}): {
  afPath: string;
  afxPath: string;
  currentDir: string;
  sha256: string;
  sha256SumsPath: string;
  sha256Key: string;
} {
  const version = opts.version ?? "0.7.9";
  const tmpAf = join(opts.stateRoot, `tmp-af-${opts.mode}-${Date.now()}`);
  writeWrappedAf(tmpAf, opts.mode);
  const sha256 = sha256File(tmpAf);
  const versionDir = join(opts.stateRoot, "install", `${version}-${sha256.slice(0, 8)}`);
  mkdirSync(versionDir, { recursive: true });
  const afPath = join(versionDir, "af");
  cpSync(tmpAf, afPath);
  chmodSync(afPath, 0o755);
  rmSync(tmpAf, { force: true });

  const afxPath = join(versionDir, "afx");
  symlinkSync("af", afxPath);

  const currentDir = join(opts.stateRoot, "install", "current");
  rmSync(currentDir, { recursive: true, force: true });
  symlinkSync(versionDir, currentDir);

  const realAfPath = realpathSync(afPath);
  const sha256Key = `darwin-arm64/af`;
  const sha256SumsPath = join(opts.stateRoot, "SHA256SUMS");
  writeFileSync(sha256SumsPath, `${sha256}  ${sha256Key}\n`);

  writeFileSync(join(opts.stateRoot, "host-id"), "c27-host-1\n");
  writeFileSync(
    join(opts.stateRoot, "tools.lock.json"),
    JSON.stringify(
      {
        schema: 1,
        af: { path: realAfPath, sha256 },
        path_env: opts.pinnedPathEnv ?? process.env.PATH ?? "/usr/bin:/bin",
      },
      null,
      2,
    ),
  );

  return {
    afPath: realAfPath,
    afxPath: join(currentDir, "afx"),
    currentDir,
    sha256,
    sha256SumsPath,
    sha256Key,
  };
}

interface BundledServerHandle {
  url: string;
  api: (
    method: string,
    path: string,
    body?: unknown,
  ) => Promise<{ status: number; body: Record<string, unknown> }>;
  close: () => Promise<void>;
}

function readRunnerLockPid(dataDir: string): number | undefined {
  const lockPath = join(dataDir, "runner", "runner.json");
  if (!existsSync(lockPath)) return undefined;
  try {
    const parsed = JSON.parse(readFileSync(lockPath, "utf8")) as { pid?: unknown };
    return typeof parsed.pid === "number" && Number.isInteger(parsed.pid) && parsed.pid > 0
      ? parsed.pid
      : undefined;
  } catch {
    return undefined;
  }
}

function isPidAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === "EPERM";
  }
}

async function waitForPidExit(pid: number, timeoutMs: number): Promise<boolean> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (!isPidAlive(pid)) return true;
    await new Promise((r) => setTimeout(r, 50));
  }
  return !isPidAlive(pid);
}

async function ensureRunnerExited(dataDir: string, knownPid?: number): Promise<void> {
  const pid = readRunnerLockPid(dataDir) ?? knownPid;
  if (!pid || !isPidAlive(pid)) return;
  if (await waitForPidExit(pid, 2_000)) return;
  try {
    process.kill(pid, "SIGTERM");
  } catch {}
  if (await waitForPidExit(pid, 2_000)) return;
  try {
    process.kill(pid, "SIGKILL");
  } catch {}
  await waitForPidExit(pid, 1_000);
}

async function removeDirWithRetry(dir: string, maxAttempts = 15): Promise<void> {
  for (let attempt = 1; ; attempt++) {
    try {
      rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
      return;
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      const transient = code === "ENOTEMPTY" || code === "EBUSY" || code === "EPERM";
      if (!transient || attempt >= maxAttempts) throw error;
      await new Promise((r) => setTimeout(r, 150));
    }
  }
}

async function startBundledServer(opts: {
  distDir: string;
  dataDir: string;
  homeDir: string;
  stateRoot: string;
  extraEnv?: Record<string, string>;
}): Promise<BundledServerHandle> {
  const serverScript = join(opts.distDir, "server.js");
  mkdirSync(opts.dataDir, { recursive: true });
  const nodeDir = dirname(process.execPath);
  const child: ChildProcess = fork(
    serverScript,
    ["--home", opts.dataDir, "--port", "0", "--fake"],
    {
      cwd: opts.homeDir,
      stdio: ["ignore", "pipe", "pipe", "ipc"],
      env: {
        HOME: opts.homeDir,
        PATH: `${nodeDir}:/usr/bin:/bin`,
        SHELL: "/bin/sh",
        AGENT_FLOW_STATE_ROOT: opts.stateRoot,
        CODEDEN_GITHUB_SYNC: "0",
        ...opts.extraEnv,
      },
    },
  );

  let stderrBuf = "";
  child.stderr?.setEncoding("utf8").on("data", (chunk: string) => {
    stderrBuf += chunk;
  });

  const close = async () => {
    const knownRunnerPid = readRunnerLockPid(opts.dataDir);
    if (child.exitCode === null && child.signalCode === null) {
      await new Promise<void>((resolveExit) => {
        let settled = false;
        const finish = () => {
          if (settled) return;
          settled = true;
          clearTimeout(killTimer);
          if (hardTimer) clearTimeout(hardTimer);
          resolveExit();
        };
        let hardTimer: ReturnType<typeof setTimeout> | undefined;
        const killTimer = setTimeout(() => {
          try {
            child.kill("SIGKILL");
          } catch {}
          hardTimer = setTimeout(finish, 2_000);
        }, 15_000);
        child.once("exit", finish);
        try {
          child.send({ type: "shutdown", stopRunner: true });
        } catch {
          try {
            child.kill("SIGTERM");
          } catch {}
        }
      });
    }
    await ensureRunnerExited(opts.dataDir, knownRunnerPid);
  };

  let ready: { url: string; launchUrl: string };
  try {
    ready = await new Promise<{ url: string; launchUrl: string }>((resolveReady, rejectReady) => {
      const timer = setTimeout(() => {
        rejectReady(new Error(`Bundled server timed out waiting for ready. stderr:\n${stderrBuf}`));
      }, 20_000);
      child.on("message", (msg: unknown) => {
        if (msg && typeof msg === "object" && (msg as { type?: string }).type === "ready") {
          clearTimeout(timer);
          const readyMsg = msg as { url: string; launchUrl: string };
          resolveReady({ url: readyMsg.url, launchUrl: readyMsg.launchUrl });
        }
      });
      child.on("exit", (code, signal) => {
        clearTimeout(timer);
        rejectReady(
          new Error(
            `Bundled server exited before ready (code=${String(code)}, signal=${String(signal)}). stderr:\n${stderrBuf}`,
          ),
        );
      });
    });
  } catch (err) {
    await close();
    throw err;
  }

  const parsedLaunch = new URL(ready.launchUrl);
  const hashToken = new URLSearchParams(parsedLaunch.hash.replace(/^#/, "")).get("token");
  const token =
    parsedLaunch.searchParams.get("token") ??
    hashToken ??
    readFileSync(join(opts.dataDir, "auth-token"), "utf8").trim();
  const api = async (method: string, path: string, body?: unknown) => {
    const res = await fetch(`${ready.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await res.text();
    let parsed: Record<string, unknown> = { raw: text };
    try {
      parsed = JSON.parse(text) as Record<string, unknown>;
    } catch {}
    return { status: res.status, body: parsed };
  };

  return { url: ready.url, api, close };
}

async function waitForCondition<T>(
  fn: () => Promise<T | null>,
  timeoutMs = 10_000,
): Promise<T | null> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const value = await fn();
    if (value !== null) return value;
    await new Promise((r) => setTimeout(r, 150));
  }
  return null;
}

function snapshotRepoLedgers(stateRoot: string, repoDir: string): Map<string, Buffer> {
  const out = new Map<string, Buffer>();
  const globalControl = join(stateRoot, "control.jsonl");
  if (existsSync(globalControl)) out.set("state/control.jsonl", readFileSync(globalControl));
  const afDir = join(repoDir, ".git", "agent-flow");
  const repoControl = join(afDir, "control.jsonl");
  if (existsSync(repoControl)) out.set("repo/control.jsonl", readFileSync(repoControl));
  const runsDir = join(afDir, "runs");
  if (existsSync(runsDir)) {
    for (const runId of readdirSync(runsDir).sort()) {
      const ledger = join(runsDir, runId, "ledger.jsonl");
      if (existsSync(ledger)) out.set(`repo/runs/${runId}/ledger.jsonl`, readFileSync(ledger));
    }
  }
  return out;
}

describe("M5 C27 installed-bundle conformance (release vs test variants)", () => {
  let tmpRoot = "";
  let releaseStage = "";
  let releaseDist = "";
  let testStage = "";
  let testDist = "";
  const activeServers: BundledServerHandle[] = [];
  const tempDirs: string[] = [];

  beforeAll(() => {
    tmpRoot = realpathSync(mkdtempSync(join(tmpdir(), "afdesk-c27-variants-")));
    releaseStage = join(tmpRoot, "release-stage");
    releaseDist = join(releaseStage, "dist");
    testStage = join(tmpRoot, "test-stage");
    testDist = join(testStage, "dist");

    mkdirSync(releaseStage, { recursive: true });
    mkdirSync(testStage, { recursive: true });
    const desktopPkg = JSON.parse(readFileSync(join(desktopRoot, "package.json"), "utf8")) as {
      version: string;
    };
    const stagePkg = JSON.stringify({ type: "module", version: desktopPkg.version });
    writeFileSync(join(releaseStage, "package.json"), stagePkg);
    writeFileSync(join(testStage, "package.json"), stagePkg);
    symlinkSync(join(desktopRoot, "node_modules"), join(releaseStage, "node_modules"));
    symlinkSync(join(desktopRoot, "node_modules"), join(testStage, "node_modules"));

    runVariantBuild(["--variant", "release", "--dist-only", "--out-dir", releaseDist]);
    runVariantBuild(["--variant", "test", "--dist-only", "--out-dir", testDist]);
  }, 60_000);

  afterEach(async () => {
    while (activeServers.length > 0) {
      await activeServers.pop()?.close();
    }
    while (tempDirs.length > 0) {
      const dir = tempDirs.pop();
      if (dir) await removeDirWithRetry(dir);
    }
  }, 30_000);

  afterAll(async () => {
    if (tmpRoot) await removeDirWithRetry(tmpRoot);
  }, 30_000);

  it("variant args, -test suffix, unsigned test env scrubbing, and build log missing-path detector", () => {
    expect(parseVariantArgs(["--dir"])).toMatchObject({ variant: "release", dir: true });
    expect(parseVariantArgs(["--variant", "test", "--dir"])).toMatchObject({
      variant: "test",
      dir: true,
    });
    expect(() => parseVariantArgs(["--variant", "staging"])).toThrow(/Unsupported --variant/);
    expect(variantArtifactSuffix("release")).toBe("");
    expect(variantArtifactSuffix("test")).toBe("-test");

    const testEnv = buildVariantEnv("test", {
      PATH: "/usr/bin:/bin",
      CSC_LINK: "secret-p12",
      CSC_NAME: "Developer ID Application: Test",
      CSC_KEY_PASSWORD: "pw",
      APPLE_ID: "a@b.c",
      APPLE_APP_SPECIFIC_PASSWORD: "app-pw",
      APPLE_TEAM_ID: "TEAM123",
      NOTARY_PROFILE: "my-notary-profile",
      APPLE_KEYCHAIN_PROFILE: "my-keychain-profile",
    });
    expect(testEnv.AFDESK_BUILD_VARIANT).toBe("test");
    expect(testEnv.CSC_IDENTITY_AUTO_DISCOVERY).toBe("false");
    expect(testEnv.CSC_LINK).toBeUndefined();
    expect(testEnv.CSC_NAME).toBeUndefined();
    expect(testEnv.CSC_KEY_PASSWORD).toBeUndefined();
    expect(testEnv.APPLE_ID).toBeUndefined();
    expect(testEnv.APPLE_APP_SPECIFIC_PASSWORD).toBeUndefined();
    expect(testEnv.APPLE_TEAM_ID).toBeUndefined();
    expect(testEnv.NOTARY_PROFILE).toBeUndefined();
    expect(testEnv.APPLE_KEYCHAIN_PROFILE).toBeUndefined();

    expect(checkBuildLogForMissingPaths("Build complete in 300ms\n")).toEqual([]);
    expect(
      checkBuildLogForMissingPaths("Error: ENOENT: no such file or directory, open '/abs/missing'"),
    ).toHaveLength(1);
    expect(checkBuildLogForMissingPaths("Error: Missing /abs/path/file")).toHaveLength(1);
  });

  it("Hookless check #5 & #3 (bundle): release & test builds have identical file lists, diffs restricted strictly to fork JS scripts, zero AFDESK_TEST in release, and disable proofs fail", () => {
    for (const dir of [join(desktopRoot, "dist"), releaseDist, testDist]) {
      const mainJs = readFileSync(join(dir, "main.js"), "utf8");
      expect(mainJs).toContain('"electron"');
      expect(mainJs).toContain("whenReady");
    }
    expect(scanBundleForString(join(desktopRoot, "dist"), "AFDESK_TEST")).toEqual([]);
    expect(scanBundleForString(releaseDist, "AFDESK_TEST")).toEqual([]);
    const testMatches = scanBundleForString(testDist, "AFDESK_TEST");
    expect(testMatches.length).toBeGreaterThan(0);

    const check5 = verifyHooklessCheck5TwoBundleDiff({
      releaseDir: releaseDist,
      testDir: testDist,
    });
    expect(check5.ok, check5.reason).toBe(true);
    expect(check5.diff?.missingInTest).toEqual([]);
    expect(check5.diff?.missingInRelease).toEqual([]);
    expect(check5.diff?.unexpectedDiffs).toEqual([]);
    expect(check5.diff?.differingFiles.length).toBeGreaterThan(0);

    const poisonedCopy = mkdtempSync(join(tmpdir(), "afdesk-c27-poison-"));
    tempDirs.push(poisonedCopy);
    cpSync(releaseDist, poisonedCopy, { recursive: true });
    writeFileSync(join(poisonedCopy, "web", "index.html"), "<html>tampered</html>\n");
    const tamperedDiff = diffBundleTrees(releaseDist, poisonedCopy);
    expect(tamperedDiff.ok).toBe(false);
    expect(tamperedDiff.unexpectedDiffs).toContain("web/index.html");

    const extraFileCopy = mkdtempSync(join(tmpdir(), "afdesk-c27-extra-"));
    tempDirs.push(extraFileCopy);
    cpSync(testDist, extraFileCopy, { recursive: true });
    writeFileSync(join(extraFileCopy, "extra-unplanned.txt"), "extra\n");
    const extraDiff = diffBundleTrees(releaseDist, extraFileCopy);
    expect(extraDiff.ok).toBe(false);
    expect(extraDiff.missingInRelease).toContain("extra-unplanned.txt");

    const symRelRoot = mkdtempSync(join(tmpdir(), "afdesk-c27-sym-rel-"));
    const symTestRoot = mkdtempSync(join(tmpdir(), "afdesk-c27-sym-test-"));
    tempDirs.push(symRelRoot, symTestRoot);
    for (const [rootDir, afPayload] of [
      [symRelRoot, "release-af-binary"],
      [symTestRoot, "test-seams-af-binary"],
    ] as const) {
      mkdirSync(join(rootDir, "Frameworks", "Electron.framework", "Versions", "A"), {
        recursive: true,
      });
      writeFileSync(
        join(rootDir, "Frameworks", "Electron.framework", "Versions", "A", "Electron"),
        "macho",
      );
      symlinkSync("A", join(rootDir, "Frameworks", "Electron.framework", "Versions", "Current"));
      mkdirSync(join(rootDir, "bin"), { recursive: true });
      writeFileSync(join(rootDir, "bin", "af"), afPayload);
      symlinkSync("af", join(rootDir, "bin", "afx"));
    }
    expect(scanBundleForString(symRelRoot, "AFDESK_TEST")).toEqual([]);
    const symDiff = diffBundleTrees(symRelRoot, symTestRoot);
    expect(symDiff.ok).toBe(true);
    expect(symDiff.differingFiles).toEqual(["bin/af"]);
    expect(symDiff.unexpectedDiffs).toEqual([]);

    rmSync(join(symTestRoot, "bin", "afx"));
    writeFileSync(join(symTestRoot, "bin", "afx"), "not-a-symlink");
    const brokenSymDiff = diffBundleTrees(symRelRoot, symTestRoot);
    expect(brokenSymDiff.ok).toBe(false);
    expect(brokenSymDiff.unexpectedDiffs).toContain("bin/afx");
  });

  it("Hookless checks #1-#3 (installed afx): doctor SHA256SUMS, canonical versioned af.path, state-root match, and release af rejects AF_TEST_FAULT (with disable proofs)", () => {
    const wsRoot = realpathSync(mkdtempSync(join(tmpdir(), "afdesk-c27-c13-")));
    tempDirs.push(wsRoot);
    const stateRoot = join(wsRoot, "state");
    const homeDir = join(wsRoot, "home");
    mkdirSync(stateRoot, { recursive: true });
    mkdirSync(homeDir, { recursive: true });

    const installed = installVersionedAf({ stateRoot, mode: "release" });
    const baseEnv = {
      ...process.env,
      HOME: homeDir,
      AGENT_FLOW_STATE_ROOT: stateRoot,
    };

    const c1 = verifyHooklessCheck1DoctorAndHash({
      afxPath: installed.afxPath,
      sha256SumsPath: installed.sha256SumsPath,
      sha256Key: installed.sha256Key,
      env: baseEnv,
    });
    expect(c1.ok, c1.reason).toBe(true);
    expect(c1.grade).toBe("A");
    expect(c1.selfSha).toBe(installed.sha256);

    const c2 = verifyHooklessCheck2Paths({
      afxPath: installed.afxPath,
      stateRoot,
      desktopStateRoot: stateRoot,
      env: baseEnv,
    });
    expect(c2.ok, c2.reason).toBe(true);
    expect(c2.lockedAfPath).toBe(installed.afPath);

    const c3 = verifyHooklessCheck3NoHooks({
      afPath: installed.afxPath,
      releaseBundleDir: releaseDist,
      env: baseEnv,
    });
    expect(c3.ok, c3.reason).toBe(true);
    expect(c3.afdeskTestMatches).toEqual([]);

    const badSums = join(wsRoot, "SHA256SUMS.bad");
    writeFileSync(badSums, `${"0".repeat(64)}  ${installed.sha256Key}\n`);
    expect(
      verifyHooklessCheck1DoctorAndHash({
        afxPath: installed.afxPath,
        sha256SumsPath: badSums,
        sha256Key: installed.sha256Key,
        env: baseEnv,
      }).ok,
    ).toBe(false);

    const warnDoctorBin = join(wsRoot, "afx-warn-doctor");
    const warnSha = "b".repeat(64);
    const warnSums = join(wsRoot, "SHA256SUMS.warn");
    writeFileSync(warnSums, `${warnSha}  darwin-arm64/af\n`);
    writeFileSync(
      warnDoctorBin,
      `#!/bin/sh\nprintf '{"doctor":{"scope":{"grade":"B"},"self":{"sha256":"${warnSha}"}}}\\n'\nexit 1\n`,
      { mode: 0o755 },
    );
    const warnC1 = verifyHooklessCheck1DoctorAndHash({
      afxPath: warnDoctorBin,
      sha256SumsPath: warnSums,
      sha256Key: "darwin-arm64/af",
      cwd: wsRoot,
      env: baseEnv,
    });
    expect(warnC1.ok, warnC1.reason).toBe(true);
    expect(warnC1.grade).toBe("B");
    expect(warnC1.selfSha).toBe(warnSha);

    writeFileSync(
      join(stateRoot, "tools.lock.json"),
      JSON.stringify({
        schema: 1,
        af: { path: join(installed.currentDir, "af"), sha256: installed.sha256 },
      }),
    );
    expect(
      verifyHooklessCheck2Paths({
        afxPath: installed.afxPath,
        stateRoot,
        desktopStateRoot: stateRoot,
        env: baseEnv,
      }).ok,
    ).toBe(false);

    const testState = join(wsRoot, "test-state");
    mkdirSync(testState, { recursive: true });
    const testInstalled = installVersionedAf({ stateRoot: testState, mode: "test" });
    expect(
      verifyHooklessCheck3NoHooks({
        afPath: testInstalled.afxPath,
        releaseBundleDir: releaseDist,
        env: { ...baseEnv, AGENT_FLOW_STATE_ROOT: testState },
      }).ok,
    ).toBe(false);

    expect(
      verifyHooklessCheck3NoHooks({
        afPath: installed.afxPath,
        releaseBundleDir: testDist,
        env: baseEnv,
      }).ok,
    ).toBe(false);
  });

  it("Hookless check #4: compiled release server.js ignores AFDESK_TEST=1 and completes afx project add -> app start -> terminal afx abort -> CANCELLED with zero run_failed", async () => {
    const wsRoot = realpathSync(mkdtempSync(join(tmpdir(), "afdesk-c27-c4-")));
    tempDirs.push(wsRoot);
    const stateRoot = join(wsRoot, "state");
    const homeDir = join(wsRoot, "home");
    const dataDir = join(wsRoot, "data");
    const repoDir = join(wsRoot, "repo");
    mkdirSync(stateRoot, { recursive: true });
    mkdirSync(homeDir, { recursive: true });
    initGitRepo(repoDir);

    const installed = installVersionedAf({ stateRoot, mode: "release" });
    const srv = await startBundledServer({
      distDir: releaseDist,
      dataDir,
      homeDir,
      stateRoot,
      extraEnv: { AFDESK_TEST: "1" },
    });
    activeServers.push(srv);

    const afEnv = {
      ...process.env,
      HOME: homeDir,
      AGENT_FLOW_STATE_ROOT: stateRoot,
    };

    const flow = await verifyHooklessCheck4RealFlow({
      afxPath: installed.afxPath,
      repoDir,
      homeDir,
      env: afEnv,
      api: srv.api,
      waitForState: (fn) => waitForCondition(fn, 15_000),
    });
    expect(flow.ok, flow.reason).toBe(true);

    const injectedReqId = "00000000-0000-4000-8000-000000000999";
    const startWithReqId = await srv.api("POST", "/af/start", {
      project: flow.projectId,
      card: "c-ignore-reqid",
      request_id: injectedReqId,
      title: "Release ignores AFDESK_TEST",
      provider: "claude",
      composition: "core-stage1",
      task: "Must generate random request_id",
    });
    expect(startWithReqId.status).toBe(200);
    const controlRaw = readFileSync(join(repoDir, ".git", "agent-flow", "control.jsonl"), "utf8");
    expect(controlRaw).toContain("card:c-ignore-reqid");
    expect(controlRaw).not.toContain(injectedReqId);
  }, 45_000);

  it("Test variant bundle: compiled test server.js honors AFDESK_TEST=1 and produces byte-identical ledgers against installed test afx (E-8 mixed flow)", async () => {
    const detRoot = realpathSync(mkdtempSync(join(tmpdir(), "afdesk-c27-test-det-")));
    tempDirs.push(detRoot);
    const reqId = "00000000-0000-4000-8000-000000000888";

    const setupDet = () => {
      rmSync(detRoot, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
      mkdirSync(detRoot, { recursive: true });
      const stateRoot = join(detRoot, "state");
      const homeDir = join(detRoot, "home");
      const dataDir = join(detRoot, "data");
      const repoDir = join(detRoot, "repo");
      mkdirSync(stateRoot, { recursive: true });
      mkdirSync(homeDir, { recursive: true });
      initGitRepo(repoDir);
      const clockFile = join(detRoot, "clock.txt");
      const seedFile = join(detRoot, "seed.txt");
      writeFileSync(clockFile, "1700000000\n");
      writeFileSync(seedFile, "c27-det-seed\n");
      const installed = installVersionedAf({ stateRoot, mode: "test" });
      const detEnv = {
        AF_TEST_CLOCK: clockFile,
        AF_TEST_ID_SEED: seedFile,
        AF_TEST_IDENTITY: "path",
      };
      return { stateRoot, homeDir, dataDir, repoDir, installed, detEnv };
    };

    const a = setupDet();
    const envA = {
      ...process.env,
      ...a.detEnv,
      HOME: a.homeDir,
      AGENT_FLOW_STATE_ROOT: a.stateRoot,
    };
    execFileSync(a.installed.afxPath, ["project", "add", a.repoDir], { cwd: a.homeDir, env: envA });
    execFileSync(
      a.installed.afxPath,
      [
        "start",
        "--request-id",
        reqId,
        "--origin",
        "card:c-det-e8",
        "--host",
        "c27-host-1",
        "--title",
        "Installed Test Variant E8",
        "--provider",
        "claude",
        "--composition",
        "core-stage1",
        "Byte parity via installed test bundle",
      ],
      { cwd: a.repoDir, env: envA },
    );
    execFileSync(a.installed.afxPath, ["abort", "--origin", "card:c-det-e8"], {
      cwd: a.repoDir,
      env: envA,
    });
    const ledgersA = snapshotRepoLedgers(a.stateRoot, a.repoDir);
    expect(ledgersA.size).toBeGreaterThanOrEqual(3);

    const b = setupDet();
    const srv = await startBundledServer({
      distDir: testDist,
      dataDir: b.dataDir,
      homeDir: b.homeDir,
      stateRoot: b.stateRoot,
      extraEnv: { AFDESK_TEST: "1", ...b.detEnv },
    });
    activeServers.push(srv);

    const addRes = await srv.api("POST", "/af/project-add", { path: b.repoDir });
    expect(addRes.status).toBe(200);

    const projectId = await waitForCondition(async () => {
      const st = await srv.api("GET", "/af/state");
      const projects = (st.body.projects as Array<{ id: string; path: string }> | undefined) ?? [];
      return projects.find((p) => p.path === b.repoDir)?.id ?? null;
    }, 15_000);
    expect(projectId).toBeTruthy();

    const startRes = await srv.api("POST", "/af/start", {
      project: projectId,
      card: "c-det-e8",
      request_id: reqId,
      title: "Installed Test Variant E8",
      provider: "claude",
      composition: "core-stage1",
      task: "Byte parity via installed test bundle",
    });
    expect(startRes.status).toBe(200);

    const envB = {
      ...process.env,
      ...b.detEnv,
      HOME: b.homeDir,
      AGENT_FLOW_STATE_ROOT: b.stateRoot,
    };
    execFileSync(b.installed.afxPath, ["abort", "--origin", "card:c-det-e8"], {
      cwd: b.repoDir,
      env: envB,
    });

    const cancelled = await waitForCondition(async () => {
      const snap = await srv.api("GET", "/snapshot");
      const af = snap.body.af as { cards?: Array<{ key: string; card_state: string }> } | undefined;
      return af?.cards?.find((c) => c.key === "card:c-det-e8")?.card_state === "CANCELLED"
        ? snap.body
        : null;
    }, 15_000);
    expect(cancelled).toBeTruthy();

    const ledgersB = snapshotRepoLedgers(b.stateRoot, b.repoDir);
    expect(Array.from(ledgersB.keys()).sort()).toEqual(Array.from(ledgersA.keys()).sort());
    for (const [key, bufA] of ledgersA.entries()) {
      const bufB = ledgersB.get(key);
      expect(bufB, `missing ${key} in B`).toBeTruthy();
      expect(Buffer.compare(bufA, bufB ?? Buffer.alloc(0)), `${key} bytes differ`).toBe(0);
    }
  }, 35_000);
});
