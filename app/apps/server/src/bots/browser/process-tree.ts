import { execFileSync } from "node:child_process";

export interface BotBrowserPosixIdentity {
  readonly pid: number;
  readonly ppid: number;
  readonly pgid: number | null;
  readonly startedAt: string | null;
  readonly comm: string;
}

export function isProcessAlive(pid: number): boolean {
  if (!Number.isInteger(pid) || pid <= 1) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    return (err as NodeJS.ErrnoException)?.code === "EPERM";
  }
}

export function capturePosixProcessIdentity(pid: number): BotBrowserPosixIdentity | null {
  if (process.platform === "win32" || !Number.isInteger(pid) || pid <= 1) return null;
  try {
    const out = execFileSync("ps", ["-p", String(pid), "-o", "pid=,ppid=,pgid=,lstart=,comm="], {
      encoding: "utf8",
      timeout: 2_000,
    }).trim();
    if (!out) return null;
    const match = /^\s*(\d+)\s+(\d+)\s+(\d+)\s+(.+?)\s+(\S+)\s*$/.exec(out);
    if (!match) return null;
    return {
      pid: Number(match[1]),
      ppid: Number(match[2]),
      pgid: Number(match[3]),
      startedAt: match[4]?.trim() || null,
      comm: match[5]?.trim() || "",
    };
  } catch {
    return null;
  }
}

export function samePosixIdentity(
  expected: BotBrowserPosixIdentity,
  actual: BotBrowserPosixIdentity | null,
): boolean {
  if (!actual) return false;
  if (expected.pid !== actual.pid || expected.ppid !== actual.ppid) return false;
  if (expected.startedAt && actual.startedAt && expected.startedAt !== actual.startedAt) {
    return false;
  }
  return expected.comm === actual.comm;
}

export interface KillBotBrowserProcessOps {
  readonly isAlive: (pid: number) => boolean;
  readonly inspect: (pid: number) => BotBrowserPosixIdentity | null;
  readonly signal: (pid: number, sig: NodeJS.Signals) => void;
  readonly waitMs: (ms: number) => Promise<void>;
}

const defaultKillOps: KillBotBrowserProcessOps = {
  isAlive: isProcessAlive,
  inspect: capturePosixProcessIdentity,
  signal: (pid, sig) => process.kill(pid, sig),
  waitMs: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
};

export async function killVerifiedBotBrowserTree(
  identity: BotBrowserPosixIdentity,
  graceMs = 1_500,
  ops: KillBotBrowserProcessOps = defaultKillOps,
): Promise<boolean> {
  if (!Number.isInteger(identity.pid) || identity.pid <= 1) return false;
  if (!ops.isAlive(identity.pid)) return true;
  const current = ops.inspect(identity.pid);
  if (!samePosixIdentity(identity, current)) {
    // PID was recycled or unowned: never signal an unowned process!
    return false;
  }

  try {
    ops.signal(identity.pid, "SIGTERM");
  } catch {
    // ignore ESRCH
  }

  const deadline = Date.now() + graceMs;
  while (Date.now() < deadline) {
    if (!ops.isAlive(identity.pid)) return true;
    await ops.waitMs(50);
  }

  const beforeForce = ops.inspect(identity.pid);
  if (!samePosixIdentity(identity, beforeForce)) {
    return !ops.isAlive(identity.pid);
  }
  try {
    ops.signal(identity.pid, "SIGKILL");
  } catch {
    // ignore ESRCH
  }
  return !ops.isAlive(identity.pid);
}
