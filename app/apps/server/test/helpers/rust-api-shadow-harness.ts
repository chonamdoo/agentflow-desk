import { type ChildProcess, execFile, spawn } from "node:child_process";
import { chmodSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import net from "node:net";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);

export const TOKEN = "rust-api-wave0-shadow-token-0123456789abcdef";

const HELPERS_DIR = dirname(fileURLToPath(import.meta.url));
const TEST_DIR = dirname(HELPERS_DIR);
const REPO_ROOT = resolve(TEST_DIR, "../../../..");
const SERVER_PKG_DIR = join(REPO_ROOT, "app/apps/server");
const SERVER_ENTRY_URL = pathToFileURL(join(SERVER_PKG_DIR, "src/server.ts")).href;
const CARGO_MANIFEST = join(REPO_ROOT, "server-rs/Cargo.toml");
const TARGET_DEBUG = join(REPO_ROOT, "server-rs/target/debug");
const DESK_SERVER_BIN = join(
  TARGET_DEBUG,
  process.platform === "win32" ? "af-desk-server.exe" : "af-desk-server",
);
const VERIFIER_BIN = join(
  TARGET_DEBUG,
  process.platform === "win32" ? "af-shadow-verifier.exe" : "af-shadow-verifier",
);
export const WAVE0_CASSETTE_PATH = join(TEST_DIR, "fixtures/rust-api-wave0-cassette.jsonl");
export const BOOTHOLD_CASSETTE_PATH = join(
  TEST_DIR,
  "fixtures/rust-api-wave0-boothold-cassette.jsonl",
);

const STARTUP_TIMEOUT_MS = 20_000;
const STOP_TIMEOUT_MS = 3_000;
const EXIT_WAIT_TIMEOUT_MS = 5_000;

interface ReadyLine {
  ready: boolean;
  url: string;
  port: number;
}

export interface ShadowMismatch {
  case_id: string;
  kind: string;
  path: string;
  legacy: string;
  candidate: string;
  fingerprint: string;
}

export interface ShadowDiffReport {
  ok: boolean;
  total: number;
  matched: number;
  mismatched: number;
  mismatches: ShadowMismatch[];
  fingerprints: Record<string, number>;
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

export interface RawHttpResponse {
  statusLine: string;
  headers: Record<string, string>;
  body: string;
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

  const stop = () => stopChild(child);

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

  const handle: ServerProcessHandle = {
    url: ready.url,
    port: ready.port,
    stop,
    waitForExit,
  };
  opts.handles.push(handle);
  return handle;
}

export async function spawnRustCandidate(opts: {
  version: string;
  legacyUpstream?: string;
  tokenFile: string;
  hostModeFile?: string;
  headlessHost?: boolean;
  resumeCmd?: string;
  shadowLog?: string;
  handles: ServerProcessHandle[];
}): Promise<ServerProcessHandle> {
  const args = [
    "--port",
    "0",
    "--host",
    "127.0.0.1",
    "--token-file",
    opts.tokenFile,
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
  });
}

export async function spawnTsBootHoldChild(opts: {
  dataDir: string;
  tokenFile: string;
  modeFile: string;
  handles: ServerProcessHandle[];
}): Promise<ServerProcessHandle> {
  const tsxEntry = pathToFileURL(createRequire(import.meta.url).resolve("tsx")).href;
  const script = [
    'import { readFileSync } from "node:fs";',
    `import { startServer } from ${JSON.stringify(SERVER_ENTRY_URL)};`,
    "const dataDir = process.env.SHADOW_TS_DATA_DIR;",
    "const tokenFile = process.env.SHADOW_TS_TOKEN_FILE;",
    "const modeFile = process.env.SHADOW_TS_MODE_FILE;",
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
    "  host: { modeFile, resumeHelper: async () => {} },",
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
    },
    handles: opts.handles,
  });
}

