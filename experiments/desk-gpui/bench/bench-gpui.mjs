import { execFileSync, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { sampleDeskMemory, sanitizeHomePaths, summarizeSamples } from "./metrics.mjs";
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
const DEFAULT_RUNS = 10;
const DEFAULT_HIDE_DWELL_MS = 5_000;

function parseArgs(argv) {
  let runs = DEFAULT_RUNS;
  let hideDwellMs = DEFAULT_HIDE_DWELL_MS;
  let gpuiBin = DEFAULT_GPUI_BIN;
  let outFile = join(BENCH_DIR, "p1-gpui-samples.json");
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--runs") runs = Number(argv[++i]);
    else if (argv[i] === "--dwell-ms") hideDwellMs = Number(argv[++i]);
    else if (argv[i] === "--bin") gpuiBin = resolve(argv[++i]);
    else if (argv[i] === "--out") outFile = resolve(argv[++i]);
  }
  if (!Number.isInteger(runs) || runs < 1) throw new Error(`Invalid --runs: ${runs}`);
  if (!Number.isFinite(hideDwellMs) || hideDwellMs < 200) {
    throw new Error(`Invalid --dwell-ms: ${hideDwellMs}`);
  }
  if (!existsSync(gpuiBin)) {
    throw new Error(`Missing GPUI release binary at ${gpuiBin}`);
  }
  return { runs, hideDwellMs, gpuiBin, outFile };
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
    await sleep(15);
  }
  throw new Error(
    `Timed out waiting for GPUI bench report ${reportPath}; last=${JSON.stringify(readBenchReportSafe(reportPath))}`,
  );
}

function spawnGpui(gpuiBin, args) {
  const stderr = [];
  const stdout = [];
  const child = spawn(gpuiBin, args, {
    cwd: REPO_ROOT,
    stdio: ["ignore", "pipe", "pipe"],
    env: { ...process.env },
  });
  child.stdout.on("data", (d) => stdout.push(String(d)));
  child.stderr.on("data", (d) => stderr.push(String(d)));
  return {
    child,
    pid: child.pid,
    logs: () => ({ stdout: stdout.join(""), stderr: stderr.join("") }),
  };
}

