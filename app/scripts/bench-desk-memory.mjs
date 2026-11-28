#!/usr/bin/env node
import { execFileSync, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { arch, cpus, platform, tmpdir, totalmem } from "node:os";
import { dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath, pathToFileURL } from "node:url";
import { runBotsMemoryBench } from "./bench-bots-memory-scenarios.mjs";

const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url));
const APP_DIR = resolve(SCRIPT_DIR, "..");
const BYTES_PER_MIB = 1024 * 1024;
const STRICT_POS_INT_RE = /^[1-9]\d*$/;

const activeChildPids = new Set();
const activeTempDirs = new Set();
let signalHandlersInstalled = false;

function killProcessTree(pid, signal = "SIGKILL") {
  if (!Number.isInteger(pid) || pid <= 0) return;
  if (platform() !== "win32") {
    try {
      process.kill(-pid, signal);
      return;
    } catch (err) {
      if (err && typeof err === "object" && "code" in err && err.code === "ESRCH") {
        return;
      }
    }
  }
  try {
    process.kill(pid, signal);
  } catch (err) {
    if (!(err && typeof err === "object" && "code" in err && err.code === "ESRCH")) {
      process.stderr.write(`bench cleanup kill(${pid}) warning: ${String(err)}\n`);
    }
  }
}

function cleanupResources() {
  for (const pid of [...activeChildPids]) {
    killProcessTree(pid, "SIGKILL");
    activeChildPids.delete(pid);
  }
  for (const dir of [...activeTempDirs]) {
    try {
      rmSync(dir, { recursive: true, force: true });
    } catch (err) {
      process.stderr.write(`bench cleanup rm(${dir}) warning: ${String(err)}\n`);
    }
    activeTempDirs.delete(dir);
  }
}

function installCleanupHandlers() {
  if (signalHandlersInstalled) return;
  signalHandlersInstalled = true;
  process.once("exit", cleanupResources);
  for (const sig of ["SIGINT", "SIGTERM"]) {
    process.once(sig, () => {
      cleanupResources();
      process.exit(sig === "SIGINT" ? 130 : 143);
    });
  }
}

function createManagedTempDir(prefix) {
  installCleanupHandlers();
  const dir = mkdtempSync(join(tmpdir(), prefix));
  activeTempDirs.add(dir);
  return dir;
}

function removeManagedTempDir(dir) {
  activeTempDirs.delete(dir);
  try {
    rmSync(dir, { recursive: true, force: true });
  } catch (err) {
    process.stderr.write(`bench rm(${dir}) warning: ${String(err)}\n`);
  }
}

function toMb(bytes) {
  return Math.round((bytes / BYTES_PER_MIB) * 100) / 100;
}

function roundNum(value, decimals = 2) {
  const factor = 10 ** decimals;
  return Math.round(value * factor) / factor;
}

function parsePositiveInt(raw, flagName) {
  if (typeof raw !== "string" || !STRICT_POS_INT_RE.test(raw)) {
    throw new Error(`${flagName} must be a positive base-10 integer, received: ${String(raw)}`);
  }
  const value = Number(raw);
  if (!Number.isSafeInteger(value) || value < 1) {
    throw new Error(`${flagName} out of safe integer range: ${raw}`);
  }
  return value;
}

export function usageText() {
  return [
    "Usage: node --expose-gc scripts/bench-desk-memory.mjs [options]",
    "  --json                     Output deterministic JSON report",
    "  --ci-smoke                 Fast smoke configuration (skips Electron unless --with-electron)",
    "  --skip-electron            Skip Electron lifecycle probe",
    "  --with-electron            Include Electron lifecycle probe in --ci-smoke mode",
    "  --sessions <n>             Number of seeded sessions",
    "  --events <n>               Number of seeded SQLite events",
    "  --lines <n>                Number of synthetic stream lines",
    "  --rounds <n>               Number of active soak rounds",
    "  --max-bounded-heap-mb <n>  Bounded stream heapUsed threshold in MB (default: 256)",
    "  --max-server-heap-mb <n>   Server post-GC heapUsed threshold in MB (default: 512)",
    "  --help                     Show this help message",
  ].join("\n");
}

export function parseArgs(argv) {
  const out = {
    help: false,
    json: false,
    ciSmoke: false,
    skipElectron: false,
    withElectron: false,
    sessions: undefined,
    events: undefined,
    streamLines: undefined,
    soakRounds: undefined,
    maxBoundedHeapMb: 256,
    maxServerHeapMb: 512,
    scenario: null,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--help" || arg === "-h") out.help = true;
    else if (arg === "--json") out.json = true;
    else if (arg === "--scenario") {
      const value = argv[++i];
      if (!["bots-10-idle", "bots-3-active-fake", "tray-only", "bots-all"].includes(value)) {
        throw new Error(`Invalid --scenario: ${String(value)}`);
      }
      out.scenario = value === "bots-all" ? "all" : value;
    } else if (arg === "--ci-smoke") out.ciSmoke = true;
    else if (arg === "--skip-electron") out.skipElectron = true;
    else if (arg === "--with-electron") out.withElectron = true;
    else if (arg === "--sessions") out.sessions = parsePositiveInt(argv[++i], "--sessions");
    else if (arg === "--events") out.events = parsePositiveInt(argv[++i], "--events");
    else if (arg === "--lines") out.streamLines = parsePositiveInt(argv[++i], "--lines");
    else if (arg === "--rounds") out.soakRounds = parsePositiveInt(argv[++i], "--rounds");
    else if (arg === "--max-bounded-heap-mb") {
      out.maxBoundedHeapMb = parsePositiveInt(argv[++i], "--max-bounded-heap-mb");
    } else if (arg === "--max-server-heap-mb") {
      out.maxServerHeapMb = parsePositiveInt(argv[++i], "--max-server-heap-mb");
    } else {
      throw new Error(`Unknown argument: ${String(arg)}`);
    }
  }
  if (out.skipElectron && out.withElectron) {
    throw new Error("Cannot pass both --skip-electron and --with-electron");
  }
  return {
    help: out.help,
    json: out.json,
    ciSmoke: out.ciSmoke,
    ...(out.scenario ? { scenario: out.scenario } : {}),
    skipElectron: out.skipElectron || (out.ciSmoke && !out.withElectron),
    sessions: out.sessions ?? (out.ciSmoke ? 4 : 50),
    events: out.events ?? (out.ciSmoke ? 400 : 60000),
    streamLines: out.streamLines ?? (out.ciSmoke ? 2000 : 100000),
    soakRounds: out.soakRounds ?? (out.ciSmoke ? 2 : 6),
    maxBoundedHeapMb: out.maxBoundedHeapMb,
    maxServerHeapMb: out.maxServerHeapMb,
  };
}

