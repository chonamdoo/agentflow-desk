import { execFileSync, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";
import { readProcessTable } from "./metrics.mjs";

const BENCH_DIR = dirname(fileURLToPath(import.meta.url));
export const REPO_ROOT = resolve(BENCH_DIR, "../../..");
export const APP_DIR = resolve(REPO_ROOT, "app");
export const DESKTOP_DIR = resolve(APP_DIR, "apps/desktop");
export const DESKTOP_DIST = resolve(DESKTOP_DIR, "dist");

const req = createRequire(resolve(DESKTOP_DIR, "package.json"));
export const WebSocketImpl = req("ws");
export const electronBinary = req("electron");

const activeChildren = new Set();
const ownedPidsByHome = new Map();
const activeTempDirs = new Set();
let cleanupInstalled = false;

export function registerOwnedPid(homeDir, pid) {
  if (!Number.isInteger(pid) || pid <= 0 || pid === process.pid) return;
  let set = ownedPidsByHome.get(homeDir);
  if (!set) {
    set = new Set();
    ownedPidsByHome.set(homeDir, set);
  }
  set.add(pid);
}

export function installProcessCleanup() {
  if (cleanupInstalled) return;
  cleanupInstalled = true;
  const cleanup = () => {
    for (const pid of [...activeChildren]) {
      try {
        process.kill(-pid, "SIGKILL");
      } catch {}
      try {
        process.kill(pid, "SIGKILL");
      } catch {}
      activeChildren.delete(pid);
    }
    for (const dir of [...activeTempDirs]) {
      try {
        rmSync(dir, { recursive: true, force: true });
      } catch {}
      activeTempDirs.delete(dir);
    }
  };
  process.once("exit", cleanup);
  for (const sig of ["SIGINT", "SIGTERM"]) {
    process.once(sig, () => {
      cleanup();
      process.exit(sig === "SIGINT" ? 130 : 143);
    });
  }
}

export function createTempBenchDir(prefix = "af-gpui-bench-") {
  installProcessCleanup();
  const dir = realpathSync.native(mkdtempSync(join(tmpdir(), prefix)));
  activeTempDirs.add(dir);
  return dir;
}

export function removeTempBenchDir(dir) {
  activeTempDirs.delete(dir);
  try {
    rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  } catch {}
}

export function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

function git(cwd, args) {
  return execFileSync("git", args, {
    cwd,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  }).trim();
}

/**
 * Create a deterministic git repository + worktree at a known base SHA,
 * with 20 tracked files modified by 270+ lines each (5,400+ total diff lines),
 * and a checkpoint ref 0 pointing at baseSha.
 */
export function createSeededGitWorkspace(baseDir, sessionId = "bench-sess-01") {
  const repoDir = join(baseDir, "repo");
  const worktreeDir = join(baseDir, "worktree");
  mkdirSync(repoDir, { recursive: true });
  git(repoDir, ["init", "-q", "-b", "main"]);
  git(repoDir, ["config", "user.email", "bench@agentflow.test"]);
  git(repoDir, ["config", "user.name", "AgentFlow Bench"]);

  mkdirSync(join(repoDir, "src"), { recursive: true });
  writeFileSync(join(repoDir, "README.md"), "# Bench Project\nDeterministic benchmark fixture.\n");

  const fileCount = 20;
  const linesPerFile = 270;
  for (let f = 1; f <= fileCount; f++) {
    const num = String(f).padStart(2, "0");
    const initialLines = [];
    for (let l = 1; l <= 10; l++) {
      initialLines.push(`export const base_${num}_${l} = ${l};`);
    }
    writeFileSync(join(repoDir, "src", `module-${num}.ts`), `${initialLines.join("\n")}\n`);
  }
  git(repoDir, ["add", "."]);
  git(repoDir, ["commit", "-q", "-m", "chore: deterministic baseline"]);
  const baseSha = git(repoDir, ["rev-parse", "HEAD"]);

  git(repoDir, ["worktree", "add", "-q", "-b", "bench/task-01", worktreeDir, baseSha]);

  // Modify all 20 files in worktree with 270 added lines each => 5,400+ diff lines.
  for (let f = 1; f <= fileCount; f++) {
    const num = String(f).padStart(2, "0");
    const target = join(worktreeDir, "src", `module-${num}.ts`);
    const existing = readFileSync(target, "utf8");
    const added = [];
    for (let l = 1; l <= linesPerFile; l++) {
      added.push(
        `export function benchFn_${num}_${String(l).padStart(3, "0")}(x: number): number { return x + ${f * 1000 + l}; }`,
      );
    }
    writeFileSync(target, `${existing}${added.join("\n")}\n`);
  }

  // Create checkpoint 0 ref at baseSha so both {kind:"session"} and {kind:"uncommitted"} return the 5,400+ line diff.
  const safeSess = sessionId.replace(/[^A-Za-z0-9_-]/g, "_");
  git(worktreeDir, ["update-ref", `refs/codeden/checkpoints/${safeSess}/0`, baseSha]);

  const diffStat = git(worktreeDir, ["diff", "--shortstat", baseSha]);
  const diffText = git(worktreeDir, ["diff", baseSha]);
  const totalAddedLines = diffText
    .split("\n")
    .filter((line) => line.startsWith("+") && !line.startsWith("+++")).length;

  return {
    repoDir,
    worktreeDir,
    baseSha,
    expectedFileCount: fileCount,
    expectedAddedLines: totalAddedLines,
    diffShortStat: diffStat,
  };
}

export function isolatedEnv(homeDir, extra = {}) {
  const baseDir = dirname(homeDir);
  return {
    ...process.env,
    HOME: join(baseDir, "user-home"),
    CODEDEN_HOME: homeDir,
    AFDESK_HOME: homeDir,
    AGENT_FLOW_STATE_ROOT: join(baseDir, "af-state"),
    CODEDEN_DESKTOP_TEST: "1",
    CODEDEN_UPDATE_CHECK: "0",
    CODEDEN_GITHUB_SYNC: "0",
    CODEDEN_BUILTIN_PROVIDERS: "0",
    CODEDEN_FAKE_PROVIDER: "1",
    ...extra,
  };
}

export function readHomeLock(homeDir) {
  const serverPath = join(homeDir, "server.json");
  const tokenPath = join(homeDir, "install-token");
  const runnerPath = join(homeDir, "runner", "runner.json");
  if (!existsSync(serverPath) || !existsSync(tokenPath)) return null;
  const server = JSON.parse(readFileSync(serverPath, "utf8"));
  const token = readFileSync(tokenPath, "utf8").trim();
  const runner = existsSync(runnerPath) ? JSON.parse(readFileSync(runnerPath, "utf8")) : null;
  return { server, token, runner, url: `http://127.0.0.1:${server.port}` };
}

export async function waitForServerReady(homeDir, timeoutMs = 45_000, { requireRunnerConnected = true } = {}) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const lock = readHomeLock(homeDir);
    if (lock && lock.runner?.port && lock.runner?.token) {
      try {
        const res = await fetch(`${lock.url}/api/health`, {
          signal: AbortSignal.timeout(1500),
        });
        if (res.ok) {
          if (!requireRunnerConnected) return lock;
          const snapRes = await fetch(`${lock.url}/api/snapshot`, {
            headers: { authorization: `Bearer ${lock.token}` },
            signal: AbortSignal.timeout(1500),
          });
          if (snapRes.ok) {
            const snap = await snapRes.json();
            if (snap.runner?.state === "connected" && snap.af?.projects?.length > 0) return lock;
          }
        }
      } catch {}
    }
    await sleep(50);
  }
  throw new Error(`Timed out waiting for isolated Desk server + runner in ${homeDir}`);
}

