import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { join, resolve } from "node:path";
import { type AfInvoker, createAfInvoker } from "../../../src/af/invoke";
import {
  isLoginShellPathApplied,
  markLoginShellPathApplied,
  resetLoginShellPathApplied,
} from "../../../src/af/tools";
import { type RunningServer, startServer } from "../../../src/server";
import {
  RUNNER_REQUEST_TIMEOUT_FLOOR_MS,
  TOKEN,
  waitForAfProjectionReady,
} from "../../support/harness";

const BUNDLED_CONFORMANCE_AF_BIN = resolve(import.meta.dirname, "conformance-af.mjs");
export const CONFORMANCE_AF_BIN = process.env.AF_SEAM_BIN || BUNDLED_CONFORMANCE_AF_BIN;

export interface DeterministicWorkspace {
  root: string;
  repo: string;
  repo2: string;
  state: string;
  home: string;
  afPath: string;
  afSha: string;
  hostId: string;
  pinnedPathEnv: string;
  clockFile: string;
  seedFile: string;
  detEnv: Record<string, string>;
}

export function sha256File(filePath: string): string {
  return createHash("sha256").update(readFileSync(filePath)).digest("hex");
}

export function initGitRepo(repoDir: string): void {
  mkdirSync(repoDir, { recursive: true });
  const git = (...args: string[]) =>
    execFileSync("git", ["-C", repoDir, ...args], { stdio: "pipe" });
  git("init", "-q", "-b", "main");
  git("config", "user.email", "conformance@example.com");
  git("config", "user.name", "Conformance");
  writeFileSync(join(repoDir, "README.md"), "# conformance\n");
  git("add", ".");
  git("commit", "-q", "-m", "init");
}

export function resetDeterministicWorkspace(
  baseRoot: string,
  opts: { hostId?: string; pinnedPathEnv?: string } = {},
): DeterministicWorkspace {
  rmSync(baseRoot, { recursive: true, force: true });
  mkdirSync(baseRoot, { recursive: true });
  const root = realpathSync(baseRoot);
  const repo = join(root, "repo");
  const repo2 = join(root, "repo2");
  const state = join(root, "state");
  const home = join(root, "home");

  initGitRepo(repo);
  initGitRepo(repo2);
  mkdirSync(state, { recursive: true });
  mkdirSync(home, { recursive: true });

  if (!process.env.AF_SEAM_BIN) {
    chmodSync(BUNDLED_CONFORMANCE_AF_BIN, 0o755);
  }
  const afPath = realpathSync(CONFORMANCE_AF_BIN);
  const afSha = sha256File(afPath);
  const hostId = opts.hostId ?? "det-host-1";
  const pinnedPathEnv = opts.pinnedPathEnv ?? process.env.PATH ?? "/usr/bin:/bin";
  const clockFile = join(root, "det-clock.txt");
  const seedFile = join(root, "det-id-seed.txt");

  writeFileSync(clockFile, "1700000000\n");
  writeFileSync(seedFile, "afdesk-c9-seed-0001\n");
  writeFileSync(join(state, "host-id"), `${hostId}\n`);
  writeFileSync(
    join(state, "tools.lock.json"),
    JSON.stringify(
      {
        schema: 1,
        af: { path: afPath, sha256: afSha },
        path_env: pinnedPathEnv,
      },
      null,
      2,
    ),
  );

  const detEnv: Record<string, string> = {
    AF_TEST_CLOCK: clockFile,
    AF_TEST_ID_SEED: seedFile,
    AF_TEST_IDENTITY: "path",
  };

  return {
    root,
    repo,
    repo2,
    state,
    home,
    afPath,
    afSha,
    hostId,
    pinnedPathEnv,
    clockFile,
    seedFile,
    detEnv,
  };
}