export function computeLinearSlope(values) {
  if (!Array.isArray(values) || values.length < 2) return 0;
  const n = values.length;
  let sumX = 0;
  let sumY = 0;
  let sumXY = 0;
  let sumXX = 0;
  for (let i = 0; i < n; i += 1) {
    const y = values[i];
    if (typeof y !== "number" || !Number.isFinite(y)) {
      throw new Error(`Non-finite numeric value at index ${i} in computeLinearSlope`);
    }
    sumX += i;
    sumY += y;
    sumXY += i * y;
    sumXX += i * i;
  }
  const denom = n * sumXX - sumX * sumX;
  return denom === 0 ? 0 : (n * sumXY - sumX * sumY) / denom;
}

export function classifyElectronRole(pid, rootPid, command) {
  if (pid === rootPid) return "main";
  if (command.includes("--type=gpu-process")) return "gpu";
  if (command.includes("--type=renderer")) return "renderer";
  if (command.includes("--type=utility")) return "utility";
  return "other";
}

export function sampleProcessTree(rootPid, psOutputOverride = null) {
  const unavailable = {
    supported: false,
    totalRssBytes: null,
    totalRssMb: null,
    processCount: 0,
    byRoleMb: { main: null, gpu: null, renderer: null, utility: null, other: null },
    processes: [],
  };
  let output = psOutputOverride;
  if (output === null) {
    if (platform() === "win32") return unavailable;
    try {
      output = execFileSync("ps", ["-axo", "pid=,ppid=,rss=,command="], {
        encoding: "utf8",
        stdio: ["ignore", "pipe", "ignore"],
      });
    } catch {
      return unavailable;
    }
  }
  const byPid = new Map();
  const childrenOf = new Map();
  for (const line of output.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    const match = /^(\d+)\s+(\d+)\s+(\d+)\s+(.+)$/.exec(trimmed);
    if (!match) continue;
    const pid = Number(match[1]);
    const ppid = Number(match[2]);
    const rssKb = Number(match[3]);
    const command = match[4] ?? "";
    byPid.set(pid, { pid, ppid, rssBytes: rssKb * 1024, command });
    const list = childrenOf.get(ppid) ?? [];
    list.push(pid);
    childrenOf.set(ppid, list);
  }
  const visited = new Set();
  const queue = [rootPid];
  const processes = [];
  const roleBytes = { main: 0, gpu: 0, renderer: 0, utility: 0, other: 0 };
  let totalRssBytes = 0;

  while (queue.length > 0) {
    const pid = queue.shift();
    if (pid === undefined || visited.has(pid)) continue;
    visited.add(pid);
    const info = byPid.get(pid);
    if (info) {
      const role = classifyElectronRole(pid, rootPid, info.command);
      totalRssBytes += info.rssBytes;
      roleBytes[role] += info.rssBytes;
      processes.push({
        pid: info.pid,
        ppid: info.ppid,
        role,
        rssBytes: info.rssBytes,
        rssMb: toMb(info.rssBytes),
      });
    }
    for (const childPid of childrenOf.get(pid) ?? []) {
      if (!visited.has(childPid)) queue.push(childPid);
    }
  }

  if (processes.length === 0) return unavailable;

  return {
    supported: true,
    totalRssBytes,
    totalRssMb: toMb(totalRssBytes),
    processCount: processes.length,
    byRoleMb: {
      main: toMb(roleBytes.main),
      gpu: toMb(roleBytes.gpu),
      renderer: toMb(roleBytes.renderer),
      utility: toMb(roleBytes.utility),
      other: toMb(roleBytes.other),
    },
    processes,
  };
}

function runJsonChild(executable, args, opts = {}) {
  installCleanupHandlers();
  const timeoutMs = opts.timeoutMs ?? 60000;
  return new Promise((resolveRun, rejectRun) => {
    const child = spawn(executable, args, {
      cwd: opts.cwd ?? APP_DIR,
      env: { ...process.env, ...opts.env },
      detached: platform() !== "win32",
      stdio: ["pipe", "pipe", "pipe"],
    });
    const childPid = child.pid;
    if (childPid) activeChildPids.add(childPid);

    const stderrChunks = [];
    let settled = false;
    const rl = createInterface({ input: child.stdout });
    const finishKill = () => {
      if (childPid) {
        killProcessTree(childPid, "SIGTERM");
        killProcessTree(childPid, "SIGKILL");
        activeChildPids.delete(childPid);
      }
    };
    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      finishKill();
      rl.close();
      rejectRun(new Error(`Child probe timed out after ${timeoutMs}ms: ${stderrChunks.join("")}`));
    }, timeoutMs);

    const messages = [];
    rl.on("line", (line) => {
      if (!line.startsWith("__BENCH_JSON__:")) return;
      try {
        const parsed = JSON.parse(line.slice("__BENCH_JSON__:".length));
        messages.push(parsed);
        opts.onMessage?.(parsed, child);
      } catch (err) {
        process.stderr.write(`bench parse warning: ${String(err)}\n`);
      }
    });
    child.stderr.on("data", (chunk) => {
      stderrChunks.push(String(chunk));
    });
    child.on("error", (err) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      finishKill();
      rl.close();
      rejectRun(err);
    });
    child.on("close", (code, signal) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      if (childPid) activeChildPids.delete(childPid);
      rl.close();
      if (code !== 0) {
        rejectRun(
          new Error(
            `Child exited with code=${String(code)} signal=${String(signal)}: ${stderrChunks.join("").slice(0, 1000)}`,
          ),
        );
        return;
      }
      resolveRun({ messages, stderr: stderrChunks.join("") });
    });
  });
}