function tryHideGpuiApp(pid) {
  try {
    execFileSync(
      "osascript",
      [
        "-e",
        `tell application "System Events" to set visible of (first process whose unix id is ${pid}) to false`,
      ],
      { stdio: ["ignore", "pipe", "pipe"], timeout: 3000 },
    );
    return { osHideSucceeded: true, method: "osascript_system_events" };
  } catch (err) {
    return {
      osHideSucceeded: false,
      method: "dwell_without_os_hide",
      note: err instanceof Error ? err.message.split("\n")[0] : String(err),
    };
  }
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

/**
 * Count unified diff body lines matching `desk_protocol::parse_unified_patch` (`+`, `-`, ` ` hunk lines).
 */
function countUnifiedPatchLines(diffResult) {
  let lines = 0;
  for (const file of diffResult.files ?? []) {
    if (file.binary || !file.patch) continue;
    let inHunk = false;
    for (const rawLine of file.patch.split("\n")) {
      if (rawLine.startsWith("@@ ")) {
        inHunk = true;
        continue;
      }
      if (!inHunk) continue;
      if (rawLine.startsWith("+") || rawLine.startsWith("-") || rawLine.startsWith(" ")) {
        lines += 1;
      }
    }
  }
  return lines;
}

async function runSingleGpuiIteration(runIdx, gpuiBin, fx, srv, fixedPty, hideDwellMs) {
  const iterDir = join(fx.baseDir, `gpui-iter-${runIdx}`);
  mkdirSync(iterDir, { recursive: true });
  const reportPath = join(iterDir, "bench-report.json");
  const statePath = join(iterDir, "pty-bindings.json");
  const echoNonce = randomBytes(4).toString("hex");
  const echoMarker = `AF_GPUI_ECHO_${echoNonce}`;

  const tokenFile = join(fx.homeDir, "install-token");
  const args = [
    "--url",
    srv.lock.url,
    "--token-file",
    tokenFile,
    "--session-id",
    fx.primarySessionId,
    "--pty-id",
    fixedPty.ptyId,
    "--state-file",
    statePath,
    "--diff-scope",
    "session",
    "--bench-report",
    reportPath,
    "--pty-marker",
    echoMarker,
  ];

  const t0 = performance.now();
  const proc = spawnGpui(gpuiBin, args);
  try {
    const initial = await waitForBenchReport(
      reportPath,
      (r) =>
        r.window_open_ms !== null &&
        r.task_list_ready_ms !== null &&
        r.pty_attached_ms !== null &&
        r.first_pty_output_ms !== null &&
        r.diff_loaded_ms !== null,
      25_000,
    );
    const wallToReadyMs = performance.now() - t0;

    // Measure PTY input -> runner -> /ws/pty -> GPUI alacritty_terminal visible_text() round-trip latency
    const tEcho = performance.now();
    await sendRunnerCommand(fx.homeDir, {
      name: "pty.input",
      ptyId: fixedPty.ptyId,
      data: `printf '%s\\n' '${echoMarker}'\r`,
    });
    const afterEcho = await waitForBenchReport(reportPath, (r) => r.pty_marker_seen === true, 15_000);
    const terminalInputEchoMs = performance.now() - tEcho;

    await sleep(600);
    const activeMem = await sampleDeskMemory({
      gpuiPid: proc.pid,
      serverPid: srv.lock.server.pid,
      runnerPid: srv.lock.runner.pid,
    });

    // Hide / background dwell memory delta
    const beforeHideMem = await sampleDeskMemory({
      gpuiPid: proc.pid,
      serverPid: srv.lock.server.pid,
      runnerPid: srv.lock.runner.pid,
    });
    const hideAttempt = tryHideGpuiApp(proc.pid);
    const dwellStart = performance.now();
    await sleep(hideDwellMs);
    const actualDwellMs = performance.now() - dwellStart;
    const afterHideMem = await sampleDeskMemory({
      gpuiPid: proc.pid,
      serverPid: srv.lock.server.pid,
      runnerPid: srv.lock.runner.pid,
    });

    await terminateProcessCompletely(proc.child);

    // Measure window-close & relaunch restore via --state-file (without --pty-id)
    const relaunchReportPath = join(iterDir, "relaunch-report.json");
    const tRelaunch = performance.now();
    const relaunchProc = spawnGpui(gpuiBin, [
      "--url",
      srv.lock.url,
      "--token-file",
      tokenFile,
      "--session-id",
      fx.primarySessionId,
      "--state-file",
      statePath,
      "--diff-scope",
      "session",
      "--bench-report",
      relaunchReportPath,
      "--pty-marker",
      echoMarker,
    ]);
    try {
      const relaunched = await waitForBenchReport(
        relaunchReportPath,
        (r) =>
          r.window_open_ms !== null &&
          r.task_list_ready_ms !== null &&
          r.pty_attached_ms !== null &&
          r.diff_loaded_ms !== null &&
          r.pty_marker_seen === true,
        20_000,
      );
      const relaunchRestoreMs = performance.now() - tRelaunch;

      return {
        run: runIdx,
        pid: proc.pid,
        relaunchPid: relaunchProc.pid,
        fixedPty: {
          ptyId: fixedPty.ptyId,
          runnerPid: fixedPty.pid,
          gpuiReportedPid: afterEcho.pty_pid,
          relaunchReportedPid: relaunched.pty_pid,
          attached: afterEcho.pty_attached,
        },
        timingsMs: {
          windowOpenMs: Math.round(initial.window_open_ms * 100) / 100,
          taskListReadyMs: Math.round(initial.task_list_ready_ms * 100) / 100,
          ptyAttachedMs: Math.round(initial.pty_attached_ms * 100) / 100,
          terminalFirstOutputMs: Math.round(initial.first_pty_output_ms * 100) / 100,
          terminalInputEchoMs: Math.round(terminalInputEchoMs * 100) / 100,
          largeDiffOpenMs: Math.round(initial.diff_loaded_ms * 100) / 100,
          wallToReadyMs: Math.round(wallToReadyMs * 100) / 100,
          relaunchRestoreMs: Math.round(relaunchRestoreMs * 100) / 100,
        },
        diff: {
          fileCount: initial.diff_file_count,
          lineCount: initial.diff_line_count,
          snapshotSeq: initial.snapshot_seq,
        },
        memory: {
          activeWorkspace: activeMem,
          hideDwell: {
            actualDwellMs: Math.round(actualDwellMs * 100) / 100,
            hideAttempt,
            beforeHide: beforeHideMem,
            afterHide: afterHideMem,
            deltaClientRssMb:
              Math.round((afterHideMem.client.desktopTotalRssMb - beforeHideMem.client.desktopTotalRssMb) * 100) /
              100,
            deltaClientPhysFootprintMb:
              afterHideMem.client.desktopTotalPhysFootprintMb !== null &&
              beforeHideMem.client.desktopTotalPhysFootprintMb !== null
                ? Math.round(
                    (afterHideMem.client.desktopTotalPhysFootprintMb -
                      beforeHideMem.client.desktopTotalPhysFootprintMb) *
                      100,
                  ) / 100
                : null,
          },
        },
      };
    } finally {
      await terminateProcessCompletely(relaunchProc.child);
    }
  } finally {
    await terminateProcessCompletely(proc.child);
  }
}

async function runPtyReattachAndNegativeE2E(gpuiBin, fx, srv, fixedPty) {
  const e2eDir = join(fx.baseDir, "gpui-e2e-reattach");
  mkdirSync(e2eDir, { recursive: true });
  const tokenFile = join(fx.homeDir, "install-token");
  const statePath = join(e2eDir, "pty-bindings.json");
  const r1Path = join(e2eDir, "r1.json");
  const r2Path = join(e2eDir, "r2.json");
  const negPath = join(e2eDir, "negative.json");

  // 1. Launch GPUI PID_1 attached to fixedPty
  const p1 = spawnGpui(gpuiBin, [
    "--url",
    srv.lock.url,
    "--token-file",
    tokenFile,
    "--session-id",
    fx.primarySessionId,
    "--pty-id",
    fixedPty.ptyId,
    "--state-file",
    statePath,
    "--bench-report",
    r1Path,
    "--pty-marker",
    fixedPty.marker,
  ]);

  let r1;
  try {
    r1 = await waitForBenchReport(
      r1Path,
      (r) => r.pty_attached === true && r.pty_pid !== null && r.pty_marker_seen === true,
      20_000,
    );
  } finally {
    // 2. Completely terminate GPUI PID_1
    await terminateProcessCompletely(p1.child);
  }
  const pid1Dead = !isPidAlive(p1.pid);

  // 3. Verify runner PTY is STILL alive with identical PID, then emit NEW marker while detached
  const midAttach = await sendRunnerCommand(fx.homeDir, {
    name: "pty.attach",
    ptyId: fixedPty.ptyId,
  });
  const postNonce = randomBytes(6).toString("hex");
  const postMarker = `AF_BENCH_POST_CLOSE_${postNonce}`;
  await sendRunnerCommand(fx.homeDir, {
    name: "pty.input",
    ptyId: fixedPty.ptyId,
    data: `printf '\\033[36mPOST_CLOSE\\033[0m %s\\n' '${postMarker}'\r`,
  });

  // Poll runner scrollback until the ANSI-colored printf output line for postMarker is present
  let runnerScrollbackAfterPost = "";
  const deadline = Date.now() + 8000;
  while (Date.now() < deadline) {
    const check = await sendRunnerCommand(fx.homeDir, { name: "pty.attach", ptyId: fixedPty.ptyId });
    runnerScrollbackAfterPost = check.scrollback ?? "";
    if (runnerScrollbackAfterPost.includes(`\x1b[0m ${postMarker}`)) break;
    await sleep(30);
  }

  // 4. Relaunch GPUI PID_2 using --state-file ONLY (no --pty-id) and verify BOTH pre & post markers + same pid
  const p2 = spawnGpui(gpuiBin, [
    "--url",
    srv.lock.url,
    "--token-file",
    tokenFile,
    "--session-id",
    fx.primarySessionId,
    "--state-file",
    statePath,
    "--bench-report",
    r2Path,
    "--pty-marker",
    postMarker,
  ]);

  let r2;
  try {
    r2 = await waitForBenchReport(
      r2Path,
      (r) => r.pty_attached === true && r.pty_pid !== null && r.pty_marker_seen === true,
      20_000,
    );
  } finally {
    await terminateProcessCompletely(p2.child);
  }

  // Also verify preCloseMarker is still rendered in GPUI on reattach
  const r2PrePath = join(e2eDir, "r2-pre.json");
  const p2Pre = spawnGpui(gpuiBin, [
    "--url",
    srv.lock.url,
    "--token-file",
    tokenFile,
    "--session-id",
    fx.primarySessionId,
    "--state-file",
    statePath,
    "--bench-report",
    r2PrePath,
    "--pty-marker",
    fixedPty.marker,
  ]);
  let r2Pre;
  try {
    r2Pre = await waitForBenchReport(
      r2PrePath,
      (r) => r.pty_attached === true && r.pty_pid !== null && r.pty_marker_seen === true,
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

  // 5. Negative check: attach to nonexistent ptyId -> must fail, never silently respawn
  const pNeg = spawnGpui(gpuiBin, [
    "--url",
    srv.lock.url,
    "--token-file",
    tokenFile,
    "--session-id",
    fx.primarySessionId,
    "--pty-id",
    "bench-pty-nonexistent-999",
    "--bench-report",
    negPath,
    "--auto-quit-after-ms",
    "1500",
  ]);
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

  const preOutputNeedle = `\x1b[0m ${fixedPty.marker}`;
  const postOutputNeedle = `\x1b[0m ${postMarker}`;

  const passed =
    pid1Dead &&
    p1.pid !== p2.pid &&
    r1.pty_id === fixedPty.ptyId &&
    r1.pty_pid === fixedPty.pid &&
    r1.pty_attached === true &&
    r1.pty_marker_seen === true &&
    midAttach.exited === false &&
    midAttach.pid === fixedPty.pid &&
    r2.pty_id === fixedPty.ptyId &&
    r2.pty_pid === fixedPty.pid &&
    r2.pty_attached === true &&
    r2.pty_marker_seen === true &&
    r2Pre.pty_id === fixedPty.ptyId &&
    r2Pre.pty_pid === fixedPty.pid &&
    r2Pre.pty_attached === true &&
    r2Pre.pty_marker_seen === true &&
    finalRunnerAttach.exited === false &&
    finalRunnerAttach.pid === fixedPty.pid &&
    countOccurrences(finalScrollback, preOutputNeedle) === 1 &&
    countOccurrences(finalScrollback, postOutputNeedle) === 1 &&
    negReport?.pty_attached === null &&
    negReport?.pty_pid === null &&
    runnerRejectedNonexistent;

  return {
    passed,
    ptyId: fixedPty.ptyId,
    runnerPtyPid: fixedPty.pid,
    preCloseMarker: fixedPty.marker,
    postCloseMarker: postMarker,
    pid1: p1.pid,
    pid1TerminatedConfirmed: pid1Dead,
    pid2: p2.pid,
    pidChangedOnRelaunch: p1.pid !== p2.pid,
    preCloseReport: r1,
    midDetachedRunnerState: { exited: midAttach.exited, pid: midAttach.pid },
    postCloseRelaunchReport: r2,
    postClosePreMarkerCheckReport: r2Pre,
    scrollbackMarkerCounts: {
      preCloseOutputLineCount: countOccurrences(finalScrollback, preOutputNeedle),
      postCloseOutputLineCount: countOccurrences(finalScrollback, postOutputNeedle),
      rawPreCloseOccurrencesIncludingCmdEcho: countOccurrences(finalScrollback, fixedPty.marker),
      rawPostCloseOccurrencesIncludingCmdEcho: countOccurrences(finalScrollback, postMarker),
    },
    negativeInvalidPtyCheck: {
      passed: negReport?.pty_attached === null && negReport?.pty_pid === null && runnerRejectedNonexistent,
      gpuiReport: negReport,
      runnerRejectedNonexistent,
    },
  };
}

async function runDiffParityCheck(srv, fx, gpuiSamples) {
  const diffRes = await fetch(`${srv.lock.url}/api/sessions/${fx.primarySessionId}/diff`, {
    method: "POST",
    headers: {
      authorization: `Bearer ${fx.token}`,
      "content-type": "application/json",
    },
    body: JSON.stringify({ kind: "session" }),
  });
  if (!diffRes.ok) {
    throw new Error(`POST /api/sessions/${fx.primarySessionId}/diff failed: ${diffRes.status}`);
  }
  const serverDiff = await diffRes.json();
  const serverFileCount = serverDiff.files.length;
  const serverAdditions = serverDiff.files.reduce((a, f) => a + f.additions, 0);
  const serverDeletions = serverDiff.files.reduce((a, f) => a + f.deletions, 0);
  const serverUnifiedLines = countUnifiedPatchLines(serverDiff);
  const serverPaths = serverDiff.files.map((f) => f.path);

  const gpuiFileCounts = [...new Set(gpuiSamples.map((s) => s.diff.fileCount))];
  const gpuiLineCounts = [...new Set(gpuiSamples.map((s) => s.diff.lineCount))];

  return {
    passed:
      serverFileCount === fx.expectedFileCount &&
      gpuiFileCounts.length === 1 &&
      gpuiFileCounts[0] === serverFileCount &&
      gpuiLineCounts.length === 1 &&
      gpuiLineCounts[0] === serverUnifiedLines,
    baseSha: fx.baseSha,
    serverApi: {
      fileCount: serverFileCount,
      additions: serverAdditions,
      deletions: serverDeletions,
      unifiedPatchBodyLines: serverUnifiedLines,
      firstPath: serverPaths[0] ?? null,
      lastPath: serverPaths[serverPaths.length - 1] ?? null,
    },
    gpuiObserved: {
      fileCounts: gpuiFileCounts,
      lineCounts: gpuiLineCounts,
    },
  };
}

async function main() {
  const { runs, hideDwellMs, gpuiBin, outFile } = parseArgs(process.argv.slice(2));
  const fx = await createSeededFixture();
  const samples = [];
  try {
    const srv = await startIsolatedServer(fx.homeDir);
    const fixedPty = await openFixedBenchPty(fx.homeDir, fx.worktreeDir);

    for (let i = 1; i <= runs; i++) {
      const sample = await runSingleGpuiIteration(i, gpuiBin, fx, srv, fixedPty, hideDwellMs);
      samples.push(sample);
      process.stderr.write(
        `[p1-gpui] run ${i}/${runs}: win=${sample.timingsMs.windowOpenMs}ms tasks=${sample.timingsMs.taskListReadyMs}ms pty=${sample.timingsMs.ptyAttachedMs}ms out=${sample.timingsMs.terminalFirstOutputMs}ms echo=${sample.timingsMs.terminalInputEchoMs}ms diff=${sample.timingsMs.largeDiffOpenMs}ms relaunch=${sample.timingsMs.relaunchRestoreMs}ms clientRSS=${sample.memory.activeWorkspace.client.desktopTotalRssMb}MB clientFP=${sample.memory.activeWorkspace.client.desktopTotalPhysFootprintMb}MB\n`,
      );
    }

    const e2eReattach = await runPtyReattachAndNegativeE2E(gpuiBin, fx, srv, fixedPty);
    const diffParity = await runDiffParityCheck(srv, fx, samples);

    await stopProcessesForHome(fx.homeDir, { stopRunner: true });

    const summary = {
      windowOpenMs: summarizeSamples(samples.map((s) => s.timingsMs.windowOpenMs)),
      taskListReadyMs: summarizeSamples(samples.map((s) => s.timingsMs.taskListReadyMs)),
      ptyAttachedMs: summarizeSamples(samples.map((s) => s.timingsMs.ptyAttachedMs)),
      terminalFirstOutputMs: summarizeSamples(samples.map((s) => s.timingsMs.terminalFirstOutputMs)),
      terminalInputEchoMs: summarizeSamples(samples.map((s) => s.timingsMs.terminalInputEchoMs)),
      largeDiffOpenMs: summarizeSamples(samples.map((s) => s.timingsMs.largeDiffOpenMs)),
      wallToReadyMs: summarizeSamples(samples.map((s) => s.timingsMs.wallToReadyMs)),
      relaunchRestoreMs: summarizeSamples(samples.map((s) => s.timingsMs.relaunchRestoreMs)),
      activeWorkspaceMemory: {
        uiRssMb: summarizeSamples(samples.map((s) => s.memory.activeWorkspace.client.uiRssMb)),
        uiPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.memory.activeWorkspace.client.uiPhysFootprintMb),
        ),
        gpuRssMb: summarizeSamples(samples.map((s) => s.memory.activeWorkspace.client.gpuRssMb)),
        gpuPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.memory.activeWorkspace.client.gpuPhysFootprintMb),
        ),
        desktopTotalRssMb: summarizeSamples(
          samples.map((s) => s.memory.activeWorkspace.client.desktopTotalRssMb),
        ),
        desktopTotalPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.memory.activeWorkspace.client.desktopTotalPhysFootprintMb),
        ),
        serverRssMb: summarizeSamples(
          samples.map((s) => s.memory.activeWorkspace.backend.serverRssMb),
        ),
        serverPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.memory.activeWorkspace.backend.serverPhysFootprintMb),
        ),
        runnerRssMb: summarizeSamples(
          samples.map((s) => s.memory.activeWorkspace.backend.runnerRssMb),
        ),
        runnerPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.memory.activeWorkspace.backend.runnerPhysFootprintMb),
        ),
      },
      hideDwell: {
        actualDwellMs: summarizeSamples(samples.map((s) => s.memory.hideDwell.actualDwellMs)),
        osHideSuccessCount: samples.filter((s) => s.memory.hideDwell.hideAttempt.osHideSucceeded)
          .length,
        deltaClientRssMb: summarizeSamples(samples.map((s) => s.memory.hideDwell.deltaClientRssMb)),
        deltaClientPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.memory.hideDwell.deltaClientPhysFootprintMb),
        ),
      },
    };

    const report = {
      schemaVersion: "desk-p1-gpui/1",
      capturedAt: new Date().toISOString(),
      platform: process.platform,
      arch: process.arch,
      gpuiBinary: gpuiBin,
      fixture: {
        baseSha: fx.baseSha,
        expectedFileCount: fx.expectedFileCount,
        expectedAddedLines: fx.expectedAddedLines,
        diffShortStat: fx.diffShortStat,
        sessionCount: fx.sessionCount,
      },
      runs,
      hideDwellMsConfigured: hideDwellMs,
      summary,
      e2eReattach,
      diffParity,
      samples,
    };

    mkdirSync(dirname(outFile), { recursive: true });
    writeFileSync(outFile, `${JSON.stringify(sanitizeHomePaths(report), null, 2)}\n`);
    process.stdout.write(`Wrote P1 GPUI benchmark to ${outFile}\n`);
    if (!e2eReattach.passed) {
      throw new Error("PTY reattach E2E verification failed!");
    }
    if (!diffParity.passed) {
      throw new Error("Diff parity verification failed!");
    }
  } finally {
    await fx.cleanup();
  }
}

await main();
