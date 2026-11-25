import { randomUUID } from "node:crypto";
import { existsSync, constants as fsConstants, lstatSync, readFileSync, unlinkSync } from "node:fs";
import { link, lstat, mkdir, open, rmdir, unlink } from "node:fs/promises";
import { join, resolve } from "node:path";
import {
  ALLOWED_BACKUP_ROOT_DIRS,
  ALLOWED_BACKUP_ROOT_FILES,
  FORBIDDEN_BACKUP_SEGMENTS,
  type LiveSafetyStateSnapshot,
  type LiveServerLockProof,
  SERVER_LOCK_FILENAME,
  SQLITE_SIDECAR_RE,
} from "./backup-constants-and-schemas";

export function compareAscii(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

export function isForbiddenBackupSegment(seg: string): boolean {
  const lower = seg.toLowerCase();
  return FORBIDDEN_BACKUP_SEGMENTS.has(lower) || SQLITE_SIDECAR_RE.test(lower);
}

function hasUnsafeChars(value: string): boolean {
  for (const ch of value) {
    const cp = ch.codePointAt(0) ?? 0;
    if (
      cp <= 0x1f ||
      cp === 0x7f ||
      (cp >= 0x80 && cp <= 0x9f) ||
      (cp >= 0x202a && cp <= 0x202e) ||
      (cp >= 0x2066 && cp <= 0x2069)
    ) {
      return true;
    }
  }
  return false;
}

export function isSafeEncryptedBackupRelPath(relativePath: string): boolean {
  if (
    relativePath.length === 0 ||
    relativePath.length > 260 ||
    relativePath.startsWith("/") ||
    relativePath.endsWith("/") ||
    relativePath.includes("\\") ||
    relativePath.includes(":") ||
    hasUnsafeChars(relativePath)
  ) {
    return false;
  }
  const segments = relativePath.split("/");
  for (const seg of segments) {
    const lower = seg.toLowerCase();
    if (!seg || seg === "." || seg === ".." || lower === ".agent-flow" || lower === ".git") {
      return false;
    }
  }
  return true;
}

export function isAllowedBackupPath(relativePath: string, includeVault: boolean): boolean {
  if (!isSafeEncryptedBackupRelPath(relativePath)) return false;
  const segments = relativePath.split("/");
  for (const seg of segments) {
    if (isForbiddenBackupSegment(seg)) {
      return false;
    }
  }
  const first = (segments[0] ?? "").toLowerCase();
  if (segments.length === 1) {
    return ALLOWED_BACKUP_ROOT_FILES.has(first);
  }
  if (ALLOWED_BACKUP_ROOT_DIRS.has(first)) return true;
  if (includeVault && first === "vault") return true;
  return false;
}

export function isAllowedBackupDirectoryPrefix(
  relativeDir: string,
  includeVault: boolean,
): boolean {
  if (!isSafeEncryptedBackupRelPath(relativeDir)) return false;
  const segments = relativeDir.split("/");
  for (const seg of segments) {
    if (isForbiddenBackupSegment(seg)) {
      return false;
    }
  }
  const first = (segments[0] ?? "").toLowerCase();
  if (ALLOWED_BACKUP_ROOT_DIRS.has(first)) return true;
  if (includeVault && first === "vault") return true;
  return false;
}

export function validateManifestPathsStrict(paths: readonly string[], includeVault: boolean): void {
  const exactSeen = new Set<string>();
  const foldedSeen = new Set<string>();
  const filePathSet = new Set<string>();
  let prev: string | null = null;
  for (const rel of paths) {
    if (!isSafeEncryptedBackupRelPath(rel)) {
      throw new Error(`Unsafe path in backup manifest: ${rel}`);
    }
    if (!isAllowedBackupPath(rel, includeVault)) {
      throw new Error(`Disallowed path in backup manifest: ${rel}`);
    }
    if (exactSeen.has(rel)) {
      throw new Error(`Duplicate path in backup manifest: ${rel}`);
    }
    exactSeen.add(rel);
    const folded = rel.normalize("NFC").toLowerCase();
    if (foldedSeen.has(folded)) {
      throw new Error(`Case or Unicode-normalization path collision in backup manifest: ${rel}`);
    }
    foldedSeen.add(folded);
    if (prev !== null && compareAscii(prev, rel) >= 0) {
      throw new Error("Backup manifest paths are not strictly sorted");
    }
    prev = rel;
    filePathSet.add(folded);
  }
  for (const rel of paths) {
    const parts = rel.normalize("NFC").toLowerCase().split("/");
    let prefix = "";
    for (let i = 0; i < parts.length - 1; i++) {
      prefix = prefix ? `${prefix}/${parts[i]}` : (parts[i] ?? "");
      if (filePathSet.has(prefix)) {
        throw new Error(`File/directory path conflict in backup manifest: ${rel}`);
      }
    }
  }
}

export async function ensureNoSymlinkAncestors(
  rootReal: string,
  relDir: string,
  createdDirs: string[],
): Promise<void> {
  if (!relDir || relDir === ".") return;
  const parts = relDir.split("/");
  let current = rootReal;
  for (const part of parts) {
    current = join(current, part);
    const st = await lstat(current).catch(() => null);
    if (!st) {
      await mkdir(current, { mode: 0o700 });
      createdDirs.push(current);
    } else if (st.isSymbolicLink() || !st.isDirectory()) {
      throw new Error(`Refusing to restore through symlink or non-directory: ${relDir}`);
    }
  }
}

export function assertServerNotRunning(homeDir: string): void {
  const serverLockPath = join(homeDir, SERVER_LOCK_FILENAME);
  if (existsSync(serverLockPath)) {
    throw new Error(
      `Failed to acquire exclusive server lock (live server active; ${SERVER_LOCK_FILENAME} present): ${serverLockPath}`,
    );
  }
}

function parseExclusiveLockPid(raw: string): number | null {
  const trimmed = raw.trim();
  if (!/^[1-9]\d*$/.test(trimmed)) return null;
  const pid = Number(trimmed);
  if (!Number.isSafeInteger(pid) || pid <= 0 || pid > 2147483647) return null;
  return pid;
}

function isLockOwnerProcessAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    const code = (err as NodeJS.ErrnoException)?.code;
    return code !== "ESRCH";
  }
}