function buildServerProbeSource(serverModuleUrl) {
  return `
import { DatabaseSync } from "node:sqlite";
import { statSync } from "node:fs";
import { performance } from "node:perf_hooks";
import { startServer } from ${JSON.stringify(serverModuleUrl)};

function forceGc() {
  if (typeof global.gc === "function") {
    global.gc();
    global.gc();
  }
}

function snapshotMem() {
  const m = process.memoryUsage();
  return {
    rssBytes: m.rss,
    heapUsedBytes: m.heapUsed,
    heapTotalBytes: m.heapTotal,
    externalBytes: m.external,
    arrayBuffersBytes: m.arrayBuffers,
  };
}

function dbFileSizes(dbPath) {
  const sizeOf = (p) => {
    try { return statSync(p).size; } catch { return 0; }
  };
  return {
    dbBytes: sizeOf(dbPath),
    walBytes: sizeOf(dbPath + "-wal"),
    shmBytes: sizeOf(dbPath + "-shm"),
  };
}

function emit(payload) {
  process.stdout.write("__BENCH_JSON__:" + JSON.stringify(payload) + "\\n");
}

function createIsolatedAfInvoker(stateRoot) {
  const emptyBoard = JSON.stringify({
    schema: "af-board/1",
    state_root: stateRoot,
    projects: [],
  });
  return {
    resolveStateRoot: async () => stateRoot,
    af: async (call) => {
      if (call.argv[0] === "status" && call.argv.includes("--watch")) {
        return new Promise((resolveWatch) => {
          const done = () => resolveWatch({ code: 0, stdout: "", stderr: "", timedOut: false });
          if (call.signal?.aborted) {
            done();
            return;
          }
          call.signal?.addEventListener("abort", done, { once: true });
        });
      }
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        return { code: 0, stdout: emptyBoard + "\\n", stderr: "", timedOut: false };
      }
      if (call.argv[0] === "host" && call.argv[1] === "id") {
        return { code: 0, stdout: "bench-host\\n", stderr: "", timedOut: false };
      }
      return { code: 0, stdout: '{"ok":true}\\n', stderr: "", timedOut: false };
    },
  };
}

let serverRef = null;
const abortAndExit = () => {
  const closePromise = serverRef ? serverRef.close().catch(() => undefined) : Promise.resolve();
  closePromise.finally(() => process.exit(0));
};
const watchdog = setTimeout(() => process.exit(1), 85000);
watchdog.unref?.();

const stdinTokens = [];
let stdinWaiter = null;
let stdinBuf = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk) => {
  stdinBuf += chunk;
  const lines = stdinBuf.split(/\\r?\\n/);
  stdinBuf = lines.pop() ?? "";
  for (const line of lines) {
    if (!line) continue;
    if (stdinWaiter) {
      const fn = stdinWaiter;
      stdinWaiter = null;
      fn(line);
    } else {
      stdinTokens.push(line);
    }
  }
});
process.stdin.on("end", abortAndExit);
process.stdin.on("close", abortAndExit);

function waitContinue() {
  if (stdinTokens.length > 0) return Promise.resolve(stdinTokens.shift());
  return new Promise((resolveWait) => {
    stdinWaiter = resolveWait;
  });
}

const cfg = JSON.parse(process.env.AFDESK_MEM_SERVER_CFG ?? "{}");
const server = await startServer({
  port: 0,
  dataDir: cfg.dataDir,
  userHome: cfg.userHome,
  projectsDir: cfg.projectsDir,
  token: cfg.token,
  runner: false,
  secrets: "memory",
  builtinProviders: false,
  enableFakeProvider: true,
  checkSetupOnStart: false,
  github: { sync: false },
  afInvoker: createIsolatedAfInvoker(cfg.afStateRoot),
  log: () => {},
});
serverRef = server;

try {
  forceGc();
  emit({ stage: "cold_idle", pid: process.pid, mem: snapshotMem(), db: dbFileSizes(server.paths.db) });
  await waitContinue();

  const rawDb = new DatabaseSync(server.paths.db);
  const nowIso = new Date().toISOString();
  const seedStart = performance.now();
  rawDb.exec("BEGIN");
  const insertSession = rawDb.prepare(
    "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, title, provider, autonomy, plan_mode, status, cwd, root_thread_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
  );
  const insertThread = rawDb.prepare(
    "INSERT INTO threads (session_id, id, title, created_at) VALUES (?, ?, ?, ?)"
  );
  const insertTurn = rawDb.prepare(
    "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at) VALUES (?, ?, ?, ?, ?, ?)"
  );
  const insertItem = rawDb.prepare(
    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
  );
  const detailPad = "x".repeat(160);
  const itemsPerSession = Math.max(4, Math.min(40, Math.floor(cfg.events / Math.max(1, cfg.sessions))));

  for (let s = 0; s < cfg.sessions; s += 1) {
    const sid = "bench-sess-" + s;
    const tid = "thr-" + s;
    const turnId = "turn-" + s;
    insertSession.run(
      sid,
      null,
      "agent",
      JSON.stringify({ kind: "user" }),
      "Soak benchmark session " + s,
      "bench:soak:" + s,
      JSON.stringify({ projectId: null, area: "soak" }),
      "Bench Session " + s,
      "fake",
      "supervised",
      0,
      s < 10 ? "running" : "completed",
      cfg.dataDir,
      tid,
      nowIso,
      nowIso
    );
    insertThread.run(sid, tid, "Bench Thread " + s, nowIso);
    insertTurn.run(sid, turnId, tid, "completed", nowIso, nowIso);
    for (let k = 0; k < itemsPerSession; k += 1) {
      insertItem.run(
        sid,
        "item-" + s + "-" + k,
        tid,
        turnId,
        k,
        "message",
        "completed",
        JSON.stringify({
          id: "item-" + s + "-" + k,
          kind: "message",
          role: k % 2 === 0 ? "user" : "assistant",
          status: "completed",
          text: "Bench message " + k + " " + detailPad,
        }),
        nowIso,
        nowIso
      );
    }
  }
  const insertEvent = rawDb.prepare(
    "INSERT INTO events (session_id, type, payload, ts) VALUES (?, ?, ?, ?)"
  );
  for (let e = 0; e < cfg.events; e += 1) {
    const sid = "bench-sess-" + (e % cfg.sessions);
    insertEvent.run(
      sid,
      "pty.exited",
      JSON.stringify({ ptyId: "pty-" + e, exitCode: 0 }),
      nowIso
    );
  }
  rawDb.exec("COMMIT");
  const seedMs = performance.now() - seedStart;
  rawDb.close();

  const rounds = [];
  for (let r = 0; r < cfg.soakRounds; r += 1) {
    const seqBefore = server.store.headSeq();
    const appendBatch = [];
    for (let i = 0; i < 200; i += 1) {
      appendBatch.push({
        type: "pty.exited",
        sessionId: "bench-sess-" + (i % cfg.sessions),
        payload: { ptyId: "pty-r" + r + "-" + i, exitCode: 0 },
      });
    }
    server.store.append(appendBatch);
    const replayed = server.store.listAfter(seqBefore);

    const snapStart = performance.now();
    const snapRes = await fetch(server.url + "/api/snapshot", {
      headers: { authorization: "Bearer " + cfg.token },
    });
    const snapText = await snapRes.text();
    const snapshotMs = performance.now() - snapStart;
    if (!snapRes.ok) throw new Error("GET /api/snapshot failed: " + snapRes.status);

    const detailSid = "bench-sess-" + (r % cfg.sessions);
    const detailStart = performance.now();
    const detailRes = await fetch(server.url + "/api/sessions/" + detailSid, {
      headers: { authorization: "Bearer " + cfg.token },
    });
    const detailText = await detailRes.text();
    const detailMs = performance.now() - detailStart;
    if (!detailRes.ok) throw new Error("GET /api/sessions/" + detailSid + " failed: " + detailRes.status);

    const preGcMem = snapshotMem();
    forceGc();
    const postGcMem = snapshotMem();
    rounds.push({
      round: r + 1,
      replayedEvents: replayed.length,
      snapshotStatus: snapRes.status,
      snapshotBytes: Buffer.byteLength(snapText),
      snapshotMs: Math.round(snapshotMs * 100) / 100,
      detailBytes: Buffer.byteLength(detailText),
      detailMs: Math.round(detailMs * 100) / 100,
      preGcMem,
      postGcMem,
    });
    emit({ stage: "soak_round", round: r + 1, pid: process.pid, mem: postGcMem });
    await waitContinue();
  }

  emit({
    stage: "done",
    pid: process.pid,
    seedMs: Math.round(seedMs * 100) / 100,
    seededItems: cfg.sessions * itemsPerSession,
    dbAfterSoak: dbFileSizes(server.paths.db),
    rounds,
    finalMem: snapshotMem(),
  });
} finally {
  clearTimeout(watchdog);
  await server.close();
  process.stdin.pause();
}
process.exit(0);
`;
}

