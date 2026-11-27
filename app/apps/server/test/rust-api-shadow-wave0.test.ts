import { type ChildProcess, execFile, spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { CODEDEN_VERSION } from "@codeden/contracts";
import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";
import { startServer } from "../src/server";
import type { RunningServer } from "../src/server-types";

const execFileAsync = promisify(execFile);

const TOKEN = "rust-api-wave0-shadow-token";
const TEST_DIR = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(TEST_DIR, "../../../..");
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
const CASSETTE_PATH = join(TEST_DIR, "fixtures/rust-api-wave0-cassette.jsonl");
const STARTUP_TIMEOUT_MS = 15_000;
const STOP_TIMEOUT_MS = 3_000;

interface ReadyLine {
  ready: boolean;
  url: string;
  port: number;
}

interface ShadowMismatch {
  case_id: string;
  kind: string;
  path: string;
  legacy: string;
  candidate: string;
  fingerprint: string;
}

interface ShadowDiffReport {
  ok: boolean;
  total: number;
  matched: number;
  mismatched: number;
  mismatches: ShadowMismatch[];
  fingerprints: Record<string, number>;
}

interface RustServerHandle {
  url: string;
  port: number;
  stop: () => Promise<void>;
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

async function spawnRustCandidate(opts: {
  version: string;
  legacyUpstream: string;
  handles: RustServerHandle[];
}): Promise<RustServerHandle> {
  const child = spawn(
    DESK_SERVER_BIN,
    [
      "--port",
      "0",
      "--host",
      "127.0.0.1",
      "--token",
      TOKEN,
      "--version",
      opts.version,
      "--host-mode",
      "normal",
      "--legacy-upstream",
      opts.legacyUpstream,
    ],
    {
      cwd: REPO_ROOT,
      stdio: ["ignore", "pipe", "pipe"],
    },
  );

  const stop = () => stopChild(child);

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
      fail(`af-desk-server did not emit ready JSON within ${STARTUP_TIMEOUT_MS}ms`);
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
      fail(`af-desk-server spawn error: ${err.message}`);
    };

    const onExit = (code: number | null, signal: NodeJS.Signals | null) => {
      fail(`af-desk-server exited prematurely (code=${String(code)}, signal=${String(signal)})`);
    };

    child.stderr?.setEncoding("utf8");
    child.stderr?.on("data", onStderr);
    child.stdout?.setEncoding("utf8");
    child.stdout?.on("data", onStdout);
    child.once("error", onError);
    child.once("exit", onExit);
  });

  const handle: RustServerHandle = {
    url: ready.url,
    port: ready.port,
    stop,
  };
  opts.handles.push(handle);
  return handle;
}

async function runShadowVerifier(opts: {
  legacyUrl: string;
  candidateUrl: string;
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
        CASSETTE_PATH,
        "--token",
        TOKEN,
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

describe("Wave 0 Rust Strangler Fig shadow differential parity", () => {
  const rustHandles: RustServerHandle[] = [];
  let dataDir: string | undefined;
  let tsServer: RunningServer | undefined;

  beforeAll(async () => {
    await execFileAsync("cargo", ["build", "--manifest-path", CARGO_MANIFEST, "--offline"], {
      cwd: REPO_ROOT,
      encoding: "utf8",
      maxBuffer: 16 * 1024 * 1024,
    });
    dataDir = mkdtempSync(join(tmpdir(), "afdesk-rust-shadow-w0-"));
    tsServer = await startServer({
      port: 0,
      dataDir,
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      afdeskFlags: { headlessHost: false },
    });
  }, 120_000);

  afterEach(async () => {
    while (rustHandles.length > 0) {
      const handle = rustHandles.pop();
      if (handle) await handle.stop();
    }
  });

  afterAll(async () => {
    while (rustHandles.length > 0) {
      const handle = rustHandles.pop();
      if (handle) await handle.stop();
    }
    if (tsServer) {
      await tsServer.close({ stopRunner: false });
      tsServer = undefined;
    }
    if (dataDir) {
      rmSync(dataDir, { recursive: true, force: true });
      dataDir = undefined;
    }
  });

  it("achieves 100% differential parity across Wave 0 native and proxied routes", async () => {
    if (!tsServer) {
      throw new Error("TS legacy server was not started");
    }
    const rust = await spawnRustCandidate({
      version: CODEDEN_VERSION,
      legacyUpstream: tsServer.url,
      handles: rustHandles,
    });
    const { exitCode, report } = await runShadowVerifier({
      legacyUrl: tsServer.url,
      candidateUrl: rust.url,
    });

    expect(exitCode).toBe(0);
    expect(report.ok).toBe(true);
    expect(report.total).toBe(5);
    expect(report.matched).toBe(5);
    expect(report.mismatched).toBe(0);
    expect(report.mismatches).toEqual([]);
  });

  it("detects a version mutant with non-zero exit, $.version mismatch, and SHA-256 fingerprint", async () => {
    if (!tsServer) {
      throw new Error("TS legacy server was not started");
    }
    const mutant = await spawnRustCandidate({
      version: "0.0.0-mutant",
      legacyUpstream: tsServer.url,
      handles: rustHandles,
    });
    const { exitCode, report } = await runShadowVerifier({
      legacyUrl: tsServer.url,
      candidateUrl: mutant.url,
    });

    expect(exitCode).toBe(1);
    expect(report.ok).toBe(false);
    expect(report.mismatched).toBeGreaterThanOrEqual(1);
    const versionMismatch = report.mismatches.find((m) => m.path === "$.version");
    expect(versionMismatch).toBeDefined();
    expect(versionMismatch?.fingerprint).toMatch(/^[0-9a-f]{64}$/);
  });
});
