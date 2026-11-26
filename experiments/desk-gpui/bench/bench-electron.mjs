import { randomBytes } from "node:crypto";
import { mkdirSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { sampleDeskMemory, sanitizeHomePaths, summarizeSamples } from "./metrics.mjs";
import {
  createSeededFixture,
  DESKTOP_DIR,
  electronBinary,
  isolatedEnv,
  openFixedBenchPty,
  readHomeLock,
  sleep,
  startIsolatedServer,
  stopProcessesForHome,
  waitForServerReady,
} from "./seed.mjs";

const BENCH_DIR = dirname(fileURLToPath(import.meta.url));
const req = createRequire(resolve(DESKTOP_DIR, "package.json"));
const { _electron } = req("playwright-core");

const DEFAULT_RUNS = 10;
const DEFAULT_HIDE_DWELL_MS = 5_000;

function parseArgs(argv) {
  let runs = DEFAULT_RUNS;
  let hideDwellMs = DEFAULT_HIDE_DWELL_MS;
  let outFile = join(BENCH_DIR, "p0-electron-samples.json");
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--runs") runs = Number(argv[++i]);
    else if (argv[i] === "--dwell-ms") hideDwellMs = Number(argv[++i]);
    else if (argv[i] === "--out") outFile = resolve(argv[++i]);
  }
  if (!Number.isInteger(runs) || runs < 1) throw new Error(`Invalid --runs: ${runs}`);
  if (!Number.isFinite(hideDwellMs) || hideDwellMs < 200) {
    throw new Error(`Invalid --dwell-ms: ${hideDwellMs}`);
  }
  return { runs, hideDwellMs, outFile };
}

async function closeElectronCleanly(electronApp) {
  if (!electronApp) return;
  const proc = electronApp.process();
  try {
    await Promise.race([
      electronApp.evaluate(({ app }) => app.quit()).then(() => electronApp.close()),
      sleep(8000),
    ]);
  } catch {}
  if (proc?.pid && proc.exitCode === null) {
    try {
      process.kill(proc.pid, "SIGKILL");
    } catch {}
  }
}

async function launchRealDesktop(homeDir) {
  const launchArgs = [DESKTOP_DIR, "--home", homeDir, "--port", "0", "--fake"];
  if (process.platform === "linux") launchArgs.push("--no-sandbox");
  const t0 = performance.now();
  const electronApp = await _electron.launch({
    executablePath: electronBinary,
    args: launchArgs,
    env: isolatedEnv(homeDir),
    timeout: 60_000,
  });
  const page = await electronApp.firstWindow({ timeout: 60_000 });
  const firstWindowMs = performance.now() - t0;

  // Wait for real @codeden/web sidebar project + seeded task list to be rendered and interactive.
  await page.locator('[data-testid="sidebar-projects"]').waitFor({ state: "visible", timeout: 60_000 });
  const projectButton = page.locator('[data-project-id="bench-proj-01"] button[aria-expanded]').first();
  await projectButton.waitFor({ state: "visible", timeout: 60_000 });
  const interactiveMs = performance.now() - t0;

  // Ensure project group is expanded so seeded sessions are visible in sidebar.
  const expanded = await projectButton.getAttribute("aria-expanded");
  if (expanded !== "true") {
    await projectButton.click();
  }
  const primaryRow = page.locator('[data-session-id="bench-sess-01"] a, a[href="/sessions/bench-sess-01"]').first();
  await primaryRow.waitFor({ state: "visible", timeout: 30_000 });

  const electronPid = electronApp.process().pid;
  return { electronApp, page, electronPid, t0, firstWindowMs, interactiveMs };
}

async function getElectronHooks(electronApp) {
  return electronApp.evaluate(() => {
    const h = globalThis.__codedenDesktopTest;
    return h
      ? {
          ownsServer: h.ownsServer(),
          serverPid: h.serverPid(),
          status: h.status(),
        }
      : null;
  });
}

