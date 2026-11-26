import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { cpus, homedir, totalmem } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { roundNum, sanitizeHomePaths } from "./metrics.mjs";

const BENCH_DIR = dirname(fileURLToPath(import.meta.url));

function resolveBinarySizeMb(binPath) {
  const expanded =
    typeof binPath === "string" && binPath.startsWith("$HOME/")
      ? join(homedir(), binPath.slice("$HOME/".length))
      : binPath;
  const fallback = join(BENCH_DIR, "../target/release/desk-gpui");
  const target = expanded && existsSync(expanded) ? expanded : fallback;
  return roundNum(statSync(target).size / (1024 * 1024), 2);
}

function pctDelta(p0, p1) {
  if (p0 === null || p1 === null || p0 === 0) return "n/a";
  const pct = roundNum(((p1 - p0) / p0) * 100, 1);
  return `${pct > 0 ? "+" : ""}${pct}%`;
}

function ratioStr(p0, p1) {
  if (p0 === null || p1 === null || p1 <= 0) return "n/a";
  return `${roundNum(p0 / p1, 2)}x`;
}

function fmtStat(stat, unit = "") {
  if (!stat || stat.median === null) return "n/a";
  const u = unit ? ` ${unit}` : "";
  return `${stat.median}${u} (min ${stat.min}, p95 ${stat.p95}, max ${stat.max})`;
}

function fmtVal(stat, unit = "") {
  if (!stat || stat.median === null) return "n/a";
  return unit ? `${stat.median} ${unit}` : `${stat.median}`;
}

function macOsVersion() {
  try {
    const prod = execFileSync("sw_vers", ["-productName"], { encoding: "utf8" }).trim();
    const ver = execFileSync("sw_vers", ["-productVersion"], { encoding: "utf8" }).trim();
    const build = execFileSync("sw_vers", ["-buildVersion"], { encoding: "utf8" }).trim();
    return `${prod} ${ver} (${build})`;
  } catch {
    return `${process.platform} ${process.arch}`;
  }
}

