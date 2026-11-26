import { spawn } from "node:child_process";
import { existsSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import {
  createSeededFixture,
  openFixedBenchPty,
  REPO_ROOT,
  startIsolatedServer,
} from "./seed.mjs";

const GPUI_BIN = resolve(REPO_ROOT, "experiments/desk-gpui/target/release/desk-gpui");

function shellQuote(value) {
  return `'${String(value).replace(/'/g, `'\\''`)}'`;
}

async function main() {
  if (!existsSync(GPUI_BIN)) {
    throw new Error(`Missing GPUI release binary at ${GPUI_BIN}`);
  }

  const fixture = await createSeededFixture({ sessionCount: 6 });
  let cleaningUp = false;
  const shutdown = async (signal) => {
    if (cleaningUp) return;
    cleaningUp = true;
    console.log(`\n[manual-gate] Received ${signal}; cleaning up isolated server, runner, and temp dir...`);
    try {
      await fixture.cleanup();
    } finally {
      process.exit(0);
    }
  };
  process.on("SIGINT", () => void shutdown("SIGINT"));
  process.on("SIGTERM", () => void shutdown("SIGTERM"));

  const server = await startIsolatedServer(fixture.homeDir);
  const pty = await openFixedBenchPty(fixture.homeDir, fixture.worktreeDir);

  const tokenFile = join(fixture.homeDir, "install-token");
  const stateFile = join(fixture.baseDir, "manual-gate-state.json");
  const reattachScript = join(fixture.baseDir, "reattach.sh");

  const reattachCmd = [
    shellQuote(GPUI_BIN),
    "--url",
    shellQuote(server.lock.url),
    "--token-file",
    shellQuote(tokenFile),
    "--session-id",
    shellQuote(fixture.primarySessionId),
    "--state-file",
    shellQuote(stateFile),
    "--diff-scope",
    "session",
  ].join(" ");

  writeFileSync(
    reattachScript,
    `#!/bin/sh\nset -eu\nexec ${reattachCmd} "$@"\n`,
    { mode: 0o755 },
  );

  const gpuiArgs = [
    "--url",
    server.lock.url,
    "--token-file",
    tokenFile,
    "--session-id",
    fixture.primarySessionId,
    "--pty-id",
    pty.ptyId,
    "--state-file",
    stateFile,
    "--diff-scope",
    "session",
  ];

  const gpuiChild = spawn(GPUI_BIN, gpuiArgs, {
    cwd: REPO_ROOT,
    stdio: ["ignore", "pipe", "pipe"],
  });

  gpuiChild.stdout?.on("data", (chunk) => {
    process.stdout.write(`[desk-gpui stdout] ${chunk}`);
  });
  gpuiChild.stderr?.on("data", (chunk) => {
    process.stderr.write(`[desk-gpui stderr] ${chunk}`);
  });
  gpuiChild.on("exit", (code, signal) => {
    if (cleaningUp) return;
    console.log(
      `[manual-gate] desk-gpui exited (code=${code ?? "null"}, signal=${signal ?? "null"}); server & PTY ${pty.ptyId} (pid ${pty.pid}) still alive. Run ${reattachScript} to verify reattach.`,
    );
  });

  const summary = {
    status: "ready",
    url: server.lock.url,
    sessionId: fixture.primarySessionId,
    ptyId: pty.ptyId,
    runnerPtyPid: pty.pid,
    gpuiPid: gpuiChild.pid ?? null,
    marker: pty.marker,
    diffFiles: fixture.expectedFileCount,
    diffAddedLines: fixture.expectedAddedLines,
    baseSha: fixture.baseSha,
    reattachScript,
  };
  console.log("MANUAL_GATE_READY:" + JSON.stringify(summary, null, 2));

  // Keep isolated server + runner alive until SIGINT/SIGTERM.
  await new Promise(() => {});
}

main().catch((err) => {
  console.error("[manual-gate] Fatal error:", err);
  process.exit(1);
});
