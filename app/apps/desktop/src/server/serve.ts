import { CODEDEN_VERSION, DesktopHostMessage, type DesktopServerMessage } from "@codeden/contracts";
import { applyLoginShellPath } from "@codeden/providers";
import {
  ensureHome,
  ensureInstallToken,
  markLoginShellPathApplied,
  readAfdeskEnvFlags,
  resolveHome,
  setDefaultAfHome,
  startServer,
} from "@codeden/server";
import { serverLog } from "./log";
import { createShutdownWatchdog, DEFAULT_SHUTDOWN_DEADLINE_MS } from "./shutdown-watchdog";
import { IpcDesktopUpdater } from "./update-bridge";

function shutdownDeadlineMs(): number {
  const raw = process.env.CODEDEN_SHUTDOWN_DEADLINE_MS;
  if (!raw) return DEFAULT_SHUTDOWN_DEADLINE_MS;
  const parsed = Number(raw);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : DEFAULT_SHUTDOWN_DEADLINE_MS;
}

/**
 * Start the server for the desktop app and connect it to the main process: report `ready`,
 * mirror the updater, and close on `shutdown` (with the runner when asked, as `codeden stop`
 * does) or when the main process goes away (the runner keeps running).
 */
export async function serve(opts: {
  home?: string;
  port: number;
  fake: boolean;
  tailscaleMobile?: boolean;
}): Promise<void> {
  const send = (message: DesktopServerMessage) => {
    if (!process.connected) return;
    process.send?.(message);
  };
  const home = resolveHome(opts.home);
  const paths = ensureHome(home);
  const token = ensureInstallToken(paths.token);
  const desktop = new IpcDesktopUpdater(send, CODEDEN_VERSION);
  let markApiClosing: (() => void) | undefined;
  // An app started from the Dock, the Finder or a desktop launcher has the system's minimal
  // PATH: the checks, the runner and agents look for tools on the user's login-shell PATH.
  await applyLoginShellPath();
  markLoginShellPathApplied();
  setDefaultAfHome(home);

  const envTailscaleMobile = readAfdeskEnvFlags().tailscaleMobile;
  const tailscaleMobile = opts.tailscaleMobile === true ? true : envTailscaleMobile;

  const server = await startServer({
    port: opts.port,
    dataDir: home,
    token,
    enableFakeProvider: opts.fake || process.env.CODEDEN_FAKE_PROVIDER === "1",
    afdeskFlags: tailscaleMobile === undefined ? undefined : { tailscaleMobile },
    shutdownTimeoutMs: shutdownDeadlineMs(),
    onShutdownStart: () => {
      markApiClosing?.();
    },
    onShutdownRequest: (exitCode) => {
      console.log(`server: shutdown requested through the API (code ${exitCode})`);
      process.exit(exitCode);
    },
    selfUpdate: {
      source: "desktop",
      restartCommand: "Quit AgentFlow from the tray and open it again",
      launcherVersion: CODEDEN_VERSION,
      desktop,
    },
    log: serverLog(),
  });

  const watchdog = createShutdownWatchdog({
    hasIpc: typeof process.send === "function",
    isConnected: () => process.connected,
    close: (stopRunner) => server.close({ stopRunner }),
    exit: (code) => process.exit(code),
    deadlineMs: shutdownDeadlineMs(),
    onLog: (message) => console.log(message),
    onError: (error) => console.error(error),
  });
  markApiClosing = () => watchdog.markClosing();

  process.on("message", (raw) => {
    const parsed = DesktopHostMessage.safeParse(raw);
    if (!parsed.success) return;
    if (parsed.data.type === "shutdown") watchdog.requestClose(parsed.data.stopRunner);
    else desktop.handle(parsed.data);
  });
  process.on("disconnect", () => {
    watchdog.onDisconnect();
  });
  for (const signal of ["SIGINT", "SIGTERM"] as const) {
    process.on(signal, () => {
      watchdog.onSignal(signal);
    });
  }
  watchdog.checkInitialConnection();
  if (watchdog.isClosing) return;

  console.log(`AgentFlow ${CODEDEN_VERSION} is running at ${server.url}`);
  // Network access (§15.1) works the same as with \`codeden\`: the server moves only its HTTP
  // listener when it is switched, so the app and the runner carry on.
  if (server.network.enabled) {
    for (const address of server.network.addresses()) {
      console.log(`  ${address.label}: ${address.url}`);
    }
  }
  send({
    type: "ready",
    url: server.url,
    port: server.port,
    launchUrl: server.launchUrl,
    version: CODEDEN_VERSION,
  });
}
