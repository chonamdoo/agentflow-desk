import { execFileSync, spawn, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { sanitizeHomePaths } from "./metrics.mjs";
import {
  createSeededFixture,
  openFixedBenchPty,
  REPO_ROOT,
  sendRunnerCommand,
  sleep,
  startIsolatedServer,
  stopProcessesForHome,
} from "./seed.mjs";

const BENCH_DIR = dirname(fileURLToPath(import.meta.url));
const DEFAULT_GPUI_BIN = resolve(REPO_ROOT, "experiments/desk-gpui/target/release/desk-gpui");
const DEFAULT_APP_BIN = resolve(
  REPO_ROOT,
  "experiments/desk-gpui/dist/AgentFlow Desk GPUI.app/Contents/MacOS/desk-gpui",
);

function parseArgs(argv) {
  let gpuiBin = DEFAULT_GPUI_BIN;
  let appBin = DEFAULT_APP_BIN;
  let outFile = join(BENCH_DIR, "p3-e2e-results.json");
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--bin") gpuiBin = resolve(argv[++i]);
    else if (argv[i] === "--app-bin") appBin = resolve(argv[++i]);
    else if (argv[i] === "--out") outFile = resolve(argv[++i]);
  }
  if (!existsSync(gpuiBin)) {
    throw new Error(`Missing GPUI release binary at ${gpuiBin}`);
  }
  if (!existsSync(appBin)) {
    throw new Error(`Missing macOS .app bundle binary at ${appBin}`);
  }
  return { gpuiBin, appBin, outFile };
}

function isPidAlive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

async function terminateProcessCompletely(child) {
  if (!child?.pid) return;
  const pid = child.pid;
  if (isPidAlive(pid)) {
    try {
      process.kill(pid, "SIGTERM");
    } catch {}
    const deadline = Date.now() + 3000;
    while (Date.now() < deadline && isPidAlive(pid)) {
      await sleep(30);
    }
  }
  if (isPidAlive(pid)) {
    try {
      process.kill(pid, "SIGKILL");
    } catch {}
    const deadline = Date.now() + 2000;
    while (Date.now() < deadline && isPidAlive(pid)) {
      await sleep(30);
    }
  }
  if (isPidAlive(pid)) {
    throw new Error(`Failed to terminate GPUI pid ${pid}`);
  }
}

function readBenchReportSafe(reportPath) {
  if (!existsSync(reportPath)) return null;
  try {
    return JSON.parse(readFileSync(reportPath, "utf8"));
  } catch {
    return null;
  }
}

async function waitForBenchReport(reportPath, predicate, timeoutMs = 20_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const r = readBenchReportSafe(reportPath);
    if (r && predicate(r)) return r;
    await sleep(20);
  }
  throw new Error(
    `Timed out waiting for GPUI bench report ${reportPath}; last=${JSON.stringify(readBenchReportSafe(reportPath))}`,
  );
}

function spawnGpuiWithEnv(binPath, args, env) {
  const stdout = [];
  const stderr = [];
  const child = spawn(binPath, args, {
    cwd: REPO_ROOT,
    stdio: ["ignore", "pipe", "pipe"],
    env,
  });
  child.stdout.on("data", (d) => stdout.push(String(d)));
  child.stderr.on("data", (d) => stderr.push(String(d)));
  return {
    child,
    pid: child.pid,
    logs: () => ({ stdout: stdout.join(""), stderr: stderr.join("") }),
  };
}

function countOccurrences(haystack, needle) {
  if (!needle) return 0;
  let count = 0;
  let idx = haystack.indexOf(needle);
  while (idx !== -1) {
    count += 1;
    idx = haystack.indexOf(needle, idx + needle.length);
  }
  return count;
}

function zeroFlagAutoDiscoveryEnv(homeDir) {
  const env = { ...process.env };
  delete env.CODEDEN_HOME;
  delete env.DESK_TOKEN;
  env.AFDESK_HOME = homeDir;
  return env;
}

