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

function passesHome(line: string, home: string, argv?: string[] | null): boolean {
  if (!home) return false;
  const tokens = argv && argv.length > 0 ? argv : parseTokens(line);
  let homeIdx = -1;
  let passedHome: string | undefined;
  for (let i = 0; i < tokens.length; i++) {
    const t = tokens[i];
    if (!t) continue;
    if (t === "--home" && i + 1 < tokens.length) {
      homeIdx = i;
      passedHome = tokens[i + 1];
      break;
    }
    if (t.startsWith("--home=")) {
      homeIdx = i;
      passedHome = t.slice("--home=".length).replace(/^["']|["']$/g, "");
      break;
    }
  }
  if (homeIdx === -1 || passedHome !== home) return false;
  const base0 = tokens[0]?.split(/[\\/]/).pop()?.toLowerCase();
  if (!base0) return false;
  if (base0 === "codeden-runner" || base0 === "codeden-runner.exe") return true;
  if ((base0 === "codeden" || base0 === "codeden.exe") && tokens[1] === "runner") return true;
  if (/^(?:runner(?:\.(?:[cm]?[jt]s|exe))?|main\.[jt]s)$/i.test(base0)) return true;
  const isInterpreter = /^(?:node|nodejs|bun|tsx|ts-node|deno|electron)(?:\.exe)?$/i.test(base0);
  if (isInterpreter) {
    let scriptIdx = -1;
    for (let i = 1; i < homeIdx; i++) {
      const t = tokens[i];
      if (!t) continue;
      if (t === "-e" || t === "--eval" || t === "-p" || t === "--print") {
        if (i + 1 < homeIdx && tokens[i + 1] === "setInterval(() => {}, 1000)" && i + 2 < homeIdx) {
          i += 2;
          continue;
        }
        break;
      }
      if (t === "-r" || t === "--require" || t === "--loader" || t === "--import") {
        i++;
        continue;
      }
      if (t.startsWith("-")) continue;
      scriptIdx = i;
      break;
    }
    if (scriptIdx === -1) return false;
    const scriptBase = tokens[scriptIdx]?.split(/[\\/]/).pop()?.toLowerCase();
    return Boolean(
      scriptBase &&
        /^(?:codeden-runner|runner(?:\.(?:[cm]?[jt]s|exe))?|main\.[jt]s)$/i.test(scriptBase),
    );
  }
  return false;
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
    if (
      isLockOwner(
        rows.find((r) => r.pid === lock.pid),
        lock,
        home,
      )
    ) {
      log(`runner pid ${lock.pid} holds the lock but does not answer; stopping it`);
      await killTree(lock.pid, 5_000);
      const exited = await waitForExit(lock.pid, 5_000);
      if (!exited) {
        throw new Error(
          `Failed to stop previous runner (pid ${lock.pid}); refusing to start duplicate runner`,
        );
      }
    }
  }
  activeLocks.add(lockFile);
}

/** Remove the lock file if it still belongs to this process. */
export function removeOwnLock(lockFile: string): void {
  activeLocks.delete(lockFile);
  const current = readLock(lockFile);
  if (current?.pid === process.pid) rmSync(lockFile, { force: true });
}
