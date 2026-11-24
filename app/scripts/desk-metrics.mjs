#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { cpus, loadavg, tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { monitorEventLoopDelay, PerformanceObserver, performance } from "node:perf_hooks";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";

const DEFAULT_MAX_LOAD_PER_CPU = 1.5;
const DEFAULT_NOISE_SAMPLES = 5;
const DEFAULT_MAX_CV = 0.35;
const DEFAULT_MAX_EL_P95_MS = 100;
const MIN_ABSOLUTE_JITTER_FLOOR_MS = 10;

function roundMs(value) {
  return Math.round(value * 1000) / 1000;
}

function roundRatio(value) {
  return Math.round(value * 10000) / 10000;
}

export function checkHostLoad({ maxLoadPerCpu = DEFAULT_MAX_LOAD_PER_CPU } = {}) {
  const cpuCount = Math.max(1, cpus().length);
  const [load1m = 0, load5m = 0, load15m = 0] = loadavg();
  const loadPerCpu = load1m / cpuCount;
  return {
    cpuCount,
    load1m: roundMs(load1m),
    load5m: roundMs(load5m),
    load15m: roundMs(load15m),
    loadPerCpu: roundRatio(loadPerCpu),
    maxLoadPerCpu,
    noisy: loadPerCpu > maxLoadPerCpu,
  };
}

export function summarizeSeries(values) {
  if (!Array.isArray(values) || values.length === 0) {
    return {
      count: 0,
      min: 0,
      max: 0,
      mean: 0,
      median: 0,
      stddev: 0,
      cv: 0,
      spreadMs: 0,
    };
  }
  const sorted = [...values].sort((a, b) => a - b);
  const count = sorted.length;
  const min = sorted[0] ?? 0;
  const max = sorted[count - 1] ?? 0;
  const sum = sorted.reduce((acc, v) => acc + v, 0);
  const mean = sum / count;
  const mid = Math.floor(count / 2);
  const median =
    count % 2 === 1 ? (sorted[mid] ?? 0) : ((sorted[mid - 1] ?? 0) + (sorted[mid] ?? 0)) / 2;
  const variance = sorted.reduce((acc, v) => acc + (v - mean) ** 2, 0) / count;
  const stddev = Math.sqrt(variance);
  const cv = mean > 0 ? stddev / mean : 0;
  return {
    count,
    min: roundMs(min),
    max: roundMs(max),
    mean: roundMs(mean),
    median: roundMs(median),
    stddev: roundMs(stddev),
    cv: roundRatio(cv),
    spreadMs: roundMs(max - min),
  };
}

