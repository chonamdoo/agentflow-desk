import { spawnSync } from "node:child_process";
import { readdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  classifyElectronRole,
  computeLinearSlope,
  evaluateThresholds,
  formatHumanReport,
  measureElectronLifecycle,
  parseArgs,
  sampleProcessTree,
  usageText,
} from "./bench-desk-memory.mjs";

const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url));
const BENCH_SCRIPT = join(SCRIPT_DIR, "bench-desk-memory.mjs");

describe("bench-desk-memory harness (E5)", () => {
  it("parses CLI arguments strictly, validates slopes, classifies process trees, and handles unavailable Electron honestly", async () => {
    expect(parseArgs(["--ci-smoke", "--json"])).toEqual({
      help: false,
      json: true,
      ciSmoke: true,
      skipElectron: true,
      sessions: 4,
      events: 400,
      streamLines: 2000,
      soakRounds: 2,
      maxBoundedHeapMb: 256,
      maxServerHeapMb: 512,
    });
    expect(parseArgs(["--ci-smoke", "--with-electron"]).skipElectron).toBe(false);
    expect(parseArgs(["--help"]).help).toBe(true);
    expect(usageText()).toContain("--ci-smoke");

    expect(() => parseArgs(["--unknown-flag"])).toThrow(/Unknown argument/);
    expect(() => parseArgs(["--sessions"])).toThrow(/positive base-10 integer/);
    expect(() => parseArgs(["--sessions", "0"])).toThrow(/positive base-10 integer/);
    expect(() => parseArgs(["--sessions", "1e3"])).toThrow(/positive base-10 integer/);
    expect(() => parseArgs(["--sessions", "0x10"])).toThrow(/positive base-10 integer/);
    expect(() => parseArgs(["--skip-electron", "--with-electron"])).toThrow(/Cannot pass both/);

    expect(computeLinearSlope([10, 12, 14, 16])).toBeCloseTo(2, 6);
    expect(computeLinearSlope([42])).toBe(0);
    expect(() => computeLinearSlope([1, Number.NaN, 3])).toThrow(/Non-finite/);

    expect(classifyElectronRole(100, 100, "/Electron")).toBe("main");
    expect(classifyElectronRole(101, 100, "/Helper --type=gpu-process")).toBe("gpu");
    expect(classifyElectronRole(102, 100, "/Helper --type=renderer")).toBe("renderer");
    expect(classifyElectronRole(103, 100, "/Helper --type=utility")).toBe("utility");
    expect(classifyElectronRole(104, 100, "/Helper --type=crashpad")).toBe("other");

    const samplePs = [
      "100 1 102400 /Applications/Electron",
      "101 100 51200 /Applications/Helper --type=gpu-process",
      "102 100 81920 /Applications/Helper --type=renderer",
      "103 100 30720 /Applications/Helper --type=utility",
      "999 1 40960 /usr/bin/unrelated",
    ].join("\n");
    const tree = sampleProcessTree(100, samplePs);
    expect(tree.supported).toBe(true);
    expect(tree.processCount).toBe(4);
    expect(tree.byRoleMb).toEqual({ main: 100, gpu: 50, renderer: 80, utility: 30, other: 0 });
    expect(tree.totalRssMb).toBe(260);

    const missingTree = sampleProcessTree(555, samplePs);
    expect(missingTree.supported).toBe(false);
    expect(missingTree.totalRssMb).toBeNull();
    expect(missingTree.byRoleMb.renderer).toBeNull();

    const missingElectron = await measureElectronLifecycle({
      skipElectron: false,
      electronBinOverride: null,
    });
    expect(missingElectron).toEqual({ status: "unavailable", reason: "electron_binary_not_found" });

    const breached = evaluateThresholds(
      {
        serverSoak: { activeSoak: { finalPostGcHeapUsedMb: 70 } },
        streamComparison: { bounded: { heapUsedMb: 12 } },
      },
      { maxBoundedHeapMb: 10, maxServerHeapMb: 50 },
    );
    expect(breached.boundedWithinThreshold).toBe(false);
    expect(breached.failures).toEqual([
      "bounded_heap_exceeded:12MB>10MB",
      "server_heap_exceeded:70MB>50MB",
    ]);
  });

  it("runs cleanly in --ci-smoke --json mode, enforces failing thresholds with non-zero exit, and leaves zero temp dirs", () => {
    const before = new Set(
      readdirSync(tmpdir()).filter((entry) => entry.startsWith("afdesk-mem-")),
    );

    const passRun = spawnSync(process.execPath, [BENCH_SCRIPT, "--ci-smoke", "--json"], {
      encoding: "utf8",
      timeout: 30000,
    });
    expect(passRun.status, passRun.stderr).toBe(0);
    const report = JSON.parse(passRun.stdout);

    expect(report.schemaVersion).toBe("desk-memory-bench/1");
    expect(report.serverSoak.status).toBe("ok");
    expect(report.serverSoak.coldIdle.rssBytes).toBeGreaterThan(0);
    expect(report.serverSoak.coldIdle.heapUsedBytes).toBeGreaterThan(0);
    expect(report.serverSoak.activeSoak.peakRssBytes).toBeGreaterThan(0);
    expect(report.serverSoak.activeSoak.finalPostGcHeapUsedBytes).toBeGreaterThan(0);
    expect(report.serverSoak.activeSoak.rounds).toHaveLength(2);
    expect(report.serverSoak.activeSoak.rounds[0].replayedEvents).toBe(200);
    expect(report.serverSoak.activeSoak.lastSnapshotBytes).toBeGreaterThan(0);
    expect(report.serverSoak.activeSoak.lastSessionDetailBytes).toBeGreaterThan(0);

    expect(report.streamComparison.status).toBe("ok");
    expect(report.streamComparison.kind).toBe("synthetic_stream_model");
    expect(report.streamComparison.unbounded.retainedLines).toBe(2000);
    expect(report.streamComparison.bounded.retainedLines).toBeLessThanOrEqual(
      report.streamComparison.bounded.capSessions *
        report.streamComparison.bounded.capLinesPerSession,
    );
    expect(report.thresholds.boundedWithinThreshold).toBe(true);
    expect(report.electronLifecycle.status).toBe("skipped");

    const human = formatHumanReport(report);
    expect(human).toContain("AgentFlow Desk Memory Benchmark");
    expect(human).toContain("Synthetic Stream Model");

    const failRun = spawnSync(
      process.execPath,
      [BENCH_SCRIPT, "--ci-smoke", "--json", "--max-bounded-heap-mb", "1"],
      {
        encoding: "utf8",
        timeout: 30000,
      },
    );
    expect(failRun.status).toBe(1);
    const failedReport = JSON.parse(failRun.stdout);
    expect(failedReport.thresholds.boundedWithinThreshold).toBe(false);
    expect(
      failedReport.thresholds.failures.some((f) => f.startsWith("bounded_heap_exceeded:")),
    ).toBe(true);

    const leaked = readdirSync(tmpdir()).filter(
      (entry) => entry.startsWith("afdesk-mem-") && !before.has(entry),
    );
    expect(leaked).toEqual([]);
  }, 45000);
});
