import { execFileSync } from "node:child_process";
import { readdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { computeLinearSlope, formatHumanReport, parseArgs } from "./bench-desk-memory.mjs";

const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url));
const BENCH_SCRIPT = join(SCRIPT_DIR, "bench-desk-memory.mjs");

describe("bench-desk-memory harness (E5)", () => {
  it("parses CLI arguments cleanly and computes deterministic linear slopes", () => {
    expect(parseArgs(["--ci-smoke", "--json"])).toEqual({
      json: true,
      ciSmoke: true,
      skipElectron: true,
      sessions: 6,
      events: 1500,
      streamLines: 6000,
      soakRounds: 3,
      maxBoundedHeapMb: 256,
    });
    expect(
      parseArgs(["--sessions", "12", "--events", "5000", "--lines", "10000", "--rounds", "4"]),
    ).toEqual({
      json: false,
      ciSmoke: false,
      skipElectron: false,
      sessions: 12,
      events: 5000,
      streamLines: 10000,
      soakRounds: 4,
      maxBoundedHeapMb: 256,
    });
    expect(() => parseArgs(["--unknown-flag"])).toThrow(/Unknown argument/);
    expect(() => parseArgs(["--sessions", "0"])).toThrow(/positive integer/);
    expect(computeLinearSlope([10, 12, 14, 16])).toBeCloseTo(2, 6);
    expect(computeLinearSlope([42])).toBe(0);
  });

  it("runs cleanly in --ci-smoke --json mode with finite positive RSS/heap metrics, bounded soak below threshold, and zero leaked temp dirs", () => {
    const before = new Set(
      readdirSync(tmpdir()).filter((entry) => entry.startsWith("afdesk-mem-")),
    );
    const stdout = execFileSync(process.execPath, [BENCH_SCRIPT, "--ci-smoke", "--json"], {
      encoding: "utf8",
      timeout: 60000,
    });
    const report = JSON.parse(stdout);

    expect(report.schemaVersion).toBe("desk-memory-bench/1");
    expect(report.serverSoak.status).toBe("ok");
    expect(Number.isFinite(report.serverSoak.coldIdle.rssBytes)).toBe(true);
    expect(report.serverSoak.coldIdle.rssBytes).toBeGreaterThan(0);
    expect(report.serverSoak.coldIdle.heapUsedBytes).toBeGreaterThan(0);
    expect(report.serverSoak.activeSoak.peakRssBytes).toBeGreaterThan(0);
    expect(report.serverSoak.activeSoak.finalPostGcHeapUsedBytes).toBeGreaterThan(0);
    expect(report.serverSoak.activeSoak.rounds).toHaveLength(3);
    expect(report.serverSoak.activeSoak.lastSnapshotBytes).toBeGreaterThan(0);

    expect(report.streamComparison.status).toBe("ok");
    expect(report.streamComparison.unbounded.retainedLines).toBe(6000);
    expect(report.streamComparison.bounded.retainedLines).toBeLessThanOrEqual(
      report.streamComparison.bounded.capSessions *
        report.streamComparison.bounded.capLinesPerSession,
    );
    expect(report.streamComparison.bounded.heapDeltaBytes).toBeLessThan(
      report.streamComparison.unbounded.heapDeltaBytes,
    );
    expect(report.streamComparison.comparison.heapReductionPct).toBeGreaterThan(0);
    expect(report.thresholds.boundedWithinThreshold).toBe(true);
    expect(report.electronLifecycle.status).toBe("skipped");

    const human = formatHumanReport(report);
    expect(human).toContain("AgentFlow Desk Memory Benchmark");
    expect(human).toContain("Before (Unbounded)");
    expect(human).toContain("After  (Ring+LRU)");

    const leaked = readdirSync(tmpdir()).filter(
      (entry) => entry.startsWith("afdesk-mem-") && !before.has(entry),
    );
    expect(leaked).toEqual([]);
  }, 60000);
});
