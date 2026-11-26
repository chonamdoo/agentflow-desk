import { type ChildProcess, execFileSync, type SpawnOptions, spawn } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, readFileSync, statSync } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";
import { agentEnv } from "./agent-env";
import { type AfScope, wrapCommand } from "./scope";
import { currentSession } from "./session-context";
import { appendBoundedTail } from "./text";
import type { ScopedWorkerLaunch } from "./worker-launch";

/**
 * How to launch a resolved executable. On Windows, npm-style `.cmd` shims cannot be spawned
 * without a shell (Node rejects them with EINVAL), so we unwrap them to `node <script>` when
 * possible and fall back to `cmd.exe /d /s /c` otherwise.
 */
export type ResolvedCommand =
  | { kind: "native"; path: string }
  | { kind: "node-script"; path: string; script: string }
  | { kind: "shell-script"; path: string };

export interface ResolveOptions {
  /** Defaults to `process.env.PATH`. */
  pathEnv?: string;
  /** Defaults to `process.env.PATHEXT` (Windows only). */
  pathExt?: string;
  /** Defaults to `process.platform`. */
  platform?: NodeJS.Platform;
}

function isFile(candidate: string): boolean {
  try {
    return statSync(candidate).isFile();
  } catch {
    return false;
  }
}

/**
 * Find `name` on PATH and decide how to launch it. Returns `undefined` when not found.
 * An absolute or relative path containing a separator is resolved directly.
 */
export function resolveExecutable(
  name: string,
  opts: ResolveOptions = {},
): ResolvedCommand | undefined {
  const win = (opts.platform ?? process.platform) === "win32";
  for (const candidate of pathCandidates(name, opts)) {
    if (isFile(candidate)) return classify(candidate, win);
  }
  return undefined;
}

/**
 * Every file `name` could be on PATH, in lookup order (PATHEXT on Windows, plus `extraExts`
 * after them in each folder). The files may not exist.
 */
export function pathCandidates(
  name: string,
  opts: ResolveOptions = {},
  extraExts: readonly string[] = [],
): string[] {
  const platform = opts.platform ?? process.platform;
  const win = platform === "win32";
  const p = win ? path.win32 : path.posix;
  const exts = win
    ? [
        ...(opts.pathExt ?? process.env.PATHEXT ?? ".COM;.EXE;.BAT;.CMD")
          .split(";")
          .filter(Boolean)
          .map((e) => e.toLowerCase()),
        ...extraExts,
      ]
    : [""];
  const hasExt = win && exts.includes(p.extname(name).toLowerCase());
  const candidatesFor = (base: string): string[] =>
    win ? (hasExt ? [base] : exts.map((e) => base + e)) : [base];
  const dirs = name.includes("/") || name.includes("\\") ? [""] : splitPath(opts, win);
  return dirs.flatMap((dir) => candidatesFor(dir ? p.join(dir, name) : name));
}

function hasControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i++) {
    const code = value.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) return true;
  }
  return false;
}

function splitPath(opts: ResolveOptions, win: boolean): string[] {
  if (win) {
    const raw = opts.pathEnv ?? process.env.PATH ?? process.env.Path ?? "";
    return raw
      .split(";")
      .map((d) => d.trim().replace(/^"(.*)"$/, "$1"))
      .filter(Boolean);
  }
  const raw = opts.pathEnv ?? process.env.PATH ?? "";
  const dirs: string[] = [];
  for (const segment of raw.split(":")) {
    const trimmed = segment.trim();
    if (!trimmed.startsWith("/") || hasControlChars(trimmed)) continue;
    dirs.push(trimmed);
  }
  return dirs;
}