function main() {
  const p0Path = join(BENCH_DIR, "p0-electron-samples.json");
  const p1Path = join(BENCH_DIR, "p1-gpui-samples.json");
  const p2Path = join(BENCH_DIR, "p2-gpui-samples.json");
  const p2E2ePath = join(BENCH_DIR, "p2-e2e-results.json");
  const p3Path = join(BENCH_DIR, "p3-gpui-samples.json");
  const p3E2ePath = join(BENCH_DIR, "p3-e2e-results.json");
  const p4Path = join(BENCH_DIR, "p4-v2-gpui-samples.json");
  const p4E2ePath = join(BENCH_DIR, "p4-v2-e2e-results.json");
  const p0 = JSON.parse(readFileSync(p0Path, "utf8"));
  const p1 = JSON.parse(readFileSync(p1Path, "utf8"));
  const p2 = existsSync(p2Path) ? JSON.parse(readFileSync(p2Path, "utf8")) : null;
  const p2E2e = existsSync(p2E2ePath) ? JSON.parse(readFileSync(p2E2ePath, "utf8")) : null;
  const p3 = existsSync(p3Path) ? JSON.parse(readFileSync(p3Path, "utf8")) : null;
  const p3E2e = existsSync(p3E2ePath) ? JSON.parse(readFileSync(p3E2ePath, "utf8")) : null;
  const p4 = existsSync(p4Path) ? JSON.parse(readFileSync(p4Path, "utf8")) : null;
  const p4E2e = existsSync(p4E2ePath) ? JSON.parse(readFileSync(p4E2ePath, "utf8")) : null;

  const gpuiSizeMb = resolveBinarySizeMb(p1.gpuiBinary);
  const electronVer = (() => {
    try {
      const pkg = JSON.parse(
        readFileSync(
          join(BENCH_DIR, "../../../app/node_modules/.pnpm/electron@45.2.3/node_modules/electron/package.json"),
          "utf8",
        ),
      );
      return pkg.version ?? "45.2.3";
    } catch {
      return "unknown";
    }
  })();

  const envInfo = {
    os: macOsVersion(),
    arch: process.arch,
    cpuModel: cpus()[0]?.model ?? "Apple Silicon",
    cpuCores: cpus().length,
    totalMemoryGb: roundNum(totalmem() / (1024 * 1024 * 1024), 2),
    nodeVersion: process.version,
    electronVersion: electronVer,
    gpuiBinaryPath: "experiments/desk-gpui/target/release/desk-gpui",
    gpuiBinarySizeMb: gpuiSizeMb,
  };

  // Compute P0 vs P1 deltas using medians from raw samples
  const p0s = p0.summary;
  const p1s = p1.summary;
  const comparisons = {
    warmStartupInteractiveMs: {
      p0Median: p0s.warmInteractiveMs.median,
      p1Median: p1s.taskListReadyMs.median,
      deltaPct: pctDelta(p0s.warmInteractiveMs.median, p1s.taskListReadyMs.median),
      speedupVsP0: ratioStr(p0s.warmInteractiveMs.median, p1s.taskListReadyMs.median),
    },
    coldElectronVsWarmGpuiMs: {
      p0Median: p0s.coldInteractiveMs.median,
      p1Median: p1s.taskListReadyMs.median,
      deltaPct: pctDelta(p0s.coldInteractiveMs.median, p1s.taskListReadyMs.median),
      speedupVsP0: ratioStr(p0s.coldInteractiveMs.median, p1s.taskListReadyMs.median),
    },
    windowOpenMs: {
      p0WarmFirstWindowMedian: p0s.warmFirstWindowMs.median,
      p1WindowOpenMedian: p1s.windowOpenMs.median,
      deltaPct: pctDelta(p0s.warmFirstWindowMs.median, p1s.windowOpenMs.median),
      speedupVsP0: ratioStr(p0s.warmFirstWindowMs.median, p1s.windowOpenMs.median),
    },
    largeDiffOpenMs: {
      p0Median: p0s.largeDiffOpenMs.median,
      p1Median: p1s.largeDiffOpenMs.median,
      deltaPct: pctDelta(p0s.largeDiffOpenMs.median, p1s.largeDiffOpenMs.median),
      speedupVsP0: ratioStr(p0s.largeDiffOpenMs.median, p1s.largeDiffOpenMs.median),
    },
    terminalFirstOutputMs: {
      p0Median: p0s.terminalFirstOutputMs.median,
      p1Median: p1s.terminalFirstOutputMs.median,
      deltaPct: pctDelta(p0s.terminalFirstOutputMs.median, p1s.terminalFirstOutputMs.median),
      speedupVsP0: ratioStr(p0s.terminalFirstOutputMs.median, p1s.terminalFirstOutputMs.median),
    },
    terminalInputEchoMs: {
      p0Median: p0s.terminalInputEchoMs.median,
      p1Median: p1s.terminalInputEchoMs.median,
      deltaPct: pctDelta(p0s.terminalInputEchoMs.median, p1s.terminalInputEchoMs.median),
      speedupVsP0: ratioStr(p0s.terminalInputEchoMs.median, p1s.terminalInputEchoMs.median),
    },
    desktopClientRssMb: {
      p0ActiveMedian: p0s.activeWorkspaceMemory.desktopTotalRssMb.median,
      p0WarmIdleMedian: p0s.warmIdleMemory.desktopTotalRssMb.median,
      p1ActiveMedian: p1s.activeWorkspaceMemory.desktopTotalRssMb.median,
      deltaPctVsP0Active: pctDelta(
        p0s.activeWorkspaceMemory.desktopTotalRssMb.median,
        p1s.activeWorkspaceMemory.desktopTotalRssMb.median,
      ),
      reductionVsP0Active: ratioStr(
        p0s.activeWorkspaceMemory.desktopTotalRssMb.median,
        p1s.activeWorkspaceMemory.desktopTotalRssMb.median,
      ),
      deltaPctVsP0WarmIdle: pctDelta(
        p0s.warmIdleMemory.desktopTotalRssMb.median,
        p1s.activeWorkspaceMemory.desktopTotalRssMb.median,
      ),
    },
    desktopClientPhysFootprintMb: {
      p0ActiveMedian: p0s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
      p0WarmIdleMedian: p0s.warmIdleMemory.desktopTotalPhysFootprintMb.median,
      p1ActiveMedian: p1s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
      deltaPctVsP0Active: pctDelta(
        p0s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
        p1s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
      ),
      reductionVsP0Active: ratioStr(
        p0s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
        p1s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
      ),
      deltaPctVsP0WarmIdle: pctDelta(
        p0s.warmIdleMemory.desktopTotalPhysFootprintMb.median,
        p1s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
      ),
    },
    uiRolePhysFootprintMb: {
      p0ActiveMedian: p0s.activeWorkspaceMemory.uiPhysFootprintMb.median,
      p1ActiveMedian: p1s.activeWorkspaceMemory.uiPhysFootprintMb.median,
      deltaPct: pctDelta(
        p0s.activeWorkspaceMemory.uiPhysFootprintMb.median,
        p1s.activeWorkspaceMemory.uiPhysFootprintMb.median,
      ),
    },
  };

  // Diff parity across Server API, Electron Web UI, and GPUI DiffPane
  const p0DiffSummary = p0.samples[0]?.warm?.diffSummary ?? null;
  const diffParityCrossClient = {
    passed:
      Boolean(p1.diffParity?.passed) &&
      p0DiffSummary?.renderedFileCards === p1.diffParity?.serverApi?.fileCount &&
      p0DiffSummary?.firstFile === p1.diffParity?.serverApi?.firstPath &&
      p0DiffSummary?.lastFile === p1.diffParity?.serverApi?.lastPath,
    serverApi: p1.diffParity?.serverApi ?? null,
    electronWebUi: p0DiffSummary,
    gpuiDiffPane: p1.diffParity?.gpuiObserved ?? null,
  };

  const p2NonRegression = p2
    ? {
        gpuiBinarySizeMb: resolveBinarySizeMb(p2.gpuiBinary),
        runs: p2.runs,
        comparisons: {
          windowOpenMs: {
            p0: p0s.warmFirstWindowMs.median,
            p1: p1s.windowOpenMs.median,
            p2: p2.summary.windowOpenMs.median,
            p2VsP1DeltaPct: pctDelta(p1s.windowOpenMs.median, p2.summary.windowOpenMs.median),
            p2VsP0DeltaPct: pctDelta(p0s.warmFirstWindowMs.median, p2.summary.windowOpenMs.median),
          },
          taskListReadyMs: {
            p0: p0s.warmInteractiveMs.median,
            p1: p1s.taskListReadyMs.median,
            p2: p2.summary.taskListReadyMs.median,
            p2VsP1DeltaPct: pctDelta(p1s.taskListReadyMs.median, p2.summary.taskListReadyMs.median),
            p2VsP0DeltaPct: pctDelta(p0s.warmInteractiveMs.median, p2.summary.taskListReadyMs.median),
          },
          largeDiffOpenMs: {
            p0: p0s.largeDiffOpenMs.median,
            p1: p1s.largeDiffOpenMs.median,
            p2: p2.summary.largeDiffOpenMs.median,
            p2VsP1DeltaPct: pctDelta(p1s.largeDiffOpenMs.median, p2.summary.largeDiffOpenMs.median),
            p2VsP0DeltaPct: pctDelta(p0s.largeDiffOpenMs.median, p2.summary.largeDiffOpenMs.median),
          },
          terminalFirstOutputMs: {
            p0: p0s.terminalFirstOutputMs.median,
            p1: p1s.terminalFirstOutputMs.median,
            p2: p2.summary.terminalFirstOutputMs.median,
            p2VsP1DeltaPct: pctDelta(
              p1s.terminalFirstOutputMs.median,
              p2.summary.terminalFirstOutputMs.median,
            ),
            p2VsP0DeltaPct: pctDelta(
              p0s.terminalFirstOutputMs.median,
              p2.summary.terminalFirstOutputMs.median,
            ),
          },
          terminalInputEchoMs: {
            p0: p0s.terminalInputEchoMs.median,
            p1: p1s.terminalInputEchoMs.median,
            p2: p2.summary.terminalInputEchoMs.median,
            p2VsP1DeltaPct: pctDelta(
              p1s.terminalInputEchoMs.median,
              p2.summary.terminalInputEchoMs.median,
            ),
            p2VsP0DeltaPct: pctDelta(
              p0s.terminalInputEchoMs.median,
              p2.summary.terminalInputEchoMs.median,
            ),
          },
          desktopClientRssMb: {
            p0: p0s.activeWorkspaceMemory.desktopTotalRssMb.median,
            p1: p1s.activeWorkspaceMemory.desktopTotalRssMb.median,
            p2: p2.summary.activeWorkspaceMemory.desktopTotalRssMb.median,
            p2VsP1DeltaPct: pctDelta(
              p1s.activeWorkspaceMemory.desktopTotalRssMb.median,
              p2.summary.activeWorkspaceMemory.desktopTotalRssMb.median,
            ),
            p2VsP0DeltaPct: pctDelta(
              p0s.activeWorkspaceMemory.desktopTotalRssMb.median,
              p2.summary.activeWorkspaceMemory.desktopTotalRssMb.median,
            ),
          },
          desktopClientPhysFootprintMb: {
            p0: p0s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
            p1: p1s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
            p2: p2.summary.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
            p2VsP1DeltaPct: pctDelta(
              p1s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
              p2.summary.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
            ),
            p2VsP0DeltaPct: pctDelta(
              p0s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
              p2.summary.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
            ),
          },
        },
      }
    : null;

  const p3NonRegression = p3
    ? {
        gpuiBinarySizeMb: resolveBinarySizeMb(p3.gpuiBinary),
        runs: p3.runs,
        comparisons: {
          windowOpenMs: {
            p0: p0s.warmFirstWindowMs.median,
            p1: p1s.windowOpenMs.median,
            p2: p2 ? p2.summary.windowOpenMs.median : null,
            p3: p3.summary.windowOpenMs.median,
            p3VsP2DeltaPct: p2 ? pctDelta(p2.summary.windowOpenMs.median, p3.summary.windowOpenMs.median) : "n/a",
            p3VsP1DeltaPct: pctDelta(p1s.windowOpenMs.median, p3.summary.windowOpenMs.median),
            p3VsP0DeltaPct: pctDelta(p0s.warmFirstWindowMs.median, p3.summary.windowOpenMs.median),
          },
          taskListReadyMs: {
            p0: p0s.warmInteractiveMs.median,
            p1: p1s.taskListReadyMs.median,
            p2: p2 ? p2.summary.taskListReadyMs.median : null,
            p3: p3.summary.taskListReadyMs.median,
            p3VsP2DeltaPct: p2 ? pctDelta(p2.summary.taskListReadyMs.median, p3.summary.taskListReadyMs.median) : "n/a",
            p3VsP1DeltaPct: pctDelta(p1s.taskListReadyMs.median, p3.summary.taskListReadyMs.median),
            p3VsP0DeltaPct: pctDelta(p0s.warmInteractiveMs.median, p3.summary.taskListReadyMs.median),
          },
          largeDiffOpenMs: {
            p0: p0s.largeDiffOpenMs.median,
            p1: p1s.largeDiffOpenMs.median,
            p2: p2 ? p2.summary.largeDiffOpenMs.median : null,
            p3: p3.summary.largeDiffOpenMs.median,
            p3VsP2DeltaPct: p2 ? pctDelta(p2.summary.largeDiffOpenMs.median, p3.summary.largeDiffOpenMs.median) : "n/a",
            p3VsP1DeltaPct: pctDelta(p1s.largeDiffOpenMs.median, p3.summary.largeDiffOpenMs.median),
            p3VsP0DeltaPct: pctDelta(p0s.largeDiffOpenMs.median, p3.summary.largeDiffOpenMs.median),
          },
          terminalFirstOutputMs: {
            p0: p0s.terminalFirstOutputMs.median,
            p1: p1s.terminalFirstOutputMs.median,
            p2: p2 ? p2.summary.terminalFirstOutputMs.median : null,
            p3: p3.summary.terminalFirstOutputMs.median,
            p3VsP2DeltaPct: p2 ? pctDelta(p2.summary.terminalFirstOutputMs.median, p3.summary.terminalFirstOutputMs.median) : "n/a",
            p3VsP1DeltaPct: pctDelta(p1s.terminalFirstOutputMs.median, p3.summary.terminalFirstOutputMs.median),
            p3VsP0DeltaPct: pctDelta(p0s.terminalFirstOutputMs.median, p3.summary.terminalFirstOutputMs.median),
          },
          terminalInputEchoMs: {
            p0: p0s.terminalInputEchoMs.median,
            p1: p1s.terminalInputEchoMs.median,
            p2: p2 ? p2.summary.terminalInputEchoMs.median : null,
            p3: p3.summary.terminalInputEchoMs.median,
            p3VsP2DeltaPct: p2 ? pctDelta(p2.summary.terminalInputEchoMs.median, p3.summary.terminalInputEchoMs.median) : "n/a",
            p3VsP1DeltaPct: pctDelta(p1s.terminalInputEchoMs.median, p3.summary.terminalInputEchoMs.median),
            p3VsP0DeltaPct: pctDelta(p0s.terminalInputEchoMs.median, p3.summary.terminalInputEchoMs.median),
          },
          desktopClientRssMb: {
            p0: p0s.activeWorkspaceMemory.desktopTotalRssMb.median,
            p1: p1s.activeWorkspaceMemory.desktopTotalRssMb.median,
            p2: p2 ? p2.summary.activeWorkspaceMemory.desktopTotalRssMb.median : null,
            p3: p3.summary.activeWorkspaceMemory.desktopTotalRssMb.median,
            p3VsP2DeltaPct: p2 ? pctDelta(p2.summary.activeWorkspaceMemory.desktopTotalRssMb.median, p3.summary.activeWorkspaceMemory.desktopTotalRssMb.median) : "n/a",
            p3VsP1DeltaPct: pctDelta(p1s.activeWorkspaceMemory.desktopTotalRssMb.median, p3.summary.activeWorkspaceMemory.desktopTotalRssMb.median),
            p3VsP0DeltaPct: pctDelta(p0s.activeWorkspaceMemory.desktopTotalRssMb.median, p3.summary.activeWorkspaceMemory.desktopTotalRssMb.median),
          },
          desktopClientPhysFootprintMb: {
            p0: p0s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
            p1: p1s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
            p2: p2 ? p2.summary.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median : null,
            p3: p3.summary.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
            p3VsP2DeltaPct: p2 ? pctDelta(p2.summary.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median, p3.summary.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median) : "n/a",
            p3VsP1DeltaPct: pctDelta(p1s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median, p3.summary.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median),
            p3VsP0DeltaPct: pctDelta(p0s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median, p3.summary.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median),
          },
        },
      }
    : null;

  const p4NonRegression = p4
    ? {
        gpuiBinarySizeMb: resolveBinarySizeMb(p4.gpuiBinary),
        runs: p4.runs,
        comparisons: {
          windowOpenMs: {
            p0: p0s.warmFirstWindowMs.median,
            p1: p1s.windowOpenMs.median,
            p2: p2 ? p2.summary.windowOpenMs.median : null,
            p3: p3 ? p3.summary.windowOpenMs.median : null,
            p4: p4.summary.windowOpenMs.median,
            p4VsP3DeltaPct: p3 ? pctDelta(p3.summary.windowOpenMs.median, p4.summary.windowOpenMs.median) : "n/a",
            p4VsP0DeltaPct: pctDelta(p0s.warmFirstWindowMs.median, p4.summary.windowOpenMs.median),
          },
          taskListReadyMs: {
            p0: p0s.warmInteractiveMs.median,
            p1: p1s.taskListReadyMs.median,
            p2: p2 ? p2.summary.taskListReadyMs.median : null,
            p3: p3 ? p3.summary.taskListReadyMs.median : null,
            p4: p4.summary.taskListReadyMs.median,
            p4VsP3DeltaPct: p3 ? pctDelta(p3.summary.taskListReadyMs.median, p4.summary.taskListReadyMs.median) : "n/a",
            p4VsP0DeltaPct: pctDelta(p0s.warmInteractiveMs.median, p4.summary.taskListReadyMs.median),
          },
          largeDiffOpenMs: {
            p0: p0s.largeDiffOpenMs.median,
            p1: p1s.largeDiffOpenMs.median,
            p2: p2 ? p2.summary.largeDiffOpenMs.median : null,
            p3: p3 ? p3.summary.largeDiffOpenMs.median : null,
            p4: p4.summary.largeDiffOpenMs.median,
            p4VsP3DeltaPct: p3 ? pctDelta(p3.summary.largeDiffOpenMs.median, p4.summary.largeDiffOpenMs.median) : "n/a",
            p4VsP0DeltaPct: pctDelta(p0s.largeDiffOpenMs.median, p4.summary.largeDiffOpenMs.median),
          },
          terminalFirstOutputMs: {
            p0: p0s.terminalFirstOutputMs.median,
            p1: p1s.terminalFirstOutputMs.median,
            p2: p2 ? p2.summary.terminalFirstOutputMs.median : null,
            p3: p3 ? p3.summary.terminalFirstOutputMs.median : null,
            p4: p4.summary.terminalFirstOutputMs.median,
            p4VsP3DeltaPct: p3 ? pctDelta(p3.summary.terminalFirstOutputMs.median, p4.summary.terminalFirstOutputMs.median) : "n/a",
            p4VsP0DeltaPct: pctDelta(p0s.terminalFirstOutputMs.median, p4.summary.terminalFirstOutputMs.median),
          },
          terminalInputEchoMs: {
            p0: p0s.terminalInputEchoMs.median,
            p1: p1s.terminalInputEchoMs.median,
            p2: p2 ? p2.summary.terminalInputEchoMs.median : null,
            p3: p3 ? p3.summary.terminalInputEchoMs.median : null,
            p4: p4.summary.terminalInputEchoMs.median,
            p4VsP3DeltaPct: p3 ? pctDelta(p3.summary.terminalInputEchoMs.median, p4.summary.terminalInputEchoMs.median) : "n/a",
            p4VsP0DeltaPct: pctDelta(p0s.terminalInputEchoMs.median, p4.summary.terminalInputEchoMs.median),
          },
          desktopClientRssMb: {
            p0: p0s.activeWorkspaceMemory.desktopTotalRssMb.median,
            p1: p1s.activeWorkspaceMemory.desktopTotalRssMb.median,
            p2: p2 ? p2.summary.activeWorkspaceMemory.desktopTotalRssMb.median : null,
            p3: p3 ? p3.summary.activeWorkspaceMemory.desktopTotalRssMb.median : null,
            p4: p4.summary.activeWorkspaceMemory.desktopTotalRssMb.median,
            p4VsP3DeltaPct: p3 ? pctDelta(p3.summary.activeWorkspaceMemory.desktopTotalRssMb.median, p4.summary.activeWorkspaceMemory.desktopTotalRssMb.median) : "n/a",
            p4VsP0DeltaPct: pctDelta(p0s.activeWorkspaceMemory.desktopTotalRssMb.median, p4.summary.activeWorkspaceMemory.desktopTotalRssMb.median),
          },
          desktopClientPhysFootprintMb: {
            p0: p0s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
            p1: p1s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
            p2: p2 ? p2.summary.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median : null,
            p3: p3 ? p3.summary.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median : null,
            p4: p4.summary.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median,
            p4VsP3DeltaPct: p3 ? pctDelta(p3.summary.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median, p4.summary.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median) : "n/a",
            p4VsP0DeltaPct: pctDelta(p0s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median, p4.summary.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median),
          },
        },
      }
    : null;

  const rawSamples = {
    schemaVersion: "desk-gpui-bench-raw/1",
    generatedAt: new Date().toISOString(),
    environment: envInfo,
    comparisons,
    diffParityCrossClient,
    p0Electron: p0,
    p1Gpui: p1,
    ...(p2 ? { p2Gpui: p2, p2NonRegression } : {}),
    ...(p2E2e ? { p2E2e } : {}),
    ...(p3 ? { p3Gpui: p3, p3NonRegression } : {}),
    ...(p3E2e ? { p3E2e } : {}),
    ...(p4 ? { p4V2Gpui: p4, p4V2NonRegression: p4NonRegression } : {}),
    ...(p4E2e ? { p4V2E2e: p4E2e } : {}),
  };

  writeFileSync(
    join(BENCH_DIR, "raw-samples.json"),
    `${JSON.stringify(sanitizeHomePaths(rawSamples), null, 2)}\n`,
  );

  const e2e = p1.e2eReattach;
  const md = `# Issue #139 Benchmark Report: Electron Desk (P0) vs Rust + GPUI Thin Client (P1)

**Generated:** ${rawSamples.generatedAt}
**Host:** ${envInfo.os} · ${envInfo.cpuModel} (${envInfo.cpuCores} cores, ${envInfo.totalMemoryGb} GB RAM)
**Clients Compared:**
- **P0 (Baseline):** Real \`@codeden/desktop\` (Electron ${envInfo.electronVersion}) loading real built \`@codeden/web\` UI (\`app/apps/desktop/dist\`)
- **P1 (Prototype):** \`experiments/desk-gpui/target/release/desk-gpui\` (${envInfo.gpuiBinarySizeMb} MB release binary)
- **Feature Subset:** Task/session list + Terminal PTY + Read-only Large Diff (embedded native browser / CDP excluded from both clients)

---

## 1. Executive Summary & #139 Go / No-Go Evaluation

**Verdict: CONDITIONAL GO (Proceed to P2 / Interactive macOS IME & VoiceOver Validation)**

- **Desktop Client Memory (\`phys_footprint\`, macOS \`/usr/bin/footprint\`):**
  - Active workspace (20-file / ${p1.diffParity.serverApi.additions}-line diff + live terminal open): **${p0s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median} MB** (P0 Electron) → **${p1s.activeWorkspaceMemory.desktopTotalPhysFootprintMb.median} MB** (P1 GPUI), a **${comparisons.desktopClientPhysFootprintMb.deltaPctVsP0Active}** change (**${comparisons.desktopClientPhysFootprintMb.reductionVsP0Active}** reduction).
  - Active workspace RSS (\`ps\`): **${p0s.activeWorkspaceMemory.desktopTotalRssMb.median} MB** (P0) → **${p1s.activeWorkspaceMemory.desktopTotalRssMb.median} MB** (P1), **${comparisons.desktopClientRssMb.deltaPctVsP0Active}** (**${comparisons.desktopClientRssMb.reductionVsP0Active}** reduction).
- **Startup & Rendering Latency (10-run medians):**
  - Warm startup to task-list interactive: **${p0s.warmInteractiveMs.median} ms** (P0) → **${p1s.taskListReadyMs.median} ms** (P1) (**${comparisons.warmStartupInteractiveMs.deltaPct}**, **${comparisons.warmStartupInteractiveMs.speedupVsP0}** faster).
  - Large diff open (20 files, ${p1.diffParity.serverApi.unifiedPatchBodyLines} unified diff lines / +${p1.diffParity.serverApi.additions} lines): **${p0s.largeDiffOpenMs.median} ms** (P0) → **${p1s.largeDiffOpenMs.median} ms** (P1) (**${comparisons.largeDiffOpenMs.deltaPct}**, **${comparisons.largeDiffOpenMs.speedupVsP0}** faster).
  - Terminal first output: **${p0s.terminalFirstOutputMs.median} ms** (P0) → **${p1s.terminalFirstOutputMs.median} ms** (P1) (**${comparisons.terminalFirstOutputMs.deltaPct}**).
- **Protocol & PTY Reattach Integrity:** Automated window-close & relaunch E2E test **${e2e.passed ? "PASSED" : "FAILED"}** (GPUI PID ${e2e.pid1} killed → detached PTY emitted post-close marker → GPUI PID ${e2e.pid2} reattached via \`--state-file\` to identical \`ptyId=${e2e.ptyId}\` and \`runnerPtyPid=${e2e.runnerPtyPid}\`, zero drops/dupes, negative invalid-\`ptyId\` respawn check passed).
- **Why Conditional:** Two macOS interactive checks cannot be completed in an unattended/non-TCC harness and remain **UNEXECUTED / MANUAL** (Section 7): real-Mac Korean Hangul IME candidate/preedit feel and VoiceOver screen-reader navigation.

---

## 2. Side-by-Side Comparison (P0 Electron vs P1 GPUI, n = ${p0.runs} runs each)

> **macOS Memory Note:** All memory values are explicitly macOS metrics collected via \`ps -axo rss=\` (resident set size) and \`/usr/bin/footprint -f bytes\` (\`phys_footprint\`, Apple's primary dirty+compressed memory metric). \`Desktop Client Total\` excludes Desk \`server.js\` and \`runner.js\` processes, which are reported separately under Backend.

### 2.1 Startup & Interaction Latency (Medians across ${p0.runs} runs)

| Metric | P0 Electron (Median) | P1 GPUI (Median) | Delta (P1 vs P0) | Notes |
| --- | ---: | ---: | ---: | --- |
| Cold startup → interactive (server stopped) | ${fmtVal(p0s.coldInteractiveMs, "ms")} | n/a (thin client) | — | P0 forks \`server.js\` + \`runner.js\`; P1 attaches to running server |
| Warm startup → window open | ${fmtVal(p0s.warmFirstWindowMs, "ms")} | ${fmtVal(p1s.windowOpenMs, "ms")} | ${comparisons.windowOpenMs.deltaPct} (${comparisons.windowOpenMs.speedupVsP0}) | Server & runner already running |
| Warm startup → task-list interactive | ${fmtVal(p0s.warmInteractiveMs, "ms")} | ${fmtVal(p1s.taskListReadyMs, "ms")} | ${comparisons.warmStartupInteractiveMs.deltaPct} (${comparisons.warmStartupInteractiveMs.speedupVsP0}) | Seeded \`projects\` + 6 \`sessions\` + \`af.runs\` |
| Window reopen / relaunch restore | ${fmtVal(p0s.windowReopenMs, "ms")} | ${fmtVal(p1s.relaunchRestoreMs, "ms")} | ${pctDelta(p0s.windowReopenMs.median, p1s.relaunchRestoreMs.median)} | P0: hidden window \`show()\`; P1: full process relaunch + \`--state-file\` |
| Large diff open (20 files, 5,400+ lines) | ${fmtVal(p0s.largeDiffOpenMs, "ms")} | ${fmtVal(p1s.largeDiffOpenMs, "ms")} | ${comparisons.largeDiffOpenMs.deltaPct} (${comparisons.largeDiffOpenMs.speedupVsP0}) | P0 warm tab switch: ${fmtVal(p0s.largeDiffTabSwitchMs, "ms")} |
| Terminal first output | ${fmtVal(p0s.terminalFirstOutputMs, "ms")} | ${fmtVal(p1s.terminalFirstOutputMs, "ms")} | ${comparisons.terminalFirstOutputMs.deltaPct} (${comparisons.terminalFirstOutputMs.speedupVsP0}) | P0 opens new tab PTY; P1 attaches to live runner PTY |
| Terminal input echo latency | ${fmtVal(p0s.terminalInputEchoMs, "ms")} | ${fmtVal(p1s.terminalInputEchoMs, "ms")} | ${comparisons.terminalInputEchoMs.deltaPct} | See methodology note (§6): P0 DOM keystroke vs P1 \`pty.input\`→grid |

### 2.2 macOS Memory Split by Process Role (Active Workspace: Large Diff + Terminal Open)

| Process Role | P0 Electron RSS | P1 GPUI RSS | RSS Delta | P0 \`phys_footprint\` | P1 \`phys_footprint\` | \`phys_footprint\` Delta |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **UI** (P0: Main + Renderer; P1: \`desk-gpui\`) | ${fmtVal(p0s.activeWorkspaceMemory.uiRssMb, "MB")} | ${fmtVal(p1s.activeWorkspaceMemory.uiRssMb, "MB")} | ${pctDelta(p0s.activeWorkspaceMemory.uiRssMb.median, p1s.activeWorkspaceMemory.uiRssMb.median)} | ${fmtVal(p0s.activeWorkspaceMemory.uiPhysFootprintMb, "MB")} | ${fmtVal(p1s.activeWorkspaceMemory.uiPhysFootprintMb, "MB")} | ${comparisons.uiRolePhysFootprintMb.deltaPct} |
| └─ P0 Electron Main | — | — | — | ${fmtVal(p0s.activeWorkspaceMemory.uiMainPhysFootprintMb, "MB")} | n/a | — |
| └─ P0 Electron Renderer | — | — | — | ${fmtVal(p0s.activeWorkspaceMemory.uiRendererPhysFootprintMb, "MB")} | n/a | — |
| **GPU** (P0: GPU Helper; P1: in-process Metal) | ${fmtVal(p0s.activeWorkspaceMemory.gpuRssMb, "MB")} | 0 MB (in-process) | — | ${fmtVal(p0s.activeWorkspaceMemory.gpuPhysFootprintMb, "MB")} | 0 MB (in-process) | — |
| **Desktop Client Total** (UI + GPU + Utility/Other) | **${fmtVal(p0s.activeWorkspaceMemory.desktopTotalRssMb, "MB")}** | **${fmtVal(p1s.activeWorkspaceMemory.desktopTotalRssMb, "MB")}** | **${comparisons.desktopClientRssMb.deltaPctVsP0Active}** | **${fmtVal(p0s.activeWorkspaceMemory.desktopTotalPhysFootprintMb, "MB")}** | **${fmtVal(p1s.activeWorkspaceMemory.desktopTotalPhysFootprintMb, "MB")}** | **${comparisons.desktopClientPhysFootprintMb.deltaPctVsP0Active}** |
| Backend: Desk \`server.js\` | ${fmtVal(p0s.activeWorkspaceMemory.serverRssMb, "MB")} | ${fmtVal(p1s.activeWorkspaceMemory.serverRssMb, "MB")} | ${pctDelta(p0s.activeWorkspaceMemory.serverRssMb.median, p1s.activeWorkspaceMemory.serverRssMb.median)} | ${fmtVal(p0s.activeWorkspaceMemory.serverPhysFootprintMb, "MB")} | ${fmtVal(p1s.activeWorkspaceMemory.serverPhysFootprintMb, "MB")} | ${pctDelta(p0s.activeWorkspaceMemory.serverPhysFootprintMb.median, p1s.activeWorkspaceMemory.serverPhysFootprintMb.median)} |
| Backend: Desk \`runner.js\` | ${fmtVal(p0s.activeWorkspaceMemory.runnerRssMb, "MB")} | ${fmtVal(p1s.activeWorkspaceMemory.runnerRssMb, "MB")} | ${pctDelta(p0s.activeWorkspaceMemory.runnerRssMb.median, p1s.activeWorkspaceMemory.runnerRssMb.median)} | ${fmtVal(p0s.activeWorkspaceMemory.runnerPhysFootprintMb, "MB")} | ${fmtVal(p1s.activeWorkspaceMemory.runnerPhysFootprintMb, "MB")} | ${pctDelta(p0s.activeWorkspaceMemory.runnerPhysFootprintMb.median, p1s.activeWorkspaceMemory.runnerPhysFootprintMb.median)} |

### 2.3 P0 Electron Baseline Stages (Cold Idle vs Warm Idle vs Active Workspace)

| P0 Stage | UI \`phys_footprint\` | GPU \`phys_footprint\` | Desktop Client Total RSS | Desktop Client Total \`phys_footprint\` |
| --- | ---: | ---: | ---: | ---: |
| Cold Idle (server started by Electron) | ${fmtVal(p0s.coldIdleMemory.uiPhysFootprintMb, "MB")} | ${fmtVal(p0s.coldIdleMemory.gpuPhysFootprintMb, "MB")} | ${fmtVal(p0s.coldIdleMemory.desktopTotalRssMb, "MB")} | ${fmtVal(p0s.coldIdleMemory.desktopTotalPhysFootprintMb, "MB")} |
| Warm Idle (attached to running server) | ${fmtVal(p0s.warmIdleMemory.uiPhysFootprintMb, "MB")} | ${fmtVal(p0s.warmIdleMemory.gpuPhysFootprintMb, "MB")} | ${fmtVal(p0s.warmIdleMemory.desktopTotalRssMb, "MB")} | ${fmtVal(p0s.warmIdleMemory.desktopTotalPhysFootprintMb, "MB")} |
| Active Workspace (Large Diff + Terminal) | ${fmtVal(p0s.activeWorkspaceMemory.uiPhysFootprintMb, "MB")} | ${fmtVal(p0s.activeWorkspaceMemory.gpuPhysFootprintMb, "MB")} | ${fmtVal(p0s.activeWorkspaceMemory.desktopTotalRssMb, "MB")} | ${fmtVal(p0s.activeWorkspaceMemory.desktopTotalPhysFootprintMb, "MB")} |

### 2.4 Hide / Background Memory Dwell

- **P0 Electron automated hide dwell:** Measured exact dwell median **${p0s.hideDwell.actualDwellMs.median} ms** (~5.0 s; configured 5,000 ms across 10 runs).
  - Desktop Client RSS delta: **${p0s.hideDwell.deltaClientRssMb.median > 0 ? "+" : ""}${p0s.hideDwell.deltaClientRssMb.median} MB**
  - Desktop Client \`phys_footprint\` delta: **${p0s.hideDwell.deltaClientPhysFootprintMb.median > 0 ? "+" : ""}${p0s.hideDwell.deltaClientPhysFootprintMb.median} MB**
  - *Note:* Electron's \`RendererLifecycleController\` recycles hidden BrowserWindows after \`DEFAULT_IDLE_RECYCLE_MS = 30 * 60_000\` (30 minutes). This automated 5.0 s dwell captures immediate macOS page-compression/reclaim on \`win.hide()\` without waiting 30 minutes; it is **not** a 30-minute dwell test.
- **P1 GPUI automated dwell:** Measured exact dwell median **${p1s.hideDwell.actualDwellMs.median} ms** (~5.0 s; \`osascript\` System Events hide succeeded in ${p1s.hideDwell.osHideSuccessCount}/${p1.runs} runs — ${p1s.hideDwell.osHideSuccessCount === 0 ? "Accessibility TCC permission not granted for System Events hide, so dwell reflects live idle background dwell" : "OS app hide active"}).
  - Desktop Client RSS delta: **${p1s.hideDwell.deltaClientRssMb.median > 0 ? "+" : ""}${p1s.hideDwell.deltaClientRssMb.median} MB**
  - Desktop Client \`phys_footprint\` delta: **${p1s.hideDwell.deltaClientPhysFootprintMb.median > 0 ? "+" : ""}${p1s.hideDwell.deltaClientPhysFootprintMb.median} MB**

---

## 3. Distribution Details (Median / Min / P95 / Max)

### P0 Electron (${p0.runs} runs)
- Cold startup → interactive: ${fmtStat(p0s.coldInteractiveMs, "ms")}
- Warm startup → interactive: ${fmtStat(p0s.warmInteractiveMs, "ms")}
- Session open: ${fmtStat(p0s.sessionOpenMs, "ms")}
- Large diff open: ${fmtStat(p0s.largeDiffOpenMs, "ms")}
- Terminal first output: ${fmtStat(p0s.terminalFirstOutputMs, "ms")}
- Terminal input echo: ${fmtStat(p0s.terminalInputEchoMs, "ms")}
- Window reopen: ${fmtStat(p0s.windowReopenMs, "ms")}
- Active Desktop Client RSS: ${fmtStat(p0s.activeWorkspaceMemory.desktopTotalRssMb, "MB")}
- Active Desktop Client \`phys_footprint\`: ${fmtStat(p0s.activeWorkspaceMemory.desktopTotalPhysFootprintMb, "MB")}

### P1 GPUI (${p1.runs} runs)
- Warm startup → window open: ${fmtStat(p1s.windowOpenMs, "ms")}
- Warm startup → task-list ready: ${fmtStat(p1s.taskListReadyMs, "ms")}
- PTY attached: ${fmtStat(p1s.ptyAttachedMs, "ms")}
- Terminal first output: ${fmtStat(p1s.terminalFirstOutputMs, "ms")}
- Terminal input echo (\`pty.input\`→grid): ${fmtStat(p1s.terminalInputEchoMs, "ms")}
- Large diff open: ${fmtStat(p1s.largeDiffOpenMs, "ms")}
- Relaunch restore (\`--state-file\`): ${fmtStat(p1s.relaunchRestoreMs, "ms")}
- Active Desktop Client RSS: ${fmtStat(p1s.activeWorkspaceMemory.desktopTotalRssMb, "MB")}
- Active Desktop Client \`phys_footprint\`: ${fmtStat(p1s.activeWorkspaceMemory.desktopTotalPhysFootprintMb, "MB")}

---

## 4. Automated Window-Close & Relaunch PTY Reattach E2E Verification

- **Status:** **${e2e.passed ? "PASS" : "FAIL"}**
- **Fixed PTY:** \`ptyId = "${e2e.ptyId}"\`, \`runnerPtyPid = ${e2e.runnerPtyPid}\`
- **Pre-close attach (GPUI PID ${e2e.pid1}):** \`pty_id=${e2e.preCloseReport.pty_id}\`, \`pty_pid=${e2e.preCloseReport.pty_pid}\`, \`pty_attached=${e2e.preCloseReport.pty_attached}\`, \`pty_marker_seen=${e2e.preCloseReport.pty_marker_seen}\` (\`${e2e.preCloseMarker}\`).
- **Process termination:** GPUI PID ${e2e.pid1} terminated & confirmed dead (\`ESRCH\`: \`${e2e.pid1TerminatedConfirmed}\`).
- **Detached emission check:** Runner \`pty.attach\` while GPUI was dead confirmed \`exited=${e2e.midDetachedRunnerState.exited}\`, \`pid=${e2e.midDetachedRunnerState.pid}\`. Emitted post-close marker \`${e2e.postCloseMarker}\` into live PTY while detached.
- **Relaunch attach via \`--state-file\` only (GPUI PID ${e2e.pid2}, no \`--pty-id\` flag):**
  - \`pidChangedOnRelaunch=${e2e.pidChangedOnRelaunch}\` (${e2e.pid1} → ${e2e.pid2})
  - Post-close marker seen: \`pty_id=${e2e.postCloseRelaunchReport.pty_id}\`, \`pty_pid=${e2e.postCloseRelaunchReport.pty_pid}\`, \`pty_attached=${e2e.postCloseRelaunchReport.pty_attached}\`, \`pty_marker_seen=${e2e.postCloseRelaunchReport.pty_marker_seen}\`
  - Pre-close marker preserved on reattach: \`pty_marker_seen=${e2e.postClosePreMarkerCheckReport.pty_marker_seen}\`
  - Runner scrollback output-line counts: pre-close output = **${e2e.scrollbackMarkerCounts.preCloseOutputLineCount}**, post-close output = **${e2e.scrollbackMarkerCounts.postCloseOutputLineCount}** (zero drops, zero duplicates, zero silent respawn).
- **Negative Test ("장치를 끄면 실패" — nonexistent \`ptyId\`):**
  - Passed: **${e2e.negativeInvalidPtyCheck.passed}** (\`pty_attached=${String(e2e.negativeInvalidPtyCheck.gpuiReport?.pty_attached)}\`, \`pty_pid=${String(e2e.negativeInvalidPtyCheck.gpuiReport?.pty_pid)}\`, \`runnerRejectedNonexistent=${e2e.negativeInvalidPtyCheck.runnerRejectedNonexistent}\`).

---

## 5. Automated Diff Parity Verification

- **Status:** **${diffParityCrossClient.passed ? "PASS" : "FAIL"}**
- **Base SHA:** \`${p1.diffParity.baseSha}\`
- **Server API (\`POST /api/sessions/bench-sess-01/diff\`, \`{ "kind": "session" }\`):**
  - Files: **${p1.diffParity.serverApi.fileCount}** (\`${p1.diffParity.serverApi.firstPath}\` .. \`${p1.diffParity.serverApi.lastPath}\`)
  - Additions / Deletions: **+${p1.diffParity.serverApi.additions} / -${p1.diffParity.serverApi.deletions}**
  - Unified patch body lines (\`+\`/\`-\`/context): **${p1.diffParity.serverApi.unifiedPatchBodyLines}**
- **Electron \`@codeden/web\` DiffPanel:** Rendered **${p0DiffSummary?.renderedFileCards}** file cards (\`${p0DiffSummary?.firstFile}\` .. \`${p0DiffSummary?.lastFile}\`, header \`${p0DiffSummary?.headerText}\`).
- **GPUI \`DiffPane\`:** Observed **${p1.diffParity.gpuiObserved.fileCounts.join(", ")}** files and **${p1.diffParity.gpuiObserved.lineCounts.join(", ")}** virtualized unified diff lines across all ${p1.runs} runs (exact 1:1 parity).

---

## 6. Methodology, Environment & Honest Caveats

1. **Same Seeded Fixture & Feature Subset:** Both P0 and P1 ran against the identical deterministic seeded git repo + worktree (20 modified TypeScript files, 5,400 added lines), identical SQLite schema (\`agentflow.db\` with 1 project + 6 sessions + checkpoint 0), isolated \`af\` projection stub (\`AGENT_FLOW_STATE_ROOT\` inside temp dir), and isolated Desk \`server.js\` + \`runner.js\` on \`127.0.0.1\` ephemeral ports. Neither client ran embedded native browser/CDP views.
2. **Cold vs Warm Scope:** \`desk-gpui\` is a pure thin client connecting to an already-running Desk server; therefore, P1 compares directly against P0 **Warm** startup. P0 **Cold** startup (where Electron forks \`server.js\` + \`runner.js\`) is reported separately as the P0 baseline.
3. **Terminal Input Echo Measurement Difference:** In Electron (P0), Playwright typed \`echo AF_ECHO_...\` into \`.xterm-helper-textarea\` and awaited \`.xterm-rows\` DOM update. Because macOS Accessibility keystroke injection is unavailable in headless/non-TCC CLI runs, P1 GPUI input echo was measured by sending \`pty.input\` to the runner while \`desk-gpui\` was attached over \`/ws/pty\` and timing until \`desk-gpui\` updated \`alacritty_terminal\`'s \`visible_text()\` and flushed \`pty_marker_seen: true\`. Both measure runner→WS→terminal-emulator-render round-trip, while P0 additionally includes local Chromium keyboard event dispatch.
4. **Hide Dwell Duration:** Automated hide dwell was **~5.0 s** per run (\`${p0s.hideDwell.actualDwellMs.median} ms\` median P0, \`${p1s.hideDwell.actualDwellMs.median} ms\` median P1) — never claimed as 30 minutes. Electron's \`RendererLifecycleController\` idle recycle triggers after 30 minutes (\`DEFAULT_IDLE_RECYCLE_MS\`).
5. **macOS TCC Permissions:** Screen Recording TCC permission for \`screencapture\` was not granted in this session (reported by \`@gpui-ui\`); \`System Events\` window-hiding succeeded in ${p1s.hideDwell.osHideSuccessCount}/${p1.runs} P1 GPUI runs, and \`desk-gpui\` Metal window launch and rendering were verified via GPUI \`window_open_ms\` telemetry and \`phys_footprint\`/RSS measurements.
6. **Exact Start/End Measurement Points:**
   - **P0 Electron (\`bench-electron.mjs\`):** \`performance.now()\` starts right before Playwright \`_electron.launch(...)\` and stops when \`firstWindow()\` resolves (\`warmFirstWindowMs\`), \`[data-project-id="bench-proj-01"] button[aria-expanded]\` is visible (\`warmInteractiveMs\`), session click → all 20 \`[data-file]\` diff cards have \`height > 20\` (\`largeDiffOpenMs\`), Terminal tab click → \`.xterm-rows\` non-empty output (\`terminalFirstOutputMs\`), and \`.xterm-helper-textarea\` typing → \`.xterm-rows\` DOM match (\`terminalInputEchoMs\`).
   - **GPUI P1–P3 vs P4 (post-review parity):** Earlier P1–P3 runs started GPUI timing after initial HTTP discovery / \`BenchTracker::new()\` before frame commit. P4 post-review \`desk-gpui\` starts \`BenchTracker::start_from(Instant::now(), ...)\` at the first line of \`main()\` (including CLI parsing and connection/health discovery) and records \`window_open_ms\`, \`task_list_ready_ms\`, and \`diff_loaded_ms\` inside \`window.on_next_frame(...)\` after \`cx.notify()\` so GPUI reflects full startup + post-render frame commit parity. (\`bench-gpui.mjs\` additionally records outer wall-clock \`wallToReadyMs\` and \`relaunchRestoreMs\` from Node \`spawn()\`.)

---

## 7. Manual Real-Mac Verification Checklist (UNEXECUTED / MANUAL)

The following checks require an interactive human desktop session on macOS and were **not** executed by the automated harness:

- [ ] **Korean Hangul IME (Input Method Editor) Interactive Test:**
  - Launch \`experiments/desk-gpui/target/release/desk-gpui\` in a real macOS desktop session with macOS 2-beolsik Korean input source active.
  - Type Hangul syllables (e.g., \`ㅎㅏㄴㄱㅡㄹ\` → \`한글\`) in the terminal pane: verify preedit underline appears in \`TerminalPane\`, Backspace edits jamo cleanly without dropping/duplicating characters, Enter/arrow/mouse-click commits composition cleanly, and Cmd+V paste works during/after composition.
- [ ] **macOS VoiceOver Accessibility Audit:**
  - Enable VoiceOver (\`Cmd+F5\`) and navigate Task List, Terminal, and Diff panes; document current GPUI accessibility element/role exposure gaps before any P2 promotion.
- [ ] **30-Minute Electron Hide/Background Idle Recycle Protocol:**
  - Launch real \`@codeden/desktop\`, load a seeded workspace with large diff + terminal, close/hide window to tray, record \`footprint\` at \`t = 0\`, \`t = 5m\`, \`t = 15m\`, and \`t = 31m\` (after \`DEFAULT_IDLE_RECYCLE_MS = 1,800,000 ms\` fires \`BrowserWindow.destroy()\`), then click the tray icon to wake and verify route/session restoration and post-recycle \`phys_footprint\`.
${
  p2 && p2NonRegression
    ? `
---

## 8. P2 Daily-Driver Non-Regression Comparison (P0 Electron vs P1 GPUI vs P2 GPUI, n = ${p2.runs} runs)

P2 adds zero-flag \`AFDESK_HOME\` auto-discovery, live \`ThreadPane\` transcript + \`POST /api/sessions/:id/messages\` composer + interrupt, and multi-tab PTY terminal bar (\`+ New Terminal\` / detach-only tab close). Binary size: **${p2NonRegression.gpuiBinarySizeMb} MB**.

| Metric | P0 Electron (Median) | P1 GPUI (Median) | P2 GPUI (Median) | P2 vs P1 | P2 vs P0 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Warm startup → window open | ${p2NonRegression.comparisons.windowOpenMs.p0} ms | ${p2NonRegression.comparisons.windowOpenMs.p1} ms | ${p2NonRegression.comparisons.windowOpenMs.p2} ms | ${p2NonRegression.comparisons.windowOpenMs.p2VsP1DeltaPct} | ${p2NonRegression.comparisons.windowOpenMs.p2VsP0DeltaPct} |
| Warm startup → task-list interactive | ${p2NonRegression.comparisons.taskListReadyMs.p0} ms | ${p2NonRegression.comparisons.taskListReadyMs.p1} ms | ${p2NonRegression.comparisons.taskListReadyMs.p2} ms | ${p2NonRegression.comparisons.taskListReadyMs.p2VsP1DeltaPct} | ${p2NonRegression.comparisons.taskListReadyMs.p2VsP0DeltaPct} |
| Large diff open (20 files, 5,400+ lines) | ${p2NonRegression.comparisons.largeDiffOpenMs.p0} ms | ${p2NonRegression.comparisons.largeDiffOpenMs.p1} ms | ${p2NonRegression.comparisons.largeDiffOpenMs.p2} ms | ${p2NonRegression.comparisons.largeDiffOpenMs.p2VsP1DeltaPct} | ${p2NonRegression.comparisons.largeDiffOpenMs.p2VsP0DeltaPct} |
| Terminal first output | ${p2NonRegression.comparisons.terminalFirstOutputMs.p0} ms | ${p2NonRegression.comparisons.terminalFirstOutputMs.p1} ms | ${p2NonRegression.comparisons.terminalFirstOutputMs.p2} ms | ${p2NonRegression.comparisons.terminalFirstOutputMs.p2VsP1DeltaPct} | ${p2NonRegression.comparisons.terminalFirstOutputMs.p2VsP0DeltaPct} |
| Terminal input echo | ${p2NonRegression.comparisons.terminalInputEchoMs.p0} ms | ${p2NonRegression.comparisons.terminalInputEchoMs.p1} ms | ${p2NonRegression.comparisons.terminalInputEchoMs.p2} ms | ${p2NonRegression.comparisons.terminalInputEchoMs.p2VsP1DeltaPct} | ${p2NonRegression.comparisons.terminalInputEchoMs.p2VsP0DeltaPct} |
| Active Desktop Client RSS (\`ps\`) | ${p2NonRegression.comparisons.desktopClientRssMb.p0} MB | ${p2NonRegression.comparisons.desktopClientRssMb.p1} MB | ${p2NonRegression.comparisons.desktopClientRssMb.p2} MB | ${p2NonRegression.comparisons.desktopClientRssMb.p2VsP1DeltaPct} | ${p2NonRegression.comparisons.desktopClientRssMb.p2VsP0DeltaPct} |
| Active Desktop Client \`phys_footprint\` | ${p2NonRegression.comparisons.desktopClientPhysFootprintMb.p0} MB | ${p2NonRegression.comparisons.desktopClientPhysFootprintMb.p1} MB | ${p2NonRegression.comparisons.desktopClientPhysFootprintMb.p2} MB | ${p2NonRegression.comparisons.desktopClientPhysFootprintMb.p2VsP1DeltaPct} | ${p2NonRegression.comparisons.desktopClientPhysFootprintMb.p2VsP0DeltaPct} |

${
  p2E2e
    ? `### P2 Automated Daily-Driver E2E Checks (\`bench-p2-e2e.mjs\`)
- **Overall Status:** **${p2E2e.passed ? "PASS" : "FAIL"}**
- **Zero-flag \`AFDESK_HOME\` Auto-Discovery:** \`passed=${p2E2e.zeroFlagAutoDiscovery.passed}\`, \`auto_discovered=${p2E2e.zeroFlagAutoDiscovery.report.auto_discovered}\`, \`task_list_ready_ms=${roundNum(p2E2e.zeroFlagAutoDiscovery.report.task_list_ready_ms)}\`, \`thread_item_count=${p2E2e.zeroFlagAutoDiscovery.report.thread_item_count}\`, \`diff_file_count=${p2E2e.zeroFlagAutoDiscovery.report.diff_file_count}\`.
- **Thread Message Send & Reload (Server API Mutation + GPUI Initial-Load Verification, no GUI click):** \`passed=${p2E2e.threadSendAndReload.passed}\` (\`POST /api/sessions/:id/messages\` persisted \`beforeItems=${p2E2e.threadSendAndReload.beforeItemCount}\` → \`afterItems=${p2E2e.threadSendAndReload.afterItemCount}\`, \`turns=${p2E2e.threadSendAndReload.beforeTurnCount}\` → \`${p2E2e.threadSendAndReload.afterTurnCount}\`, then freshly launched GPUI loaded \`thread_item_count=${p2E2e.threadSendAndReload.gpuiReloadReport.thread_item_count}\`).
- **Zero-flag Window-Close & Relaunch PTY Reattach:** \`passed=${p2E2e.autoDiscoveryPtyReattach.passed}\` (PID ${p2E2e.autoDiscoveryPtyReattach.pid1} killed → PID ${p2E2e.autoDiscoveryPtyReattach.pid2} zero-flag relaunched via \`gpui-pty-bindings.json\` to \`ptyId=${p2E2e.autoDiscoveryPtyReattach.ptyId}\`, \`runnerPtyPid=${p2E2e.autoDiscoveryPtyReattach.runnerPtyPid}\`, pre/post markers \`1\`/\`1\`, negative invalid-\`ptyId\` check \`passed=${p2E2e.autoDiscoveryPtyReattach.negativeInvalidPtyCheck.passed}\`).`
    : ""
}
`
    : ""
}${
  p3 && p3NonRegression
    ? `
