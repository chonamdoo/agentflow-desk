import { type ChildProcess, execFile, spawn } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath, pathToFileURL } from "node:url";
import { promisify } from "node:util";
import { expect } from "vitest";

export const execFileAsync = promisify(execFile);

export const TOKEN = "rust-api-wave0-shadow-token-0123456789abcdef";

const HELPERS_DIR = dirname(fileURLToPath(import.meta.url));
export const TEST_DIR = dirname(HELPERS_DIR);
export const REPO_ROOT = resolve(TEST_DIR, "../../../..");
const SERVER_PKG_DIR = join(REPO_ROOT, "app/apps/server");
const SERVER_ENTRY_URL = pathToFileURL(join(SERVER_PKG_DIR, "src/server.ts")).href;
const CARGO_MANIFEST = join(REPO_ROOT, "server-rs/Cargo.toml");
const CARGO_TARGET_DIR = process.env.CARGO_TARGET_DIR?.trim();
const TARGET_DEBUG = join(
  CARGO_TARGET_DIR ? resolve(REPO_ROOT, CARGO_TARGET_DIR) : join(REPO_ROOT, "server-rs/target"),
  "debug",
);
const EXE = process.platform === "win32" ? ".exe" : "";
const DESK_SERVER_BIN = join(TARGET_DEBUG, `af-desk-server${EXE}`);
export const VERIFIER_BIN = join(TARGET_DEBUG, `af-shadow-verifier${EXE}`);

const STARTUP_TIMEOUT_MS = 10_000;
const STOP_TIMEOUT_MS = 3_000;
const EXIT_WAIT_TIMEOUT_MS = 5_000;

interface ReadyLine {
  ready: boolean;
  url: string;
  port: number;
}

export interface ProcessExitResult {
  code: number | null;
  signal: NodeJS.Signals | null;
}

export interface ServerProcessHandle {
  url: string;
  port: number;
  stop: () => Promise<void>;
  waitForExit: (timeoutMs?: number) => Promise<ProcessExitResult>;
}

export async function buildRustWorkspace(): Promise<void> {
  await execFileAsync("cargo", ["build", "--manifest-path", CARGO_MANIFEST, "--offline"], {
    cwd: REPO_ROOT,
    encoding: "utf8",
    maxBuffer: 16 * 1024 * 1024,
  });
}

export function createTokenFile(dir: string, token = TOKEN): string {
  const tokenFile = join(dir, "shadow.token");
  writeFileSync(tokenFile, token, { mode: 0o600 });
  chmodSync(tokenFile, 0o600);
  return tokenFile;
}

async function stopChild(child: ChildProcess): Promise<void> {
  if (child.exitCode !== null || child.signalCode !== null) {
    return;
  }
  await new Promise<void>((resolveExit) => {
    let settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      clearTimeout(killTimer);
      resolveExit();
    };
    child.once("exit", finish);
    child.kill("SIGTERM");
    const killTimer = setTimeout(() => {
      if (child.exitCode === null && child.signalCode === null) {
        child.kill("SIGKILL");
      }
      finish();
    }, STOP_TIMEOUT_MS);
  });
}

function tryParseReadyLine(line: string): ReadyLine | undefined {
  const trimmed = line.trim();
  if (!trimmed.startsWith("{")) return undefined;
  try {
    const parsed = JSON.parse(trimmed) as Partial<ReadyLine>;
    if (
      parsed.ready === true &&
      typeof parsed.url === "string" &&
      typeof parsed.port === "number"
    ) {
      return { ready: true, url: parsed.url, port: parsed.port };
    }
    return undefined;
  } catch (err) {
    void err;
    return undefined;
  }
}