export async function measureRealServerSoak({
  sessions = 50,
  events = 60000,
  soakRounds = 6,
} = {}) {
  const workDir = createManagedTempDir("afdesk-mem-server-");
  const dataDir = join(workDir, "home");
  const userHome = join(workDir, "user-home");
  const projectsDir = join(workDir, "projects");
  const afStateRoot = join(workDir, "af-state");
  const probeScript = join(workDir, "server-probe.mjs");
  const serverModuleUrl = pathToFileURL(join(APP_DIR, "apps/server/src/server.ts")).href;
  const token = `bench_${randomBytes(12).toString("hex")}`;
  writeFileSync(probeScript, buildServerProbeSource(serverModuleUrl), { mode: 0o600 });

  let coldIdlePs = null;
  const roundPsSamples = [];
  try {
    const { messages } = await runJsonChild(
      process.execPath,
      ["--expose-gc", "--import", "tsx", probeScript],
      {
        cwd: APP_DIR,
        timeoutMs: 90000,
        env: {
          HOME: userHome,
          CODEDEN_HOME: dataDir,
          CODEDEN_BUILTIN_PROVIDERS: "0",
          CODEDEN_UPDATE_CHECK: "0",
          CODEDEN_GITHUB_SYNC: "0",
          AFDESK_MEM_SERVER_CFG: JSON.stringify({
            dataDir,
            userHome,
            projectsDir,
            afStateRoot,
            token,
            sessions,
            events,
            soakRounds,
          }),
        },
        onMessage: (msg, child) => {
          if (msg.stage === "cold_idle") {
            coldIdlePs = sampleProcessTree(msg.pid);
            child.stdin.write("next\n");
          } else if (msg.stage === "soak_round") {
            roundPsSamples.push({ round: msg.round, ps: sampleProcessTree(msg.pid) });
            child.stdin.write("next\n");
          }
        },
      },
    );

    const cold = messages.find((m) => m.stage === "cold_idle");
    const done = messages.find((m) => m.stage === "done");
    if (!cold || !done) {
      throw new Error("Server memory probe did not complete cleanly");
    }

    const postGcHeaps = done.rounds.map((r) => r.postGcMem.heapUsedBytes);
    const postGcRss = done.rounds.map((r) => r.postGcMem.rssBytes);
    const peakHeapBytes = Math.max(...done.rounds.map((r) => r.preGcMem.heapUsedBytes));
    const peakRssBytes = Math.max(...done.rounds.map((r) => r.preGcMem.rssBytes));
    const heapSlopeBytesPerRound = computeLinearSlope(postGcHeaps);
    const rssSlopeBytesPerRound = computeLinearSlope(postGcRss);

    return {
      status: "ok",
      config: { sessions, events, soakRounds },
      seedMs: done.seedMs,
      seededItems: done.seededItems,
      coldIdle: {
        ...cold.mem,
        rssMb: toMb(cold.mem.rssBytes),
        heapUsedMb: toMb(cold.mem.heapUsedBytes),
        heapTotalMb: toMb(cold.mem.heapTotalBytes),
        externalMb: toMb(cold.mem.externalBytes),
        arrayBuffersMb: toMb(cold.mem.arrayBuffersBytes),
        osPsRssMb: coldIdlePs?.supported ? coldIdlePs.totalRssMb : null,
      },
      activeSoak: {
        peakHeapUsedBytes: peakHeapBytes,
        peakHeapUsedMb: toMb(peakHeapBytes),
        peakRssBytes,
        peakRssMb: toMb(peakRssBytes),
        finalPostGcHeapUsedBytes: done.finalMem.heapUsedBytes,
        finalPostGcHeapUsedMb: toMb(done.finalMem.heapUsedBytes),
        finalPostGcRssBytes: done.finalMem.rssBytes,
        finalPostGcRssMb: toMb(done.finalMem.rssBytes),
        finalOsPsRssMb: roundPsSamples.at(-1)?.ps.supported
          ? roundPsSamples.at(-1).ps.totalRssMb
          : null,
        heapSlopeMbPerRound: roundNum(heapSlopeBytesPerRound / BYTES_PER_MIB, 4),
        rssSlopeMbPerRound: roundNum(rssSlopeBytesPerRound / BYTES_PER_MIB, 4),
        lastSnapshotBytes: done.rounds.at(-1)?.snapshotBytes ?? 0,
        lastSnapshotMs: done.rounds.at(-1)?.snapshotMs ?? 0,
        lastSessionDetailBytes: done.rounds.at(-1)?.detailBytes ?? 0,
        lastSessionDetailMs: done.rounds.at(-1)?.detailMs ?? 0,
        dbAfterSoakMb: {
          db: toMb(done.dbAfterSoak.dbBytes),
          wal: toMb(done.dbAfterSoak.walBytes),
          shm: toMb(done.dbAfterSoak.shmBytes),
        },
        rounds: done.rounds.map((r, idx) => ({
          round: r.round,
          replayedEvents: r.replayedEvents,
          snapshotMs: r.snapshotMs,
          snapshotBytes: r.snapshotBytes,
          detailMs: r.detailMs,
          detailBytes: r.detailBytes,
          preGcHeapUsedMb: toMb(r.preGcMem.heapUsedBytes),
          postGcHeapUsedMb: toMb(r.postGcMem.heapUsedBytes),
          postGcRssMb: toMb(r.postGcMem.rssBytes),
          osPsRssMb: roundPsSamples[idx]?.ps.supported ? roundPsSamples[idx].ps.totalRssMb : null,
        })),
      },
    };
  } finally {
    removeManagedTempDir(workDir);
  }
}