/** Decide how to launch a file that exists. */
export function classify(file: string, win: boolean): ResolvedCommand {
  const ext = path.extname(file).toLowerCase();
  if (win && (ext === ".cmd" || ext === ".bat")) {
    const script = scriptFromCmdShim(file);
    return script
      ? { kind: "node-script", path: file, script }
      : { kind: "shell-script", path: file };
  }
  if ([".js", ".mjs", ".cjs"].includes(ext))
    return { kind: "node-script", path: file, script: file };
  return { kind: "native", path: file };
}

/**
 * Extract the JavaScript entry point from an npm/pnpm/yarn `.cmd` shim, e.g.
 * `"%dp0%\node_modules\@openai\codex\bin\codex.js" %*`. Returns `undefined` if the shim does
 * not point at a script that exists.
 */
export function scriptFromCmdShim(shimPath: string, content?: string): string | undefined {
  let text = content;
  if (text === undefined) {
    try {
      text = readFileSync(shimPath, "utf8");
    } catch {
      return undefined;
    }
  }
  const re = /"%~?dp0%?\\?([^"%]+?\.[cm]?js)"/gi;
  let last: string | undefined;
  for (const match of text.matchAll(re)) last = match[1];
  if (!last) return undefined;
  const script = path.win32.resolve(path.win32.dirname(shimPath), last);
  if (content === undefined && !existsSync(script)) return undefined;
  return script;
}

/** True inside the desktop app, where `process.execPath` is the Electron binary (§17). */
export function isElectronRuntime(versions: NodeJS.ProcessVersions = process.versions): boolean {
  return typeof (versions as { electron?: unknown }).electron === "string";
}

/**
 * Environment for running one of CodeDen's own scripts (the runner, npm, Playwright's CLI)
 * with `process.execPath`. In the desktop app that is the Electron binary, which only acts
 * as Node.js with `ELECTRON_RUN_AS_NODE=1`; elsewhere the environment is returned unchanged.
 */
export function ownNodeEnv(
  env: NodeJS.ProcessEnv = process.env,
  versions: NodeJS.ProcessVersions = process.versions,
): NodeJS.ProcessEnv {
  return isElectronRuntime(versions) ? { ...env, ELECTRON_RUN_AS_NODE: "1" } : env;
}

let systemNode: string | null | undefined;

/**
 * The Node.js that runs `node-script` commands (npm-style shims of the user's own tools, such
 * as a globally installed Codex on Windows). Normally the Node running CodeDen. In the desktop
 * app the user's `node` from PATH is preferred, so their tools run exactly as in a terminal
 * and `ELECTRON_RUN_AS_NODE` never leaks into agent processes; without one, the Electron
 * binary runs them as Node.js.
 */
export function scriptRuntime(): { path: string; electron: boolean } {
  if (!isElectronRuntime()) return { path: process.execPath, electron: false };
  if (systemNode === undefined) {
    const found = resolveExecutable("node");
    systemNode = found?.kind === "native" ? found.path : null;
  }
  return systemNode
    ? { path: systemNode, electron: false }
    : { path: process.execPath, electron: true };
}

/** The `[command, args]` to pass to `spawn` for a resolved executable (never needs `shell`). */
export function spawnArgs(cmd: ResolvedCommand, args: readonly string[]): [string, string[]] {
  switch (cmd.kind) {
    case "native":
      return [cmd.path, [...args]];
    case "node-script":
      return [scriptRuntime().path, [cmd.script, ...args]];
    case "shell-script":
      return [
        process.env.ComSpec ?? "cmd.exe",
        ["/d", "/s", "/c", `"${[cmd.path, ...args].map(quoteCmdArg).join(" ")}"`],
      ];
  }
}

