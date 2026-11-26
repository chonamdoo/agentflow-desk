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

  // Seed default_state_file (`<home>/gpui-pty-bindings.json`) so zero-flag `AFDESK_HOME=... desk-gpui`
  // auto-discovers the server, selects the primary session, loads thread + 20-file diff, and reattaches PTY.
  const bindingsFile = join(fixture.homeDir, "gpui-pty-bindings.json");
  writeFileSync(
    bindingsFile,
    `${JSON.stringify(
      {
        version: 1,
        slots: {
          default: {
            ptyId: pty.ptyId,
            sessionId: fixture.primarySessionId,
          },
        },
      },
      null,
      2,
    )}\n`,
    { mode: 0o600 },
  );

  const reattachScript = join(fixture.baseDir, "reattach.sh");
  writeFileSync(
    reattachScript,
    `#!/bin/sh\nset -eu\nexport AFDESK_HOME=${shellQuote(fixture.homeDir)}\nexec ${shellQuote(GPUI_BIN)} "$@"\n`,
    { mode: 0o755 },
  );

  const zeroFlagEnv = {
    ...process.env,
    AFDESK_HOME: fixture.homeDir,
  };

  // Launch desk-gpui with ZERO CLI flags via AFDESK_HOME auto-discovery.
  const gpuiChild = spawn(GPUI_BIN, [], {
    cwd: REPO_ROOT,
    env: zeroFlagEnv,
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
      `[manual-gate] desk-gpui exited (code=${code ?? "null"}, signal=${signal ?? "null"}); server & PTY ${pty.ptyId} (pid ${pty.pid}) still alive. Run ${reattachScript} (or AFDESK_HOME=${shellQuote(fixture.homeDir)} ${GPUI_BIN}) to verify zero-flag reattach.`,
    );
  });

  const summary = {
    status: "ready",
    launchMode: "zero_flag_afdesk_home_auto_discovery",
    afdeskHome: fixture.homeDir,
    bindingsFile,
    url: server.lock.url,
    sessionId: fixture.primarySessionId,
    ptyId: pty.ptyId,
    runnerPtyPid: pty.pid,
    gpuiPid: gpuiChild.pid ?? null,
    marker: pty.marker,
    diffFiles: fixture.expectedFileCount,
    diffAddedLines: fixture.expectedAddedLines,
    baseSha: fixture.baseSha,
    inboxOpenItems: 2,
    zeroFlagLaunchCommand: `AFDESK_HOME=${shellQuote(fixture.homeDir)} ${shellQuote(GPUI_BIN)}`,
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