async function runZeroFlagWithInboxAndPtyCheck(gpuiBin, fx, fixedPty) {
  // Pre-seed gpui-pty-bindings.json so zero-flag launch exercises auto-discovery + PTY reattach + inbox_open_count >= 2.
  const bindingsFile = join(fx.homeDir, "gpui-pty-bindings.json");
  writeFileSync(
    bindingsFile,
    `${JSON.stringify(
      {
        version: 1,
        slots: {
          default: {
            ptyId: fixedPty.ptyId,
            sessionId: fx.primarySessionId,
          },
        },
      },
      null,
      2,
    )}\n`,
    { mode: 0o600 },
  );

  const reportPath = join(fx.baseDir, "p3-zero-flag-report.json");
  const proc = spawnGpuiWithEnv(
    gpuiBin,
    [
      "--bench-report",
      reportPath,
      "--pty-marker",
      fixedPty.marker,
      "--auto-quit-after-ms",
      "2500",
    ],
    zeroFlagAutoDiscoveryEnv(fx.homeDir),
  );
  const exitPromise = new Promise((resolveExit) => proc.child.once("close", resolveExit));
  try {
    const report = await waitForBenchReport(
      reportPath,
      (r) =>
        r.auto_discovered === true &&
        r.task_list_ready_ms !== null &&
        r.thread_loaded_ms !== null &&
        r.diff_loaded_ms !== null &&
        r.pty_attached === true &&
        r.pty_marker_seen === true,
      20_000,
    );
    await Promise.race([exitPromise, sleep(4000)]);
    const passed =
      report.auto_discovered === true &&
      report.inbox_open_count >= 2 &&
      report.thread_item_count >= 2 &&
      report.diff_file_count === fx.expectedFileCount &&
      report.pty_id === fixedPty.ptyId &&
      report.pty_pid === fixedPty.pid &&
      report.pty_attached === true &&
      report.pty_marker_seen === true;
    return { passed, report };
  } finally {
    await terminateProcessCompletely(proc.child);
  }
}

async function runNewSessionAndInboxDismissCheck(gpuiBin, fx, srv) {
  const h = {
    authorization: `Bearer ${fx.token}`,
    "content-type": "application/json",
  };
  const beforeSnap = await (await fetch(`${srv.lock.url}/api/snapshot`, { headers: h })).json();
  const beforeSessions = beforeSnap.sessions?.length ?? 0;
  const beforeInbox = beforeSnap.inbox?.length ?? 0;

  // 1. Create a new session via POST /api/sessions
  const newTitle = `P3 E2E Session ${randomBytes(3).toString("hex")}`;
  const createRes = await fetch(`${srv.lock.url}/api/sessions`, {
    method: "POST",
    headers: h,
    body: JSON.stringify({
      projectId: fx.projectId,
      provider: "fake",
      purpose: "P3 E2E session creation verification",
      title: newTitle,
      workspace: { mode: "repo_root" },
    }),
  });
  const createBody = await createRes.json();
  const afterCreateSnap = await (await fetch(`${srv.lock.url}/api/snapshot`, { headers: h })).json();
  const createdSessionVisible = (afterCreateSnap.sessions ?? []).some(
    (s) => s.id === createBody.sessionId || s.title === newTitle,
  );

  // 2. Dismiss the non-af notice item via POST /api/inbox/dismiss
  const dismissRes = await fetch(`${srv.lock.url}/api/inbox/dismiss`, {
    method: "POST",
    headers: h,
    body: JSON.stringify({
      ids: ["bench-inbox-notice-01"],
      note: "Dismissed in P3 E2E",
    }),
  });
  const dismissBody = await dismissRes.json();
  const afterDismissSnap = await (await fetch(`${srv.lock.url}/api/snapshot`, { headers: h })).json();
  const afterInbox = afterDismissSnap.inbox?.length ?? 0;

  // 3. Verify zero-flag GPUI observes updated inbox_open_count === afterInbox
  const reportPath = join(fx.baseDir, "p3-after-dismiss-report.json");
  const proc = spawnGpuiWithEnv(
    gpuiBin,
    ["--bench-report", reportPath, "--auto-quit-after-ms", "2000"],
    zeroFlagAutoDiscoveryEnv(fx.homeDir),
  );
  try {
    const report = await waitForBenchReport(
      reportPath,
      (r) => r.auto_discovered === true && r.task_list_ready_ms !== null,
      20_000,
    );
    const passed =
      createRes.status === 200 &&
      createBody.status === "started" &&
      createdSessionVisible &&
      (afterCreateSnap.sessions?.length ?? 0) === beforeSessions + 1 &&
      dismissRes.status === 200 &&
      dismissBody.dismissed === 1 &&
      afterInbox === beforeInbox - 1 &&
      report.inbox_open_count === afterInbox;
    return {
      passed,
      verificationScope: "server_api_mutation_plus_gpui_initial_load",
      simulatedUiInteractions: false,
      beforeSessions,
      afterSessions: afterCreateSnap.sessions?.length ?? 0,
      createdSessionId: createBody.sessionId ?? null,
      createdSessionVisible,
      beforeInbox,
      afterInbox,
      dismissResponse: dismissBody,
      gpuiAfterDismissReport: report,
    };
  } finally {
    await terminateProcessCompletely(proc.child);
  }
}

