import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  checkHostLoad,
  parseArgs,
  runBenchmark,
  runNoiseCalibration,
  summarizeSeries,
} from "./desk-metrics.mjs";

const tempDirs = [];

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

function createTempGitRepo() {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-metrics-repo-"));
  tempDirs.push(dir);
  execFileSync("git", ["init", "-b", "main"], { cwd: dir, stdio: "ignore" });
  execFileSync("git", ["config", "user.email", "test@afdesk.local"], { cwd: dir, stdio: "ignore" });
  execFileSync("git", ["config", "user.name", "Test"], { cwd: dir, stdio: "ignore" });
  writeFileSync(join(dir, "README.md"), "bench\n");
  execFileSync("git", ["add", "README.md"], { cwd: dir, stdio: "ignore" });
  execFileSync("git", ["commit", "-m", "init"], { cwd: dir, stdio: "ignore" });
  return dir;
}

describe("desk-metrics harness", () => {
  it("parses CLI arguments and summarizes numeric series accurately", () => {
    expect(parseArgs(["noise", "--quick", "--samples", "4", "--json", "--allow-dirty"])).toEqual({
      command: "noise",
      quick: true,
      json: true,
      allowDirty: true,
      strictHost: false,
      samples: 4,
      turns: undefined,
      itemsPerTurn: undefined,
      queries: undefined,
      maxCv: 0.35,
      maxEventLoopP95Ms: 100,
      maxLoadPerCpu: 1.5,
    });

    const stats = summarizeSeries([10, 20, 30, 40]);
    expect(stats.count).toBe(4);
    expect(stats.min).toBe(10);
    expect(stats.max).toBe(40);
    expect(stats.mean).toBe(25);
    expect(stats.median).toBe(25);
    expect(stats.spreadMs).toBe(30);
    expect(stats.cv).toBeGreaterThan(0);

    const host = checkHostLoad({ maxLoadPerCpu: 100 });
    expect(host.cpuCount).toBeGreaterThanOrEqual(1);
    expect(host.noisy).toBe(false);
  });

  it("runs a seeded SQLite + V8 event-loop + GC benchmark without leaking temp dirs", async () => {
    const before = new Set(readdirSync(tmpdir()).filter((e) => e.startsWith("afdesk-metrics-")));
    const sample = await runBenchmark({ sessions: 4, turns: 30, itemsPerTurn: 5, queries: 6 });

    expect(sample.totals.seededItems).toBe(150);
    expect(sample.totals.serializedBytes).toBeGreaterThan(0);
    expect(sample.totals.searchHits).toBeGreaterThan(0);
    expect(sample.timingsMs.seedMs).toBeGreaterThan(0);
    expect(sample.timingsMs.snapshotQueryMs).toBeGreaterThanOrEqual(0);
    expect(sample.eventLoopMs.p95).toBeGreaterThanOrEqual(0);
    expect(sample.gc.count).toBeGreaterThanOrEqual(0);
    expect(sample.memoryMb.rssAfter).toBeGreaterThan(0);

    const leaked = readdirSync(tmpdir()).filter(
      (e) => e.startsWith("afdesk-metrics-") && !before.has(e),
    );
    expect(leaked).toEqual([]);
  });

  it("enforces clean-tree, strict host load gate, and passes A/A calibration on a clean commit", async () => {
    const repo = createTempGitRepo();

    const cleanReport = await runNoiseCalibration({
      cwd: repo,
      samples: 3,
      quick: true,
      maxCv: 10,
      maxEventLoopP95Ms: 500,
      benchConfig: { sessions: 4, turns: 25, itemsPerTurn: 5, queries: 5 },
    });
    expect(cleanReport.ok).toBe(true);
    expect(cleanReport.commit).toMatch(/^[0-9a-f]{40}$/);
    expect(cleanReport.dirty).toBe(false);
    expect(cleanReport.samples).toBe(3);

    const noisyReport = await runNoiseCalibration({
      cwd: repo,
      samples: 2,
      quick: true,
      strictHost: true,
      maxLoadPerCpu: -1,
    });
    expect(noisyReport.ok).toBe(false);
    expect(noisyReport.failures.some((f) => f.startsWith("noisy_host:"))).toBe(true);

    writeFileSync(join(repo, "dirty.txt"), "uncommitted\n");
    const dirtyReport = await runNoiseCalibration({
      cwd: repo,
      samples: 2,
      quick: true,
    });
    expect(dirtyReport.ok).toBe(false);
    expect(dirtyReport.failures.some((f) => f.startsWith("dirty_working_tree:"))).toBe(true);

    const allowedDirtyReport = await runNoiseCalibration({
      cwd: repo,
      samples: 2,
      quick: true,
      allowDirty: true,
      maxCv: 10,
      maxEventLoopP95Ms: 500,
      benchConfig: { sessions: 4, turns: 20, itemsPerTurn: 4, queries: 4 },
    });
    expect(allowedDirtyReport.ok).toBe(true);
    expect(allowedDirtyReport.dirty).toBe(true);
  });
});