export function runCliAf(
  ws: DeterministicWorkspace,
  argv: string[],
  opts: { cwd?: string; env?: NodeJS.ProcessEnv } = {},
): { code: number; stdout: string; stderr: string } {
  const res = spawnSync(ws.afPath, argv, {
    cwd: opts.cwd ?? ws.repo,
    encoding: "utf8",
    env: {
      ...process.env,
      ...ws.detEnv,
      AGENT_FLOW_STATE_ROOT: ws.state,
      HOME: ws.home,
      ...opts.env,
    },
  });
  return {
    code: res.status ?? 1,
    stdout: res.stdout ?? "",
    stderr: res.stderr ?? "",
  };
}

export function parseStartRunId(stdout: string): string {
  const lines = stdout
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  for (let i = lines.length - 1; i >= 0; i -= 1) {
    try {
      const parsed = JSON.parse(lines[i] ?? "") as { run?: unknown };
      if (typeof parsed.run === "string" && parsed.run.length > 0) {
        return parsed.run;
      }
    } catch {}
  }
  throw new Error(`Unable to parse run id from af start output: ${stdout}`);
}

export interface DesktopPathBHandle {
  server: RunningServer;
  invoker: AfInvoker;
  api: (method: string, path: string, body?: unknown) => Promise<{ status: number; body: unknown }>;
  close: () => Promise<void>;
}

export async function startDesktopPathB(
  ws: DeterministicWorkspace,
  opts: {
    envOverride?: Record<string, string>;
    dataDir?: string;
    invokerEnv?: NodeJS.ProcessEnv;
    bootstrapAfPath?: string;
    omitProcessStateRoot?: boolean;
  } = {},
): Promise<DesktopPathBHandle> {
  const prevLoginShellApplied = isLoginShellPathApplied();
  const prevAfdeskTest = process.env.AFDESK_TEST;
  const prevStateRoot = process.env.AGENT_FLOW_STATE_ROOT;
  const prevClock = process.env.AF_TEST_CLOCK;
  const prevSeed = process.env.AF_TEST_ID_SEED;
  const prevIdentity = process.env.AF_TEST_IDENTITY;
  const prevOverrides = new Map<string, string | undefined>();
  if (opts.envOverride) {
    for (const key of Object.keys(opts.envOverride)) {
      prevOverrides.set(key, process.env[key]);
    }
  }

  const restoreEnv = () => {
    if (!prevLoginShellApplied) resetLoginShellPathApplied();
    if (prevAfdeskTest === undefined) delete process.env.AFDESK_TEST;
    else process.env.AFDESK_TEST = prevAfdeskTest;
    if (prevStateRoot === undefined) delete process.env.AGENT_FLOW_STATE_ROOT;
    else process.env.AGENT_FLOW_STATE_ROOT = prevStateRoot;
    if (prevClock === undefined) delete process.env.AF_TEST_CLOCK;
    else process.env.AF_TEST_CLOCK = prevClock;
    if (prevSeed === undefined) delete process.env.AF_TEST_ID_SEED;
    else process.env.AF_TEST_ID_SEED = prevSeed;
    if (prevIdentity === undefined) delete process.env.AF_TEST_IDENTITY;
    else process.env.AF_TEST_IDENTITY = prevIdentity;
    for (const [key, prev] of prevOverrides.entries()) {
      if (prev === undefined) delete process.env[key];
      else process.env[key] = prev;
    }
  };

  markLoginShellPathApplied();
  process.env.AFDESK_TEST = "1";
  if (opts.omitProcessStateRoot) {
    delete process.env.AGENT_FLOW_STATE_ROOT;
  } else {
    process.env.AGENT_FLOW_STATE_ROOT = ws.state;
  }
  process.env.AF_TEST_CLOCK = ws.detEnv.AF_TEST_CLOCK;
  process.env.AF_TEST_ID_SEED = ws.detEnv.AF_TEST_ID_SEED;
  process.env.AF_TEST_IDENTITY = ws.detEnv.AF_TEST_IDENTITY;
  if (opts.envOverride) {
    for (const [k, v] of Object.entries(opts.envOverride)) {
      process.env[k] = v;
    }
  }

  let server: RunningServer;
  let invoker: AfInvoker;
  try {
    const dataDir = opts.dataDir ?? join(ws.home, "data");
    mkdirSync(dataDir, { recursive: true });

    invoker = createAfInvoker({
      home: dataDir,
      userHome: ws.home,
      ...(opts.invokerEnv ? { env: opts.invokerEnv } : {}),
      ...(opts.bootstrapAfPath ? { bootstrapAfPath: opts.bootstrapAfPath } : {}),
    });

    server = await startServer({
      port: 0,
      dataDir,
      token: TOKEN,
      enableFakeProvider: true,
      waitForRunner: true,
      secrets: "memory",
      checkSetupOnStart: false,
      userHome: ws.home,
      realtimeFlushMs: 10,
      runnerRequestTimeoutFloorMs: RUNNER_REQUEST_TIMEOUT_FLOOR_MS,
      afInvoker: invoker,
    });
    await waitForAfProjectionReady(server);
  } catch (err) {
    restoreEnv();
    throw err;
  }

  const api = async (method: string, path: string, body?: unknown) => {
    const res = await fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await res.text();
    let parsed: unknown = text;
    try {
      parsed = JSON.parse(text);
    } catch {}
    return { status: res.status, body: parsed };
  };

  return {
    server,
    invoker,
    api,
    close: async () => {
      try {
        await server.close({ stopRunner: true });
      } finally {
        restoreEnv();
      }
    },
  };
}

