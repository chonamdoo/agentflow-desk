import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { DEEP_LINK_SCHEME } from "@codeden/contracts";

export interface RemoteLaunchArgs {
  destination: string;
  identityFile?: string;
  remotePort?: number;
  sshBinary?: string;
}

/** What the app was started with. */
export interface LaunchArgs {
  /** `--home <dir>`, else `AFDESK_HOME`, else `CODEDEN_HOME`, else `~/.agentflow-desk`. */
  home: string;
  /** `--port <n>`: port for a server the app starts (default 4317, then any free port). */
  port: number | null;
  /** `--hidden`: start in the tray without showing the window (open at login). */
  hidden: boolean;
  /** `--fake`: load the scripted Fake provider (development and tests). */
  fake: boolean;
  /** An `agentflow-desk://` link passed on the command line (Windows and Linux). */
  deepLink: string | null;
  /** `--remote <ssh-dest>` or `AFDESK_REMOTE_SSH`: attach to a remote headless host (§3.3). */
  remote?: RemoteLaunchArgs;
}

export const DEFAULT_PORT = 4317;

/**
 * Parse the app's command line. Chromium and Electron switches (`--inspect`, `--no-sandbox`,
 * the app path in development) are ignored. Works on a second instance's argv too.
 */
export function parseLaunchArgs(
  argv: readonly string[],
  env: NodeJS.ProcessEnv = process.env,
  home = homedir(),
  exists: (path: string) => boolean = existsSync,
): LaunchArgs {
  let explicitHome: string | null = null;
  let port: number | null = null;
  let hidden = false;
  let fake = false;
  let deepLink: string | null = null;
  let remoteDestination: string | null = null;
  let remoteIdentity: string | null = null;
  let remotePort: number | null = null;
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i] as string;
    const [flag, inline] = arg.startsWith("--") ? splitFlag(arg) : [arg, undefined];
    const value = () => inline ?? argv[++i];
    if (flag === "--home") explicitHome = value() ?? null;
    else if (flag === "--port") {
      const n = Number(value());
      port = Number.isInteger(n) && n >= 0 && n <= 65535 ? n : null;
    } else if (flag === "--hidden") hidden = true;
    else if (flag === "--fake") fake = true;
    else if (flag === "--remote") remoteDestination = value()?.trim() || null;
    else if (flag === "--remote-identity") remoteIdentity = value()?.trim() || null;
    else if (flag === "--remote-port") {
      const n = Number(value());
      remotePort = Number.isInteger(n) && n >= 1 && n <= 65535 ? n : null;
    } else if (arg.toLowerCase().startsWith(`${DEEP_LINK_SCHEME}:`)) deepLink = arg;
  }
  const chosen = explicitHome || env.AFDESK_HOME || env.CODEDEN_HOME;
  const preferred = join(home, ".agentflow-desk");
  const legacy = join(home, ".codeden");
  const defaultHome = !exists(preferred) && exists(legacy) ? legacy : preferred;
  const resolvedRemoteDest = remoteDestination || env.AFDESK_REMOTE_SSH?.trim() || null;
  const resolvedRemoteIdentity = remoteIdentity || env.AFDESK_REMOTE_IDENTITY?.trim() || undefined;
  const envRemotePort = env.AFDESK_REMOTE_PORT ? Number(env.AFDESK_REMOTE_PORT) : Number.NaN;
  const resolvedRemotePort =
    remotePort ??
    (Number.isInteger(envRemotePort) && envRemotePort >= 1 && envRemotePort <= 65535
      ? envRemotePort
      : undefined);
  const remote: RemoteLaunchArgs | undefined = resolvedRemoteDest
    ? {
        destination: resolvedRemoteDest,
        ...(resolvedRemoteIdentity ? { identityFile: resolvedRemoteIdentity } : {}),
        ...(resolvedRemotePort !== undefined ? { remotePort: resolvedRemotePort } : {}),
      }
    : undefined;
  return {
    home: chosen ? resolve(chosen) : defaultHome,
    port,
    hidden,
    fake: fake || env.CODEDEN_FAKE_PROVIDER === "1",
    deepLink,
    ...(remote ? { remote } : {}),
  };
}

function splitFlag(arg: string): [string, string | undefined] {
  const eq = arg.indexOf("=");
  return eq === -1 ? [arg, undefined] : [arg.slice(0, eq), arg.slice(eq + 1)];
}