function buildStreamProbeSource() {
  return `
function forceGc() {
  if (typeof global.gc === "function") {
    global.gc();
    global.gc();
  }
}

function mem() {
  const m = process.memoryUsage();
  return {
    rssBytes: m.rss,
    heapUsedBytes: m.heapUsed,
    heapTotalBytes: m.heapTotal,
    externalBytes: m.external,
    arrayBuffersBytes: m.arrayBuffers,
  };
}

class BoundedLruRingStore {
  constructor(maxSessions, maxLinesPerSession) {
    this.maxSessions = maxSessions;
    this.maxLinesPerSession = maxLinesPerSession;
    this.map = new Map();
    this.evictedSessions = 0;
    this.evictedLines = 0;
  }

  push(sessionId, line) {
    let ring = this.map.get(sessionId);
    if (ring) {
      this.map.delete(sessionId);
      this.map.set(sessionId, ring);
    } else {
      if (this.map.size >= this.maxSessions) {
        const oldestKey = this.map.keys().next().value;
        const oldestRing = this.map.get(oldestKey);
        this.map.delete(oldestKey);
        this.evictedSessions += 1;
        this.evictedLines += oldestRing ? oldestRing.count : 0;
      }
      ring = { buf: new Array(this.maxLinesPerSession), head: 0, count: 0 };
      this.map.set(sessionId, ring);
    }
    if (ring.count < this.maxLinesPerSession) {
      ring.buf[(ring.head + ring.count) % this.maxLinesPerSession] = line;
      ring.count += 1;
    } else {
      ring.buf[ring.head] = line;
      ring.head = (ring.head + 1) % this.maxLinesPerSession;
      this.evictedLines += 1;
    }
  }

  retainedLines() {
    let total = 0;
    for (const ring of this.map.values()) total += ring.count;
    return total;
  }
}

const cfg = JSON.parse(process.env.AFDESK_MEM_STREAM_CFG ?? "{}");
const pad = "payload-chunk-".repeat(14);
const linesPerSession = Math.max(1, Math.ceil(cfg.streamLines / cfg.sessions));
const sessionIdFor = (i) => "s-" + Math.min(cfg.sessions - 1, Math.floor(i / linesPerSession));
const makeLine = (i, sid) => JSON.stringify({ seq: i, sid, ts: 1732440000000 + i, msg: pad + i });

forceGc();
const baseline = mem();

if (cfg.mode === "unbounded") {
  const store = new Map();
  for (let i = 0; i < cfg.streamLines; i += 1) {
    const sid = sessionIdFor(i);
    let arr = store.get(sid);
    if (!arr) {
      arr = [];
      store.set(sid, arr);
    }
    arr.push(makeLine(i, sid));
  }
  forceGc();
  const after = mem();
  let retainedLines = 0;
  for (const arr of store.values()) retainedLines += arr.length;
  process.stdout.write("__BENCH_JSON__:" + JSON.stringify({
    baseline,
    after,
    heapDeltaBytes: after.heapUsedBytes - baseline.heapUsedBytes,
    rssDeltaBytes: after.rssBytes - baseline.rssBytes,
    retainedLines,
    retainedSessions: store.size,
  }) + "\\n");
} else {
  const maxSessions = Math.min(10, cfg.sessions);
  const maxLinesPerSession = 500;
  const bounded = new BoundedLruRingStore(maxSessions, maxLinesPerSession);
  for (let i = 0; i < cfg.streamLines; i += 1) {
    const sid = sessionIdFor(i);
    bounded.push(sid, makeLine(i, sid));
  }
  forceGc();
  const after = mem();
  process.stdout.write("__BENCH_JSON__:" + JSON.stringify({
    baseline,
    after,
    heapDeltaBytes: after.heapUsedBytes - baseline.heapUsedBytes,
    rssDeltaBytes: after.rssBytes - baseline.rssBytes,
    retainedLines: bounded.retainedLines(),
    retainedSessions: bounded.map.size,
    evictedLines: bounded.evictedLines,
    evictedSessions: bounded.evictedSessions,
    capSessions: maxSessions,
    capLinesPerSession: maxLinesPerSession,
  }) + "\\n");
}
`;
}

