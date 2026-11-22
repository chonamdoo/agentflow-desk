import { readFileSync, rmSync } from "node:fs";
import { RunnerLock } from "@codeden/contracts";
import type { ProcessRow } from "./process/inside";
import { processTable } from "./process/table";
import { getProcessStartTime, isAlive, killTree, waitForExit } from "./process/tree";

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

function isRunnerScript(scriptPath: string | undefined): boolean {
  if (!scriptPath) return false;
  const normalized = scriptPath.replace(/\\/g, "/");
  const scriptBase = normalized.split("/").pop()?.toLowerCase() ?? "";
  if (/^runner(?:\.[cm]?[jt]s)?$/i.test(scriptBase)) {
    return true;
  }
  if (
    /^(?:main|index)\.[cm]?[jt]s$/i.test(scriptBase) &&
    /(?:^|\/)runner\/(?:src|dist)\//i.test(normalized)
  ) {
    return true;
  }
  return false;
}

const RUNTIME_EXES = new Set([
  "node",
  "node.exe",
  "bun",
  "bun.exe",
  "tsx",
  "deno",
  "deno.exe",
  "electron",
  "electron.exe",
]);

const KNOWN_LOADER_FLAGS = new Set(["-r", "--require", "--import", "--loader"]);

function isRunnerCommand(tokens: string[], exe: string | null): boolean {
  const base0 =
    (exe ? exe.split(/[\\/]/).pop() : tokens[0]?.split(/[\\/]/).pop())?.toLowerCase() ?? "";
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
  const selfExe = process.execPath.split(/[\\/]/).pop()?.toLowerCase();
  const isRuntime =
    RUNTIME_EXES.has(base0) ||
    (selfExe && base0 === selfExe) ||
    base0.startsWith("codeden helper") ||
    base0 === "codeden";
  if (!isRuntime) return false;

  let scriptIndex = 1;
  if ((base0 === "codeden" || base0 === "codeden.exe") && tokens[1] === "runner") {
    scriptIndex = 2;
  }
  while (scriptIndex < tokens.length) {
    const tok = tokens[scriptIndex];
    if (!tok) {
      scriptIndex++;
      continue;
    }
    if (tok === "--") {
      scriptIndex++;
      break;
    }
    if (KNOWN_LOADER_FLAGS.has(tok)) {
      scriptIndex += 2;
      continue;
    }
    if (
      tok.startsWith("--require=") ||
      tok.startsWith("--import=") ||
      tok.startsWith("--loader=")
    ) {
      scriptIndex += 1;
      continue;
    }
    if (tok.startsWith("-")) {
      scriptIndex++;
      continue;
    }
    break;
  }
  const scriptPart = tokens[scriptIndex];
  return isRunnerScript(scriptPart);
}