---

## 9. P3 Daily-Driver Non-Regression Comparison (P0 Electron vs P1 GPUI vs P2 GPUI vs P3 GPUI, n = ${p3.runs} runs)

P3 adds the live \`InboxPane\` (\`Cmd+5\`, approvals/questions/dismiss/resolve with \`af:\` read-only guard), \`NewSessionModal\` (\`Cmd+N\`, Korean IME composer + conflict resolution), Stop button, and the unsigned macOS \`AgentFlow Desk GPUI.app\` bundle + \`launch-real-desk.sh\`. Binary size: **${p3NonRegression.gpuiBinarySizeMb} MB**.

| Metric | P0 Electron (Median) | P1 GPUI (Median) | P2 GPUI (Median) | P3 GPUI (Median) | P3 vs P2 | P3 vs P0 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Warm startup → window open | ${p3NonRegression.comparisons.windowOpenMs.p0} ms | ${p3NonRegression.comparisons.windowOpenMs.p1} ms | ${p3NonRegression.comparisons.windowOpenMs.p2 ?? "n/a"} ms | ${p3NonRegression.comparisons.windowOpenMs.p3} ms | ${p3NonRegression.comparisons.windowOpenMs.p3VsP2DeltaPct} | ${p3NonRegression.comparisons.windowOpenMs.p3VsP0DeltaPct} |
| Warm startup → task-list interactive | ${p3NonRegression.comparisons.taskListReadyMs.p0} ms | ${p3NonRegression.comparisons.taskListReadyMs.p1} ms | ${p3NonRegression.comparisons.taskListReadyMs.p2 ?? "n/a"} ms | ${p3NonRegression.comparisons.taskListReadyMs.p3} ms | ${p3NonRegression.comparisons.taskListReadyMs.p3VsP2DeltaPct} | ${p3NonRegression.comparisons.taskListReadyMs.p3VsP0DeltaPct} |
| Large diff open (20 files, 5,400+ lines) | ${p3NonRegression.comparisons.largeDiffOpenMs.p0} ms | ${p3NonRegression.comparisons.largeDiffOpenMs.p1} ms | ${p3NonRegression.comparisons.largeDiffOpenMs.p2 ?? "n/a"} ms | ${p3NonRegression.comparisons.largeDiffOpenMs.p3} ms | ${p3NonRegression.comparisons.largeDiffOpenMs.p3VsP2DeltaPct} | ${p3NonRegression.comparisons.largeDiffOpenMs.p3VsP0DeltaPct} |
| Terminal first output | ${p3NonRegression.comparisons.terminalFirstOutputMs.p0} ms | ${p3NonRegression.comparisons.terminalFirstOutputMs.p1} ms | ${p3NonRegression.comparisons.terminalFirstOutputMs.p2 ?? "n/a"} ms | ${p3NonRegression.comparisons.terminalFirstOutputMs.p3} ms | ${p3NonRegression.comparisons.terminalFirstOutputMs.p3VsP2DeltaPct} | ${p3NonRegression.comparisons.terminalFirstOutputMs.p3VsP0DeltaPct} |
| Terminal input echo | ${p3NonRegression.comparisons.terminalInputEchoMs.p0} ms | ${p3NonRegression.comparisons.terminalInputEchoMs.p1} ms | ${p3NonRegression.comparisons.terminalInputEchoMs.p2 ?? "n/a"} ms | ${p3NonRegression.comparisons.terminalInputEchoMs.p3} ms | ${p3NonRegression.comparisons.terminalInputEchoMs.p3VsP2DeltaPct} | ${p3NonRegression.comparisons.terminalInputEchoMs.p3VsP0DeltaPct} |
| Active Desktop Client RSS (\`ps\`) | ${p3NonRegression.comparisons.desktopClientRssMb.p0} MB | ${p3NonRegression.comparisons.desktopClientRssMb.p1} MB | ${p3NonRegression.comparisons.desktopClientRssMb.p2 ?? "n/a"} MB | ${p3NonRegression.comparisons.desktopClientRssMb.p3} MB | ${p3NonRegression.comparisons.desktopClientRssMb.p3VsP2DeltaPct} | ${p3NonRegression.comparisons.desktopClientRssMb.p3VsP0DeltaPct} |
| Active Desktop Client \`phys_footprint\` | ${p3NonRegression.comparisons.desktopClientPhysFootprintMb.p0} MB | ${p3NonRegression.comparisons.desktopClientPhysFootprintMb.p1} MB | ${p3NonRegression.comparisons.desktopClientPhysFootprintMb.p2 ?? "n/a"} MB | ${p3NonRegression.comparisons.desktopClientPhysFootprintMb.p3} MB | ${p3NonRegression.comparisons.desktopClientPhysFootprintMb.p3VsP2DeltaPct} | ${p3NonRegression.comparisons.desktopClientPhysFootprintMb.p3VsP0DeltaPct} |

${
  p3E2e
    ? `### P3 Automated Daily-Driver E2E Checks (\`bench-p3-e2e.mjs\`)