async function readExclusiveLockOwner(lockPath: string): Promise<{
  readonly pid: number | null;
  readonly size: number;
  readonly dev: number | bigint;
  readonly ino: number | bigint;
}> {
  const readFlags = fsConstants.O_RDONLY | (fsConstants.O_NOFOLLOW ?? 0);
  const readFh = await open(lockPath, readFlags);
  try {
    const st = await readFh.stat();
    if (!st.isFile()) {
      throw new Error(`Failed to acquire exclusive server lock (already held): ${lockPath}`);
    }
    const content = await readFh.readFile({ encoding: "utf8" });
    return {
      pid: parseExclusiveLockPid(content),
      size: st.size,
      dev: st.dev,
      ino: st.ino,
    };
  } finally {
    await readFh.close().catch(() => undefined);
  }
}

async function createPidLockFileViaLink(
  lockPath: string,
): Promise<{ readonly dev: number | bigint; readonly ino: number | bigint }> {
  const tmpPath = `${lockPath}.tmp-${process.pid}-${randomUUID()}`;
  const tmpFlags =
    fsConstants.O_WRONLY | fsConstants.O_CREAT | fsConstants.O_EXCL | (fsConstants.O_NOFOLLOW ?? 0);
  const fh = await open(tmpPath, tmpFlags, 0o600);
  let ownedStat: Awaited<ReturnType<typeof fh.stat>>;
  try {
    await fh.writeFile(Buffer.from(`${process.pid}\n`, "utf8"));
    await fh.sync();
    ownedStat = await fh.stat();
  } finally {
    await fh.close().catch(() => undefined);
  }
  try {
    await link(tmpPath, lockPath);
    return { dev: ownedStat.dev, ino: ownedStat.ino };
  } finally {
    await unlink(tmpPath).catch(() => undefined);
  }
}

