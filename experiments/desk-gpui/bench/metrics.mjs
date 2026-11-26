import { execFile, execFileSync } from "node:child_process";
import { homedir, platform } from "node:os";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);
const BYTES_PER_MIB = 1024 * 1024;
const USER_HOME_DIR = homedir();

/**
 * Recursively sanitize local user home directory paths (`/Users/<user>/...` -> `$HOME/...`)
 * in strings, arrays, and plain objects before persisting benchmark artifacts.
 */
export function sanitizeHomePaths(value) {
  if (!USER_HOME_DIR || USER_HOME_DIR === "/") return value;
  if (typeof value === "string") {
    return value.replaceAll(USER_HOME_DIR, "$HOME");
  }
  if (Array.isArray(value)) {
    return value.map((item) => sanitizeHomePaths(item));
  }
  if (value && typeof value === "object") {
    const out = {};
    for (const [k, v] of Object.entries(value)) {
      out[k] = sanitizeHomePaths(v);
    }
    return out;
  }
  return value;
}

export function toMb(bytes) {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes)) return null;
  return Math.round((bytes / BYTES_PER_MIB) * 100) / 100;
}

export function roundNum(value, decimals = 2) {
  if (value === null || value === undefined || !Number.isFinite(value)) return null;
  const factor = 10 ** decimals;
  return Math.round(value * factor) / factor;
}

/**
 * Compute descriptive statistics (median, min, max, p95, mean) from finite numeric samples.
 */
export function summarizeSamples(values) {
  const clean = values.filter((v) => typeof v === "number" && Number.isFinite(v)).sort((a, b) => a - b);
  if (clean.length === 0) {
    return { n: 0, median: null, min: null, max: null, p95: null, mean: null };
  }
  const n = clean.length;
  const mid = Math.floor(n / 2);
  const median = n % 2 === 1 ? clean[mid] : (clean[mid - 1] + clean[mid]) / 2;
  const p95Idx = Math.min(n - 1, Math.ceil(0.95 * n) - 1);
  const sum = clean.reduce((acc, v) => acc + v, 0);
  return {
    n,
    median: roundNum(median),
    min: roundNum(clean[0]),
    max: roundNum(clean[n - 1]),
    p95: roundNum(clean[p95Idx]),
    mean: roundNum(sum / n),
  };
}

/**
 * List all live processes via `ps`.
 * Returns Map<pid, { pid, ppid, rssBytes, command }> and children Map<ppid, pid[]>.
 */
export function readProcessTable() {
  if (platform() === "win32") {
    throw new Error("macOS/POSIX ps is required for this benchmark harness");
  }
  const out = execFileSync("ps", ["-axo", "pid=,ppid=,rss=,command="], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "ignore"],
    maxBuffer: 8 * 1024 * 1024,
  });
  const byPid = new Map();
  const childrenOf = new Map();
  for (const line of out.split(/\r?\n/)) {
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
  return { byPid, childrenOf };
}

/**
 * Collect descendant PIDs starting from `rootPid`.
 */
export function collectProcessTree(rootPid, table = readProcessTable()) {
  const visited = new Set();
  const queue = [rootPid];
  const entries = [];
  while (queue.length > 0) {
    const pid = queue.shift();
    if (pid === undefined || visited.has(pid)) continue;
    visited.add(pid);
    const info = table.byPid.get(pid);
    if (info) entries.push(info);
    for (const childPid of table.childrenOf.get(pid) ?? []) {
      if (!visited.has(childPid)) queue.push(childPid);
    }
  }
  return entries;
}

/**
 * Measure macOS `phys_footprint` in bytes using `/usr/bin/footprint -f bytes -p <pid>`.
 * Returns Map<pid, number | null>.
 */