export function snapshotLedgers(ws: DeterministicWorkspace): Map<string, Buffer> {
  const out = new Map<string, Buffer>();
  const globalControl = join(ws.state, "control.jsonl");
  if (existsSync(globalControl)) {
    out.set("state/control.jsonl", readFileSync(globalControl));
  }
  const collectRepo = (label: string, repoDir: string) => {
    const afDir = join(repoDir, ".git", "agent-flow");
    const repoControl = join(afDir, "control.jsonl");
    if (existsSync(repoControl)) {
      out.set(`${label}/control.jsonl`, readFileSync(repoControl));
    }
    const runsDir = join(afDir, "runs");
    if (existsSync(runsDir)) {
      for (const runId of readdirSync(runsDir).sort()) {
        const ledger = join(runsDir, runId, "ledger.jsonl");
        if (existsSync(ledger)) {
          out.set(`${label}/runs/${runId}/ledger.jsonl`, readFileSync(ledger));
        }
      }
    }
  };
  collectRepo("repo", ws.repo);
  collectRepo("repo2", ws.repo2);
  return out;
}

export function stripSelfFromBoard(board: unknown): unknown {
  if (Array.isArray(board)) return board.map(stripSelfFromBoard);
  if (board && typeof board === "object") {
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(board as Record<string, unknown>)) {
      if (k === "self") continue;
      out[k] = stripSelfFromBoard(v);
    }
    return out;
  }
  return board;
}

export function readAfCallsLog(
  dataDir: string,
): Array<{ kind?: string; argv?: string[]; human?: boolean }> {
  const logPath = join(dataDir, "af-calls.jsonl");
  if (!existsSync(logPath)) return [];
  const raw = readFileSync(logPath, "utf8").trim();
  if (!raw) return [];
  return raw
    .split("\n")
    .map((line) => JSON.parse(line) as { kind?: string; argv?: string[]; human?: boolean });
}

export function relativeLedgerDiff(a: Map<string, Buffer>, b: Map<string, Buffer>): string[] {
  const keys = Array.from(new Set([...a.keys(), ...b.keys()])).sort();
  const diffs: string[] = [];
  for (const key of keys) {
    const bufA = a.get(key);
    const bufB = b.get(key);
    if (!bufA || !bufB) {
      diffs.push(`${key}: missing in ${!bufA ? "A" : "B"}`);
    } else if (Buffer.compare(bufA, bufB) !== 0) {
      diffs.push(`${key}: bytes differ (A=${bufA.length}B vs B=${bufB.length}B)`);
    }
  }
  return diffs;
}
