import { readFileSync, rmSync } from "node:fs";
import { RunnerLock } from "@codeden/contracts";
import type { ProcessRow } from "./process/inside";
import { processTable } from "./process/table";
import { isAlive, killTree, waitForExit } from "./process/tree";

/** Lock files owned by runners in this process (several embedded runners in tests). */
const activeLocks = new Set<string>();

export function readLock(lockFile: string): RunnerLock | undefined {
  try {
    const parsed = RunnerLock.safeParse(JSON.parse(readFileSync(lockFile, "utf8")));
    return parsed.success ? parsed.data : undefined;
  } catch {
    return undefined;
  }
}

/**
 * Liveness check beyond "the pid exists": the runner answers `/health` with its token.
 * Guards against pid reuse after a crash left a stale lock file.
 */
export async function probeRunner(lock: RunnerLock, timeoutMs = 3_000): Promise<boolean> {
  if (!isAlive(lock.pid)) return false;
  try {
    const res = await fetch(`http://127.0.0.1:${lock.port}/health`, {
      headers: { authorization: `Bearer ${lock.token}` },
      signal: AbortSignal.timeout(timeoutMs),
    });
    return res.ok;
  } catch {
    return false;
  }
}

const START_SLACK_MS = 2_000;

function parseTokens(line: string): string[] {
  if (line.includes("\0")) {
    return line.replace(/\0+$/, "").split("\0");
  }
  const tokens: string[] = [];
  const re = /(?:[^\s"']+|"[^"]*"|'[^']*')+/g;
  let match = re.exec(line);
  while (match !== null) {
    let t = match[0];
    if ((t.startsWith('"') && t.endsWith('"')) || (t.startsWith("'") && t.endsWith("'"))) {
      t = t.slice(1, -1);
    }
    tokens.push(t);
    match = re.exec(line);
  }
  return tokens;
}

function isRunnerScript(scriptPath: string | undefined): boolean {
  if (!scriptPath) return false;
  const scriptBase = scriptPath.split(/[\\/]/).pop()?.toLowerCase();
  return Boolean(
    scriptBase &&
      /^(?:codeden-runner|runner(?:\.(?:[cm]?[jt]s|exe))?|main\.[jt]s)$/i.test(scriptBase),
  );
}

function lineContainsHome(line: string, home: string): boolean {
  for (const prefix of ["--home=", "--home "]) {
    let idx = line.indexOf(prefix);
    while (idx !== -1) {
      let start = idx + prefix.length;
      let quote = "";
      if (line.charAt(start) === '"' || line.charAt(start) === "'") {
        quote = line.charAt(start);
        start++;
      }
      if (line.slice(start, start + home.length) === home) {
        let after = line.charAt(start + home.length);
        if (quote && after === quote) {
          after = line.charAt(start + home.length + 1);
        }
        if (after === "" || after === " " || after === '"' || after === "'") {
          return true;
        }
      }
      idx = line.indexOf(prefix, idx + 1);
    }
  }
  return false;
}

const KNOWN_LOADER_FLAGS = new Set(["-r", "--require", "--import", "--loader"]);

function isRunnerCommand(tokens: string[], line: string): boolean {
  const tok0 = tokens[0] ?? "";
  const base0 = tok0.split(/[\\/]/).pop()?.toLowerCase();
  if (!base0) return false;
  if (
    base0 === "codeden-runner" ||
    base0 === "codeden-runner.exe" ||
    base0 === "runner" ||
    base0 === "runner.exe"
  ) {
    return true;
  }
  if ((base0 === "codeden" || base0 === "codeden.exe") && tokens[1] === "runner") {
    return true;
  }
  if (isRunnerScript(tokens[1])) return true;
  if (tokens[1] && KNOWN_LOADER_FLAGS.has(tokens[1]) && isRunnerScript(tokens[3])) return true;
  const homeIdx = line.search(/(?:^|\s)--home(?:=|\s)/);
  if (homeIdx > 0) {
    let scriptPart = line.slice(tok0.length, homeIdx).trim();
    if (scriptPart.startsWith('"') && scriptPart.endsWith('"')) {
      scriptPart = scriptPart.slice(1, -1);
    }
    if (tokens[1] && KNOWN_LOADER_FLAGS.has(tokens[1]) && tokens[2]) {
      const loaderEnd = line.indexOf(tokens[2]) + tokens[2].length;
      scriptPart = line.slice(loaderEnd, homeIdx).trim();
      if (scriptPart.startsWith('"') && scriptPart.endsWith('"')) {
        scriptPart = scriptPart.slice(1, -1);
      }
    }
    if (!scriptPart.includes(" -") && !scriptPart.startsWith("-") && isRunnerScript(scriptPart)) {
      return true;
    }
  }
  return false;
}

function passesHome(line: string, home: string, argv?: string[] | null): boolean {
  if (!home) return false;
  const tokens = argv && argv.length > 0 ? argv : parseTokens(line);
  if (argv && argv.length > 0) {
    let hasHome = false;
    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i];
      if (!t) continue;
      if (t === "--home" && tokens[i + 1] === home) {
        hasHome = true;
        break;
      }
      if (t.startsWith("--home=")) {
        const val = t.slice("--home=".length).replace(/^["']|["']$/g, "");
        if (val === home) {
          hasHome = true;
          break;
        }
      }
    }
    if (!hasHome) return false;
  } else if (!lineContainsHome(line, home)) {
    return false;
  }
  return isRunnerCommand(tokens, line);
}

export function isLockOwner(row: ProcessRow | undefined, lock: RunnerLock, home: string): boolean {
  if (
    row?.pid !== lock.pid ||
    row.startedAt === null ||
    (!row.commandLine && (!row.argv || row.argv.length === 0))
  ) {
    return false;
  }
  const written = Date.parse(lock.startedAt);
  return (
    row.startedAt <= written + START_SLACK_MS && passesHome(row.commandLine ?? "", home, row.argv)
  );
}

/** Throw when another live runner owns this home; claim the lock for this process. */
export async function assertSingleInstance(
  lockFile: string,
  home: string,
  log: (message: string) => void = () => {},
): Promise<void> {
  if (activeLocks.has(lockFile)) throw new Error("Another runner is already running for this home");
  const lock = readLock(lockFile);
  if (lock && lock.pid !== process.pid && isAlive(lock.pid)) {
    if (await probeRunner(lock, 10_000)) {
      throw new Error(`Another runner (pid ${lock.pid}) is already running for this home`);
    }
    const rows = await processTable().catch(() => [] as ProcessRow[]);
    const targetRow = rows.find((r) => r.pid === lock.pid);
    if (isLockOwner(targetRow, lock, home)) {
      const freshLock = readLock(lockFile);
      if (
        freshLock &&
        freshLock.pid === lock.pid &&
        freshLock.startedAt === lock.startedAt &&
        isAlive(lock.pid)
      ) {
        log(`runner pid ${lock.pid} holds the lock but does not answer; stopping it`);
        await killTree(lock.pid, 5_000);
        const exited = await waitForExit(lock.pid, 5_000);
        if (!exited) {
          throw new Error(
            `Failed to stop previous runner (pid ${lock.pid}); refusing to start duplicate runner`,
          );
        }
        rmSync(lockFile, { force: true });
      }
    }
  } else if (lock && lock.pid !== process.pid && !isAlive(lock.pid)) {
    rmSync(lockFile, { force: true });
  }
  activeLocks.add(lockFile);
}

/** Remove the lock file if it still belongs to this process. */
export function removeOwnLock(lockFile: string): void {
  activeLocks.delete(lockFile);
  const current = readLock(lockFile);
  if (current?.pid === process.pid) rmSync(lockFile, { force: true });
}
