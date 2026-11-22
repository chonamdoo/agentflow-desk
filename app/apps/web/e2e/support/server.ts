import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { sweepProcesses } from "./process-sweep";

export interface E2eServer {
  url: string;
  launchUrl: string;
  token: string;
  home: string;
  afStateDir: string;
  /**
   * The folder the server treats as `~` for agent config (`~/.claude`, `~/.codex`): a temp
   * folder, so tests never touch the real user's files. Seeded with `~/.claude/CLAUDE.md`.
   */
  userHome: string;
  /** A fresh git repo the tests add as a project. */
  repo: string;
  stop(): Promise<void>;
}

const here = import.meta.dirname;

/** The seeded global Claude memory file in the temp user home. */
export const E2E_CLAUDE_MD = "# Global rules\n\n- Keep answers short.\n";
const repoRoot = resolve(here, "../../../..");

/** A small committed git repo in a temp folder. */
export function makeTempRepo(parent: string): string {
  const repo = join(parent, "demo-repo");
  const git = (...args: string[]) => execFileSync("git", args, { cwd: repo, stdio: "ignore" });
  execFileSync("git", ["init", "-q", "-b", "main", repo], { stdio: "ignore" });
  git("config", "user.email", "e2e@codeden.test");
  git("config", "user.name", "CodeDen E2E");
  git("config", "core.autocrlf", "false");
  writeFileSync(join(repo, "README.md"), "# Demo repo\n\nUsed by the CodeDen end-to-end tests.\n");
  writeFileSync(join(repo, "package.json"), '{ "name": "demo-repo", "version": "1.0.0" }\n');
  git("add", ".");
  git("commit", "-q", "-m", "Initial commit");
  return repo;
}

export interface E2eServerOptions {
  /** Load the real Claude Code, Codex and OpenCode adapters. */
  builtin?: boolean;
  /**
   * Adjust the server's environment, e.g. a PATH with fake CLIs. Gets the run's temp folder
   * (removed on stop) and the environment so far.
   */
  env?: (base: string, env: NodeJS.ProcessEnv) => NodeJS.ProcessEnv;
  /**
   * Keep the server's PATH as given: no refresh from the Windows registry before setup
   * checks, so tools installed on this machine stay out of a test that pins PATH.
   */
  pinPath?: boolean;
}

/**
 * Start a real server + runner on a free port with an isolated `CODEDEN_HOME`, the Fake
 * provider on and the real adapters off (unless `builtin`). Resolves once it is listening.
 */