async function spawnReadyProcess(opts: {
  label: string;
  command: string;
  args: string[];
  cwd: string;
  env?: NodeJS.ProcessEnv;
  handles: ServerProcessHandle[];
  onAfterStop?: () => void;
}): Promise<ServerProcessHandle> {
  const child = spawn(opts.command, opts.args, {
    cwd: opts.cwd,
    env: opts.env,
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
  });

  const exitPromise = new Promise<ProcessExitResult>((resolveExit) => {
    child.once("exit", (code, signal) => {
      resolveExit({ code, signal });
    });
  });

  const stop = async () => {
    try {
      await stopChild(child);
    } finally {
      opts.onAfterStop?.();
    }
  };

  const waitForExit = (timeoutMs = EXIT_WAIT_TIMEOUT_MS): Promise<ProcessExitResult> => {
    if (child.exitCode !== null || child.signalCode !== null) {
      return Promise.resolve({ code: child.exitCode, signal: child.signalCode });
    }
    return new Promise<ProcessExitResult>((resolveWait, rejectWait) => {
      const timer = setTimeout(() => {
        rejectWait(new Error(`${opts.label} did not exit within ${timeoutMs}ms`));
      }, timeoutMs);
      void exitPromise.then((result) => {
        clearTimeout(timer);
        resolveWait(result);
      });
    });
  };

  const handle: ServerProcessHandle = {
    url: "",
    port: 0,
    stop,
    waitForExit,
  };
  opts.handles.push(handle);

  const ready = await new Promise<ReadyLine>((resolveReady, rejectReady) => {
    let stdoutBuf = "";
    let stderrBuf = "";
    let settled = false;

    const cleanupListeners = () => {
      child.stderr?.off("data", onStderr);
      child.stdout?.off("data", onStdout);
      child.off("error", onError);
      child.off("exit", onExit);
    };

    const fail = (reason: string) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      cleanupListeners();
      void stop().finally(() => {
        rejectReady(new Error(`${reason}\nstdout: ${stdoutBuf}\nstderr: ${stderrBuf}`));
      });
    };

    const timer = setTimeout(() => {
      fail(`${opts.label} did not emit ready JSON within ${STARTUP_TIMEOUT_MS}ms`);
    }, STARTUP_TIMEOUT_MS);

    const onStderr = (chunk: string) => {
      stderrBuf += chunk;
    };

    const onStdout = (chunk: string) => {
      stdoutBuf += chunk;
      for (const line of stdoutBuf.split(/\r?\n/)) {
        const parsed = tryParseReadyLine(line);
        if (parsed) {
          if (settled) return;
          settled = true;
          clearTimeout(timer);
          cleanupListeners();
          resolveReady(parsed);
          return;
        }
      }
    };

    const onError = (err: Error) => {
      fail(`${opts.label} spawn error: ${err.message}`);
    };

    const onExit = (code: number | null, signal: NodeJS.Signals | null) => {
      fail(`${opts.label} exited prematurely (code=${String(code)}, signal=${String(signal)})`);
    };

    child.stderr?.setEncoding("utf8");
    child.stderr?.on("data", onStderr);
    child.stdout?.setEncoding("utf8");
    child.stdout?.on("data", onStdout);
    child.once("error", onError);
    child.once("exit", onExit);
  });

  handle.url = ready.url;
  handle.port = ready.port;
  return handle;
}

export async function spawnRustCandidate(opts: {
  version: string;
  legacyUpstream?: string;
  tokenFile: string;
  lockHome?: string;
  hostModeFile?: string;
  headlessHost?: boolean;
  resumeCmd?: string;
  shadowLog?: string;
  handles: ServerProcessHandle[];
}): Promise<ServerProcessHandle> {
  const autoLockHome = opts.lockHome ? undefined : mkdtempSync(join(tmpdir(), "afdesk-rust-lock-"));
  const lockHome = opts.lockHome ?? autoLockHome;
  if (!lockHome) {
    throw new Error("Failed to resolve Rust lock home directory");
  }
  const args = [
    "--port",
    "0",
    "--host",
    "127.0.0.1",
    "--token-file",
    opts.tokenFile,
    "--lock-home",
    lockHome,
    "--version",
    opts.version,
  ];
  if (opts.legacyUpstream) {
    args.push("--legacy-upstream", opts.legacyUpstream);
  }
  if (opts.hostModeFile) {
    args.push("--host-mode-file", opts.hostModeFile);
  } else {
    args.push("--host-mode", "normal");
  }
  if (opts.headlessHost) {
    args.push("--headless-host");
  }
  if (opts.resumeCmd) {
    args.push("--resume-cmd", opts.resumeCmd);
  }
  if (opts.shadowLog) {
    args.push("--shadow-log", opts.shadowLog);
  }

  return spawnReadyProcess({
    label: "af-desk-server",
    command: DESK_SERVER_BIN,
    args,
    cwd: REPO_ROOT,
    handles: opts.handles,
    onAfterStop: () => {
      if (autoLockHome) {
        rmSync(autoLockHome, { recursive: true, force: true });
      }
    },
  });
}