async function acquireReclaimGuard(reclaimPath: string): Promise<() => Promise<void>> {
  for (let attempt = 0; attempt < 2; attempt += 1) {
    try {
      const owned = await createPidLockFileViaLink(reclaimPath);
      return async () => {
        const cur = await lstat(reclaimPath).catch(() => null);
        if (
          cur &&
          !cur.isSymbolicLink() &&
          cur.isFile() &&
          cur.dev === owned.dev &&
          cur.ino === owned.ino
        ) {
          await unlink(reclaimPath).catch(() => undefined);
        }
      };
    } catch (err) {
      const code = (err as NodeJS.ErrnoException)?.code;
      if (code !== "EEXIST" || attempt > 0) {
        if (code === "EEXIST") {
          throw new Error(`Failed to acquire exclusive server lock (already held): ${reclaimPath}`);
        }
        throw err;
      }
      const st = await lstat(reclaimPath).catch(() => null);
      if (!st) continue;
      if (st.isDirectory()) {
        await rmdir(reclaimPath).catch(() => undefined);
        continue;
      }
      if (st.isSymbolicLink()) {
        await unlink(reclaimPath).catch(() => undefined);
        continue;
      }
      const owner = await readExclusiveLockOwner(reclaimPath).catch(() => null);
      if (!owner || owner.pid === null || isLockOwnerProcessAlive(owner.pid)) {
        throw new Error(`Failed to acquire exclusive server lock (already held): ${reclaimPath}`);
      }
      await unlink(reclaimPath).catch((unlinkErr) => {
        const unlinkCode = (unlinkErr as NodeJS.ErrnoException)?.code;
        if (unlinkCode !== "ENOENT") throw unlinkErr;
      });
    }
  }
  throw new Error(`Failed to acquire exclusive server lock (already held): ${reclaimPath}`);
}

async function tryReclaimStaleExclusiveServerLock(lockPath: string): Promise<boolean> {
  const existing = await readExclusiveLockOwner(lockPath).catch((err) => {
    const code = (err as NodeJS.ErrnoException)?.code;
    if (code === "ENOENT") return null;
    if (code === "ELOOP") {
      throw new Error(`Failed to acquire exclusive server lock (symlink rejected): ${lockPath}`);
    }
    throw new Error(`Failed to acquire exclusive server lock (already held): ${lockPath}`);
  });
  if (!existing) {
    return true;
  }
  if (existing.pid !== null && isLockOwnerProcessAlive(existing.pid)) {
    throw new Error(
      `Failed to acquire exclusive server lock (already held by pid ${existing.pid}): ${lockPath}`,
    );
  }
  if (existing.pid === null && existing.size > 0) {
    throw new Error(`Failed to acquire exclusive server lock (already held): ${lockPath}`);
  }
  const releaseGuard = await acquireReclaimGuard(`${lockPath}.reclaim`);
  try {
    const verified = await readExclusiveLockOwner(lockPath).catch((err) => {
      const code = (err as NodeJS.ErrnoException)?.code;
      if (code === "ENOENT") return null;
      if (code === "ELOOP") {
        throw new Error(`Failed to acquire exclusive server lock (symlink rejected): ${lockPath}`);
      }
      throw new Error(`Failed to acquire exclusive server lock (already held): ${lockPath}`);
    });
    if (!verified) {
      return true;
    }
    if (
      verified.dev !== existing.dev ||
      verified.ino !== existing.ino ||
      verified.pid !== existing.pid ||
      (verified.pid !== null && isLockOwnerProcessAlive(verified.pid)) ||
      (verified.pid === null && verified.size > 0)
    ) {
      throw new Error(`Failed to acquire exclusive server lock (already held): ${lockPath}`);
    }
    await unlink(lockPath).catch((err) => {
      const code = (err as NodeJS.ErrnoException)?.code;
      if (code !== "ENOENT") throw err;
    });
    return true;
  } finally {
    await releaseGuard();
  }
}

export function releaseOwnedServerLockSync(lockPath: string, expectedPid = process.pid): void {
  const st = lstatSync(lockPath, { throwIfNoEntry: false });
  if (!st || st.isSymbolicLink() || !st.isFile()) return;
  const raw = readFileSync(lockPath, "utf8");
  const ownerPid = parseExclusiveLockPid(raw);
  if (ownerPid === expectedPid) {
    unlinkSync(lockPath);
  }
}