/** Quote one argument for `cmd.exe /s /c "..."`. */
export function quoteCmdArg(arg: string): string {
  if (arg !== "" && !/[\s"&|<>^%!()]/.test(arg)) return arg;
  return `"${arg.replace(/(["^%!])/g, "^$1")}"`;
}

export function logSpawn(pid: number | undefined, argv0: string, session?: string | null): void {
  if (pid === undefined) return;
  if (process.env.AFDESK_TEST !== "1") return;
  const home = process.env.CODEDEN_HOME ?? process.env.HOME ?? homedir();
  const file = path.join(home, "spawn-log.jsonl");
  try {
    mkdirSync(path.dirname(file), { recursive: true });
    const line = `${JSON.stringify({ pid, argv0, session: session ?? currentSession() ?? null })}\n`;
    appendFileSync(file, line);
  } catch {
    return;
  }
}

export const DEFAULT_KILL_GRACE_MS = 1_500;
export const MAX_RUN_OUTPUT_BYTES = 1024 * 1024;

export interface SpawnResolvedExtra {
  session?: string;
  scope?: AfScope;
  workerLaunch?: ScopedWorkerLaunch;
  ownedProcessGroup?: boolean;
}

export interface KillTreeOptions {
  ownedProcessGroup?: boolean;
  graceMs?: number;
}

const ownedProcessGroups = new WeakSet<ChildProcess>();
const pendingKillCleanups = new WeakMap<ChildProcess, () => void>();

export function markOwnedProcessGroup(child: ChildProcess): void {
  ownedProcessGroups.add(child);
}

export function isOwnedProcessGroup(child: ChildProcess): boolean {
  return ownedProcessGroups.has(child);
}

export function spawnResolved(
  cmd: ResolvedCommand,
  args: readonly string[],
  options: SpawnOptions = {},
  extra?: SpawnResolvedExtra,
): ChildProcess {
  let [file, argv] = spawnArgs(cmd, args);
  let effectiveEnv = options.env ?? process.env;
  const asNode = cmd.kind === "node-script" && scriptRuntime().electron;
  const useOwnedProcessGroup = Boolean(
    extra?.ownedProcessGroup &&
      !extra.scope &&
      process.platform !== "win32" &&
      options.detached !== false,
  );
  try {
    if (extra?.scope) {
      if (extra.workerLaunch) {
        [file, argv] = extra.workerLaunch.command(
          file,
          argv,
          asNode,
          cmd.kind === "node-script" ? cmd.script : undefined,
        );
      }
      const wrapped = wrapCommand(extra.scope, file, argv, extra.scope.afPath);
      file = wrapped.command;
      argv = wrapped.args;
      if (extra.scope.afPath && path.isAbsolute(extra.scope.afPath)) {
        const sanitized = { ...effectiveEnv };
        delete sanitized.PATH;
        effectiveEnv = sanitized;
      }
    }
    const verbatim = !extra?.scope && cmd.kind === "shell-script";

    const child = spawn(file, argv, {
      windowsHide: true,
      ...options,
      ...(useOwnedProcessGroup ? { detached: true } : {}),
      env: effectiveEnv,
      ...(asNode || extra?.workerLaunch ? { env: ownNodeEnv(effectiveEnv) } : {}),
      ...(verbatim ? { windowsVerbatimArguments: true } : {}),
    });

    if (useOwnedProcessGroup) {
      ownedProcessGroups.add(child);
    }
    extra?.workerLaunch?.observe(child);
    logSpawn(child.pid, file, extra?.session);

    return child;
  } catch (error) {
    extra?.workerLaunch?.dispose();
    throw error;
  }
}

export interface RunResult {
  code: number | null;
  stdout: string;
  stderr: string;
  timedOut: boolean;
  error?: Error;
}

export function runCommand(
  cmd: ResolvedCommand,
  args: readonly string[],
  opts: {
    timeoutMs?: number;
    cwd?: string;
    env?: NodeJS.ProcessEnv;
    ownedProcessGroup?: boolean;
    maxOutputBytes?: number;
  } = {},
): Promise<RunResult> {
  const maxOutputBytes =
    opts.maxOutputBytes !== undefined && Number.isFinite(opts.maxOutputBytes)
      ? Math.min(MAX_RUN_OUTPUT_BYTES, Math.max(1, Math.trunc(opts.maxOutputBytes)))
      : MAX_RUN_OUTPUT_BYTES;
  return new Promise((resolve) => {
    let stdout = "";
    let stderr = "";
    let timedOut = false;
    let settled = false;
    const done = (result: RunResult) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve(result);
    };
    let child: ChildProcess;
    try {
      child = spawnResolved(
        cmd,
        args,
        {
          cwd: opts.cwd,
          env: opts.env ?? agentEnv({}, process.env),
          stdio: ["ignore", "pipe", "pipe"],
        },
        { ownedProcessGroup: opts.ownedProcessGroup ?? true },
      );
    } catch (error) {
      resolve({ code: null, stdout, stderr, timedOut, error: error as Error });
      return;
    }
    const timer = setTimeout(() => {
      timedOut = true;
      killTree(child);
      done({ code: null, stdout, stderr, timedOut });
    }, opts.timeoutMs ?? 15_000);
    timer.unref?.();
    child.stdout?.setEncoding("utf8").on("data", (d: string) => {
      stdout = appendBoundedTail(stdout, d, maxOutputBytes);
    });
    child.stderr?.setEncoding("utf8").on("data", (d: string) => {
      stderr = appendBoundedTail(stderr, d, maxOutputBytes);
    });
    child.on("error", (error) => done({ code: null, stdout, stderr, timedOut, error }));
    child.on("close", (code) => done({ code, stdout, stderr, timedOut }));
  });
}

export interface DarwinProcessEntry {
  pid: number;
  ppid: number;
  lstart: string;
}

export interface DarwinDescendantSnapshot {
  pid: number;
  lstart: string;
}

export function parseDarwinPsTable(output: string): DarwinProcessEntry[] {
  const entries: DarwinProcessEntry[] = [];
  for (const line of output.split(/\r?\n/)) {
    const match = /^\s*(\d+)\s+(\d+)\s+(.+?)\s*$/.exec(line);
    if (!match) continue;
    const pid = Number(match[1]);
    const ppid = Number(match[2]);
    const lstart = match[3]?.trim() ?? "";
    if (!Number.isInteger(pid) || pid <= 0 || !Number.isInteger(ppid) || !lstart) continue;
    entries.push({ pid, ppid, lstart });
  }
  return entries;
}

export function collectDarwinDescendants(
  rootPid: number,
  entries: readonly DarwinProcessEntry[],
): DarwinDescendantSnapshot[] {
  const childrenByParent = new Map<number, DarwinProcessEntry[]>();
  for (const entry of entries) {
    let list = childrenByParent.get(entry.ppid);
    if (!list) {
      list = [];
      childrenByParent.set(entry.ppid, list);
    }
    list.push(entry);
  }
  const descendants: DarwinDescendantSnapshot[] = [];
  const seen = new Set<number>([rootPid]);
  const queue: number[] = [rootPid];
  while (queue.length > 0) {
    const current = queue.shift() as number;
    const children = childrenByParent.get(current);
    if (!children) continue;
    for (const child of children) {
      if (seen.has(child.pid)) continue;
      seen.add(child.pid);
      if (child.pid > 1 && child.pid !== process.pid) {
        descendants.push({ pid: child.pid, lstart: child.lstart });
      }
      queue.push(child.pid);
    }
  }
  return descendants;
}

export function survivingDarwinDescendantPids(
  snapshot: readonly DarwinDescendantSnapshot[],
  currentEntries: readonly DarwinProcessEntry[],
): number[] {
  const currentStartByPid = new Map<number, string>();
  for (const entry of currentEntries) {
    currentStartByPid.set(entry.pid, entry.lstart);
  }
  const surviving: number[] = [];
  for (const target of snapshot) {
    if (target.pid <= 1 || target.pid === process.pid) continue;
    if (currentStartByPid.get(target.pid) === target.lstart) {
      surviving.push(target.pid);
    }
  }
  return surviving;
}

function readDarwinPsTable(): DarwinProcessEntry[] {
  try {
    const output = execFileSync("/bin/ps", ["-eo", "pid=,ppid=,lstart="], {
      encoding: "utf8",
      env: { ...process.env, LC_ALL: "C" },
      stdio: ["ignore", "pipe", "ignore"],
    });
    return parseDarwinPsTable(output);
  } catch {
    return [];
  }
}

function signalProcess(target: number, signal: NodeJS.Signals): boolean {
  try {
    process.kill(target, signal);
    return true;
  } catch {
    return false;
  }
}

function killChild(child: ChildProcess, signal: NodeJS.Signals): boolean {
  try {
    return child.kill(signal);
  } catch {
    return false;
  }
}

function killSurvivingDarwinDescendants(snapshot: readonly DarwinDescendantSnapshot[]): void {
  if (snapshot.length === 0) return;
  const currentEntries = readDarwinPsTable();
  for (const pid of survivingDarwinDescendantPids(snapshot, currentEntries)) {
    signalProcess(pid, "SIGKILL");
  }
}

function isProcessGroupAlive(pid: number): boolean {
  try {
    process.kill(-pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === "EPERM";
  }
}

export function killTree(child: ChildProcess, opts: KillTreeOptions = {}): void {
  const pid = child.pid;
  if (pid === undefined || !Number.isInteger(pid) || pid <= 1) return;
  const owned = opts.ownedProcessGroup ?? ownedProcessGroups.has(child);
  const leaderGone = child.exitCode !== null || child.signalCode !== null;
  if (leaderGone && !(process.platform !== "win32" && owned && isProcessGroupAlive(pid))) {
    ownedProcessGroups.delete(child);
    return;
  }
  if (process.platform === "win32") {
    try {
      spawn("taskkill", ["/pid", String(pid), "/T", "/F"], {
        windowsHide: true,
        stdio: "ignore",
      }).on("error", () => child.kill());
      return;
    } catch {
      child.kill();
      return;
    }
  }
  if (!owned) {
    killChild(child, "SIGTERM");
    return;
  }
  const existingCleanup = pendingKillCleanups.get(child);
  if (existingCleanup) existingCleanup();
  const darwinDescendants =
    process.platform === "darwin" ? collectDarwinDescendants(pid, readDarwinPsTable()) : [];
  let darwinDescendantsHandled = false;
  const finishDarwinDescendants = () => {
    if (darwinDescendantsHandled || darwinDescendants.length === 0) return;
    darwinDescendantsHandled = true;
    killSurvivingDarwinDescendants(darwinDescendants);
  };
  if (!signalProcess(-pid, "SIGTERM")) {
    killChild(child, "SIGTERM");
  }
  const graceMs = opts.graceMs ?? DEFAULT_KILL_GRACE_MS;
  if (!Number.isFinite(graceMs) || graceMs < 0) return;
  const cleanup = () => {
    clearTimeout(escalationTimer);
    child.off?.("exit", maybeCleanup);
    child.off?.("close", maybeCleanup);
    if (pendingKillCleanups.get(child) === cleanup) {
      pendingKillCleanups.delete(child);
    }
  };
  const maybeCleanup = () => {
    if (!isProcessGroupAlive(pid)) {
      finishDarwinDescendants();
      ownedProcessGroups.delete(child);
      cleanup();
    }
  };
  const escalationTimer = setTimeout(() => {
    cleanup();
    signalProcess(-pid, "SIGKILL");
    finishDarwinDescendants();
    if (!isProcessGroupAlive(pid)) ownedProcessGroups.delete(child);
  }, graceMs);
  escalationTimer.unref?.();
  pendingKillCleanups.set(child, cleanup);
  child.once?.("exit", maybeCleanup);
  child.once?.("close", maybeCleanup);
}
