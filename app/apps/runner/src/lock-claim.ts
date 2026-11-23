import { createHash, randomUUID } from "node:crypto";
import {
  closeSync,
  existsSync,
  fstatSync,
  linkSync,
  openSync,
  readdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { basename, dirname, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import type { RunnerLock } from "@codeden/contracts";
import { isAlive, type PosixProcessEntry, type TreeCleanup } from "./process/tree";

/** Lock files owned by runners in this process (several embedded runners in tests). */
export const activeLocks = new Set<string>();

function shutdownFile(lockFile: string): string {
  return `${lockFile}.shutdown`;
}

function shutdownGeneration(lock: RunnerLock): string {
  return createHash("sha256").update(lock.token).digest("hex");
}

function cleanupFile(lockFile: string): string {
  return `${lockFile}.cleanup`;
}

function isCleanupEntry(row: Partial<PosixProcessEntry> | null): row is PosixProcessEntry {
  return (
    typeof row?.pid === "number" &&
    Number.isSafeInteger(row.pid) &&
    row.pid > 1 &&
    typeof row.ppid === "number" &&
    Number.isSafeInteger(row.ppid) &&
    row.ppid >= 0 &&
    Number.isFinite(row.startedAt) &&
    (row.pgid == null || (Number.isSafeInteger(row.pgid) && row.pgid > 0)) &&
    (row.sessionId == null || typeof row.sessionId === "string") &&
    (row.sessionLeader === undefined || typeof row.sessionLeader === "boolean") &&
    (row.windowsCreationTime === undefined ||
      (typeof row.windowsCreationTime === "string" &&
        /^\d{17,19}$/.test(row.windowsCreationTime))) &&
    (row.processInstance === undefined || typeof row.processInstance === "string") &&
    (row.parentInstance === undefined || typeof row.parentInstance === "string") &&
    (row.observedAt === undefined || Number.isFinite(row.observedAt))
  );
}

export function readTreeCleanup(lockFile: string, lock: RunnerLock): TreeCleanup | undefined {
  let raw: string;
  try {
    raw = readFileSync(cleanupFile(lockFile), "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
    throw error;
  }
  const { generation, tree } = JSON.parse(raw) as {
    generation: string;
    tree: TreeCleanup;
  };
  if (generation !== shutdownGeneration(lock)) return undefined;
  if (
    !isCleanupEntry(tree?.root) ||
    tree.root.pid !== lock.pid ||
    !Array.isArray(tree.known) ||
    !tree.known.every(isCleanupEntry) ||
    !Number.isFinite(tree.rootObservedAt) ||
    (tree.rootEndedAt !== undefined && !Number.isFinite(tree.rootEndedAt)) ||
    (tree.windowsRootTerminationRequested !== undefined &&
      (tree.platform !== "win32" ||
        tree.windowsRootTerminationRequested !== true ||
        tree.root.windowsCreationTime === undefined)) ||
    (tree.windowsUnverified !== undefined &&
      (!Array.isArray(tree.windowsUnverified) ||
        !tree.windowsUnverified.every((pid) => Number.isSafeInteger(pid) && pid > 1))) ||
    (tree.windowsCensusUnverified !== undefined &&
      (tree.platform !== "win32" ||
        !Array.isArray(tree.windowsCensusUnverified) ||
        !tree.windowsCensusUnverified.every((pid) => Number.isSafeInteger(pid) && pid > 1))) ||
    (tree.platform !== undefined && tree.platform !== "win32") ||
    (tree.sessionObservedAt !== undefined && !Number.isFinite(tree.sessionObservedAt))
  )
    throw new Error(`Invalid process cleanup state for runner (pid ${lock.pid})`);
  return tree;
}

/** Read the shutdown deadline published by this lock generation, even when health stalls. */
export function readShutdownDeadline(lockFile: string, lock: RunnerLock): number | undefined {
  try {
    const { generation, deadline } = JSON.parse(readFileSync(shutdownFile(lockFile), "utf8")) as {
      generation?: unknown;
      deadline?: unknown;
    };
    if (
      generation === shutdownGeneration(lock) &&
      typeof deadline === "number" &&
      Number.isSafeInteger(deadline)
    ) {
      return deadline;
    }
  } catch {
    return undefined;
  }
}

export interface FileIdentity {
  dev: bigint;
  ino: bigint;
  raw: string;
}

function readIdentity(file: string): FileIdentity | undefined {
  let fd: number;
  try {
    fd = openSync(file, "r");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
    throw error;
  }
  try {
    const { dev, ino } = fstatSync(fd, { bigint: true });
    return { dev, ino, raw: readFileSync(fd, "utf8") };
  } finally {
    closeSync(fd);
  }
}

function sameInode(a: FileIdentity, b: FileIdentity): boolean {
  return a.dev === b.dev && a.ino === b.ino;
}

function sameGeneration(a?: FileIdentity, b?: FileIdentity): boolean {
  if (!a || !b) return a === b;
  return sameInode(a, b) && a.raw === b.raw;
}

function claimOwner(
  file: string,
  identity: FileIdentity,
): { pid?: number; startedAt?: number; ownerFile?: string } {
  if (identity.raw) {
    try {
      const { pid, nonce, startedAt } = JSON.parse(identity.raw) as {
        pid?: number;
        nonce?: string;
        startedAt?: number;
      };
      if (typeof pid === "number" && Number.isSafeInteger(pid) && pid > 0) {
        const ownerFile =
          typeof nonce === "string" && /^[0-9a-f-]{36}$/.test(nonce)
            ? `${file}.${pid}.${nonce}`
            : undefined;
        const verifiedStart =
          typeof startedAt === "number" && Number.isFinite(startedAt) ? startedAt : undefined;
        return {
          pid,
          ...(verifiedStart !== undefined ? { startedAt: verifiedStart } : {}),
          ownerFile,
        };
      }
    } catch {}
    return {};
  }
  const prefix = `${basename(file)}.`;
  for (const entry of readdirSync(dirname(file))) {
    if (!entry.startsWith(prefix)) continue;
    const match = /^(\d+)\.[0-9a-f-]{36}$/.exec(entry.slice(prefix.length));
    const pid = Number(match?.[1]);
    if (!Number.isSafeInteger(pid) || pid <= 0) continue;
    const ownerFile = join(dirname(file), entry);
    const owner = readIdentity(ownerFile);
    if (owner && sameInode(identity, owner)) return { pid, ownerFile };
  }
  return {};
}

export class LockGuard {
  private readonly db: DatabaseSync;
  readonly lockFile: string;
  readonly claimFile: string;

  constructor(file: string) {
    this.lockFile = join(realpathSync(dirname(file)), basename(file));
    this.claimFile = `${this.lockFile}.claim`;
    this.db = new DatabaseSync(`${this.claimFile}.sqlite`, { timeout: 5_000 });
  }

  run<T>(action: () => T): T {
    this.db.exec("BEGIN IMMEDIATE");
    try {
      return action();
    } finally {
      this.db.exec("ROLLBACK");
    }
  }

  removeClaim(identity: FileIdentity, ownerFile?: string): void {
    if (!sameGeneration(readIdentity(this.claimFile), identity)) return;
    rmSync(this.claimFile);
    if (ownerFile) {
      const owner = readIdentity(ownerFile);
      if (owner && sameInode(identity, owner)) rmSync(ownerFile);
    }
  }

  close(): void {
    this.db.close();
  }
}

type AcquireResult =
  | { acquired: true }
  | {
      acquired: false;
      needsSelfStart?: boolean;
      blockedBy?: { identity: FileIdentity; pid: number; startedAt?: number };
    };

export class RunnerOwnership {
  private identity: FileIdentity | undefined;
  private ownerFile: string | undefined;
  private generation: FileIdentity | undefined;
  private published: FileIdentity | undefined;

  constructor(
    private readonly guard: LockGuard,
    private readonly tracksActiveLock = true,
  ) {}

  tryAcquire(selfStartedAt?: number | null, staleIdentity?: FileIdentity): AcquireResult {
    return this.guard.run(() => {
      const file = this.guard.claimFile;
      const current = readIdentity(file);
      if (current) {
        const owner = claimOwner(file, current);
        if (staleIdentity && sameGeneration(current, staleIdentity)) {
          this.guard.removeClaim(current, owner.ownerFile);
        } else if (owner.pid === undefined) {
          return { acquired: false };
        } else if (isAlive(owner.pid)) {
          return {
            acquired: false,
            blockedBy: { identity: current, pid: owner.pid, startedAt: owner.startedAt },
          };
        } else {
          this.guard.removeClaim(current, owner.ownerFile);
        }
      }

      if (selfStartedAt === undefined) {
        return { acquired: false, needsSelfStart: true };
      }

      const nonce = randomUUID();
      const ownerFile = `${file}.${process.pid}.${nonce}`;
      writeFileSync(
        ownerFile,
        JSON.stringify({
          pid: process.pid,
          nonce,
          ...(selfStartedAt !== null ? { startedAt: selfStartedAt } : {}),
        }),
        {
          flag: "wx",
          mode: 0o600,
        },
      );
      try {
        linkSync(ownerFile, file);
      } catch (error) {
        rmSync(ownerFile);
        if ((error as NodeJS.ErrnoException).code === "EEXIST") return { acquired: false };
        throw error;
      }
      this.ownerFile = ownerFile;
      this.identity = readIdentity(ownerFile);
      this.generation = readIdentity(this.guard.lockFile);
      return { acquired: true };
    });
  }

  verifyGeneration(): void {
    if (
      !sameGeneration(readIdentity(this.guard.claimFile), this.identity) ||
      !sameGeneration(readIdentity(this.guard.lockFile), this.generation)
    ) {
      throw new Error("Lock generation changed or owned by another runner");
    }
  }

  publish<T>(lock: RunnerLock, initialize: () => T): T {
    return this.guard.run(() => {
      this.verifyGeneration();
      const tmp = `${this.guard.lockFile}.${process.pid}.tmp`;
      writeFileSync(tmp, `${JSON.stringify(lock, null, 2)}\n`, { mode: 0o600 });
      renameSync(tmp, this.guard.lockFile);
      rmSync(shutdownFile(this.guard.lockFile), { force: true });
      rmSync(cleanupFile(this.guard.lockFile), { force: true });
      this.published = readIdentity(this.guard.lockFile);
      const initialized = initialize();
      this.releaseWhileGuarded();
      return initialized;
    });
  }

  yieldClaim(): void {
    this.guard.run(() => this.releaseWhileGuarded());
  }

  treeCleanup(lock: RunnerLock) {
    const file = cleanupFile(this.guard.lockFile);
    return {
      previous: readTreeCleanup(this.guard.lockFile, lock),
      save: (tree: TreeCleanup) => {
        this.verifyGeneration();
        const temp = `${file}.${process.pid}.tmp`;
        writeFileSync(temp, JSON.stringify({ generation: shutdownGeneration(lock), tree }), {
          mode: 0o600,
        });
        renameSync(temp, file);
      },
    };
  }

  finishTreeCleanup(removeLock = false): void {
    this.guard.run(() => {
      this.verifyGeneration();
      rmSync(cleanupFile(this.guard.lockFile), { force: true });
      if (removeLock) {
        rmSync(this.guard.lockFile);
        rmSync(shutdownFile(this.guard.lockFile), { force: true });
      }
    });
  }

  withOwner(action: () => void): boolean {
    return this.guard.run(() => {
      if (!this.published || !sameGeneration(readIdentity(this.guard.lockFile), this.published))
        return false;
      action();
      return true;
    });
  }

  /** Publish the grace period before cleanup can block the runner's HTTP and WebSocket replies. */
  markShuttingDown(lock: RunnerLock, deadline: number): void {
    this.withOwner(() => {
      const file = shutdownFile(this.guard.lockFile);
      const temp = `${file}.${process.pid}.tmp`;
      writeFileSync(temp, JSON.stringify({ generation: shutdownGeneration(lock), deadline }), {
        mode: 0o600,
      });
      renameSync(temp, file);
    });
  }

  /** Remove the lock file if it still belongs to this process. */
  release(): void {
    try {
      this.guard.run(() => {
        this.releaseWhileGuarded();
        const activeClaim = readIdentity(this.guard.claimFile);
        if (!this.published || !sameGeneration(readIdentity(this.guard.lockFile), this.published))
          return;
        if (activeClaim || existsSync(cleanupFile(this.guard.lockFile))) return;
        rmSync(this.guard.lockFile);
        rmSync(shutdownFile(this.guard.lockFile), { force: true });
      });
    } finally {
      if (this.tracksActiveLock) activeLocks.delete(this.guard.lockFile);
      this.guard.close();
    }
  }

  private releaseWhileGuarded(): void {
    if (this.identity) this.guard.removeClaim(this.identity, this.ownerFile);
    this.identity = undefined;
  }
}
