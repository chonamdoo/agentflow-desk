import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";

const BYTES_PER_MIB = 1024 * 1024;
const VALID_SCENARIOS = new Set(["bots-10-idle", "bots-3-active-fake", "tray-only", "all"]);
const MAX_TICKS_PER_BOT = 2000;
const MAX_DEDUP_ENTRIES = 4096;
const MAX_PREVIEW_LRU_ENTRIES = 12;

export const DEFAULT_E5_THRESHOLDS = Object.freeze({
  maxIdleRssDeltaMb: 15,
  maxIdleSlopeMbPerHour: 1,
  maxActiveRssDeltaMb: 20,
  maxTrayRenderers: 0,
  maxTrayRssDeltaMb: 15,
});

function toMb(bytes) {
  return Math.round((bytes / BYTES_PER_MIB) * 1000) / 1000;
}

function round4(value) {
  return Math.round(value * 10_000) / 10_000;
}

function maybeRunGc() {
  if (typeof globalThis.gc === "function") {
    globalThis.gc();
    globalThis.gc();
  }
}

export function computeOlsSlope(points) {
  if (!Array.isArray(points) || points.length < 2) return 0;
  const n = points.length;
  let sumX = 0;
  let sumY = 0;
  let sumXY = 0;
  let sumXX = 0;
  for (const pt of points) {
    sumX += pt.x;
    sumY += pt.y;
    sumXY += pt.x * pt.y;
    sumXX += pt.x * pt.x;
  }
  const denom = n * sumXX - sumX * sumX;
  if (denom === 0) return 0;
  return round4((n * sumXY - sumX * sumY) / denom);
}

export function usageText() {
  return [
    "Usage: node scripts/bench-bots-memory-scenarios.mjs [options]",
    "  --scenario <name>                 bots-10-idle | bots-3-active-fake | tray-only | all (default: all)",
    "  --json                            Output JSON report (default output is JSON)",
    "  --max-idle-rss-delta-mb <num>     Max RSS delta for bots-10-idle in MiB (default: 15)",
    "  --max-idle-slope-mb-per-hour <n>  Max simulated-schedule RSS slope in MiB/h (default: 1)",
    "  --max-active-rss-delta-mb <num>   Max post-idle RSS delta for bots-3-active-fake in MiB (default: 20)",
    "  --help                            Show this help message",
  ].join("\n");
}

function parseNonNegativeFloat(raw, flagName) {
  const num = Number(raw);
  if (raw === undefined || !Number.isFinite(num) || num < 0) {
    throw new Error(`${flagName} must be a finite non-negative number, received: ${String(raw)}`);
  }
  return num;
}

export function parseBenchArgs(argv) {
  const out = {
    help: false,
    json: true,
    scenario: "all",
    maxIdleRssDeltaMb: DEFAULT_E5_THRESHOLDS.maxIdleRssDeltaMb,
    maxIdleSlopeMbPerHour: DEFAULT_E5_THRESHOLDS.maxIdleSlopeMbPerHour,
    maxActiveRssDeltaMb: DEFAULT_E5_THRESHOLDS.maxActiveRssDeltaMb,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--help" || arg === "-h") {
      out.help = true;
    } else if (arg === "--json") {
      out.json = true;
    } else if (arg === "--scenario") {
      const value = argv[++i];
      if (typeof value !== "string" || !VALID_SCENARIOS.has(value)) {
        throw new Error(`Invalid --scenario: ${String(value)}`);
      }
      out.scenario = value;
    } else if (arg === "--max-idle-rss-delta-mb") {
      out.maxIdleRssDeltaMb = parseNonNegativeFloat(argv[++i], "--max-idle-rss-delta-mb");
    } else if (arg === "--max-idle-slope-mb-per-hour") {
      out.maxIdleSlopeMbPerHour = parseNonNegativeFloat(argv[++i], "--max-idle-slope-mb-per-hour");
    } else if (arg === "--max-active-rss-delta-mb") {
      out.maxActiveRssDeltaMb = parseNonNegativeFloat(argv[++i], "--max-active-rss-delta-mb");
    } else {
      throw new Error(`Unknown argument: ${String(arg)}`);
    }
  }
  return out;
}

