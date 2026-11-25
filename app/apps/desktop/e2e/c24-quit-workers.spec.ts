import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readlinkSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { _electron, type ElectronApplication, expect, test } from "@playwright/test";
import { processesMentioning, sweepProcesses } from "../../web/e2e/support/process-sweep";
import { appLaunch, makeRepo } from "./support";

function packagedBundledAf(executablePath: string): string {
  const exeDir = dirname(executablePath);
  if (process.platform === "darwin") {
    return resolve(exeDir, "..", "Resources", "bin", "af");
  }
  return join(exeDir, "resources", "bin", process.platform === "win32" ? "af.exe" : "af");
}

function parseVersion(stdout: string): string {
  const match = /\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?/.exec(stdout);
  if (!match?.[0]) throw new Error(`Could not parse version from: ${stdout}`);
  return match[0];
}

let base: string;
let home: string;
let app: ElectronApplication | undefined;

test.beforeEach(() => {
  base = mkdtempSync(join(tmpdir(), "codeden-e2e-c24-quit-"));
  home = join(base, "home");
  mkdirSync(join(base, "repo"), { recursive: true });
  makeRepo(join(base, "repo"));
});

test.afterEach(async () => {
  if (app) {
    const proc = app.process();
    const closed = app.close().then(
      () => true,
      () => false,
    );
    const done = await Promise.race([
      closed,
      new Promise((r) => setTimeout(() => r(false), 10_000)),
    ]);
    if (!done && proc.pid && proc.exitCode === null) proc.kill();
    app = undefined;
  }
  await sweepProcesses(home, 15_000);
  rmSync(base, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
});

test("desktop quit leaves workers running and logs continuing count within 5s window", async () => {
  const spacedStateRoot = join(base, "상태 루트 with spaces");
  const bundledAf = join(base, "bundled", "af");
  mkdirSync(join(base, "bundled"), { recursive: true });
  writeFileSync(
    bundledAf,
    `#!${process.execPath}
const fs = require("node:fs");
const path = require("node:path");
const args = process.argv.slice(2);
if (args[0] === "--version") { process.stdout.write("af 0.9.1\\n"); process.exit(0); }
if (args[0] === "host" && args[1] === "id") { process.stdout.write("e2e-host-id\\n"); process.exit(0); }
if (args[0] === "state-root") { process.stdout.write(JSON.stringify({ resolved: ${JSON.stringify(spacedStateRoot)} }) + "\\n"); process.exit(0); }
if (args[0] === "status" && args.includes("--watch")) {
  process.stdout.write(JSON.stringify({ event: "ready" }) + "\\n");
  setInterval(() => {}, 60_000);
  return;
}
if (args[0] === "status" && args.includes("--board")) {
  process.stdout.write(JSON.stringify({ schema: "af-board/1", host: "e2e-host-id", projects: [] }) + "\\n");
  process.exit(0);
}
if (args[0] === "doctor") {
  process.stdout.write(JSON.stringify({ doctor: { scope: { grade: "D", containment: "none", root: null }, recovery: { timer: false } } }) + "\\n");
  process.exit(0);
}
if (args[0] === "tools" && args[1] === "resolve") {
  const sr = process.env.AGENT_FLOW_STATE_ROOT || ${JSON.stringify(spacedStateRoot)};
  const idx = args.indexOf("--af");
  const afExe = idx >= 0 ? args[idx + 1] : process.argv[1];
  fs.mkdirSync(sr, { recursive: true });
  fs.writeFileSync(path.join(sr, "tools.lock.json"), JSON.stringify({ schema: 1, af: { path: afExe }, providers: {} }));
  process.exit(0);
}
process.exit(0);
`,
    "utf8",
  );
  chmodSync(bundledAf, 0o755);
  const launch = appLaunch(["--home", home, "--port", "0", "--fake"]);
  if (process.platform === "linux") launch.args.push("--no-sandbox");
  if (process.platform === "darwin") launch.args.push("--use-mock-keychain");
  const isDevLaunch = process.env.CODEDEN_DESKTOP_DEV === "1";
  const effectiveBundledAf = isDevLaunch ? bundledAf : packagedBundledAf(launch.executablePath);
  expect(existsSync(effectiveBundledAf)).toBe(true);
  const expectedVersion = isDevLaunch
    ? "0.9.1"
    : parseVersion(execFileSync(effectiveBundledAf, ["--version"], { encoding: "utf8" }));
  const sha8 = createHash("sha256")
    .update(readFileSync(effectiveBundledAf))
    .digest("hex")
    .slice(0, 8);

  const env = {
    ...process.env,
    CODEDEN_HOME: "",
    CODEDEN_DESKTOP_TEST: "1",
    CODEDEN_UPDATE_CHECK: "0",
    CODEDEN_GITHUB_SYNC: "0",
    CODEDEN_BUILTIN_PROVIDERS: "0",
    AGENT_FLOW_STATE_ROOT: spacedStateRoot,
    AFDESK_BUNDLED_AF: bundledAf,
  };
  app = await _electron.launch({ ...launch, env });
  const electronApp = app;
  const page = await electronApp.firstWindow();
  await expect(page).toHaveURL(/^http:\/\/127\.0\.0\.1:\d+\/setup$/, { timeout: 90_000 });
  await expect(page.getByTestId("first-run-af-banner")).toBeVisible();
  await expect(page.getByTestId("first-run-path-hint")).toContainText(
    join(spacedStateRoot, "install", "current"),
  );
  if (process.platform === "darwin" && !isDevLaunch) {
    expect(existsSync(join(spacedStateRoot, "scope.json"))).toBe(true);
    await expect(page.getByTestId("first-run-scope-init")).toHaveCount(0);
  } else {
    await expect(page.getByTestId("first-run-scope-init")).toContainText(
      "af scope init을 한 번 실행해 주세요",
    );
  }

  const desktopLogPath = join(home, "logs", "desktop.log");
  const expectedDirName = `${expectedVersion}-${sha8}`;
  const expectedAf = join(spacedStateRoot, "install", expectedDirName, "af");
  const bootLog = existsSync(desktopLogPath)
    ? readFileSync(desktopLogPath, "utf8")
    : "(no desktop.log)";
  expect(existsSync(expectedAf), bootLog).toBe(true);
  expect(readlinkSync(join(spacedStateRoot, "install", "current"))).toBe(expectedDirName);
  expect(lstatSync(join(spacedStateRoot, "install", expectedDirName, "afx")).isSymbolicLink()).toBe(
    true,
  );
  const lockJson = JSON.parse(readFileSync(join(spacedStateRoot, "tools.lock.json"), "utf8")) as {
    af?: { path?: string };
  };
  expect(lockJson.af?.path).toBe(expectedAf);
  const origin = new URL(page.url()).origin;
  const token = readFileSync(join(home, "install-token"), "utf8").trim();

  const api = async <T>(method: string, path: string, body?: unknown): Promise<T> => {
    const res = await fetch(`${origin}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    expect(res.ok, `${method} ${path}: ${res.status}`).toBe(true);
    return (await res.json()) as T;
  };

  await api("POST", "/setup/complete", {});
  const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
    source: { type: "local", path: join(base, "repo") },
  });
  const { sessionId } = await api<{ sessionId: string }>("POST", "/sessions", {
    projectId: project.id,
    provider: "fake",
    purpose: "c24-quit-worker",
    workKey: "task:c24-quit",
    input: { text: "Keep running [approval]" },
  });
  expect(sessionId).toBeTruthy();

  await expect
    .poll(
      async () =>
        electronApp.evaluate(() => {
          const hook = (
            globalThis as unknown as {
              __codedenDesktopTest?: {
                status?: () => { activity: { running: number; waiting: number } | null };
              };
            }
          ).__codedenDesktopTest;
          const act = hook?.status?.().activity;
          return act ? act.running + act.waiting : 0;
        }),
      { timeout: 15_000 },
    )
    .toBeGreaterThanOrEqual(1);

  const runnerPid = JSON.parse(readFileSync(join(home, "runner", "runner.json"), "utf8"))
    .pid as number;

  const quitStarted = Date.now();
  const exited = new Promise<void>((done) => electronApp.process().once("exit", () => done()));
  await electronApp.evaluate(({ app: a }) => a.quit());
  await exited;
  const quitElapsedMs = Date.now() - quitStarted;
  app = undefined;

  expect(quitElapsedMs).toBeLessThan(5_000);
  expect(processesMentioning(home).some((p) => p.pid === runnerPid)).toBe(true);

  expect(existsSync(desktopLogPath)).toBe(true);
  const desktopLog = readFileSync(desktopLogPath, "utf8");
  expect(desktopLog).toMatch(/도는 작업 [1-9]\d*개가 계속된다/);
});