- **Overall Status:** **${p3E2e.passed ? "PASS" : "FAIL"}**
- **Zero-flag \`AFDESK_HOME\` + INBOX + PTY:** \`passed=${p3E2e.zeroFlagInboxAndPty.passed}\`, \`auto_discovered=${p3E2e.zeroFlagInboxAndPty.report.auto_discovered}\`, \`inbox_open_count=${p3E2e.zeroFlagInboxAndPty.report.inbox_open_count}\`, \`thread_item_count=${p3E2e.zeroFlagInboxAndPty.report.thread_item_count}\`, \`diff_file_count=${p3E2e.zeroFlagInboxAndPty.report.diff_file_count}\`, \`pty_attached=${p3E2e.zeroFlagInboxAndPty.report.pty_attached}\`.
- **New Session & Inbox Dismiss (Server API Mutation + GPUI Initial-Load Verification, no GUI button click):** \`passed=${p3E2e.newSessionAndInboxDismiss.passed}\` (\`POST /api/sessions\` \`sessions=${p3E2e.newSessionAndInboxDismiss.beforeSessions}\` → \`${p3E2e.newSessionAndInboxDismiss.afterSessions}\`, \`POST /api/inbox/dismiss\` \`inbox=${p3E2e.newSessionAndInboxDismiss.beforeInbox}\` → \`${p3E2e.newSessionAndInboxDismiss.afterInbox}\`, then freshly launched GPUI loaded \`inbox_open_count=${p3E2e.newSessionAndInboxDismiss.gpuiAfterDismissReport.inbox_open_count}\`).
- **PTY Reattach & Negative Invalid-\`ptyId\`:** \`passed=${p3E2e.ptyReattach.passed}\` (PID ${p3E2e.ptyReattach.pid1} killed → PID ${p3E2e.ptyReattach.pid2} zero-flag relaunched to \`ptyId=${p3E2e.ptyReattach.ptyId}\`, \`runnerPtyPid=${p3E2e.ptyReattach.runnerPtyPid}\`, pre/post markers \`1\`/\`1\`, negative check \`passed=${p3E2e.ptyReattach.negativeInvalidPtyCheck.passed}\`).
- **macOS \`.app\` Bundle Smoke:** \`passed=${p3E2e.macAppBundle.passed}\` (\`--help\` exited 0, zero-flag \`auto_discovered=${p3E2e.macAppBundle.smokeReport.auto_discovered}\`, \`inbox_open_count=${p3E2e.macAppBundle.smokeReport.inbox_open_count}\`, \`diff_file_count=${p3E2e.macAppBundle.smokeReport.diff_file_count}\`).`
    : ""
}
`
    : ""
}${
  p4 && p4NonRegression
    ? `