export async function spawnTsBootHoldChild(opts: {
  dataDir: string;
  tokenFile: string;
  modeFile: string;
  resumeMarker?: string;
  handles: ServerProcessHandle[];
}): Promise<ServerProcessHandle> {
  const { createRequire } = await import("node:module");
  const tsxEntry = pathToFileURL(createRequire(import.meta.url).resolve("tsx")).href;
  const script = [
    'import { readFileSync, writeFileSync } from "node:fs";',
    `import { startServer } from ${JSON.stringify(SERVER_ENTRY_URL)};`,
    "const dataDir = process.env.SHADOW_TS_DATA_DIR;",
    "const tokenFile = process.env.SHADOW_TS_TOKEN_FILE;",
    "const modeFile = process.env.SHADOW_TS_MODE_FILE;",
    "const resumeMarker = process.env.SHADOW_TS_RESUME_MARKER;",
    'if (!dataDir || !tokenFile || !modeFile) throw new Error("missing shadow ts env");',
    'const token = readFileSync(tokenFile, "utf8").trim();',
    "const srv = await startServer({",
    "  port: 0,",
    "  dataDir,",
    "  token,",
    "  runner: false,",
    '  secrets: "memory",',
    "  checkSetupOnStart: false,",
    "  afdeskFlags: { headlessHost: true },",
    "  host: {",
    "    modeFile,",
    '    resumeHelper: async () => { if (resumeMarker) writeFileSync(resumeMarker, "resumed\\n", "utf8"); },',
    "  },",
    "  onShutdownRequest: (exitCode) => process.exit(exitCode),",
    "});",
    'process.stdout.write(JSON.stringify({ ready: true, url: srv.url, port: srv.port }) + "\\n");',
  ].join("\n");

  return spawnReadyProcess({
    label: "ts-boot-hold-child",
    command: process.execPath,
    args: ["--import", tsxEntry, "--input-type=module", "-e", script],
    cwd: SERVER_PKG_DIR,
    env: {
      ...process.env,
      SHADOW_TS_DATA_DIR: opts.dataDir,
      SHADOW_TS_TOKEN_FILE: opts.tokenFile,
      SHADOW_TS_MODE_FILE: opts.modeFile,
      ...(opts.resumeMarker ? { SHADOW_TS_RESUME_MARKER: opts.resumeMarker } : {}),
    },
    handles: opts.handles,
  });
}

export async function assertStranglerHostResumeParity(opts: {
  bootHoldDir: string;
  tokenFile: string;
  modeFile: string;
  version: string;
  handles: ServerProcessHandle[];
}): Promise<void> {
  writeFileSync(opts.modeFile, "boot-hold\n", "utf8");
  const tsStranglerDir = join(opts.bootHoldDir, "ts-strangler");
  const resumeMarker = join(opts.bootHoldDir, "ts-strangler-resumed");
  const tsStrangler = await spawnTsBootHoldChild({
    dataDir: tsStranglerDir,
    tokenFile: opts.tokenFile,
    modeFile: opts.modeFile,
    resumeMarker,
    handles: opts.handles,
  });
  const rust = await spawnRustCandidate({
    version: opts.version,
    legacyUpstream: tsStrangler.url,
    tokenFile: opts.tokenFile,
    hostModeFile: opts.modeFile,
    headlessHost: true,
    handles: opts.handles,
  });
  const res = await fetch(`${rust.url}/api/host/resume`, {
    method: "POST",
    headers: { authorization: `Bearer ${TOKEN}` },
  });
  expect(res.status).toBe(200);
  expect(await res.json()).toEqual({ ok: true, mode: "normal", restarting: true });
  await expect(tsStrangler.waitForExit()).resolves.toEqual({ code: 0, signal: null });
  await expect(rust.waitForExit()).resolves.toEqual({ code: 0, signal: null });
  expect(existsSync(resumeMarker)).toBe(true);
  const db = new DatabaseSync(join(tsStranglerDir, "agentflow.db"));
  try {
    const rows = db.prepare("SELECT type FROM events WHERE type = ?").all("host.mode_changed");
    expect(rows.length).toBeGreaterThanOrEqual(1);
  } finally {
    db.close();
  }
}

export async function assertQueryTokenMobilePairParity(
  legacyUrl: string,
  candidateUrl: string,
): Promise<void> {
  const path = `/api/network/mobile-pair?token=${encodeURIComponent(TOKEN)}`;
  const req = { method: "POST", headers: { "content-type": "application/json" }, body: "{}" };
  const [legacyRes, candidateRes] = await Promise.all([
    fetch(`${legacyUrl}${path}`, req),
    fetch(`${candidateUrl}${path}`, req),
  ]);
  for (const res of [legacyRes, candidateRes]) {
    expect(res.status).toBe(401);
    const body = (await res.json()) as { error: { code: string; message: string } };
    expect(body.error.code).toBe("unauthorized");
    expect(body.error.message).toBe("Local owner authentication is required.");
  }
}