/**
 * Start the real desktop server (`dist/server.js`) using Electron's Node runtime (`ELECTRON_RUN_AS_NODE=1`),
 * matching how `@codeden/desktop` runs its server & runner in production.
 */
export async function startIsolatedServer(homeDir, opts = {}) {
  mkdirSync(join(dirname(homeDir), "user-home"), { recursive: true });
  mkdirSync(homeDir, { recursive: true });
  const serverEntry = resolve(DESKTOP_DIST, "server.js");
  const args = [serverEntry, "--home", homeDir, "--port", String(opts.port ?? 0), "--fake"];

  const child = spawn(electronBinary, args, {
    cwd: DESKTOP_DIR,
    detached: true,
    stdio: ["ignore", "pipe", "pipe"],
    env: isolatedEnv(homeDir, { ELECTRON_RUN_AS_NODE: "1" }),
  });
  if (child.pid) {
    activeChildren.add(child.pid);
    registerOwnedPid(homeDir, child.pid);
    child.once("exit", () => {
      activeChildren.delete(child.pid);
      ownedPidsByHome.get(homeDir)?.delete(child.pid);
    });
  }

  const logs = [];
  child.stdout.on("data", (d) => logs.push(String(d)));
  child.stderr.on("data", (d) => logs.push(String(d)));

  try {
    const lock = await waitForServerReady(homeDir, opts.timeoutMs ?? 45_000);
    return {
      pid: child.pid,
      child,
      lock,
      logs: () => logs.join(""),
    };
  } catch (err) {
    try {
      child.kill("SIGKILL");
    } catch {}
    throw new Error(`${err.message}\nLogs:\n${logs.join("").slice(-2000)}`);
  }
}