export interface AcquiredExclusiveServerLock {
  readonly lockPath: string;
  readonly proof: LiveServerLockProof;
  readonly release: () => Promise<void>;
}

export interface LiveServerDbContext {
  readonly proof: LiveServerLockProof;
  readonly readSafetyState: () => LiveSafetyStateSnapshot;
}

const activeOwnedLocks = new WeakMap<
  LiveServerLockProof,
  {
    readonly lockPath: string;
    readonly dev: number | bigint;
    readonly ino: number | bigint;
    released: boolean;
  }
>();

const liveServerDbContexts = new WeakMap<object, LiveServerDbContext>();

export function registerLiveServerContextForDb(db: object, ctx: LiveServerDbContext): void {
  liveServerDbContexts.set(db, ctx);
}

export function unregisterLiveServerContextForDb(db: object): void {
  liveServerDbContexts.delete(db);
}

export function lookupLiveServerContextForDb(db: object): LiveServerDbContext | undefined {
  return liveServerDbContexts.get(db);
}

export function verifyOwnedServerLockProof(
  proof: LiveServerLockProof | undefined,
  expectedLockPath: string,
): boolean {
  if (!proof) return false;
  const record = activeOwnedLocks.get(proof);
  if (!record || record.released) return false;
  if (resolve(record.lockPath) !== resolve(expectedLockPath)) return false;
  const st = lstatSync(record.lockPath, { throwIfNoEntry: false });
  if (!st || st.isSymbolicLink() || !st.isFile()) return false;
  if (st.dev !== record.dev || st.ino !== record.ino) return false;
  const raw = readFileSync(record.lockPath, "utf8");
  return parseExclusiveLockPid(raw) === process.pid;
}

export async function acquireExclusiveServerLockHandle(
  lockPath: string,
): Promise<AcquiredExclusiveServerLock> {
  const resolvedLockPath = resolve(lockPath);
  let ownedStat: { readonly dev: number | bigint; readonly ino: number | bigint } | null = null;
  for (let attempt = 0; attempt < 2; attempt += 1) {
    try {
      ownedStat = await createPidLockFileViaLink(resolvedLockPath);
      break;
    } catch (err) {
      const code = (err as NodeJS.ErrnoException)?.code;
      if (code === "EEXIST") {
        const lockStat = await lstat(resolvedLockPath).catch(() => null);
        if (lockStat?.isSymbolicLink()) {
          throw new Error(
            `Failed to acquire exclusive server lock (symlink rejected): ${resolvedLockPath}`,
          );
        }
        if (attempt === 0) {
          const reclaimed = await tryReclaimStaleExclusiveServerLock(resolvedLockPath);
          if (reclaimed) continue;
        }
        throw new Error(
          `Failed to acquire exclusive server lock (already held): ${resolvedLockPath}`,
        );
      }
      throw err;
    }
  }
  if (!ownedStat) {
    throw new Error(`Failed to acquire exclusive server lock (already held): ${resolvedLockPath}`);
  }
  const lockedStat = ownedStat;
  const proof: LiveServerLockProof = Object.freeze({ lockPath: resolvedLockPath });
  const record = {
    lockPath: resolvedLockPath,
    dev: lockedStat.dev,
    ino: lockedStat.ino,
    released: false,
  };
  activeOwnedLocks.set(proof, record);
  return {
    lockPath: resolvedLockPath,
    proof,
    release: async () => {
      record.released = true;
      const current = await lstat(resolvedLockPath).catch(() => null);
      if (
        current &&
        !current.isSymbolicLink() &&
        current.isFile() &&
        current.dev === lockedStat.dev &&
        current.ino === lockedStat.ino
      ) {
        await unlink(resolvedLockPath).catch(() => undefined);
      }
    },
  };
}

export async function acquireExclusiveServerLock(lockPath: string): Promise<() => Promise<void>> {
  const handle = await acquireExclusiveServerLockHandle(lockPath);
  return handle.release;
}
