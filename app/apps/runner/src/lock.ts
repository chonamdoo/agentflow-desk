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

function passesHome(line: string, home: string): boolean {
  if (!home) return false;
  const homeArgMatch = /(?:^|\s)--home(?:=|\s+)(?:"([^"]+)"|'([^']+)'|(\S+))/.exec(line);
  if (!homeArgMatch) return false;
  const passedHome = homeArgMatch[1] ?? homeArgMatch[2] ?? homeArgMatch[3];
  if (passedHome !== home) return false;
  const leader = line.slice(0, homeArgMatch.index);
  return /(?:^|[/\s"'])(?:codeden-runner|runner(?:\.(?:[cm]?[jt]s|exe))?|main\.[jt]s|codeden\s+runner)(?:[\s"']|$)/i.test(
    leader,
  );
}

export function isLockOwner(row: ProcessRow | undefined, lock: RunnerLock, home: string): boolean {
  if (row?.pid !== lock.pid || row.startedAt === null || row.commandLine === null) return false;
  const written = Date.parse(lock.startedAt);
  return row.startedAt <= written + START_SLACK_MS && passesHome(row.commandLine, home);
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