export async function runShadowVerifier(opts: {
  legacyUrl: string;
  candidateUrl: string;
  cassettePath: string;
  tokenFile: string;
}): Promise<{ exitCode: number; report: ShadowDiffReport; stderr: string }> {
  return new Promise((resolveRun, rejectRun) => {
    const child = spawn(
      VERIFIER_BIN,
      [
        "replay",
        "--legacy",
        opts.legacyUrl,
        "--candidate",
        opts.candidateUrl,
        "--cassette",
        opts.cassettePath,
        "--token-file",
        opts.tokenFile,
      ],
      {
        cwd: REPO_ROOT,
        stdio: ["ignore", "pipe", "pipe"],
      },
    );

    let stdout = "";
    let stderr = "";

    child.stdout?.setEncoding("utf8");
    child.stdout?.on("data", (chunk: string) => {
      stdout += chunk;
    });

    child.stderr?.setEncoding("utf8");
    child.stderr?.on("data", (chunk: string) => {
      stderr += chunk;
    });

    child.once("error", (err) => {
      rejectRun(err);
    });

    child.once("close", (code) => {
      try {
        const report = JSON.parse(stdout) as ShadowDiffReport;
        resolveRun({ exitCode: code ?? -1, report, stderr });
      } catch (err) {
        const message = err instanceof Error ? err.message : String(err);
        rejectRun(
          new Error(
            `Failed to parse af-shadow-verifier JSON (${message}); exit=${String(code)}\nstdout: ${stdout}\nstderr: ${stderr}`,
          ),
        );
      }
    });
  });
}

export async function sendRawRequest(port: number, payload: Buffer): Promise<RawHttpResponse> {
  return new Promise((resolveRaw, rejectRaw) => {
    const socket = net.connect(port, "127.0.0.1", () => {
      socket.write(payload);
    });
    const chunks: Buffer[] = [];
    socket.on("data", (chunk: Buffer) => {
      chunks.push(chunk);
    });
    socket.on("error", rejectRaw);
    socket.on("end", () => {
      const raw = Buffer.concat(chunks).toString("utf8");
      const sepIdx = raw.indexOf("\r\n\r\n");
      const head = sepIdx >= 0 ? raw.slice(0, sepIdx) : raw;
      const body = sepIdx >= 0 ? raw.slice(sepIdx + 4) : "";
      const lines = head.split("\r\n");
      const statusLine = lines[0] ?? "";
      const headers: Record<string, string> = {};
      for (const line of lines.slice(1)) {
        const colon = line.indexOf(":");
        if (colon > 0) {
          headers[line.slice(0, colon).trim().toLowerCase()] = line.slice(colon + 1).trim();
        }
      }
      resolveRaw({ statusLine, headers, body });
    });
  });
}

export function buildNonAsciiOriginRequest(port: number, token = TOKEN): Buffer {
  return Buffer.concat([
    Buffer.from(
      `GET /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nAuthorization: Bearer ${token}\r\nOrigin: http://`,
    ),
    Buffer.from([0x80]),
    Buffer.from("evil.example\r\nConnection: close\r\n\r\n"),
  ]);
}

export function writeCassetteLines(filePath: string, entries: readonly unknown[]): string {
  const body = entries.map((entry) => JSON.stringify(entry)).join("\n");
  writeFileSync(filePath, `${body}\n`, "utf8");
  return filePath;
}

export function countCassetteCases(cassettePath: string): number {
  const raw = readFileSync(cassettePath, "utf8");
  return raw
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0).length;
}

export function loadBootHoldBlockedCases(): Array<{ id: string; path: string }> {
  const raw = readFileSync(BOOTHOLD_CASSETTE_PATH, "utf8");
  const out: Array<{ id: string; path: string }> = [];
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    const parsed = JSON.parse(trimmed) as { id: string; method?: string; path: string };
    if (parsed.method === "POST" && parsed.path !== "/api/host/resume") {
      out.push({ id: parsed.id, path: parsed.path });
    }
  }
  return out;
}