export function readGitState(cwd = process.cwd()) {
  try {
    const head = execFileSync("git", ["rev-parse", "HEAD"], {
      cwd,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();
    const porcelain = execFileSync("git", ["status", "--porcelain"], {
      cwd,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();
    return {
      ok: true,
      head,
      dirty: porcelain.length > 0,
      dirtyCount: porcelain ? porcelain.split(/\r?\n/).length : 0,
    };
  } catch (error) {
    return {
      ok: false,
      head: null,
      dirty: false,
      dirtyCount: 0,
      error: error instanceof Error ? error.message : String(error),
    };
  }
}

function yieldTick() {
  return new Promise((resolveTick) => setImmediate(resolveTick));
}

function createSeededSchema(db) {
  db.exec(`
    PRAGMA journal_mode = WAL;
    PRAGMA synchronous = NORMAL;
    CREATE TABLE sessions (
      id TEXT PRIMARY KEY,
      project_id TEXT NOT NULL,
      title TEXT NOT NULL,
      status TEXT NOT NULL,
      updated_at INTEGER NOT NULL
    );
    CREATE TABLE turns (
      id TEXT PRIMARY KEY,
      session_id TEXT NOT NULL,
      seq INTEGER NOT NULL,
      status TEXT NOT NULL,
      created_at INTEGER NOT NULL
    );
    CREATE TABLE items (
      id TEXT PRIMARY KEY,
      session_id TEXT NOT NULL,
      turn_id TEXT NOT NULL,
      seq INTEGER NOT NULL,
      kind TEXT NOT NULL,
      body TEXT NOT NULL
    );
    CREATE INDEX idx_turns_session_seq ON turns(session_id, seq);
    CREATE INDEX idx_items_turn_seq ON items(turn_id, seq);
    CREATE INDEX idx_items_session_kind ON items(session_id, kind);
  `);
}

export async function runBenchmark({
  sessions = 8,
  turns = 160,
  itemsPerTurn = 12,
  queries = 20,
} = {}) {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-metrics-"));
  const dbPath = join(dir, "desk-bench.sqlite");
  const gcStats = { count: 0, totalMs: 0, maxMs: 0 };
  const gcObserver = new PerformanceObserver((list) => {
    for (const entry of list.getEntries()) {
      gcStats.count += 1;
      gcStats.totalMs += entry.duration;
      if (entry.duration > gcStats.maxMs) gcStats.maxMs = entry.duration;
    }
  });
  const elHistogram = monitorEventLoopDelay({ resolution: 10 });

  let db = null;
  try {
    gcObserver.observe({ entryTypes: ["gc"] });
    elHistogram.enable();

    const memBefore = process.memoryUsage();
    db = new DatabaseSync(dbPath);
    createSeededSchema(db);

    const insertSession = db.prepare(
      "INSERT INTO sessions (id, project_id, title, status, updated_at) VALUES (?, ?, ?, ?, ?)",
    );
    const insertTurn = db.prepare(
      "INSERT INTO turns (id, session_id, seq, status, created_at) VALUES (?, ?, ?, ?, ?)",
    );
    const insertItem = db.prepare(
      "INSERT INTO items (id, session_id, turn_id, seq, kind, body) VALUES (?, ?, ?, ?, ?, ?)",
    );

    const seedStart = performance.now();
    db.exec("BEGIN");
    const now = Date.now();
    for (let s = 0; s < sessions; s += 1) {
      insertSession.run(`s-${s}`, `p-${s % 3}`, `Session ${s}`, "idle", now - s * 1000);
    }
    const payloadPad = "x".repeat(120);
    for (let t = 0; t < turns; t += 1) {
      const sessionId = `s-${t % sessions}`;
      const turnId = `t-${t}`;
      insertTurn.run(turnId, sessionId, t, "completed", now - (turns - t) * 500);
      for (let i = 0; i < itemsPerTurn; i += 1) {
        const kind = i % 3 === 0 ? "tool_call" : i % 3 === 1 ? "assistant" : "command";
        const marker = i === 0 && t % 17 === 0 ? "needle-checkpoint-sync" : "steady-work";
        insertItem.run(
          `i-${t}-${i}`,
          sessionId,
          turnId,
          i,
          kind,
          JSON.stringify({ marker, seq: i, detail: payloadPad }),
        );
      }
    }
    db.exec("COMMIT");
    const seedMs = performance.now() - seedStart;

    await yieldTick();

    const snapshotStmt = db.prepare(`
      SELECT t.id AS turn_id, t.seq AS turn_seq, i.id AS item_id, i.kind, i.body
      FROM turns t
      JOIN items i ON i.turn_id = t.id
      WHERE t.session_id = ?
      ORDER BY t.seq DESC, i.seq ASC
      LIMIT 200
    `);
    const searchStmt = db.prepare(`
      SELECT id, session_id, turn_id, kind
      FROM items
      WHERE body LIKE ?
      LIMIT 50
    `);

    let snapshotQueryMs = 0;
    let jsonSerializeMs = 0;
    let searchQueryMs = 0;
    let serializedBytes = 0;
    let searchHits = 0;

    for (let q = 0; q < queries; q += 1) {
      const sid = `s-${q % sessions}`;
      const qStart = performance.now();
      const rows = snapshotStmt.all(sid);
      snapshotQueryMs += performance.now() - qStart;

      const sStart = performance.now();
      const serialized = JSON.stringify({ sessionId: sid, rows });
      jsonSerializeMs += performance.now() - sStart;
      serializedBytes += serialized.length;

      const fStart = performance.now();
      const hits = searchStmt.all("%needle-checkpoint-sync%");
      searchQueryMs += performance.now() - fStart;
      searchHits += hits.length;

      if (q % 4 === 3) await yieldTick();
    }

    await yieldTick();
    elHistogram.disable();
    gcObserver.disconnect();
    const memAfter = process.memoryUsage();

    const nsToMs = (ns) => (Number.isFinite(ns) && ns >= 0 ? roundMs(ns / 1e6) : 0);

    return {
      config: { sessions, turns, itemsPerTurn, queries },
      timingsMs: {
        seedMs: roundMs(seedMs),
        snapshotQueryMs: roundMs(snapshotQueryMs),
        searchQueryMs: roundMs(searchQueryMs),
        jsonSerializeMs: roundMs(jsonSerializeMs),
      },
      totals: {
        seededItems: turns * itemsPerTurn,
        serializedBytes,
        searchHits,
      },
      eventLoopMs: {
        min: nsToMs(elHistogram.min),
        mean: nsToMs(elHistogram.mean),
        p50: nsToMs(elHistogram.percentile(50)),
        p95: nsToMs(elHistogram.percentile(95)),
        p99: nsToMs(elHistogram.percentile(99)),
        max: nsToMs(elHistogram.max),
      },
      gc: {
        count: gcStats.count,
        totalMs: roundMs(gcStats.totalMs),
        maxMs: roundMs(gcStats.maxMs),
      },
      memoryMb: {
        rssBefore: roundMs(memBefore.rss / (1024 * 1024)),
        rssAfter: roundMs(memAfter.rss / (1024 * 1024)),
        heapUsedAfter: roundMs(memAfter.heapUsed / (1024 * 1024)),
      },
    };
  } finally {
    try {
      elHistogram.disable();
    } catch {}
    try {
      gcObserver.disconnect();
    } catch {}
    try {
      db?.close();
    } catch {}
    rmSync(dir, { recursive: true, force: true });
  }
}

export async function runNoiseCalibration({
  samples = DEFAULT_NOISE_SAMPLES,
  quick = false,
  allowDirty = false,
  strictHost = false,
  maxCv = DEFAULT_MAX_CV,
  maxEventLoopP95Ms = DEFAULT_MAX_EL_P95_MS,
  maxLoadPerCpu = DEFAULT_MAX_LOAD_PER_CPU,
  minAbsoluteJitterMs = MIN_ABSOLUTE_JITTER_FLOOR_MS,
  cwd = process.cwd(),
  benchConfig,
} = {}) {
  const hostLoad = checkHostLoad({ maxLoadPerCpu });
  const gitBefore = readGitState(cwd);
  const failures = [];

  if (!gitBefore.ok) {
    failures.push(`git_unavailable:${gitBefore.error ?? "unknown"}`);
  } else if (gitBefore.dirty && !allowDirty) {
    failures.push(`dirty_working_tree:${gitBefore.dirtyCount}`);
  }
  if (strictHost && hostLoad.noisy) {
    failures.push(`noisy_host:${hostLoad.loadPerCpu}>${hostLoad.maxLoadPerCpu}`);
  }

  const effectiveBench =
    benchConfig ??
    (quick
      ? { sessions: 6, turns: 80, itemsPerTurn: 10, queries: 10 }
      : { sessions: 8, turns: 200, itemsPerTurn: 14, queries: 20 });

  const runs = [];
  if (failures.length === 0) {
    const sampleCount = Math.max(2, samples);
    for (let i = 0; i < sampleCount; i += 1) {
      runs.push(await runBenchmark(effectiveBench));
    }
  }

  const gitAfter = readGitState(cwd);
  if (gitBefore.ok && gitAfter.ok && gitBefore.head !== gitAfter.head) {
    failures.push(`mixed_commit_head:${gitBefore.head}->${gitAfter.head}`);
  }

  const metrics = {
    seedMs: summarizeSeries(runs.map((r) => r.timingsMs.seedMs)),
    snapshotQueryMs: summarizeSeries(runs.map((r) => r.timingsMs.snapshotQueryMs)),
    searchQueryMs: summarizeSeries(runs.map((r) => r.timingsMs.searchQueryMs)),
    jsonSerializeMs: summarizeSeries(runs.map((r) => r.timingsMs.jsonSerializeMs)),
    eventLoopP95Ms: summarizeSeries(runs.map((r) => r.eventLoopMs.p95)),
  };

  if (runs.length > 0) {
    if (metrics.eventLoopP95Ms.max > maxEventLoopP95Ms) {
      failures.push(`event_loop_p95_exceeded:${metrics.eventLoopP95Ms.max}>${maxEventLoopP95Ms}`);
    }
    for (const key of ["seedMs", "snapshotQueryMs", "searchQueryMs", "jsonSerializeMs"]) {
      const series = metrics[key];
      if (series.cv > maxCv && series.spreadMs > minAbsoluteJitterMs) {
        failures.push(
          `noise_cv_exceeded:${key}:${series.cv}>${maxCv}(spread=${series.spreadMs}ms)`,
        );
      }
    }
  }

  return {
    ok: failures.length === 0,
    mode: "aa_same_commit_noise",
    commit: gitBefore.head,
    dirty: gitBefore.dirty,
    hostLoad,
    thresholds: { maxCv, maxEventLoopP95Ms, maxLoadPerCpu, minAbsoluteJitterMs },
    samples: runs.length,
    metrics,
    failures,
  };
}

export function parseArgs(argv) {
  const args = [...argv];
  const command = args[0] && !args[0].startsWith("-") ? args.shift() : "run";
  const flagValue = (name, fallback) => {
    const idx = args.indexOf(name);
    if (idx === -1 || idx + 1 >= args.length) return fallback;
    const num = Number(args[idx + 1]);
    return Number.isFinite(num) ? num : fallback;
  };
  return {
    command,
    quick: args.includes("--quick"),
    json: args.includes("--json"),
    allowDirty: args.includes("--allow-dirty"),
    strictHost: args.includes("--strict-host"),
    samples: flagValue("--samples", DEFAULT_NOISE_SAMPLES),
    turns: flagValue("--turns", undefined),
    itemsPerTurn: flagValue("--items-per-turn", undefined),
    queries: flagValue("--queries", undefined),
    maxCv: flagValue("--max-cv", DEFAULT_MAX_CV),
    maxEventLoopP95Ms: flagValue("--max-el-p95", DEFAULT_MAX_EL_P95_MS),
    maxLoadPerCpu: flagValue("--max-load-per-cpu", DEFAULT_MAX_LOAD_PER_CPU),
  };
}

function isCliEntrypoint() {
  const invoked = process.argv[1];
  if (!invoked) return false;
  try {
    return resolve(invoked) === resolve(fileURLToPath(import.meta.url));
  } catch {
    return false;
  }
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.command === "noise") {
    const report = await runNoiseCalibration({
      samples: opts.samples,
      quick: opts.quick,
      allowDirty: opts.allowDirty,
      strictHost: opts.strictHost,
      maxCv: opts.maxCv,
      maxEventLoopP95Ms: opts.maxEventLoopP95Ms,
      maxLoadPerCpu: opts.maxLoadPerCpu,
    });
    if (opts.json) {
      console.log(JSON.stringify(report, null, 2));
    } else {
      console.log(
        `desk-metrics noise: ${report.ok ? "PASS" : "FAIL"} commit=${report.commit?.slice(0, 10) ?? "none"} samples=${report.samples} loadPerCpu=${report.hostLoad.loadPerCpu} elP95Max=${report.metrics.eventLoopP95Ms.max}ms seedMed=${report.metrics.seedMs.median}ms snapMed=${report.metrics.snapshotQueryMs.median}ms`,
      );
      if (report.failures.length > 0) {
        console.error(`failures: ${report.failures.join(", ")}`);
      }
    }
    process.exit(report.ok ? 0 : 1);
  }

  if (opts.command === "run") {
    const hostLoad = checkHostLoad({ maxLoadPerCpu: opts.maxLoadPerCpu });
    if (opts.strictHost && hostLoad.noisy) {
      console.error(
        `desk-metrics run: FAIL noisy host (loadPerCpu=${hostLoad.loadPerCpu} > ${hostLoad.maxLoadPerCpu})`,
      );
      process.exit(1);
    }
    const bench = await runBenchmark({
      turns: opts.turns ?? (opts.quick ? 80 : 160),
      itemsPerTurn: opts.itemsPerTurn ?? (opts.quick ? 10 : 12),
      queries: opts.queries ?? (opts.quick ? 10 : 20),
    });
    const payload = { ok: true, hostLoad, bench };
    if (opts.json) {
      console.log(JSON.stringify(payload, null, 2));
    } else {
      console.log(
        `desk-metrics run: PASS loadPerCpu=${hostLoad.loadPerCpu} seed=${bench.timingsMs.seedMs}ms snap=${bench.timingsMs.snapshotQueryMs}ms search=${bench.timingsMs.searchQueryMs}ms elP95=${bench.eventLoopMs.p95}ms gcCount=${bench.gc.count}`,
      );
    }
    process.exit(0);
  }

  console.error(`desk-metrics: unknown command "${opts.command}" (expected "run" or "noise")`);
  process.exit(1);
}

if (isCliEntrypoint()) {
  await main();
}