export async function measureMacOsFootprintBytes(pids) {
  const result = new Map();
  if (platform() !== "darwin" || pids.length === 0) return result;
  const unique = [...new Set(pids.filter((p) => Number.isInteger(p) && p > 0))];

  await Promise.all(
    unique.map(async (pid) => {
      try {
        const { stdout } = await execFileAsync("/usr/bin/footprint", ["-f", "bytes", "--noCategories", "-p", String(pid)], {
          timeout: 8000,
          maxBuffer: 2 * 1024 * 1024,
        });
        // Output header line: "<name> [<pid>]: 64-bit    Footprint: 12345678 B (16384 bytes per page)"
        const match = /Footprint:\s+(\d+)\s+B/i.exec(stdout);
        if (match) {
          result.set(pid, Number(match[1]));
          return;
        }
        // Fallback: look for "TOTAL" line if --noCategories still prints table
        const totalMatch = /^\s*(\d+)\s+B\s+\d+.*?TOTAL/im.exec(stdout);
        result.set(pid, totalMatch ? Number(totalMatch[1]) : null);
      } catch {
        result.set(pid, null);
      }
    }),
  );
  return result;
}

/**
 * Classify an Electron-family or Desk process into explicit benchmark roles.
 */
export function classifyDeskRole(info, { rootElectronPid = null, serverPid = null, runnerPid = null, gpuiPid = null } = {}) {
  const cmd = info.command;
  if (gpuiPid !== null && info.pid === gpuiPid) return "ui";
  if (serverPid !== null && info.pid === serverPid) return "server";
  if (runnerPid !== null && info.pid === runnerPid) return "runner";
  if (cmd.includes("dist/server.js") || cmd.includes("server.js --home")) return "server";
  if (cmd.includes("dist/runner.js") || cmd.includes("runner.js")) return "runner";
  if (rootElectronPid !== null && info.pid === rootElectronPid) return "ui_main";
  if (cmd.includes("--type=renderer")) return "ui_renderer";
  if (cmd.includes("--type=gpu-process")) return "gpu";
  if (cmd.includes("--type=utility")) return "utility";
  if (gpuiPid !== null && info.ppid === gpuiPid) return "ui_helper";
  return "other";
}

/**
 * Sample macOS RSS (`ps`) and `phys_footprint` (`/usr/bin/footprint`) across Electron/GPUI + Server + Runner.
 * Explicitly separates desktop client processes (UI + GPU + utility/other) from Server and Runner.
 */