export async function startE2eServer(opts: E2eServerOptions = {}): Promise<E2eServer> {
  // Canonical path: the server stores realpaths, and CI temp dirs are 8.3 short names on
  // Windows and a symlink on macOS, so the specs could not find the project they added.
  const base = realpathSync.native(mkdtempSync(join(tmpdir(), "codeden-e2e-")));
  const home = join(base, "home");
  const repo = makeTempRepo(base);
  const userHome = join(base, "user-home");
  mkdirSync(join(userHome, ".claude"), { recursive: true });
  mkdirSync(join(userHome, ".codex"), { recursive: true });
  writeFileSync(join(userHome, ".claude", "CLAUDE.md"), E2E_CLAUDE_MD);

  const afBinDir = join(base, "af-bin");
  const afStateDir = join(base, "af-state");
  mkdirSync(afBinDir, { recursive: true });
  mkdirSync(afStateDir, { recursive: true });
  writeFileSync(join(afStateDir, "events.log"), "");
  mkdirSync(home, { recursive: true });
  const afBin = process.env.AF_SEAM_BIN || join(afBinDir, "af");
  if (!process.env.AF_SEAM_BIN) {
    const afScript = `#!/bin/sh
cmd="$1"
shift

node -e '
  const fs = require("node:fs");
  const path = require("node:path");
  const stateRoot = process.env.AGENT_FLOW_STATE_ROOT || process.argv[1];
  const cmd = process.argv[2];
  const args = process.argv.slice(3);
  try {
    fs.mkdirSync(stateRoot, { recursive: true });
    fs.appendFileSync(path.join(stateRoot, "af-calls.jsonl"), JSON.stringify({ cmd, args }) + "\\n");
  } catch (err) {
    console.error(err);
  }
' "${afStateDir}" "$cmd" "$@"

if [ "$cmd" = "state-root" ]; then
  echo "\${AGENT_FLOW_STATE_ROOT:-${afStateDir}}"
  exit 0
fi

if [ "$cmd" = "host" ] && [ "$1" = "id" ]; then
  echo "e2e-host-id"
  exit 0
fi

if [ "$cmd" = "status" ]; then
  board_file="\${AGENT_FLOW_STATE_ROOT:-${afStateDir}}/board.json"
  events_file="\${AGENT_FLOW_STATE_ROOT:-${afStateDir}}/events.log"
  is_watch=0
  for a in "$@"; do
    if [ "$a" = "--watch" ]; then
      is_watch=1
    fi
  done
  if [ "$is_watch" = "1" ]; then
    printf '{"event":"ready"}\\n'
    touch "$events_file"
    exec tail -n 0 -F "$events_file" 2>/dev/null
  fi
  if [ -f "$board_file" ]; then
    cat "$board_file"
    exit 0
  fi
  exit 1
fi

if [ "$cmd" = "start" ]; then
  req_id="req-e2e"
  origin=""
  while [ $# -gt 0 ]; do
    if [ "$1" = "--request-id" ]; then
      req_id="$2"
      shift 2
    elif [ "$1" = "--origin" ]; then
      origin="$2"
      shift 2
    else
      shift
    fi
  done
  printf '{"requested":"%s","origin":"%s","run":"run-e2e"}\\n' "$req_id" "$origin"
  exit 0
fi

if [ "$cmd" = "project" ] && [ "$1" = "add" ]; then
  proj_path="$2"
  [ -z "$proj_path" ] && proj_path="/repo"
  exec node -e '
    const fs = require("node:fs");
    const path = require("node:path");
    const stateRoot = process.env.AGENT_FLOW_STATE_ROOT || process.argv[1];
    const pPath = process.argv[2];
    const boardFile = path.join(stateRoot, "board.json");
    let board = { schema: "af-board/1", host: "e2e-host-id", projects: [], cards: [], runs: [] };
    if (fs.existsSync(boardFile)) {
      try { board = JSON.parse(fs.readFileSync(boardFile, "utf-8")); } catch {}
    }
    if (!board.projects) board.projects = [];
    const existing = board.projects.find((p) => p.path === pPath);
    const projId = existing ? existing.id : (pPath === "/repo" ? "proj-c13" : "proj-" + path.basename(pPath));
    if (!existing) {
      board.projects.push({
        id: projId,
        path: pPath,
        board: { cards: [], runs: [] },
      });
    }
    fs.writeFileSync(boardFile, JSON.stringify(board));
    fs.appendFileSync(path.join(stateRoot, "events.log"), JSON.stringify({ event: "board", path: pPath }) + "\\n");
    console.log(JSON.stringify({ project: { id: projId, path: pPath }, added: !existing, kit: { action: "current", version: "0.2.0", capabilities: [] } }));
  ' "\${AGENT_FLOW_STATE_ROOT:-${afStateDir}}" "$proj_path"
fi

if [ "$cmd" = "install" ]; then
  printf '{"ok":true,"kit":{"version":"0.2.0"}}\\n'
  exit 0
fi

printf '{"ok":true}\\n'
exit 0
`;
    writeFileSync(afBin, afScript, { mode: 0o755 });
  }
  const toolsLockJson = JSON.stringify({
    schema: 1,
    af: { path: afBin, version: "0.1.0" },
  });
  writeFileSync(join(home, "tools.lock.json"), toolsLockJson);
  writeFileSync(join(afStateDir, "tools.lock.json"), toolsLockJson);

  const baseEnv = {
    ...process.env,
    CODEDEN_HOME: home,
    CODEDEN_UPDATE_CHECK: "0",
    AGENT_FLOW_STATE_ROOT: afStateDir,
    AFDESK_TEST: "1",
    // A real OpenCode on this machine (the setup check) never sees the user's own data.
    XDG_DATA_HOME: join(base, "xdg", "data"),
    XDG_CONFIG_HOME: join(base, "xdg", "config"),
    XDG_STATE_HOME: join(base, "xdg", "state"),
    XDG_CACHE_HOME: join(base, "xdg", "cache"),
  };
  const child: ChildProcess = spawn(
    process.execPath,
    [
      "--import",
      "tsx",
      join(here, "start-server.ts"),
      "--home",
      home,
      "--user-home",
      userHome,
      "--port",
      "0",
      "--exit-with-stdin",
      ...(opts.builtin ? ["--builtin"] : []),
      ...(opts.pinPath ? ["--no-path-refresh"] : []),
    ],
    {
      cwd: repoRoot,
      stdio: ["pipe", "pipe", "pipe"],
      env: opts.env ? opts.env(base, baseEnv) : baseEnv,
    },
  );
  let log = "";
  const ready = await new Promise<{ url: string; launchUrl: string; token: string }>(
    (resolveReady, reject) => {
      const timer = setTimeout(
        () => reject(new Error(`server did not start in time:\n${log}`)),
        90_000,
      );
      const onData = (chunk: Buffer) => {
        log += chunk.toString();
        const line = log.split(/\r?\n/).find((l) => l.startsWith("CODEDEN_E2E_READY "));
        if (!line) return;
        clearTimeout(timer);
        resolveReady(JSON.parse(line.slice("CODEDEN_E2E_READY ".length)));
      };
      child.stdout?.on("data", onData);
      child.stderr?.on("data", (c: Buffer) => {
        log += c.toString();
      });
      child.once("exit", (code) => {
        clearTimeout(timer);
        reject(new Error(`server exited early (${code}):\n${log}`));
      });
    },
  );
  if (process.env.CODEDEN_E2E_LOG) child.stdout?.pipe(process.stdout);

  return {
    ...ready,
    home,
    userHome,
    repo,
    afStateDir,
    async stop() {
      await fetch(`${ready.url}/api/shutdown`, {
        method: "POST",
        headers: { authorization: `Bearer ${ready.token}`, "content-type": "application/json" },
        body: JSON.stringify({ stopRunner: true }),
      }).catch(() => undefined);
      await new Promise<void>((done) => {
        if (child.exitCode !== null) return done();
        const timer = setTimeout(() => {
          child.kill();
          done();
        }, 15_000);
        child.once("exit", () => {
          clearTimeout(timer);
          done();
        });
      });
      // Backstop: nothing started from this run's temp folder (runner, terminals) survives it.
      await sweepProcesses(base, 5_000);
      try {
        rmSync(base, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
      } catch {
        // Windows may still hold a handle on the worktree; the temp folder is cleaned later.
      }
    },
  };
}