export async function measureStreamMemoryComparison({ sessions = 50, streamLines = 100000 } = {}) {
  const workDir = createManagedTempDir("afdesk-mem-stream-");
  const probeScript = join(workDir, "stream-probe.mjs");
  writeFileSync(probeScript, buildStreamProbeSource(), { mode: 0o600 });
  try {
    const unboundedRun = await runJsonChild(process.execPath, ["--expose-gc", probeScript], {
      cwd: workDir,
      timeoutMs: 60000,
      env: {
        AFDESK_MEM_STREAM_CFG: JSON.stringify({ mode: "unbounded", sessions, streamLines }),
      },
    });
    const boundedRun = await runJsonChild(process.execPath, ["--expose-gc", probeScript], {
      cwd: workDir,
      timeoutMs: 60000,
      env: {
        AFDESK_MEM_STREAM_CFG: JSON.stringify({ mode: "bounded", sessions, streamLines }),
      },
    });
    const uRaw = unboundedRun.messages[0];
    const bRaw = boundedRun.messages[0];
    if (!uRaw || !bRaw) throw new Error("Stream memory probe produced no output");
    const unboundedDelta = uRaw.heapDeltaBytes;
    const boundedDelta = bRaw.heapDeltaBytes;
    const heapReductionBytes = unboundedDelta - boundedDelta;
    const heapReductionPct =
      unboundedDelta > 0 ? roundNum((heapReductionBytes / unboundedDelta) * 100, 2) : 0;

    return {
      status: "ok",
      kind: "synthetic_stream_model",
      config: { sessions, streamLines },
      unbounded: {
        ...uRaw.after,
        heapDeltaBytes: uRaw.heapDeltaBytes,
        rssDeltaBytes: uRaw.rssDeltaBytes,
        retainedLines: uRaw.retainedLines,
        retainedSessions: uRaw.retainedSessions,
        rssMb: toMb(uRaw.after.rssBytes),
        heapUsedMb: toMb(uRaw.after.heapUsedBytes),
        heapDeltaMb: toMb(uRaw.heapDeltaBytes),
      },
      bounded: {
        ...bRaw.after,
        heapDeltaBytes: bRaw.heapDeltaBytes,
        rssDeltaBytes: bRaw.rssDeltaBytes,
        retainedLines: bRaw.retainedLines,
        retainedSessions: bRaw.retainedSessions,
        evictedLines: bRaw.evictedLines,
        evictedSessions: bRaw.evictedSessions,
        capSessions: bRaw.capSessions,
        capLinesPerSession: bRaw.capLinesPerSession,
        rssMb: toMb(bRaw.after.rssBytes),
        heapUsedMb: toMb(bRaw.after.heapUsedBytes),
        heapDeltaMb: toMb(bRaw.heapDeltaBytes),
      },
      comparison: {
        heapReductionBytes,
        heapReductionMb: toMb(heapReductionBytes),
        heapReductionPct,
        rssSavedMb: roundNum(toMb(uRaw.after.rssBytes - bRaw.after.rssBytes), 2),
      },
    };
  } finally {
    removeManagedTempDir(workDir);
  }
}

export function findLocalElectronBinary(appDir = APP_DIR) {
  try {
    const req = createRequire(join(appDir, "package.json"));
    const resolved = req("electron");
    if (typeof resolved === "string" && existsSync(resolved)) return resolved;
  } catch (err) {
    if (err && typeof err === "object" && "code" in err && err.code !== "MODULE_NOT_FOUND") {
      process.stderr.write(`electron resolve warning: ${String(err)}\n`);
    }
  }
  const candidate = join(appDir, "node_modules/.bin/electron");
  if (existsSync(candidate)) return candidate;
  return null;
}

function buildElectronProbeMainSource() {
  return `
import { app, BrowserWindow } from "electron";

const watchdog = setTimeout(() => app.exit(1), 25000);
watchdog.unref?.();

const stdinTokens = [];
let stdinWaiter = null;
let stdinBuf = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk) => {
  stdinBuf += chunk;
  const lines = stdinBuf.split(/\\r?\\n/);
  stdinBuf = lines.pop() ?? "";
  for (const line of lines) {
    if (!line) continue;
    if (stdinWaiter) {
      const fn = stdinWaiter;
      stdinWaiter = null;
      fn(line);
    } else {
      stdinTokens.push(line);
    }
  }
});
process.stdin.on("end", () => app.exit(0));
process.stdin.on("close", () => app.exit(0));

function emit(payload) {
  process.stdout.write("__BENCH_JSON__:" + JSON.stringify(payload) + "\\n");
}

function waitToken(expected) {
  const pull = () => {
    while (stdinTokens.length > 0) {
      const tok = stdinTokens.shift();
      if (tok === expected) return true;
    }
    return false;
  };
  if (pull()) return Promise.resolve();
  return new Promise((resolveWait) => {
    const check = (tok) => {
      if (tok === expected) {
        resolveWait();
      } else {
        stdinWaiter = check;
      }
    };
    stdinWaiter = check;
  });
}

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

function summarizeAppMetrics() {
  return app.getAppMetrics().map((m) => ({
    pid: m.pid,
    type: m.type,
    workingSetKb: m.memory?.workingSetSize ?? 0,
  }));
}

app.on("window-all-closed", (event) => {
  event.preventDefault();
});

const html = "<!doctype html><html><head><meta charset=utf-8><style>body{font-family:sans-serif;margin:0;padding:12px}.row{padding:4px;border-bottom:1px solid #ddd}</style></head><body><canvas id=c width=1024 height=512></canvas><div id=root></div><script>const root=document.getElementById('root');const frag=document.createDocumentFragment();for(let i=0;i<2500;i++){const d=document.createElement('div');d.className='row';d.textContent='Session #'+i+' status=running payload='+'x'.repeat(120);frag.appendChild(d);}root.appendChild(frag);const ctx=document.getElementById('c').getContext('2d');ctx.fillStyle='#2563eb';ctx.fillRect(0,0,1024,512);</script></body></html>";

app.whenReady().then(async () => {
  const win = new BrowserWindow({
    width: 1280,
    height: 800,
    show: false,
    paintWhenInitiallyHidden: true,
    webPreferences: {
      contextIsolation: true,
      sandbox: true,
      nodeIntegration: false,
    },
  });
  await win.loadURL("data:text/html;charset=utf-8," + encodeURIComponent(html));
  await sleep(800);
  emit({
    stage: "window_open",
    pid: process.pid,
    electronVersion: process.versions.electron,
    chromeVersion: process.versions.chrome,
    appMetrics: summarizeAppMetrics(),
  });
  await waitToken("hide");

  win.hide();
  await sleep(600);
  emit({
    stage: "window_hidden",
    pid: process.pid,
    appMetrics: summarizeAppMetrics(),
  });
  await waitToken("destroy");

  win.destroy();
  await sleep(1500);
  emit({
    stage: "window_destroyed",
    pid: process.pid,
    appMetrics: summarizeAppMetrics(),
  });
  await waitToken("quit");
  clearTimeout(watchdog);
  app.exit(0);
}).catch((err) => {
  process.stderr.write(String(err) + "\\n");
  app.exit(1);
});
`;
}

