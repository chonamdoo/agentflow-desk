import { readFileSync, rmSync, writeFileSync } from "node:fs";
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
    let lastHome: string | undefined;
    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i];
      if (!t) continue;
      if (t === "--home") {
        if (i + 1 < tokens.length) {
          lastHome = tokens[i + 1];
          i++;
        }
      } else if (t.startsWith("--home=")) {
        lastHome = t.slice("--home=".length);
      }
    }
    return lastHome === home;
  }

  const line = row.commandLine ?? "";
  const homeRegex = /(?:^|\s)--home(?:=|\s+)/g;
  let lastMatch: RegExpExecArray | null = null;
  let m = homeRegex.exec(line);
  while (m !== null) {
    lastMatch = m;
    m = homeRegex.exec(line);
  }
  if (!lastMatch) return false;

  const homeStart = lastMatch.index + lastMatch[0].length;
  const afterHome = line.slice(homeStart).trim();
  let extractedHome = "";
  if (afterHome.startsWith('"') || afterHome.startsWith("'")) {
    const quote = afterHome[0] ?? "";
    const closeIdx = quote ? afterHome.indexOf(quote, 1) : -1;
    if (closeIdx === -1) return false;
    extractedHome = afterHome.slice(1, closeIdx);
  } else {
    const nextFlagMatch =
      /\s+--(?:fake|no-builtin|replay|mcp-upstream|opencode|backend|inspect|inspect-brk|home)\b/.exec(
        afterHome,
      );
    if (nextFlagMatch) {
      extractedHome = afterHome.slice(0, nextFlagMatch.index).trim();
    } else {
      extractedHome = afterHome.trim();
    }
  }
  if (extractedHome !== home) return false;

  const prefix = line.slice(0, lastMatch.index).trim();
  let exePart = "";
  let restPart = "";
  if (prefix.startsWith('"') || prefix.startsWith("'")) {
    const q = prefix[0] ?? "";
    const endQ = q ? prefix.indexOf(q, 1) : -1;
    if (endQ !== -1) {
      exePart = prefix.slice(1, endQ);
      restPart = prefix.slice(endQ + 1).trim();
    }
  }
  if (!exePart) {
    const selfExe = process.execPath;
    if (prefix.startsWith(`${selfExe} `) || prefix === selfExe) {
      exePart = selfExe;
      restPart = prefix.slice(selfExe.length).trim();
    } else {
      const appMatch =
        /^(\S.*?\.app\/Contents\/(?:MacOS|Frameworks\/[^/]+\.app\/Contents\/MacOS)\/[^\s]+(?:\s+[^\s]+)*?)(?=\s+(?:runner\b|[^\s]*runner\.[cm]?[jt]s|-[^\s]+|\/[^\s]+))/i.exec(
          prefix,
        );
      if (appMatch?.[1]) {
        exePart = appMatch[1];
        restPart = prefix.slice(exePart.length).trim();
      } else {
        const firstSpace = prefix.search(/\s/);
        if (firstSpace !== -1) {
          exePart = prefix.slice(0, firstSpace);
          restPart = prefix.slice(firstSpace + 1).trim();
        } else {
          exePart = prefix;
          restPart = "";
        }
      }
    }
  }

  const base0 =
    (row.exe ? row.exe.split(/[\\/]/).pop() : exePart.split(/[\\/]/).pop())?.toLowerCase() ?? "";
  const isDirect =
    base0 === "codeden-runner" ||
    base0 === "codeden-runner.exe" ||
    base0 === "runner" ||
    base0 === "runner.exe";
  const isCodedenOrDesk =
    base0 === "codeden" ||
    base0 === "codeden.exe" ||
    base0 === "agentflow" ||
    base0 === "agentflow.exe" ||
    base0 === "agentflow desk" ||
    base0.includes("codeden") ||
    base0.includes("agentflow");
  const isSubcommand =
    isCodedenOrDesk &&
    (/(?:^|\s)runner(?:\s|$)/.test(restPart) || /(?:^|\s)runner(?:\s|$)/.test(prefix));
  const selfExeName = process.execPath.split(/[\\/]/).pop()?.toLowerCase();
  const isRuntime =
    isDirect ||
    isSubcommand ||
    RUNTIME_EXES.has(base0) ||
    (selfExeName && base0 === selfExeName) ||
    base0.startsWith("codeden helper") ||
    base0.startsWith("agentflow helper") ||
    isCodedenOrDesk;
  if (!isRuntime) return false;

  if (!isDirect && !isSubcommand) {
    let scriptPart = restPart;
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
    let unwrapped = "";
    if (scriptTarget.startsWith('"') || scriptTarget.startsWith("'")) {
      const q = scriptTarget[0] ?? "";
      const endQ = q ? scriptTarget.indexOf(q, 1) : -1;
      unwrapped = endQ !== -1 ? scriptTarget.slice(1, endQ) : scriptTarget.slice(1);
    } else {
      const scriptMatch = /^(\S.*?\.(?:[cm]?[jt]sx?))(?:\s|$)/i.exec(scriptTarget);
      if (scriptMatch?.[1]) {
        unwrapped = scriptMatch[1].trim();
      } else {
        const firstSpaceIdx = scriptTarget.search(/\s/);
        unwrapped = firstSpaceIdx !== -1 ? scriptTarget.slice(0, firstSpaceIdx) : scriptTarget;
      }
    }
    if (!isRunnerScript(unwrapped)) return false;
  }

  return true;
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
  return row.startedAt <= written && passesHome(row, home);
}

