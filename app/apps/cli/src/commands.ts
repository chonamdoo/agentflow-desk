/**
 * The commands that run on the server code: start CodeDen (the default), `doctor`, `update`,
 * `stop`, `password` and `network`. `main.ts` loads this module only for them, so
 * `runner-link` never loads the server.
 */
import { join } from "node:path";
import { CODEDEN_VERSION } from "@codeden/contracts";
import { applyLoginShellPath } from "@codeden/providers";
import {
  ensureHome,
  ensureInstallToken,
  markLoginShellPathApplied,
  type RunningServer,
  resolveHome,
  setDefaultAfHome,
  startServer,
} from "@codeden/server";
import { DEFAULT_PORT, HELP, type ParsedCli } from "./args";
import { botsCommand } from "./bots-commands";
import { doctor } from "./doctor";
import { hostCommand } from "./host-command";
import type { LaunchInfo } from "./launcher";
import { networkCommand, passwordCommand } from "./network-command";
import { openBrowser } from "./open-browser";
import { handOver } from "./restart";
import { findRunningServer } from "./running";
import { sessionCommand } from "./session-command";
import { stop } from "./stop";
import { updateCommand } from "./update-command";

/** What the launcher recorded; a plain workspace run (tests) counts as a source checkout. */
function launchInfo(home: string): LaunchInfo {
  const info = (globalThis as Record<string, unknown>).__CODEDEN_LAUNCH__ as LaunchInfo | undefined;
  return (
    info ?? {
      binEntry: process.argv[1] ?? "",
      binVersion: CODEDEN_VERSION,
      kind: "source",
      source: "source",
      restartCommand: "codeden",
      home,
      warning: null,
    }
  );
}

/** Run the command in `parsed`; resolves with the exit code (never, while a server runs). */
export async function runCommand(args: string[], parsed: ParsedCli): Promise<number> {
  const { values, positionals } = parsed;
  const home = resolveHome(values.home);
  const launch = launchInfo(home);
  const command = positionals[0];
  // Started from a desktop launcher, this process has the system's minimal PATH: the checks,
  // the server and the runner it starts look for tools on the user's login-shell PATH.
  if (command === undefined || command === "doctor" || command === "host") {
    await applyLoginShellPath();
    markLoginShellPathApplied();
    setDefaultAfHome(home);
  }
  if (command === "doctor") return doctor(home, { install: values.install, launch });
  if (command === "stop") return stop(home);
  if (command === "update") return updateCommand(home, { rollback: values.rollback, launch });
  if (command === "password") return passwordCommand(home, { generate: values.generate });
  if (command === "network") return networkCommand(home, positionals[1]);
  if (command === "host") {
    return hostCommand(home, positionals.slice(1), {
      json: values.json,
      commit: values.commit,
      originalRetired: values["original-retired"],
      modeFile: values["mode-file"],
      hostctlBin: values.hostctl,
      url: values.url,
    });
  }
  if (command === "session") {
    return sessionCommand(home, positionals.slice(1), {
      scope: values.scope,
      json: values.json,
      port: values.port,
      url: values.url,
    });
  }
  if (command === "bots") {
    return botsCommand(home, positionals.slice(1), {
      json: values.json,
      all: values.all,
      bot: values.bot,
      status: values.status,
      routine: values.routine,
      limit: values.limit,
      reason: values.reason,
      url: values.url,
    });
  }
  if (command) {
    console.error(`Unknown command "${command}".\n\n${HELP}`);
    return 2;
  }

  const paths = ensureHome(home);
  const token = ensureInstallToken(paths.token);
  const running = await findRunningServer(paths.serverLock);
  if (running) {
    const cleanUrl = `http://127.0.0.1:${running.port}/`;
    const url = `${cleanUrl}?token=${token}`;
    console.log(`AgentFlow is already running: ${values["no-open"] ? cleanUrl : url}`);
    if (!values["no-open"]) openBrowser(url);
    return 0;
  }

  const port = values.port ? Number(values.port) : DEFAULT_PORT;
  if (!Number.isInteger(port) || port < 0 || port > 65535) {
    console.error(`Invalid port "${values.port}".`);
    return 2;
  }
  let server: RunningServer;
  let stopping = false;
  const shutdown = (signal: NodeJS.Signals) => {
    if (stopping) return;
    stopping = true;
    console.log(`Received ${signal}; stopping the server.`);
    void server.close().then(
      () => process.exit(0),
      () => process.exit(1),
    );
  };
  try {
    server = await startServer({
      port,
      dataDir: home,
      token,
      enableFakeProvider: process.env.CODEDEN_FAKE_PROVIDER === "1",
      ...(values["tailscale-mobile"] ? { afdeskFlags: { tailscaleMobile: true } } : {}),
      onShutdownRequest: (exitCode) => process.exit(exitCode),
      selfUpdate: {
        source: launch.source,
        restartCommand: launch.restartCommand,
        launcherVersion: launch.binVersion,
        warning: launch.warning,
        restart:
          launch.source === "packaged"
            ? (target) => {
                process.off("SIGINT", shutdown);
                process.off("SIGTERM", shutdown);
                void handOver({
                  server,
                  home,
                  args,
                  target,
                  fromVersion: CODEDEN_VERSION,
                  launch,
                  selfEntry: join(import.meta.dirname, "cli.js"),
                }).then((code) => process.exit(code));
              }
            : undefined,
      },
      log: (m) => {
        if (process.env.CODEDEN_DEBUG) console.log(`[codeden] ${m}`);
      },
    });
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "EADDRINUSE") {
      console.error(`Port ${port} is in use. Try: codeden --port ${port + 1}`);
      return 1;
    }
    throw error;
  }

  console.log(`AgentFlow ${CODEDEN_VERSION} is running at ${server.url}`);
  const cleanUrl = server.url ? `${server.url.replace(/\/$/, "")}/` : undefined;
  console.log(`Open: ${values["no-open"] ? cleanUrl : server.launchUrl}`);
  if (server.network.enabled) {
    console.log("Network access is on. Open AgentFlow on your phone or tablet at:");
    for (const a of server.network.addresses()) console.log(`  ${a.label.padEnd(16)} ${a.url}`);
  }
  console.log("Press Ctrl+C to stop the server (agents keep running in the runner).");
  if (!values["no-open"]) openBrowser(server.launchUrl);

  process.on("SIGINT", shutdown);
  process.on("SIGTERM", shutdown);
  return new Promise<number>(() => {});
}