async function measureWarmInteractionsAndMemory(fx, srv, hideDwellMs) {
  const { electronApp, page, electronPid, firstWindowMs, interactiveMs } = await launchRealDesktop(
    fx.homeDir,
  );
  try {
    await sleep(600);
    const warmHooks = await getElectronHooks(electronApp);
    const warmIdleMem = await sampleDeskMemory({
      electronPid,
      serverPid: srv.lock.server.pid,
      runnerPid: srv.lock.runner.pid,
    });

    // 1. Open seeded primary session (bench-sess-01) and measure first-open large diff render
    const tOpenSess = performance.now();
    await page.locator('[data-session-id="bench-sess-01"] a, a[href="/sessions/bench-sess-01"]').first().click();
    await page.waitForURL(new RegExp(`/sessions/${fx.primarySessionId}$`), { timeout: 30_000 });
    await page.locator('[data-testid="diff-panel"]').waitFor({ state: "visible", timeout: 30_000 });
    const sessionOpenMs = performance.now() - tOpenSess;

    // RightPanel defaults to Diff tab on session open; wait for all 20 files + non-zero rendered height.
    await page.locator('[data-testid="diff-panel"]').getByText("20 files").waitFor({
      state: "visible",
      timeout: 30_000,
    });
    await page.waitForFunction(
      () => {
        const cards = [...document.querySelectorAll('[data-testid="diff-panel"] [data-file]')];
        if (cards.length < 20) return false;
        return cards[0].getBoundingClientRect().height > 20 && cards[19].getBoundingClientRect().height > 20;
      },
      null,
      { timeout: 30_000 },
    );
    const largeDiffOpenMs = performance.now() - tOpenSess;

    const diffSummary = await page.locator('[data-testid="diff-panel"]').evaluate((el) => {
      const files = [...el.querySelectorAll("[data-file]")].map((n) => n.getAttribute("data-file"));
      return {
        renderedFileCards: files.length,
        firstFile: files[0] ?? null,
        lastFile: files[files.length - 1] ?? null,
        headerText: el.querySelector(".tabular-nums")?.textContent?.trim() ?? null,
      };
    });

    // Also measure warm tab switch away -> back to Diff
    await page.getByRole("tab", { name: "Details" }).click();
    await page.locator('[data-testid="details-diagnostics"]').waitFor({ state: "visible", timeout: 10_000 });
    const tDiffTab = performance.now();
    await page.getByRole("tab", { name: "Diff" }).click();
    await page.locator('[data-testid="diff-panel"]').getByText("20 files").waitFor({
      state: "visible",
      timeout: 15_000,
    });
    const largeDiffTabSwitchMs = performance.now() - tDiffTab;

    // 3. Measure Terminal first output + input echo latency
    const termTab = page.getByRole("tab", { name: "Terminal" });
    const tTerm = performance.now();
    await termTab.click();
    const xtermRows = page.locator('[data-testid="terminal"] .xterm-rows');
    await xtermRows.waitFor({ state: "visible", timeout: 30_000 });
    await page.waitForFunction(
      () => {
        const rows = document.querySelector('[data-testid="terminal"] .xterm-rows');
        const text = rows?.textContent?.trim() ?? "";
        return text.length > 0 && !text.includes("connecting");
      },
      null,
      { timeout: 30_000 },
    );
    const terminalFirstOutputMs = performance.now() - tTerm;

    const echoNonce = randomBytes(4).toString("hex");
    const echoMarker = `AF_ECHO_${echoNonce}`;
    const termHelper = page.locator('[data-testid="terminal"] textarea.xterm-helper-textarea');
    await page.locator('[data-testid="terminal"]').click();
    await termHelper.focus();
    const tEcho = performance.now();
    await page.keyboard.type(`echo ${echoMarker}`, { delay: 0 });
    await page.keyboard.press("Enter");
    try {
      await page.waitForFunction(
        (marker) => {
          const rows = document.querySelector('[data-testid="terminal"] .xterm-rows');
          const acc = document.querySelector('[data-testid="terminal"] .xterm-accessibility');
          return Boolean(
            rows?.textContent?.includes(marker) || acc?.textContent?.includes(marker),
          );
        },
        echoMarker,
        { timeout: 15_000 },
      );
    } catch (err) {
      const diag = await page.locator('[data-testid="terminal"]').evaluate((el) => ({
        rowsText: el.querySelector(".xterm-rows")?.textContent?.slice(0, 400) ?? null,
        accText: el.querySelector(".xterm-accessibility")?.textContent?.slice(0, 400) ?? null,
        activeTag: document.activeElement?.tagName,
        activeClass: document.activeElement?.className,
      }));
      throw new Error(`Terminal echo timeout (${echoMarker}): ${JSON.stringify(diag)}`);
    }
    const terminalInputEchoMs = performance.now() - tEcho;

    await sleep(500);
    const activeMem = await sampleDeskMemory({
      electronPid,
      serverPid: srv.lock.server.pid,
      runnerPid: srv.lock.runner.pid,
    });

    // 4. Session restore / window reopen (close hides to tray, then activate reopens)
    await electronApp.evaluate(({ BrowserWindow }) => {
      BrowserWindow.getAllWindows()[0]?.close();
    });
    await page.waitForTimeout(300);
    const tReopen = performance.now();
    await electronApp.evaluate(({ app, BrowserWindow }) => {
      app.emit("activate");
      const w = BrowserWindow.getAllWindows()[0];
      if (w && !w.isVisible()) w.show();
    });
    await page.waitForFunction(
      () => document.visibilityState === "visible" && Boolean(document.querySelector('[data-testid="sidebar-projects"]')),
      null,
      { timeout: 15_000 },
    );
    const windowReopenMs = performance.now() - tReopen;

    // 5. Hide / background dwell memory delta (exact measured dwell duration)
    const beforeHideMem = await sampleDeskMemory({
      electronPid,
      serverPid: srv.lock.server.pid,
      runnerPid: srv.lock.runner.pid,
    });
    await electronApp.evaluate(({ BrowserWindow }) => {
      BrowserWindow.getAllWindows()[0]?.hide();
    });
    const dwellStart = performance.now();
    await sleep(hideDwellMs);
    const actualDwellMs = performance.now() - dwellStart;
    const afterHideMem = await sampleDeskMemory({
      electronPid,
      serverPid: srv.lock.server.pid,
      runnerPid: srv.lock.runner.pid,
    });

    return {
      ownsServer: warmHooks?.ownsServer ?? false,
      warmFirstWindowMs: Math.round(firstWindowMs * 100) / 100,
      warmInteractiveMs: Math.round(interactiveMs * 100) / 100,
      sessionOpenMs: Math.round(sessionOpenMs * 100) / 100,
      largeDiffOpenMs: Math.round(largeDiffOpenMs * 100) / 100,
      largeDiffTabSwitchMs: Math.round(largeDiffTabSwitchMs * 100) / 100,
      terminalFirstOutputMs: Math.round(terminalFirstOutputMs * 100) / 100,
      terminalInputEchoMs: Math.round(terminalInputEchoMs * 100) / 100,
      windowReopenMs: Math.round(windowReopenMs * 100) / 100,
      diffSummary,
      memory: {
        warmIdle: warmIdleMem,
        activeWorkspace: activeMem,
        hideDwell: {
          actualDwellMs: Math.round(actualDwellMs * 100) / 100,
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
    await closeElectronCleanly(electronApp);
  }
}

async function measureColdRun(fx) {
  await stopProcessesForHome(fx.homeDir, { stopRunner: true });
  const { electronApp, electronPid, firstWindowMs, interactiveMs } = await launchRealDesktop(fx.homeDir);
  try {
    const lock = await waitForServerReady(fx.homeDir, 45_000);
    const hooks = await getElectronHooks(electronApp);
    await sleep(600);
    const coldMem = await sampleDeskMemory({
      electronPid,
      serverPid: hooks?.serverPid ?? lock.server.pid,
      runnerPid: lock.runner.pid,
    });
    return {
      ownsServer: hooks?.ownsServer ?? true,
      coldFirstWindowMs: Math.round(firstWindowMs * 100) / 100,
      coldInteractiveMs: Math.round(interactiveMs * 100) / 100,
      coldIdleMem: coldMem,
    };
  } finally {
    await closeElectronCleanly(electronApp);
    await stopProcessesForHome(fx.homeDir, { stopRunner: true });
  }
}

async function main() {
  const { runs, hideDwellMs, outFile } = parseArgs(process.argv.slice(2));
  const fx = await createSeededFixture();
  const samples = [];
  try {
    for (let i = 1; i <= runs; i++) {
      // A) Cold run (server & runner stopped; Electron starts server + runner)
      const cold = await measureColdRun(fx);

      // B) Warm run (server & runner already running + fixed PTY open)
      const srv = await startIsolatedServer(fx.homeDir);
      const fixedPty = await openFixedBenchPty(fx.homeDir, fx.worktreeDir);
      let warm;
      try {
        warm = await measureWarmInteractionsAndMemory(fx, srv, hideDwellMs);
      } finally {
        await stopProcessesForHome(fx.homeDir, { stopRunner: true });
      }

      const sample = {
        run: i,
        fixedPty: { ptyId: fixedPty.ptyId, pid: fixedPty.pid, marker: fixedPty.marker },
        cold,
        warm,
      };
      samples.push(sample);
      process.stderr.write(
        `[p0-electron] run ${i}/${runs}: cold=${cold.coldInteractiveMs}ms warm=${warm.warmInteractiveMs}ms diff=${warm.largeDiffOpenMs}ms term=${warm.terminalFirstOutputMs}ms echo=${warm.terminalInputEchoMs}ms reopen=${warm.windowReopenMs}ms clientRSS=${warm.memory.activeWorkspace.client.desktopTotalRssMb}MB clientFP=${warm.memory.activeWorkspace.client.desktopTotalPhysFootprintMb}MB\n`,
      );
    }

    const summary = {
      coldFirstWindowMs: summarizeSamples(samples.map((s) => s.cold.coldFirstWindowMs)),
      coldInteractiveMs: summarizeSamples(samples.map((s) => s.cold.coldInteractiveMs)),
      warmFirstWindowMs: summarizeSamples(samples.map((s) => s.warm.warmFirstWindowMs)),
      warmInteractiveMs: summarizeSamples(samples.map((s) => s.warm.warmInteractiveMs)),
      sessionOpenMs: summarizeSamples(samples.map((s) => s.warm.sessionOpenMs)),
      largeDiffOpenMs: summarizeSamples(samples.map((s) => s.warm.largeDiffOpenMs)),
      largeDiffTabSwitchMs: summarizeSamples(samples.map((s) => s.warm.largeDiffTabSwitchMs)),
      terminalFirstOutputMs: summarizeSamples(samples.map((s) => s.warm.terminalFirstOutputMs)),
      terminalInputEchoMs: summarizeSamples(samples.map((s) => s.warm.terminalInputEchoMs)),
      windowReopenMs: summarizeSamples(samples.map((s) => s.warm.windowReopenMs)),
      coldIdleMemory: {
        uiMainPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.cold.coldIdleMem.client.uiMainPhysFootprintMb),
        ),
        uiRendererPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.cold.coldIdleMem.client.uiRendererPhysFootprintMb),
        ),
        uiRssMb: summarizeSamples(samples.map((s) => s.cold.coldIdleMem.client.uiRssMb)),
        uiPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.cold.coldIdleMem.client.uiPhysFootprintMb),
        ),
        gpuRssMb: summarizeSamples(samples.map((s) => s.cold.coldIdleMem.client.gpuRssMb)),
        gpuPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.cold.coldIdleMem.client.gpuPhysFootprintMb),
        ),
        desktopTotalRssMb: summarizeSamples(
          samples.map((s) => s.cold.coldIdleMem.client.desktopTotalRssMb),
        ),
        desktopTotalPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.cold.coldIdleMem.client.desktopTotalPhysFootprintMb),
        ),
        serverRssMb: summarizeSamples(samples.map((s) => s.cold.coldIdleMem.backend.serverRssMb)),
        serverPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.cold.coldIdleMem.backend.serverPhysFootprintMb),
        ),
        runnerRssMb: summarizeSamples(samples.map((s) => s.cold.coldIdleMem.backend.runnerRssMb)),
        runnerPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.cold.coldIdleMem.backend.runnerPhysFootprintMb),
        ),
      },
      warmIdleMemory: {
        uiMainPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.warm.memory.warmIdle.client.uiMainPhysFootprintMb),
        ),
        uiRendererPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.warm.memory.warmIdle.client.uiRendererPhysFootprintMb),
        ),
        uiRssMb: summarizeSamples(samples.map((s) => s.warm.memory.warmIdle.client.uiRssMb)),
        uiPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.warm.memory.warmIdle.client.uiPhysFootprintMb),
        ),
        gpuRssMb: summarizeSamples(samples.map((s) => s.warm.memory.warmIdle.client.gpuRssMb)),
        gpuPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.warm.memory.warmIdle.client.gpuPhysFootprintMb),
        ),
        desktopTotalRssMb: summarizeSamples(
          samples.map((s) => s.warm.memory.warmIdle.client.desktopTotalRssMb),
        ),
        desktopTotalPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.warm.memory.warmIdle.client.desktopTotalPhysFootprintMb),
        ),
        serverRssMb: summarizeSamples(samples.map((s) => s.warm.memory.warmIdle.backend.serverRssMb)),
        serverPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.warm.memory.warmIdle.backend.serverPhysFootprintMb),
        ),
        runnerRssMb: summarizeSamples(samples.map((s) => s.warm.memory.warmIdle.backend.runnerRssMb)),
        runnerPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.warm.memory.warmIdle.backend.runnerPhysFootprintMb),
        ),
      },
      activeWorkspaceMemory: {
        uiMainPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.warm.memory.activeWorkspace.client.uiMainPhysFootprintMb),
        ),
        uiRendererPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.warm.memory.activeWorkspace.client.uiRendererPhysFootprintMb),
        ),
        uiRssMb: summarizeSamples(samples.map((s) => s.warm.memory.activeWorkspace.client.uiRssMb)),
        uiPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.warm.memory.activeWorkspace.client.uiPhysFootprintMb),
        ),
        gpuRssMb: summarizeSamples(samples.map((s) => s.warm.memory.activeWorkspace.client.gpuRssMb)),
        gpuPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.warm.memory.activeWorkspace.client.gpuPhysFootprintMb),
        ),
        desktopTotalRssMb: summarizeSamples(
          samples.map((s) => s.warm.memory.activeWorkspace.client.desktopTotalRssMb),
        ),
        desktopTotalPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.warm.memory.activeWorkspace.client.desktopTotalPhysFootprintMb),
        ),
        serverRssMb: summarizeSamples(
          samples.map((s) => s.warm.memory.activeWorkspace.backend.serverRssMb),
        ),
        serverPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.warm.memory.activeWorkspace.backend.serverPhysFootprintMb),
        ),
        runnerRssMb: summarizeSamples(
          samples.map((s) => s.warm.memory.activeWorkspace.backend.runnerRssMb),
        ),
        runnerPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.warm.memory.activeWorkspace.backend.runnerPhysFootprintMb),
        ),
      },
      hideDwell: {
        actualDwellMs: summarizeSamples(samples.map((s) => s.warm.memory.hideDwell.actualDwellMs)),
        deltaClientRssMb: summarizeSamples(
          samples.map((s) => s.warm.memory.hideDwell.deltaClientRssMb),
        ),
        deltaClientPhysFootprintMb: summarizeSamples(
          samples.map((s) => s.warm.memory.hideDwell.deltaClientPhysFootprintMb),
        ),
      },
    };

    const report = {
      schemaVersion: "desk-p0-electron/1",
      capturedAt: new Date().toISOString(),
      platform: process.platform,
      arch: process.arch,
      electronBinary,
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
      samples,
    };

    mkdirSync(dirname(outFile), { recursive: true });
    writeFileSync(outFile, `${JSON.stringify(sanitizeHomePaths(report), null, 2)}\n`);
    process.stdout.write(`Wrote P0 Electron benchmark to ${outFile}\n`);
  } finally {
    await fx.cleanup();
  }
}

await main();