/**
 * Collect ONLY process IDs directly spawned by this harness or recorded in this
 * isolated `homeDir` lockfiles (`server.json` / `runner.json`) whose live
 * `ps` command/ppid strictly matches this isolated `homeDir`.
 * Never sweeps arbitrary processes on the host.
 */
function collectOwnedHomeProcesses(homeDir, preLock, { stopRunner = true } = {}) {
  const table = readProcessTable();
  const currentLock = readHomeLock(homeDir);
  const trackedPids = new Set(ownedPidsByHome.get(homeDir) ?? []);

  const serverCandidates = new Set();
  for (const pid of trackedPids) serverCandidates.add(pid);
  if (preLock?.server?.pid) serverCandidates.add(preLock.server.pid);
  if (currentLock?.server?.pid) serverCandidates.add(currentLock.server.pid);

  const verifiedServers = [];
  const verifiedServerPidSet = new Set();
  for (const pid of serverCandidates) {
    if (!Number.isInteger(pid) || pid <= 0 || pid === process.pid) continue;
    const info = table.byPid.get(pid);
    if (!info) continue;
    const matchesServer =
      info.command.includes(homeDir) && info.command.includes("server.js");
    if (matchesServer) {
      verifiedServers.push(info);
      verifiedServerPidSet.add(pid);
    }
  }

  const verifiedRunners = [];
  if (stopRunner) {
    const runnerCandidates = new Set();
    if (preLock?.runner?.pid) runnerCandidates.add(preLock.runner.pid);
    if (currentLock?.runner?.pid) runnerCandidates.add(currentLock.runner.pid);
    for (const sPid of verifiedServerPidSet) {
      for (const childPid of table.childrenOf.get(sPid) ?? []) {
        runnerCandidates.add(childPid);
      }
    }
    for (const pid of runnerCandidates) {
      if (!Number.isInteger(pid) || pid <= 0 || pid === process.pid) continue;
      if (verifiedServerPidSet.has(pid)) continue;
      const info = table.byPid.get(pid);
      if (!info) continue;
      const matchesRunner =
        info.command.includes("runner.js") &&
        (info.command.includes(homeDir) || verifiedServerPidSet.has(info.ppid));
      if (matchesRunner) {
        verifiedRunners.push(info);
      }
    }
  }

  return [...verifiedServers, ...verifiedRunners];
}

export async function stopProcessesForHome(homeDir, { stopRunner = true } = {}) {
  const preLock = readHomeLock(homeDir);
  if (preLock) {
    try {
      await fetch(`${preLock.url}/api/shutdown`, {
        method: "POST",
        headers: {
          authorization: `Bearer ${preLock.token}`,
          "content-type": "application/json",
        },
        body: JSON.stringify({ stopRunner }),
        signal: AbortSignal.timeout(3000),
      });
    } catch {}
  }

  const deadline = Date.now() + 8000;
  while (Date.now() < deadline) {
    const remaining = collectOwnedHomeProcesses(homeDir, preLock, { stopRunner });
    if (remaining.length === 0) {
      ownedPidsByHome.delete(homeDir);
      return;
    }
    await sleep(100);
  }

  for (const p of collectOwnedHomeProcesses(homeDir, preLock, { stopRunner })) {
    try {
      process.kill(p.pid, "SIGTERM");
    } catch {}
  }
  await sleep(300);
  for (const p of collectOwnedHomeProcesses(homeDir, preLock, { stopRunner })) {
    try {
      process.kill(p.pid, "SIGKILL");
    } catch {}
  }
  ownedPidsByHome.delete(homeDir);
}

