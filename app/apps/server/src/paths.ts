import { existsSync, mkdirSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

export function resolveHome(
  explicit?: string,
  env: NodeJS.ProcessEnv = process.env,
  home = homedir(),
  exists: (path: string) => boolean = existsSync,
): string {
  if (explicit) return resolve(explicit);
  const fromEnv = env.AFDESK_HOME || env.CODEDEN_HOME;
  if (fromEnv) return resolve(fromEnv);
  const preferred = join(home, ".agentflow-desk");
  const legacy = join(home, ".codeden");
  return !exists(preferred) && exists(legacy) ? legacy : preferred;
}

function resolveDbPath(home: string): string {
  const primary = join(home, "agentflow.db");
  const legacy = join(home, "codeden.db");
  if (!existsSync(primary) && existsSync(legacy)) return legacy;
  return primary;
}

/** Well-known paths inside the data directory. */
export function homePaths(home: string) {
  return {
    home,
    db: resolveDbPath(home),
    settings: join(home, "settings.json"),
    token: join(home, "install-token"),
    /** Network access switch, password hash and remote sessions (§15.1). */
    remoteAccess: join(home, "remote-access.json"),
    tailscalePendingCleanup: join(home, "tailscale-pending-cleanup.json"),
    tailscaleServeDesired: join(home, "tailscale-serve-desired.json"),
    /** Failed remote sign-ins (address and time, never the password). */
    remoteAccessLog: join(home, "logs", "remote-access.log"),
    serverLock: join(home, "server.json"),
    runnerDir: join(home, "runner"),
    runnerLock: join(home, "runner", "runner.json"),
    worktrees: join(home, "wt"),
    artifacts: join(home, "artifacts"),
    logs: join(home, "logs"),
    /** The orchestrator's working directory (§8.1). */
    orchestrator: join(home, "orchestrator"),
    /** Copies of config files taken before the editors overwrite them (§12.4). */
    backups: join(home, "backups"),
    /** Hooks switched off on the Agents page, until they are enabled again (§12.4). */
    disabledHooks: join(home, "agent-config", "disabled-hooks.json"),
    /** Dependencies installed on demand, e.g. Claude Code support (§14). */
    deps: join(home, "deps"),
    /** Models downloaded on demand, e.g. local Whisper for dictation (§11.3). */
    models: join(home, "models"),
  };
}
export type HomePaths = ReturnType<typeof homePaths>;

/** Create the data directory layout if missing. */
export function ensureHome(home: string): HomePaths {
  const paths = homePaths(home);
  for (const dir of [paths.home, paths.runnerDir, paths.worktrees, paths.artifacts, paths.logs]) {
    mkdirSync(dir, { recursive: true });
  }
  return paths;
}