export async function measureElectronLifecycle({ skipElectron = false, electronBinOverride } = {}) {
  if (skipElectron) {
    return { status: "skipped", reason: "skip_electron_flag" };
  }
  const electronBin =
    electronBinOverride !== undefined ? electronBinOverride : findLocalElectronBinary();
  if (!electronBin) {
    return { status: "unavailable", reason: "electron_binary_not_found" };
  }
  const workDir = createManagedTempDir("afdesk-mem-electron-");
  writeFileSync(
    join(workDir, "package.json"),
    JSON.stringify({ name: "afdesk-mem-electron-probe", type: "module", main: "main.mjs" }),
    { mode: 0o600 },
  );
  writeFileSync(join(workDir, "main.mjs"), buildElectronProbeMainSource(), { mode: 0o600 });

  const stages = {};
  let electronVersion = null;
  let chromeVersion = null;
  try {
    await runJsonChild(electronBin, [workDir], {
      cwd: workDir,
      timeoutMs: 30000,
      env: { ELECTRON_ENABLE_LOGGING: "0" },
      onMessage: (msg, child) => {
        if (msg.stage === "window_open") {
          electronVersion = msg.electronVersion ?? null;
          chromeVersion = msg.chromeVersion ?? null;
          stages.windowOpen = { ps: sampleProcessTree(msg.pid), appMetrics: msg.appMetrics };
          child.stdin.write("hide\n");
        } else if (msg.stage === "window_hidden") {
          stages.windowHidden = { ps: sampleProcessTree(msg.pid), appMetrics: msg.appMetrics };
          child.stdin.write("destroy\n");
        } else if (msg.stage === "window_destroyed") {
          stages.windowDestroyed = { ps: sampleProcessTree(msg.pid), appMetrics: msg.appMetrics };
          child.stdin.write("quit\n");
        }
      },
    });

    if (!stages.windowOpen || !stages.windowHidden || !stages.windowDestroyed) {
      return {
        status: "unavailable",
        reason: "incomplete_electron_stages",
        stagesCaptured: Object.keys(stages),
      };
    }

    if (
      !stages.windowOpen.ps.supported ||
      !stages.windowHidden.ps.supported ||
      !stages.windowDestroyed.ps.supported
    ) {
      return {
        status: "unavailable",
        reason: "ps_sampling_unavailable",
        electronBinary: electronBin,
        electronVersion,
        chromeVersion,
      };
    }

    const openTotalMb = stages.windowOpen.ps.totalRssMb;
    const hiddenTotalMb = stages.windowHidden.ps.totalRssMb;
    const destroyedTotalMb = stages.windowDestroyed.ps.totalRssMb;

    return {
      status: "ok",
      electronBinary: electronBin,
      electronVersion,
      chromeVersion,
      stages: {
        windowOpen: stages.windowOpen.ps,
        windowHidden: stages.windowHidden.ps,
        windowDestroyed: stages.windowDestroyed.ps,
      },
      reclamation: {
        hiddenVsOpenDeltaMb: roundNum(openTotalMb - hiddenTotalMb, 2),
        destroyedVsOpenSavedMb: roundNum(openTotalMb - destroyedTotalMb, 2),
        destroyedVsHiddenSavedMb: roundNum(hiddenTotalMb - destroyedTotalMb, 2),
        rendererReclaimedMb: roundNum(
          stages.windowOpen.ps.byRoleMb.renderer - stages.windowDestroyed.ps.byRoleMb.renderer,
          2,
        ),
      },
    };
  } catch (error) {
    return {
      status: "unavailable",
      reason: "electron_launch_failed",
      electronBinary: electronBin,
      error: error instanceof Error ? error.message : String(error),
    };
  } finally {
    removeManagedTempDir(workDir);
  }
}

export function evaluateThresholds(
  { serverSoak, streamComparison },
  { maxBoundedHeapMb = 256, maxServerHeapMb = 512 } = {},
) {
  const failures = [];
  if (streamComparison.bounded.heapUsedMb > maxBoundedHeapMb) {
    failures.push(
      `bounded_heap_exceeded:${streamComparison.bounded.heapUsedMb}MB>${maxBoundedHeapMb}MB`,
    );
  }
  if (serverSoak.activeSoak.finalPostGcHeapUsedMb > maxServerHeapMb) {
    failures.push(
      `server_heap_exceeded:${serverSoak.activeSoak.finalPostGcHeapUsedMb}MB>${maxServerHeapMb}MB`,
    );
  }
  return {
    maxBoundedHeapMb,
    maxServerHeapMb,
    boundedWithinThreshold: failures.length === 0,
    failures,
  };
}