function passesHome(row: ProcessRow, home: string): boolean {
  if (!home) return false;
  if (row.argv && row.argv.length > 0) {
    const tokens = row.argv;
    if (!isRunnerCommand(tokens, row.exe)) return false;
    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i];
      if (!t) continue;
      if (t === "--home") {
        if (tokens[i + 1] === home) return true;
      } else if (t.startsWith("--home=")) {
        let val = t.slice("--home=".length);
        if (
          (val.startsWith('"') && val.endsWith('"')) ||
          (val.startsWith("'") && val.endsWith("'"))
        ) {
          val = val.slice(1, -1);
        }
        if (val === home) return true;
      }
    }
    return false;
  }

  const line = row.commandLine ?? "";
  const matchExe = /^\s*([^\s]+)/.exec(line);
  if (!matchExe) return false;
  const tok0 = matchExe[1] ?? "";
  const base0 =
    (row.exe ? row.exe.split(/[\\/]/).pop() : tok0.split(/[\\/]/).pop())?.toLowerCase() ?? "";
  const isDirect =
    base0 === "codeden-runner" ||
    base0 === "codeden-runner.exe" ||
    base0 === "runner" ||
    base0 === "runner.exe";
  const selfExe = process.execPath.split(/[\\/]/).pop()?.toLowerCase();
  const isSubcommand =
    (base0 === "codeden" || base0 === "codeden.exe") && /^\s*[^\s]+\s+runner\b/.test(line);
  const isRuntime =
    isDirect ||
    isSubcommand ||
    RUNTIME_EXES.has(base0) ||
    (selfExe && base0 === selfExe) ||
    base0.startsWith("codeden helper") ||
    base0 === "codeden";
  if (!isRuntime) return false;

  const homeMatch = /(?:^|\s)--home(?:=|\s+)/.exec(line);
  if (!homeMatch) return false;
  const homeStart = homeMatch.index + homeMatch[0].length;

  if (!isDirect && !isSubcommand) {
    let scriptPart = line.slice(matchExe[0].length, homeMatch.index).trim();
    for (const flag of ["-r", "--require", "--import", "--loader"]) {
      const flagIdx = scriptPart.indexOf(flag);
      if (flagIdx !== -1) {
        const afterFlag = scriptPart.slice(flagIdx + flag.length).trim();
        const nextSpace = afterFlag.search(/\s/);
        if (nextSpace !== -1) {
          scriptPart = afterFlag.slice(nextSpace).trim();
        }
      }
    }
    const firstFlagIdx = scriptPart.search(/(?:^|\s)-/);
    const scriptTarget =
      firstFlagIdx !== -1 ? scriptPart.slice(0, firstFlagIdx).trim() : scriptPart;
    let cleanScript = scriptTarget;
    if (
      (cleanScript.startsWith('"') && cleanScript.endsWith('"')) ||
      (cleanScript.startsWith("'") && cleanScript.endsWith("'"))
    ) {
      cleanScript = cleanScript.slice(1, -1);
    }
    if (!isRunnerScript(cleanScript)) return false;
  }

  let after = line.slice(homeStart);
  let quote = "";
  if (after.startsWith('"') || after.startsWith("'")) {
    quote = after[0] ?? "";
    after = after.slice(1);
  }
  if (!after.startsWith(home)) return false;
  const trailing = after.slice(home.length);
  if (quote) {
    if (!trailing.startsWith(quote)) return false;
    const charAfter = trailing.slice(quote.length, quote.length + 1);
    return charAfter === "" || charAfter === " ";
  }
  const charAfter = trailing.slice(0, 1);
  return charAfter === "" || charAfter === " ";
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
  return row.startedAt <= written + START_SLACK_MS && passesHome(row, home);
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
      const verifyIdentity = async (): Promise<boolean> => {
        if (!isAlive(lock.pid)) return false;
        const currentLock = readLock(lockFile);
        if (
          !currentLock ||
          currentLock.pid !== lock.pid ||
          currentLock.startedAt !== lock.startedAt ||
          currentLock.token !== lock.token
        ) {
          return false;
        }
        if (targetRow && targetRow.startedAt !== null) {
          const currentStart = await getProcessStartTime(lock.pid);
          if (currentStart === null || Math.abs(currentStart - targetRow.startedAt) > 1000) {
            return false;
          }
        }
        return true;
      };

      if (await verifyIdentity()) {
        log(`runner pid ${lock.pid} holds the lock but does not answer; stopping it`);
        await killTree(lock.pid, 5_000, verifyIdentity);
        const exited = await waitForExit(lock.pid, 5_000);
        if (!exited) {
          throw new Error(
            `Failed to stop previous runner (pid ${lock.pid}); refusing to start duplicate runner`,
          );
        }
        const postLock = readLock(lockFile);
        if (
          postLock &&
          postLock.pid === lock.pid &&
          postLock.startedAt === lock.startedAt &&
          postLock.token === lock.token
        ) {
          rmSync(lockFile, { force: true });
        }
      }
    }
  } else if (lock && lock.pid !== process.pid && !isAlive(lock.pid)) {
    const deadLock = readLock(lockFile);
    if (
      deadLock &&
      deadLock.pid === lock.pid &&
      deadLock.startedAt === lock.startedAt &&
      deadLock.token === lock.token
    ) {
      rmSync(lockFile, { force: true });
    }
  }
  activeLocks.add(lockFile);
}

/** Remove the lock file if it still belongs to this process. */
export function removeOwnLock(lockFile: string, token?: string): void {
  activeLocks.delete(lockFile);
  const current = readLock(lockFile);
  if (current?.pid === process.pid && (!token || current.token === token)) {
    rmSync(lockFile, { force: true });
  }
}