/**
 * Send a single command directly to the isolated runner over `/runner` WS,
 * identical to `app/apps/desktop/e2e/support.ts`.
 */
export function sendRunnerCommand(homeDir, command, timeoutMs = 20_000) {
  const lock = JSON.parse(readFileSync(join(homeDir, "runner", "runner.json"), "utf8"));
  return new Promise((resolvePromise, reject) => {
    const ws = new WebSocketImpl(`ws://127.0.0.1:${lock.port}/runner`, {
      headers: { authorization: `Bearer ${lock.token}` },
    });
    const finish = (err, val) => {
      clearTimeout(timer);
      ws.removeAllListeners();
      ws.on("error", () => {});
      try {
        ws.close();
      } catch {}
      if (err) reject(err);
      else resolvePromise(val);
    };
    const timer = setTimeout(() => finish(new Error(`${command.name} timed out`)), timeoutMs);
    ws.on("open", () => {
      ws.send(
        JSON.stringify({
          type: "hello",
          protocolVersion: 1,
          serverVersion: "0.7.10",
        }),
      );
    });
    ws.on("message", (raw) => {
      let msg;
      try {
        msg = JSON.parse(String(raw));
      } catch {
        return;
      }
      if (msg.type === "welcome") {
        ws.send(JSON.stringify({ type: "command", id: "bench-1", command }));
      } else if (msg.type === "result" && msg.id === "bench-1") {
        if (msg.ok) finish(null, msg.result);
        else finish(new Error(`${command.name}: ${msg.error?.message ?? "failed"}`));
      }
    });
    ws.on("error", (err) => finish(err));
  });
}

/**
 * Initialize and seed an isolated Desk home with:
 * - Completed setup & desktop settings
 * - Deterministic git repo + worktree (20 files, 5,400+ diff lines)
 * - Seeded project, 6 sessions, threads/turns/items, checkpoint 0
 * - Seeded `af` projection DB (run + card) so `/api/snapshot` includes `af.runs` & `af.cards`
 */