export async function sampleDeskMemory({
  electronPid = null,
  gpuiPid = null,
  serverPid = null,
  runnerPid = null,
} = {}) {
  const table = readProcessTable();
  const collected = new Map();

  if (electronPid) {
    for (const entry of collectProcessTree(electronPid, table)) {
      collected.set(entry.pid, entry);
    }
  }
  if (gpuiPid) {
    for (const entry of collectProcessTree(gpuiPid, table)) {
      collected.set(entry.pid, entry);
    }
  }
  for (const explicitPid of [serverPid, runnerPid]) {
    if (explicitPid && !collected.has(explicitPid)) {
      const info = table.byPid.get(explicitPid);
      if (info) collected.set(explicitPid, info);
    }
  }

  const allEntries = [...collected.values()];
  const footprints = await measureMacOsFootprintBytes(allEntries.map((e) => e.pid));

  const roles = {
    ui_main: { rssBytes: 0, physFootprintBytes: 0, count: 0, footprintMissing: 0 },
    ui_renderer: { rssBytes: 0, physFootprintBytes: 0, count: 0, footprintMissing: 0 },
    ui: { rssBytes: 0, physFootprintBytes: 0, count: 0, footprintMissing: 0 },
    gpu: { rssBytes: 0, physFootprintBytes: 0, count: 0, footprintMissing: 0 },
    utility: { rssBytes: 0, physFootprintBytes: 0, count: 0, footprintMissing: 0 },
    other: { rssBytes: 0, physFootprintBytes: 0, count: 0, footprintMissing: 0 },
    server: { rssBytes: 0, physFootprintBytes: 0, count: 0, footprintMissing: 0 },
    runner: { rssBytes: 0, physFootprintBytes: 0, count: 0, footprintMissing: 0 },
  };

  const processes = [];
  for (const info of allEntries) {
    const role = classifyDeskRole(info, { rootElectronPid: electronPid, serverPid, runnerPid, gpuiPid });
    const fp = footprints.get(info.pid) ?? null;
    const bucket = roles[role] ?? roles.other;
    bucket.rssBytes += info.rssBytes;
    bucket.count += 1;
    if (fp !== null) bucket.physFootprintBytes += fp;
    else bucket.footprintMissing += 1;

    processes.push({
      pid: info.pid,
      ppid: info.ppid,
      role,
      rssBytes: info.rssBytes,
      rssMb: toMb(info.rssBytes),
      physFootprintBytes: fp,
      physFootprintMb: toMb(fp),
      command: sanitizeHomePaths(info.command).slice(0, 180),
    });
  }

  // Combined UI = ui_main + ui_renderer + ui (for GPUI)
  const uiRssBytes = roles.ui_main.rssBytes + roles.ui_renderer.rssBytes + roles.ui.rssBytes;
  const uiFpBytes =
    roles.ui_main.physFootprintBytes + roles.ui_renderer.physFootprintBytes + roles.ui.physFootprintBytes;
  const uiFpMissing =
    roles.ui_main.footprintMissing + roles.ui_renderer.footprintMissing + roles.ui.footprintMissing;
  const uiCount = roles.ui_main.count + roles.ui_renderer.count + roles.ui.count;

  const clientRssBytes = uiRssBytes + roles.gpu.rssBytes + roles.utility.rssBytes + roles.other.rssBytes;
  const clientFpBytes =
    uiFpBytes + roles.gpu.physFootprintBytes + roles.utility.physFootprintBytes + roles.other.physFootprintBytes;
  const clientFpMissing =
    uiFpMissing + roles.gpu.footprintMissing + roles.utility.footprintMissing + roles.other.footprintMissing;

  const totalWithBackendRssBytes = clientRssBytes + roles.server.rssBytes + roles.runner.rssBytes;
  const totalWithBackendFpBytes = clientFpBytes + roles.server.physFootprintBytes + roles.runner.physFootprintBytes;

  return {
    os: "macos",
    metricsSource: { rss: "ps -axo rss=", physFootprint: "/usr/bin/footprint -f bytes" },
    client: {
      uiMainRssMb: toMb(roles.ui_main.rssBytes),
      uiMainPhysFootprintMb: roles.ui_main.footprintMissing === 0 && roles.ui_main.count > 0 ? toMb(roles.ui_main.physFootprintBytes) : null,
      uiRendererRssMb: toMb(roles.ui_renderer.rssBytes),
      uiRendererPhysFootprintMb: roles.ui_renderer.footprintMissing === 0 && roles.ui_renderer.count > 0 ? toMb(roles.ui_renderer.physFootprintBytes) : null,
      uiRssMb: toMb(uiRssBytes),
      uiPhysFootprintMb: uiFpMissing === 0 && uiCount > 0 ? toMb(uiFpBytes) : null,
      gpuRssMb: toMb(roles.gpu.rssBytes),
      gpuPhysFootprintMb: roles.gpu.count > 0 && roles.gpu.footprintMissing === 0 ? toMb(roles.gpu.physFootprintBytes) : (roles.gpu.count === 0 ? 0 : null),
      utilityAndOtherRssMb: toMb(roles.utility.rssBytes + roles.other.rssBytes),
      utilityAndOtherPhysFootprintMb:
        roles.utility.footprintMissing + roles.other.footprintMissing === 0
          ? toMb(roles.utility.physFootprintBytes + roles.other.physFootprintBytes)
          : null,
      desktopTotalRssMb: toMb(clientRssBytes),
      desktopTotalPhysFootprintMb: clientFpMissing === 0 ? toMb(clientFpBytes) : null,
      processCount: uiCount + roles.gpu.count + roles.utility.count + roles.other.count,
    },
    backend: {
      serverRssMb: roles.server.count > 0 ? toMb(roles.server.rssBytes) : null,
      serverPhysFootprintMb:
        roles.server.count > 0 && roles.server.footprintMissing === 0 ? toMb(roles.server.physFootprintBytes) : null,
      runnerRssMb: roles.runner.count > 0 ? toMb(roles.runner.rssBytes) : null,
      runnerPhysFootprintMb:
        roles.runner.count > 0 && roles.runner.footprintMissing === 0 ? toMb(roles.runner.physFootprintBytes) : null,
    },
    totalWithBackend: {
      rssMb: toMb(totalWithBackendRssBytes),
      physFootprintMb:
        clientFpMissing + roles.server.footprintMissing + roles.runner.footprintMissing === 0
          ? toMb(totalWithBackendFpBytes)
          : null,
    },
    processes,
  };
}