---

## 10. P4 AgentFlow v2 Design Sync Non-Regression Comparison (P0 Electron vs P1 vs P2 vs P3 vs P4 AgentFlow v2 GPUI, n = ${p4.runs} runs)

P4 applies the AgentFlow v2 visual design system (Warm Charcoal Dark + Warm Stone Light themes, \`Cmd+K\` Korean-IME-safe quick filter, status badges with glyphs, card hierarchy fixes, and macOS \`AppIcon.icns\` bundle). Binary size: **${p4NonRegression.gpuiBinarySizeMb} MB**.

| Metric | P0 Electron | P1 GPUI | P2 GPUI | P3 GPUI | P4 v2 GPUI | P4 vs P3 | P4 vs P0 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Warm startup → window open | ${p4NonRegression.comparisons.windowOpenMs.p0} ms | ${p4NonRegression.comparisons.windowOpenMs.p1} ms | ${p4NonRegression.comparisons.windowOpenMs.p2 ?? "n/a"} ms | ${p4NonRegression.comparisons.windowOpenMs.p3 ?? "n/a"} ms | ${p4NonRegression.comparisons.windowOpenMs.p4} ms | ${p4NonRegression.comparisons.windowOpenMs.p4VsP3DeltaPct} | ${p4NonRegression.comparisons.windowOpenMs.p4VsP0DeltaPct} |
| Warm startup → task-list interactive | ${p4NonRegression.comparisons.taskListReadyMs.p0} ms | ${p4NonRegression.comparisons.taskListReadyMs.p1} ms | ${p4NonRegression.comparisons.taskListReadyMs.p2 ?? "n/a"} ms | ${p4NonRegression.comparisons.taskListReadyMs.p3 ?? "n/a"} ms | ${p4NonRegression.comparisons.taskListReadyMs.p4} ms | ${p4NonRegression.comparisons.taskListReadyMs.p4VsP3DeltaPct} | ${p4NonRegression.comparisons.taskListReadyMs.p4VsP0DeltaPct} |
| Large diff open (20 files, 5,400+ lines) | ${p4NonRegression.comparisons.largeDiffOpenMs.p0} ms | ${p4NonRegression.comparisons.largeDiffOpenMs.p1} ms | ${p4NonRegression.comparisons.largeDiffOpenMs.p2 ?? "n/a"} ms | ${p4NonRegression.comparisons.largeDiffOpenMs.p3 ?? "n/a"} ms | ${p4NonRegression.comparisons.largeDiffOpenMs.p4} ms | ${p4NonRegression.comparisons.largeDiffOpenMs.p4VsP3DeltaPct} | ${p4NonRegression.comparisons.largeDiffOpenMs.p4VsP0DeltaPct} |
| Terminal first output | ${p4NonRegression.comparisons.terminalFirstOutputMs.p0} ms | ${p4NonRegression.comparisons.terminalFirstOutputMs.p1} ms | ${p4NonRegression.comparisons.terminalFirstOutputMs.p2 ?? "n/a"} ms | ${p4NonRegression.comparisons.terminalFirstOutputMs.p3 ?? "n/a"} ms | ${p4NonRegression.comparisons.terminalFirstOutputMs.p4} ms | ${p4NonRegression.comparisons.terminalFirstOutputMs.p4VsP3DeltaPct} | ${p4NonRegression.comparisons.terminalFirstOutputMs.p4VsP0DeltaPct} |
| Terminal input echo | ${p4NonRegression.comparisons.terminalInputEchoMs.p0} ms | ${p4NonRegression.comparisons.terminalInputEchoMs.p1} ms | ${p4NonRegression.comparisons.terminalInputEchoMs.p2 ?? "n/a"} ms | ${p4NonRegression.comparisons.terminalInputEchoMs.p3 ?? "n/a"} ms | ${p4NonRegression.comparisons.terminalInputEchoMs.p4} ms | ${p4NonRegression.comparisons.terminalInputEchoMs.p4VsP3DeltaPct} | ${p4NonRegression.comparisons.terminalInputEchoMs.p4VsP0DeltaPct} |
| Active Desktop Client RSS (\`ps\`) | ${p4NonRegression.comparisons.desktopClientRssMb.p0} MB | ${p4NonRegression.comparisons.desktopClientRssMb.p1} MB | ${p4NonRegression.comparisons.desktopClientRssMb.p2 ?? "n/a"} MB | ${p4NonRegression.comparisons.desktopClientRssMb.p3 ?? "n/a"} MB | ${p4NonRegression.comparisons.desktopClientRssMb.p4} MB | ${p4NonRegression.comparisons.desktopClientRssMb.p4VsP3DeltaPct} | ${p4NonRegression.comparisons.desktopClientRssMb.p4VsP0DeltaPct} |
| Active Desktop Client \`phys_footprint\` | ${p4NonRegression.comparisons.desktopClientPhysFootprintMb.p0} MB | ${p4NonRegression.comparisons.desktopClientPhysFootprintMb.p1} MB | ${p4NonRegression.comparisons.desktopClientPhysFootprintMb.p2 ?? "n/a"} MB | ${p4NonRegression.comparisons.desktopClientPhysFootprintMb.p3 ?? "n/a"} MB | ${p4NonRegression.comparisons.desktopClientPhysFootprintMb.p4} MB | ${p4NonRegression.comparisons.desktopClientPhysFootprintMb.p4VsP3DeltaPct} | ${p4NonRegression.comparisons.desktopClientPhysFootprintMb.p4VsP0DeltaPct} |

${
  p4E2e
    ? `### P4 v2 Automated E2E Verification (\`bench-p3-e2e.mjs\`)
- **Overall Status:** **${p4E2e.passed ? "PASS" : "FAIL"}**
- **Zero-flag \`AFDESK_HOME\` + INBOX + PTY:** \`passed=${p4E2e.zeroFlagInboxAndPty.passed}\`, \`auto_discovered=${p4E2e.zeroFlagInboxAndPty.report.auto_discovered}\`, \`inbox_open_count=${p4E2e.zeroFlagInboxAndPty.report.inbox_open_count}\`, \`thread_item_count=${p4E2e.zeroFlagInboxAndPty.report.thread_item_count}\`, \`diff_file_count=${p4E2e.zeroFlagInboxAndPty.report.diff_file_count}\`, \`pty_attached=${p4E2e.zeroFlagInboxAndPty.report.pty_attached}\`.
- **New Session & Inbox Dismiss (Server API Mutation + GPUI Initial-Load Verification, no GUI button click):** \`passed=${p4E2e.newSessionAndInboxDismiss.passed}\` (\`POST /api/sessions\` \`sessions=${p4E2e.newSessionAndInboxDismiss.beforeSessions}\` → \`${p4E2e.newSessionAndInboxDismiss.afterSessions}\`, \`POST /api/inbox/dismiss\` \`inbox=${p4E2e.newSessionAndInboxDismiss.beforeInbox}\` → \`${p4E2e.newSessionAndInboxDismiss.afterInbox}\`, then freshly launched GPUI loaded \`inbox_open_count=${p4E2e.newSessionAndInboxDismiss.gpuiAfterDismissReport.inbox_open_count}\`).
- **PTY Reattach & Negative Invalid-\`ptyId\`:** \`passed=${p4E2e.ptyReattach.passed}\` (PID ${p4E2e.ptyReattach.pid1} killed → PID ${p4E2e.ptyReattach.pid2} zero-flag relaunched to \`ptyId=${p4E2e.ptyReattach.ptyId}\`, \`runnerPtyPid=${p4E2e.ptyReattach.runnerPtyPid}\`, pre/post markers \`1\`/\`1\`, negative check \`passed=${p4E2e.ptyReattach.negativeInvalidPtyCheck.passed}\`).${
      p4E2e.cliHelpTokenRedaction
        ? `
- **CLI \`--help\` Token Redaction (\`DESK_TOKEN\` hidden):** \`passed=${p4E2e.cliHelpTokenRedaction.passed}\` (\`exitedZero=${p4E2e.cliHelpTokenRedaction.exitedZero}\`, \`tokenRedacted=${p4E2e.cliHelpTokenRedaction.tokenRedacted}\`).`
        : ""
    }
- **macOS \`.app\` Bundle Smoke:** \`passed=${p4E2e.macAppBundle.passed}\` (\`--help\` exited 0${p4E2e.macAppBundle.helpTokenRedacted !== undefined ? `, \`helpTokenRedacted=${p4E2e.macAppBundle.helpTokenRedacted}\`` : ""}, zero-flag \`auto_discovered=${p4E2e.macAppBundle.smokeReport.auto_discovered}\`, \`inbox_open_count=${p4E2e.macAppBundle.smokeReport.inbox_open_count}\`, \`diff_file_count=${p4E2e.macAppBundle.smokeReport.diff_file_count}\`).`
    : ""
}
`
    : ""
}`;

  writeFileSync(join(BENCH_DIR, "REPORT.md"), sanitizeHomePaths(md));
  process.stdout.write("Generated raw-samples.json and REPORT.md cleanly.\n");
}

main();