function claimLockFile(lockFile: string): string {
  return `${lockFile}.claim`;
}

export function releaseLockClaim(lockFile: string): void {
  const claim = claimLockFile(lockFile);
  try {
    const raw = readFileSync(claim, "utf8");
    const parsed = JSON.parse(raw) as { pid?: number };
    if (parsed.pid === process.pid) {
      rmSync(claim, { force: true });
    }
  } catch {
    rmSync(claim, { force: true });
  }
}

/** Throw when another live runner owns this home; claim the lock for this process. */
export async function assertSingleInstance(
  lockFile: string,
  home: string,
  log: (message: string) => void = () => {},
): Promise<void> {
  if (activeLocks.has(lockFile)) throw new Error("Another runner is already running for this home");

  const claim = claimLockFile(lockFile);
  const deadline = Date.now() + 5_000;
  let acquired = false;
  while (Date.now() < deadline) {
    try {
      writeFileSync(claim, JSON.stringify({ pid: process.pid, time: Date.now() }), {
        flag: "wx",
        mode: 0o600,
      });
      acquired = true;
      break;
    } catch (err: unknown) {
      if ((err as NodeJS.ErrnoException).code === "EEXIST") {
        try {
          const raw = readFileSync(claim, "utf8");
          if (raw.length === 0) {
            await new Promise((r) => setTimeout(r, 50));
            continue;
          }
          const parsed = JSON.parse(raw) as { pid?: number; time?: number };
          if (parsed.pid && !isAlive(parsed.pid)) {
            rmSync(claim, { force: true });
            continue;
          }
          if (parsed.time && Date.now() - parsed.time > 10_000) {
            rmSync(claim, { force: true });
            continue;
          }
        } catch {
          await new Promise((r) => setTimeout(r, 50));
          continue;
        }
        await new Promise((r) => setTimeout(r, 50));
      } else {
        throw err;
      }
    }
  }
  if (!acquired) {
    throw new Error("Failed to acquire runner lock claim within timeout");
  }

  const lock = readLock(lockFile);
  if (lock && lock.pid !== process.pid && isAlive(lock.pid)) {
    if (await probeRunner(lock, 10_000)) {
      releaseLockClaim(lockFile);
      throw new Error(`Another runner (pid ${lock.pid}) is already running for this home`);
    }
    const rows = await processTable().catch(() => [] as ProcessRow[]);
    const targetRow = rows.find((r) => r.pid === lock.pid);
    if (isLockOwner(targetRow, lock, home)) {
      const verifyIdentity = async (): Promise<boolean> => {
        if (!isAlive(lock.pid)) return false;
        const currentLock1 = readLock(lockFile);
        if (
          !currentLock1 ||
          currentLock1.pid !== lock.pid ||
          currentLock1.startedAt !== lock.startedAt ||
          currentLock1.token !== lock.token
        ) {
          return false;
        }
        if (targetRow && targetRow.startedAt !== null) {
          const currentStart = await getProcessStartTime(lock.pid);
          if (currentStart === null || currentStart !== targetRow.startedAt) {
            return false;
          }
        }
        const currentLock2 = readLock(lockFile);
        if (
          !currentLock2 ||
          currentLock2.pid !== lock.pid ||
          currentLock2.startedAt !== lock.startedAt ||
          currentLock2.token !== lock.token
        ) {
          return false;
        }
        return true;
      };

      if (await verifyIdentity()) {
        log(`runner pid ${lock.pid} holds the lock but does not answer; stopping it`);
        await killTree(lock.pid, 5_000, verifyIdentity);
        const exited = await waitForExit(lock.pid, 5_000);
        if (!exited) {
          releaseLockClaim(lockFile);
          throw new Error(
            `Failed to stop previous runner (pid ${lock.pid}); refusing to start duplicate runner`,
          );
        }
      } else {
        releaseLockClaim(lockFile);
        throw new Error("Lock generation changed or owned by another runner");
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
  releaseLockClaim(lockFile);
  const current = readLock(lockFile);
  if (current?.pid === process.pid && (!token || current.token === token)) {
    rmSync(lockFile, { force: true });
  }
}