function sha256Text(text) {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

export class ActiveBotTabPool {
  constructor(opts = {}) {
    this.maxPreviewEntries = opts.maxPreviewEntries ?? MAX_PREVIEW_LRU_ENTRIES;
    this.tabs = new Map();
    this.previewLru = new Map();
    this.revokedPreviewUrls = 0;
  }

  openTab(tabId, seedByte) {
    this.tabs.set(tabId, {
      tabId,
      domNodes: Array.from({ length: 100 }, (_, n) => `node-${tabId}-${n}`),
      snapshotBuf: Buffer.alloc(131_072, seedByte & 0xff),
    });
  }

  recordPreviewBlob(key, bytes = 32_768) {
    this.previewLru.delete(key);
    this.previewLru.set(key, Buffer.alloc(bytes, 0x42));
    while (this.previewLru.size > this.maxPreviewEntries) {
      const oldest = this.previewLru.keys().next().value;
      if (oldest === undefined) break;
      this.previewLru.delete(oldest);
      this.revokedPreviewUrls += 1;
    }
  }

  hibernateAll() {
    this.tabs.clear();
    for (const key of [...this.previewLru.keys()]) {
      this.previewLru.delete(key);
      this.revokedPreviewUrls += 1;
    }
  }

  activeTabCount() {
    return this.tabs.size;
  }

  activePreviewCount() {
    return this.previewLru.size;
  }
}

export class TrayAmbientControllerHarness {
  constructor(opts = {}) {
    this.recycleOnHide = opts.recycleOnHide !== false;
    this.liveRenderers = new Set();
    this.polledTicks = 0;
    this.lastSnapshot = null;
  }

  openWindow(id) {
    this.liveRenderers.add(id);
  }

  hideToTray(id) {
    if (this.recycleOnHide) {
      this.liveRenderers.delete(id);
    }
  }

  pollTick(tick) {
    this.polledTicks += 1;
    this.lastSnapshot = {
      tick,
      runningBots: 0,
      needsYouCount: 0,
      estopped: false,
      rendererCount: this.liveRenderers.size,
    };
    return this.lastSnapshot;
  }

  activeRendererCount() {
    return this.liveRenderers.size;
  }
}

export function runBots10IdleScenario(thresholds = {}) {
  const maxRssDeltaMb = thresholds.maxIdleRssDeltaMb ?? DEFAULT_E5_THRESHOLDS.maxIdleRssDeltaMb;
  const maxSlopeMbPerHour =
    thresholds.maxIdleSlopeMbPerHour ?? DEFAULT_E5_THRESHOLDS.maxIdleSlopeMbPerHour;
  const leakBytesPerTick = thresholds.leakBytesPerTick ?? 0;

  const botCount = 10;
  const ticksPerBot = 600;
  const epochs = 10;
  const ticksPerEpoch = ticksPerBot / epochs;
  const tempDir = mkdtempSync(join(tmpdir(), "af-e5-bots10-"));
  const dbPath = join(tempDir, "bots-idle.sqlite");
  let db = null;
  const startedAtMs = Date.now();
  const retainedLeak = [];

  try {
    db = new DatabaseSync(dbPath);
    db.exec(`
      PRAGMA journal_mode = WAL;
      PRAGMA synchronous = NORMAL;
      CREATE TABLE watch_state (
        bot_id TEXT PRIMARY KEY,
        last_hash TEXT NOT NULL,
        quiet_skips INTEGER NOT NULL DEFAULT 0,
        updated_at INTEGER NOT NULL
      );
      CREATE TABLE tick_ring (
        bot_id TEXT NOT NULL,
        slot INTEGER NOT NULL,
        at INTEGER NOT NULL,
        result TEXT NOT NULL,
        PRIMARY KEY (bot_id, slot)
      );
    `);

    const upsertState = db.prepare(
      "INSERT INTO watch_state(bot_id, last_hash, quiet_skips, updated_at) VALUES (?, ?, ?, ?) ON CONFLICT(bot_id) DO UPDATE SET last_hash = excluded.last_hash, quiet_skips = excluded.quiet_skips, updated_at = excluded.updated_at",
    );
    const upsertTick = db.prepare(
      "INSERT INTO tick_ring(bot_id, slot, at, result) VALUES (?, ?, ?, ?) ON CONFLICT(bot_id, slot) DO UPDATE SET at = excluded.at, result = excluded.result",
    );

    const bots = Array.from({ length: botCount }, (_, idx) => {
      const botId = `bot-${idx + 1}`;
      const stablePayload = JSON.stringify({ botId, items: ["a", "b", "c"], version: 1 });
      const stableHash = sha256Text(stablePayload);
      upsertState.run(botId, stableHash, 0, startedAtMs);
      return {
        botId,
        stablePayload,
        lastHash: stableHash,
        quietSkips: 0,
        dedupSeen: new Map(),
      };
    });

    for (let w = 0; w < 50; w += 1) {
      for (const bot of bots) {
        const digest = sha256Text(bot.stablePayload);
        if (digest === bot.lastHash) {
          upsertTick.run(bot.botId, w % MAX_TICKS_PER_BOT, startedAtMs + w * 60_000, "quiet_skip");
        }
      }
    }
    maybeRunGc();

    const baselineMem = process.memoryUsage();
    const baselineRssMb = toMb(baselineMem.rss);
    const baselineHeapMb = toMb(baselineMem.heapUsed);
    const samples = [{ hour: 0, rssMb: baselineRssMb, heapMb: baselineHeapMb }];

    let totalQuietTicks = 0;
    let llmTurnsExecuted = 0;
    let peakRssBytes = baselineMem.rss;

    for (let ep = 1; ep <= epochs; ep += 1) {
      db.exec("BEGIN IMMEDIATE;");
      try {
        for (let t = 0; t < ticksPerEpoch; t += 1) {
          const tickIndex = (ep - 1) * ticksPerEpoch + t;
          const simAt = startedAtMs + (tickIndex + 1) * 60_000;
          for (const bot of bots) {
            const digest = sha256Text(bot.stablePayload);
            if (digest !== bot.lastHash) {
              llmTurnsExecuted += 1;
              bot.lastHash = digest;
            } else {
              bot.quietSkips += 1;
              totalQuietTicks += 1;
              if (leakBytesPerTick > 0) {
                retainedLeak.push(Buffer.alloc(leakBytesPerTick, 0x55));
              }
              bot.dedupSeen.set(`k:${tickIndex}`, simAt + 86_400_000);
              if (bot.dedupSeen.size > MAX_DEDUP_ENTRIES) {
                const oldest = bot.dedupSeen.keys().next().value;
                if (oldest !== undefined) bot.dedupSeen.delete(oldest);
              }
              upsertTick.run(bot.botId, tickIndex % MAX_TICKS_PER_BOT, simAt, "quiet_skip");
            }
          }
        }
        for (const bot of bots) {
          upsertState.run(bot.botId, bot.lastHash, bot.quietSkips, startedAtMs + ep * 3_600_000);
        }
        db.exec("COMMIT;");
      } catch (err) {
        db.exec("ROLLBACK;");
        throw err;
      }

      maybeRunGc();
      const snap = process.memoryUsage();
      if (snap.rss > peakRssBytes) peakRssBytes = snap.rss;
      samples.push({
        hour: ep,
        rssMb: toMb(snap.rss),
        heapMb: toMb(snap.heapUsed),
      });
    }

    const finalMem = process.memoryUsage();
    if (finalMem.rss > peakRssBytes) peakRssBytes = finalMem.rss;
    const finalRssMb = toMb(finalMem.rss);
    const finalHeapMb = toMb(finalMem.heapUsed);
    const rssDeltaMb = round4(finalRssMb - baselineRssMb);
    const peakRssDeltaMb = round4(toMb(peakRssBytes) - baselineRssMb);
    const heapDeltaMb = round4(finalHeapMb - baselineHeapMb);
    const slopeMbPerSimulatedHour = computeOlsSlope(
      samples.map((s) => ({ x: s.hour, y: s.rssMb })),
    );
    const rssDeltaMbPer1kTicks = round4((rssDeltaMb / Math.max(1, totalQuietTicks)) * 1000);

    const violations = [];
    if (totalQuietTicks !== botCount * ticksPerBot) {
      violations.push(`unexpected_quiet_tick_count:${totalQuietTicks}`);
    }
    if (llmTurnsExecuted !== 0) {
      violations.push(`unexpected_llm_turns:${llmTurnsExecuted}`);
    }
    if (!Number.isFinite(maxRssDeltaMb) || rssDeltaMb > maxRssDeltaMb) {
      violations.push(`rss_delta_exceeded:${rssDeltaMb}>${maxRssDeltaMb}`);
    }
    if (!Number.isFinite(maxRssDeltaMb) || peakRssDeltaMb > maxRssDeltaMb) {
      violations.push(`peak_rss_delta_exceeded:${peakRssDeltaMb}>${maxRssDeltaMb}`);
    }
    if (!Number.isFinite(maxSlopeMbPerHour) || slopeMbPerSimulatedHour > maxSlopeMbPerHour) {
      violations.push(`rss_slope_exceeded:${slopeMbPerSimulatedHour}>${maxSlopeMbPerHour}`);
    }

    return {
      scenario: "bots-10-idle",
      passed: violations.length === 0,
      botCount,
      ticksPerBot,
      totalQuietTicks,
      llmTurnsExecuted,
      baselineRssMb,
      finalRssMb,
      rssDeltaMb,
      peakRssDeltaMb,
      baselineHeapMb,
      finalHeapMb,
      heapDeltaMb,
      slopeMbPerHour: slopeMbPerSimulatedHour,
      slopeMbPerSimulatedHour,
      slopeUnit: "MiB_per_simulated_hour_at_1_tick_per_min",
      rssDeltaMbPer1kTicks,
      simulatedHours: epochs,
      wallClockMs: Date.now() - startedAtMs,
      thresholds: {
        maxIdleRssDeltaMb: maxRssDeltaMb,
        maxIdleSlopeMbPerHour: maxSlopeMbPerHour,
      },
      violations,
    };
  } finally {
    retainedLeak.length = 0;
    try {
      db?.close();
    } catch {}
    rmSync(tempDir, { recursive: true, force: true });
  }
}

export function runBots3ActiveFakeScenario(thresholds = {}) {
  const maxActiveRssDeltaMb =
    thresholds.maxActiveRssDeltaMb ?? DEFAULT_E5_THRESHOLDS.maxActiveRssDeltaMb;
  const skipHibernate = thresholds.skipHibernate === true;
  const pool = thresholds.tabPool ?? new ActiveBotTabPool();
  const startedAtMs = Date.now();
  const botCount = 3;
  const tabsPerBot = 2;
  const turnsPerBot = 2;

  const warmupBuffers = Array.from({ length: 6 }, () => Buffer.alloc(65_536, 0x41));
  warmupBuffers.length = 0;
  maybeRunGc();

  const baselineMem = process.memoryUsage();
  const baselineRssMb = toMb(baselineMem.rss);
  const baselineHeapMb = toMb(baselineMem.heapUsed);

  for (let b = 0; b < botCount; b += 1) {
    for (let t = 0; t < tabsPerBot; t += 1) {
      pool.openTab(`bot-${b + 1}-tab-${t + 1}`, b + t + 1);
    }
    for (let turn = 0; turn < turnsPerBot; turn += 1) {
      pool.recordPreviewBlob(`blob:${b}:${turn}`, 32_768);
    }
  }

  const peakMem = process.memoryUsage();
  const peakRssDeltaMb = round4(toMb(peakMem.rss) - baselineRssMb);

  if (!skipHibernate) {
    pool.hibernateAll();
  }
  maybeRunGc();

  const postIdleMem = process.memoryUsage();
  const postIdleRssMb = toMb(postIdleMem.rss);
  const postIdleHeapMb = toMb(postIdleMem.heapUsed);
  const postIdleRssDeltaMb = round4(postIdleRssMb - baselineRssMb);

  const activeTabs = pool.activeTabCount();
  const activePreviews = pool.activePreviewCount();
  const violations = [];
  if (activeTabs !== 0) violations.push(`unclosed_tabs:${activeTabs}`);
  if (activePreviews !== 0) violations.push(`unreleased_preview_blobs:${activePreviews}`);
  if (!Number.isFinite(maxActiveRssDeltaMb) || postIdleRssDeltaMb > maxActiveRssDeltaMb) {
    violations.push(`post_idle_rss_delta_exceeded:${postIdleRssDeltaMb}>${maxActiveRssDeltaMb}`);
  }

  return {
    scenario: "bots-3-active-fake",
    passed: violations.length === 0,
    botCount,
    tabsPerBot,
    turnsPerBot,
    activeTabsAfterHibernate: activeTabs,
    activePreviewsAfterHibernate: activePreviews,
    revokedPreviewUrls: pool.revokedPreviewUrls,
    baselineRssMb,
    postIdleRssMb,
    postIdleRssDeltaMb,
    peakRssDeltaMb,
    baselineHeapMb,
    postIdleHeapMb,
    wallClockMs: Date.now() - startedAtMs,
    thresholds: { maxActiveRssDeltaMb },
    violations,
  };
}

export function runTrayOnlyScenario(thresholds = {}) {
  const maxTrayRssDeltaMb = thresholds.maxTrayRssDeltaMb ?? DEFAULT_E5_THRESHOLDS.maxTrayRssDeltaMb;
  const controller =
    thresholds.controller ??
    new TrayAmbientControllerHarness({ recycleOnHide: thresholds.recycleOnHide !== false });
  const startedAtMs = Date.now();
  maybeRunGc();
  const baselineRssMb = toMb(process.memoryUsage().rss);

  controller.openWindow("main-window");
  controller.hideToTray("main-window");

  for (let tick = 0; tick < 120; tick += 1) {
    controller.pollTick(tick);
  }
  maybeRunGc();

  const rendererCount = controller.activeRendererCount();
  const finalRssMb = toMb(process.memoryUsage().rss);
  const rssDeltaMb = round4(finalRssMb - baselineRssMb);
  const violations = [];
  if (rendererCount !== DEFAULT_E5_THRESHOLDS.maxTrayRenderers) {
    violations.push(`tray_renderers_nonzero:${rendererCount}`);
  }
  if (!Number.isFinite(maxTrayRssDeltaMb) || rssDeltaMb > maxTrayRssDeltaMb) {
    violations.push(`tray_rss_delta_exceeded:${rssDeltaMb}>${maxTrayRssDeltaMb}`);
  }

  return {
    scenario: "tray-only",
    passed: violations.length === 0,
    rendererCount,
    polledTicks: controller.polledTicks,
    baselineRssMb,
    finalRssMb,
    rssDeltaMb,
    wallClockMs: Date.now() - startedAtMs,
    thresholds: {
      maxTrayRenderers: DEFAULT_E5_THRESHOLDS.maxTrayRenderers,
      maxTrayRssDeltaMb,
    },
    violations,
  };
}

export function runBotsMemoryBench(opts = {}) {
  const scenario = opts.scenario ?? "all";
  const thresholds = {
    maxIdleRssDeltaMb: opts.maxIdleRssDeltaMb ?? DEFAULT_E5_THRESHOLDS.maxIdleRssDeltaMb,
    maxIdleSlopeMbPerHour:
      opts.maxIdleSlopeMbPerHour ?? DEFAULT_E5_THRESHOLDS.maxIdleSlopeMbPerHour,
    maxActiveRssDeltaMb: opts.maxActiveRssDeltaMb ?? DEFAULT_E5_THRESHOLDS.maxActiveRssDeltaMb,
    maxTrayRssDeltaMb: opts.maxTrayRssDeltaMb ?? DEFAULT_E5_THRESHOLDS.maxTrayRssDeltaMb,
  };

  const results = {};
  if (scenario === "bots-10-idle" || scenario === "all") {
    results["bots-10-idle"] = runBots10IdleScenario(thresholds);
  }
  if (scenario === "bots-3-active-fake" || scenario === "all") {
    results["bots-3-active-fake"] = runBots3ActiveFakeScenario(thresholds);
  }
  if (scenario === "tray-only" || scenario === "all") {
    results["tray-only"] = runTrayOnlyScenario(thresholds);
  }

  const allEntries = Object.values(results);
  const violations = [];
  for (const entry of allEntries) {
    for (const v of entry.violations) {
      violations.push(`${entry.scenario}:${v}`);
    }
  }

  return {
    schemaVersion: "p45.e5.bots-memory.v1",
    scenario,
    passed: violations.length === 0 && allEntries.length > 0,
    paidLlmCalls: 0,
    gcExposed: typeof globalThis.gc === "function",
    scenarios: results,
    violations,
  };
}

export function executeBenchCli(argv) {
  const opts = parseBenchArgs(argv);
  if (opts.help) {
    return { exitCode: 0, output: usageText(), report: null };
  }
  const report = runBotsMemoryBench(opts);
  return {
    exitCode: report.passed ? 0 : 1,
    output: JSON.stringify(report, null, 2),
    report,
  };
}

const isDirectRun =
  process.argv[1] !== undefined && fileURLToPath(import.meta.url) === resolve(process.argv[1]);

if (isDirectRun) {
  try {
    const res = executeBenchCli(process.argv.slice(2));
    process.stdout.write(`${res.output}\n`);
    process.exitCode = res.exitCode;
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    process.stderr.write(`Error: ${message}\n`);
    process.exitCode = 1;
  }
}