async function runPtyReattachAndNegativeCheck(gpuiBin, fx, fixedPty) {
  const e2eDir = join(fx.baseDir, "p3-e2e-reattach");
  mkdirSync(e2eDir, { recursive: true });
  const r1Path = join(e2eDir, "r1.json");
  const r2Path = join(e2eDir, "r2.json");
  const r2PrePath = join(e2eDir, "r2-pre.json");
  const negPath = join(e2eDir, "neg.json");
  const env = zeroFlagAutoDiscoveryEnv(fx.homeDir);

  const p1 = spawnGpuiWithEnv(
    gpuiBin,
    ["--bench-report", r1Path, "--pty-marker", fixedPty.marker],
    env,
  );
  let r1;
  try {
    r1 = await waitForBenchReport(
      r1Path,
      (r) => r.auto_discovered === true && r.pty_attached === true && r.pty_marker_seen === true,
      20_000,
    );
  } finally {
    await terminateProcessCompletely(p1.child);
  }
  const pid1Dead = !isPidAlive(p1.pid);

  const midAttach = await sendRunnerCommand(fx.homeDir, {
    name: "pty.attach",
    ptyId: fixedPty.ptyId,
  });
  const postMarker = `AF_P3_POST_CLOSE_${randomBytes(6).toString("hex")}`;
  await sendRunnerCommand(fx.homeDir, {
    name: "pty.input",
    ptyId: fixedPty.ptyId,
    data: `printf '\\033[36mPOST_CLOSE\\033[0m %s\\n' '${postMarker}'\r`,
  });
  const deadline = Date.now() + 8000;
  while (Date.now() < deadline) {
    const check = await sendRunnerCommand(fx.homeDir, { name: "pty.attach", ptyId: fixedPty.ptyId });
    if ((check.scrollback ?? "").includes(`\x1b[0m ${postMarker}`)) break;
    await sleep(30);
  }

  const p2 = spawnGpuiWithEnv(
    gpuiBin,
    ["--bench-report", r2Path, "--pty-marker", postMarker],
    env,
  );
  let r2;
  try {
    r2 = await waitForBenchReport(
      r2Path,
      (r) => r.auto_discovered === true && r.pty_attached === true && r.pty_marker_seen === true,
      20_000,
    );
  } finally {
    await terminateProcessCompletely(p2.child);
  }

  const p2Pre = spawnGpuiWithEnv(
    gpuiBin,
    ["--bench-report", r2PrePath, "--pty-marker", fixedPty.marker],
    env,
  );
  let r2Pre;
  try {
    r2Pre = await waitForBenchReport(
      r2PrePath,
      (r) => r.auto_discovered === true && r.pty_attached === true && r.pty_marker_seen === true,
      20_000,
    );
  } finally {
    await terminateProcessCompletely(p2Pre.child);
  }

  const finalRunnerAttach = await sendRunnerCommand(fx.homeDir, {
    name: "pty.attach",
    ptyId: fixedPty.ptyId,
  });
  const finalScrollback = finalRunnerAttach.scrollback ?? "";

  const pNeg = spawnGpuiWithEnv(
    gpuiBin,
    ["--pty-id", "bench-pty-nonexistent-999", "--bench-report", negPath, "--auto-quit-after-ms", "1500"],
    env,
  );
  await new Promise((resolveExit) => pNeg.child.once("close", resolveExit));
  const negReport = readBenchReportSafe(negPath);
  let runnerRejectedNonexistent = false;
  try {
    await sendRunnerCommand(fx.homeDir, {
      name: "pty.attach",
      ptyId: "bench-pty-nonexistent-999",
    });
  } catch {
    runnerRejectedNonexistent = true;
  }

  const preCount = countOccurrences(finalScrollback, `\x1b[0m ${fixedPty.marker}`);
  const postCount = countOccurrences(finalScrollback, `\x1b[0m ${postMarker}`);
  const passed =
    pid1Dead &&
    p1.pid !== p2.pid &&
    r1.pty_id === fixedPty.ptyId &&
    r1.pty_pid === fixedPty.pid &&
    midAttach.exited === false &&
    midAttach.pid === fixedPty.pid &&
    r2.pty_id === fixedPty.ptyId &&
    r2.pty_pid === fixedPty.pid &&
    r2.pty_attached === true &&
    r2.pty_marker_seen === true &&
    r2Pre.pty_id === fixedPty.ptyId &&
    r2Pre.pty_pid === fixedPty.pid &&
    r2Pre.pty_marker_seen === true &&
    preCount === 1 &&
    postCount === 1 &&
    negReport?.pty_attached === null &&
    negReport?.pty_pid === null &&
    runnerRejectedNonexistent;

  return {
    passed,
    ptyId: fixedPty.ptyId,
    runnerPtyPid: fixedPty.pid,
    pid1: p1.pid,
    pid2: p2.pid,
    pid1Dead,
    scrollbackMarkerCounts: { preCloseOutputLineCount: preCount, postCloseOutputLineCount: postCount },
    negativeInvalidPtyCheck: {
      passed: negReport?.pty_attached === null && negReport?.pty_pid === null && runnerRejectedNonexistent,
      gpuiReport: negReport,
      runnerRejectedNonexistent,
    },
  };
}