export async function runMemoryBenchmark(opts = {}) {
  const cfg = {
    sessions: opts.sessions ?? 50,
    events: opts.events ?? 60000,
    streamLines: opts.streamLines ?? 100000,
    soakRounds: opts.soakRounds ?? 6,
    skipElectron: opts.skipElectron ?? false,
    maxBoundedHeapMb: opts.maxBoundedHeapMb ?? 256,
    maxServerHeapMb: opts.maxServerHeapMb ?? 512,
  };

  const serverSoak = await measureRealServerSoak({
    sessions: cfg.sessions,
    events: cfg.events,
    soakRounds: cfg.soakRounds,
  });
  const streamComparison = await measureStreamMemoryComparison({
    sessions: cfg.sessions,
    streamLines: cfg.streamLines,
  });
  const electronLifecycle = await measureElectronLifecycle({
    skipElectron: cfg.skipElectron,
  });

  const thresholds = evaluateThresholds(
    { serverSoak, streamComparison },
    { maxBoundedHeapMb: cfg.maxBoundedHeapMb, maxServerHeapMb: cfg.maxServerHeapMb },
  );

  return {
    schemaVersion: "desk-memory-bench/1",
    capturedAt: new Date().toISOString(),
    environment: {
      nodeVersion: process.version,
      platform: platform(),
      arch: arch(),
      cpuModel: cpus()[0]?.model ?? "unknown",
      cpuCount: cpus().length,
      totalMemoryGb: roundNum(totalmem() / (1024 * 1024 * 1024), 2),
    },
    config: cfg,
    serverSoak,
    streamComparison,
    electronLifecycle,
    thresholds,
  };
}

export function formatHumanReport(report) {
  const psOrNa = (v) => (v === null || v === undefined ? "n/a" : `${v} MB`);
  const signedDelta = (delta) => `${delta > 0 ? "+" : ""}${delta} MB`;
  const lines = [
    `AgentFlow Memory Benchmark (${report.schemaVersion})`,
    `Host: ${report.environment.cpuModel} (${report.environment.cpuCount} cores, ${report.environment.totalMemoryGb} GB) | Node ${report.environment.nodeVersion} | ${report.environment.platform}/${report.environment.arch}`,
    "",
    "1) Real Server Cold-Idle vs Active Soak (SQLite WAL + /api/snapshot + /api/sessions/:id + EventStore.listAfter):",
    `   Cold Idle   : RSS ${report.serverSoak.coldIdle.rssMb} MB (ps ${psOrNa(report.serverSoak.coldIdle.osPsRssMb)}) | HeapUsed ${report.serverSoak.coldIdle.heapUsedMb} MB`,
    `   Active Peak : RSS ${report.serverSoak.activeSoak.peakRssMb} MB | HeapUsed ${report.serverSoak.activeSoak.peakHeapUsedMb} MB`,
    `   Post-GC End : RSS ${report.serverSoak.activeSoak.finalPostGcRssMb} MB (ps ${psOrNa(report.serverSoak.activeSoak.finalOsPsRssMb)}) | HeapUsed ${report.serverSoak.activeSoak.finalPostGcHeapUsedMb} MB`,
    `   GC Slope    : Heap ${report.serverSoak.activeSoak.heapSlopeMbPerRound} MB/round | RSS ${report.serverSoak.activeSoak.rssSlopeMbPerRound} MB/round`,
    "",
    `2) Synthetic Stream Model (${report.streamComparison.config.streamLines} lines across ${report.streamComparison.config.sessions} sessions):`,
    `   Unbounded Array : HeapDelta ${report.streamComparison.unbounded.heapDeltaMb} MB | HeapUsed ${report.streamComparison.unbounded.heapUsedMb} MB | RSS ${report.streamComparison.unbounded.rssMb} MB | Retained ${report.streamComparison.unbounded.retainedLines} lines`,
    `   Bounded Ring+LRU: HeapDelta ${report.streamComparison.bounded.heapDeltaMb} MB | HeapUsed ${report.streamComparison.bounded.heapUsedMb} MB | RSS ${report.streamComparison.bounded.rssMb} MB | Retained ${report.streamComparison.bounded.retainedLines} lines`,
    `   Delta (B - U)   : ${signedDelta(-report.streamComparison.comparison.heapReductionMb)} heap delta (${report.streamComparison.comparison.heapReductionPct}% reduction) | RSS ${signedDelta(-report.streamComparison.comparison.rssSavedMb)}`,
    "",
    "3) Electron Main + BrowserWindow Lifecycle:",
  ];
  if (report.electronLifecycle.status === "ok") {
    const s = report.electronLifecycle.stages;
    lines.push(
      `   Electron ${report.electronLifecycle.electronVersion} (Chromium ${report.electronLifecycle.chromeVersion})`,
      `   Window Open      : Total ${s.windowOpen.totalRssMb} MB (Main ${s.windowOpen.byRoleMb.main}, GPU ${s.windowOpen.byRoleMb.gpu}, Renderer ${s.windowOpen.byRoleMb.renderer}, Utility ${s.windowOpen.byRoleMb.utility})`,
      `   Window Hidden    : Total ${s.windowHidden.totalRssMb} MB (Main ${s.windowHidden.byRoleMb.main}, GPU ${s.windowHidden.byRoleMb.gpu}, Renderer ${s.windowHidden.byRoleMb.renderer}, Utility ${s.windowHidden.byRoleMb.utility})`,
      `   Window Destroyed : Total ${s.windowDestroyed.totalRssMb} MB (Main ${s.windowDestroyed.byRoleMb.main}, GPU ${s.windowDestroyed.byRoleMb.gpu}, Renderer ${s.windowDestroyed.byRoleMb.renderer}, Utility ${s.windowDestroyed.byRoleMb.utility})`,
      `   Reclaimed        : Destroyed vs Open ${signedDelta(-report.electronLifecycle.reclamation.destroyedVsOpenSavedMb)} (Renderer ${signedDelta(-report.electronLifecycle.reclamation.rendererReclaimedMb)})`,
    );
  } else {
    lines.push(
      `   Status: ${report.electronLifecycle.status} (${report.electronLifecycle.reason})`,
    );
  }
  return lines.join("\n");
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  if (args.help) {
    process.stdout.write(`${usageText()}\n`);
    return;
  }
  if (args.scenario) {
    const botReport = runBotsMemoryBench({ scenario: args.scenario });
    process.stdout.write(`${JSON.stringify(botReport, null, 2)}\n`);
    if (!botReport.passed) {
      process.exitCode = 1;
    }
    return;
  }
  const report = await runMemoryBenchmark(args);
  if (args.json) {
    process.stdout.write(`${JSON.stringify(report, null, 2)}\n`);
  } else {
    process.stdout.write(`${formatHumanReport(report)}\n`);
  }
  if (!report.thresholds.boundedWithinThreshold) {
    process.exitCode = 1;
  }
}

const isEntrypoint =
  process.argv[1] !== undefined && resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isEntrypoint) {
  await main();
}