export async function createSeededFixture({ sessionCount = 6 } = {}) {
  const baseDir = createTempBenchDir("af-gpui-bench-");
  const homeDir = join(baseDir, "home");
  const primarySessionId = "bench-sess-01";
  const gitInfo = createSeededGitWorkspace(baseDir, primarySessionId);

  // 1. Pre-write settings.json + isolated af-state tools.lock.json + deterministic af stub.
  const stateRoot = join(baseDir, "af-state");
  const binDir = join(baseDir, "bin");
  const afWtDir = join(baseDir, "af-wt-01");
  mkdirSync(homeDir, { recursive: true });
  mkdirSync(stateRoot, { recursive: true });
  mkdirSync(binDir, { recursive: true });
  mkdirSync(afWtDir, { recursive: true });

  const boardSnapshot = {
    schema: "af-board/1",
    state_root: stateRoot,
    projects: [
      {
        id: "bench-proj-01",
        path: gitInfo.repoDir,
        kit: { version: "1.0.0", digest: "bench", capabilities: [], differs_from_machine: false },
        board: {
          runs: [
            {
              run: "bench-run-01",
              desired: "live",
              intent_pending: false,
              origin: "bench",
              request_id: null,
              attempt: { task: "T-139-1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "WORKING",
              worktree: afWtDir,
            },
          ],
          cards: [
            {
              project: "bench-proj-01",
              key: "T-139-1",
              origin: "bench",
              title: "Benchmark Task T-139-1",
              provider: "fake",
              host: null,
              request_id: null,
              run: "bench-run-01",
              card_state: "WORKING",
            },
          ],
          requests: [],
          prs: [],
          roles: [],
        },
      },
    ],
  };
  const afStubPath = join(binDir, "af-bench");
  const boardFile = join(stateRoot, "board.json");
  writeFileSync(boardFile, JSON.stringify(boardSnapshot), { mode: 0o600 });
  writeFileSync(
    afStubPath,
    `#!/bin/sh
if [ "$1" = "status" ]; then
  for a in "$@"; do
    if [ "$a" = "--watch" ]; then
      while :; do sleep 60; done
    fi
  done
  cat ${JSON.stringify(boardFile)}
  echo ""
  exit 0
fi
if [ "$1" = "host" ] && [ "$2" = "id" ]; then
  echo "bench-host"
  exit 0
fi
if [ "$1" = "state-root" ]; then
  printf '{"state_root":%s}\\n' ${JSON.stringify(JSON.stringify(stateRoot))}
  exit 0
fi
echo '{"ok":true}'
`,
    { mode: 0o755 },
  );
  writeFileSync(
    join(stateRoot, "tools.lock.json"),
    JSON.stringify({
      schema: 1,
      af: { path: afStubPath, version: "1.0.0" },
    }),
    { mode: 0o600 },
  );

  writeFileSync(
    join(homeDir, "settings.json"),
    JSON.stringify(
      {
        setup: { completed: true },
        desktop: { closeToTray: true, launchAtLogin: false, keepAwake: false },
      },
      null,
      2,
    ),
    { mode: 0o600 },
  );

  // 2. Boot server briefly to run Drizzle migrations & create install-token, then stop it cleanly.
  const initSrv = await startIsolatedServer(homeDir);
  await stopProcessesForHome(homeDir, { stopRunner: true });
  activeChildren.delete(initSrv.pid);

  // 3. Seed agentflow.db directly while server is stopped.
  const dbPath = existsSync(join(homeDir, "agentflow.db"))
    ? join(homeDir, "agentflow.db")
    : join(homeDir, "codeden.db");
  const db = new DatabaseSync(dbPath);
  const nowIso = new Date().toISOString();
  const projectId = "bench-proj-01";
  const afProjectId = "bench-proj-01";

  db.exec("BEGIN");
  db.prepare(
    `INSERT OR REPLACE INTO projects (id, kind, name, slug, path, is_git_repo, default_branch, default_provider, created_at, updated_at)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
  ).run(projectId, "local", "Bench Workspace", "bench-workspace", gitInfo.repoDir, 1, "main", "fake", nowIso, nowIso);

  const insertSession = db.prepare(
    `INSERT OR REPLACE INTO sessions (
      id, project_id, role, started_by, purpose, work_key, scope, title, provider,
      model, autonomy, plan_mode, status, cwd, worktree_path, branch, base_branch,
      resume_token, root_thread_id, af_run, af_task, af_attempt, created_at, updated_at
    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
  );
  const insertThread = db.prepare(
    "INSERT OR REPLACE INTO threads (session_id, id, title, created_at) VALUES (?, ?, ?, ?)",
  );
  const insertTurn = db.prepare(
    "INSERT OR REPLACE INTO turns (session_id, id, thread_id, status, started_at, completed_at) VALUES (?, ?, ?, ?, ?, ?)",
  );
  const insertItem = db.prepare(
    "INSERT OR REPLACE INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
  );

  for (let i = 1; i <= sessionCount; i++) {
    const sid = i === 1 ? primarySessionId : `bench-sess-${String(i).padStart(2, "0")}`;
    const tid = `thr-${sid}`;
    const turnId = `turn-${sid}-1`;
    const isPrimary = i === 1;
    const isAfTask = i === 2;
    insertSession.run(
      sid,
      projectId,
      "agent",
      JSON.stringify({ kind: "user" }),
      isPrimary ? "Large diff & PTY benchmark task" : `Seeded benchmark task #${i}`,
      `bench:task:${i}`,
      JSON.stringify({ projectId, area: "bench" }),
      isPrimary ? "Bench Task 01 (Large Diff + PTY)" : `Bench Task ${String(i).padStart(2, "0")}`,
      "fake",
      "fake-1",
      "supervised",
      0,
      isPrimary ? "idle" : i === 2 ? "running" : "completed",
      isPrimary ? gitInfo.worktreeDir : gitInfo.repoDir,
      isPrimary ? gitInfo.worktreeDir : null,
      isPrimary ? "bench/task-01" : "main",
      "main",
      `fake-${sid}`,
      tid,
      isAfTask ? "bench-run-01" : null,
      isAfTask ? "T-139-1" : null,
      isAfTask ? 1 : null,
      nowIso,
      nowIso,
    );
    insertThread.run(sid, tid, `Thread ${i}`, nowIso);
    insertTurn.run(sid, turnId, tid, "completed", nowIso, nowIso);
    insertItem.run(
      sid,
      `item-${sid}-0`,
      tid,
      turnId,
      0,
      "message",
      "completed",
      JSON.stringify({
        id: `item-${sid}-0`,
        kind: "message",
        role: "user",
        status: "completed",
        text: `Inspect ${gitInfo.expectedFileCount} modified files (${gitInfo.expectedAddedLines}+ lines) and verify PTY reattach.`,
      }),
      nowIso,
      nowIso,
    );
    insertItem.run(
      sid,
      `item-${sid}-1`,
      tid,
      turnId,
      1,
      "message",
      "completed",
      JSON.stringify({
        id: `item-${sid}-1`,
        kind: "message",
        role: "assistant",
        status: "completed",
        text: `Ready on ${isPrimary ? gitInfo.worktreeDir : gitInfo.repoDir} at base SHA ${gitInfo.baseSha}.`,
      }),
      nowIso,
      nowIso,
    );
  }

  db.prepare(
    "INSERT OR REPLACE INTO checkpoints (session_id, idx, ref, commit_sha, turn_id, created_at) VALUES (?, ?, ?, ?, ?, ?)",
  ).run(
    primarySessionId,
    0,
    `refs/codeden/checkpoints/${primarySessionId}/0`,
    gitInfo.baseSha,
    `turn-${primarySessionId}-1`,
    nowIso,
  );

  // Seed 2 open inbox_items (1 approval linked to bench-sess-01 + 1 dismissible message notice).
  const insertInbox = db.prepare(
    `INSERT OR REPLACE INTO inbox_items (
      id, kind, status, priority, notify, title, body, project_id, session_id,
      thread_id, item_id, request_id, attempts, created_at, updated_at
    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
  );
  insertInbox.run(
    "bench-inbox-approval-01",
    "approval",
    "open",
    "high",
    "needs_you",
    "Approve benchmark workspace check",
    "Simulated approval request linked to bench-sess-01 for P3 INBOX verification.",
    projectId,
    primarySessionId,
    `thr-${primarySessionId}`,
    `item-${primarySessionId}-1`,
    "req-bench-01",
    1,
    nowIso,
    nowIso,
  );
  insertInbox.run(
    "bench-inbox-notice-01",
    "message",
    "open",
    "normal",
    "needs_you",
    "Benchmark workspace notice",
    "Dismissible non-af notice item for P3 INBOX E2E.",
    projectId,
    primarySessionId,
    null,
    null,
    null,
    1,
    nowIso,
    nowIso,
  );

  db.exec("COMMIT");
  db.close();

  const token = readFileSync(join(homeDir, "install-token"), "utf8").trim();

  return {
    baseDir,
    homeDir,
    token,
    projectId,
    primarySessionId,
    sessionCount,
    ...gitInfo,
    cleanup: async () => {
      await stopProcessesForHome(homeDir, { stopRunner: true });
      removeTempBenchDir(baseDir);
    },
  };
}

/**
 * Open a fixed live PTY on the isolated runner with ANSI color output and a unique marker string.
 */
export async function openFixedBenchPty(homeDir, cwd, { ptyId = "bench-pty-fixed-01", cols = 120, rows = 36 } = {}) {
  const nonce = randomBytes(6).toString("hex");
  const marker = `AF_BENCH_MARKER_${nonce}`;
  const opened = await sendRunnerCommand(homeDir, {
    name: "pty.open",
    ptyId,
    cwd,
    cols,
    rows,
  });
  const cmd = `printf '\\033[32mANSI_GREEN\\033[0m %s\\n' '${marker}'\r`;
  await sendRunnerCommand(homeDir, {
    name: "pty.input",
    ptyId,
    data: cmd,
  });

  // Poll pty.attach until marker appears in runner scrollback.
  const deadline = Date.now() + 8000;
  let scrollback = "";
  while (Date.now() < deadline) {
    const attached = await sendRunnerCommand(homeDir, { name: "pty.attach", ptyId });
    scrollback = attached.scrollback ?? "";
    if (scrollback.includes(marker)) {
      return {
        ptyId,
        pid: opened.pid,
        nonce,
        marker,
        scrollback,
      };
    }
    await sleep(50);
  }
  throw new Error(`Fixed PTY ${ptyId} did not emit marker ${marker}; scrollback=${JSON.stringify(scrollback)}`);
}