async function runCliHelpTokenRedactionCheck(gpuiBin) {
  const secretToken = "secret_test_token";
  const res = spawnSync(gpuiBin, ["--help"], {
    encoding: "utf8",
    timeout: 5000,
    env: {
      ...process.env,
      DESK_TOKEN: secretToken,
    },
  });
  const stdout = res.stdout ?? "";
  const stderr = res.stderr ?? "";
  const exitedZero = res.status === 0;
  const hasExpectedFlags = stdout.includes("--home") && stdout.includes("--token");
  const tokenRedacted = !stdout.includes(secretToken) && !stderr.includes(secretToken);
  return {
    passed: exitedZero && hasExpectedFlags && tokenRedacted,
    exitedZero,
    hasExpectedFlags,
    tokenRedacted,
  };
}

async function runMacAppBundleCheck(appBin, fx) {
  const secretToken = "secret_test_token";
  const helpOut = execFileSync(appBin, ["--help"], {
    encoding: "utf8",
    timeout: 5000,
    env: {
      ...process.env,
      DESK_TOKEN: secretToken,
    },
  });
  const helpTokenRedacted = !helpOut.includes(secretToken);
  const helpOk = helpOut.includes("--home") && helpOut.includes("--bench-report") && helpTokenRedacted;

  const reportPath = join(fx.baseDir, "p3-app-bundle-smoke.json");
  const proc = spawnGpuiWithEnv(
    appBin,
    ["--bench-report", reportPath, "--auto-quit-after-ms", "2000"],
    zeroFlagAutoDiscoveryEnv(fx.homeDir),
  );
  const exitPromise = new Promise((resolveExit) => proc.child.once("close", resolveExit));
  try {
    const report = await waitForBenchReport(
      reportPath,
      (r) => r.auto_discovered === true && r.task_list_ready_ms !== null && r.diff_loaded_ms !== null,
      20_000,
    );
    await Promise.race([exitPromise, sleep(4000)]);
    const passed =
      helpOk &&
      report.auto_discovered === true &&
      report.inbox_open_count >= 1 &&
      report.diff_file_count === fx.expectedFileCount;
    return {
      passed,
      appBinary: appBin,
      helpExitedZero: helpOk,
      helpTokenRedacted,
      smokeReport: report,
    };
  } finally {
    await terminateProcessCompletely(proc.child);
  }
}

async function main() {
  const { gpuiBin, appBin, outFile } = parseArgs(process.argv.slice(2));
  const fx = await createSeededFixture({ sessionCount: 6 });
  try {
    const srv = await startIsolatedServer(fx.homeDir);
    const fixedPty = await openFixedBenchPty(fx.homeDir, fx.worktreeDir);

    const zeroFlagInboxAndPty = await runZeroFlagWithInboxAndPtyCheck(gpuiBin, fx, fixedPty);
    const newSessionAndInboxDismiss = await runNewSessionAndInboxDismissCheck(gpuiBin, fx, srv);
    const ptyReattach = await runPtyReattachAndNegativeCheck(gpuiBin, fx, fixedPty);
    const cliHelpTokenRedaction = await runCliHelpTokenRedactionCheck(gpuiBin);
    const macAppBundle = await runMacAppBundleCheck(appBin, fx);

    await stopProcessesForHome(fx.homeDir, { stopRunner: true });

    const allPassed =
      zeroFlagInboxAndPty.passed &&
      newSessionAndInboxDismiss.passed &&
      ptyReattach.passed &&
      cliHelpTokenRedaction.passed &&
      macAppBundle.passed;

    const results = {
      schemaVersion: "desk-p3-e2e/1",
      capturedAt: new Date().toISOString(),
      gpuiBinary: gpuiBin,
      appBinary: appBin,
      passed: allPassed,
      zeroFlagInboxAndPty,
      newSessionAndInboxDismiss,
      ptyReattach,
      cliHelpTokenRedaction,
      macAppBundle,
    };

    mkdirSync(dirname(outFile), { recursive: true });
    writeFileSync(outFile, `${JSON.stringify(sanitizeHomePaths(results), null, 2)}\n`);
    process.stdout.write(
      `P3 E2E summary: passed=${allPassed} zeroFlag=${zeroFlagInboxAndPty.passed} newSessionInbox=${newSessionAndInboxDismiss.passed} ptyReattach=${ptyReattach.passed} cliTokenRedaction=${cliHelpTokenRedaction.passed} macAppBundle=${macAppBundle.passed}\n`,
    );
    if (!allPassed) {
      throw new Error(`One or more P3 E2E checks failed; inspect ${outFile}`);
    }
  } finally {
    await fx.cleanup();
  }
}

await main();
