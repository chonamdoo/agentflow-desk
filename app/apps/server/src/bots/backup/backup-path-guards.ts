import { existsSync, constants as fsConstants } from "node:fs";
import { lstat, mkdir, open, unlink } from "node:fs/promises";
import { join } from "node:path";
import {
  ALLOWED_BACKUP_ROOT_DIRS,
  ALLOWED_BACKUP_ROOT_FILES,
  FORBIDDEN_BACKUP_SEGMENTS,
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

export async function acquireExclusiveServerLock(lockPath: string): Promise<() => Promise<void>> {
  const flags =
    fsConstants.O_WRONLY | fsConstants.O_CREAT | fsConstants.O_EXCL | (fsConstants.O_NOFOLLOW ?? 0);
  let fh: Awaited<ReturnType<typeof open>>;
  try {
    fh = await open(lockPath, flags, 0o600);
  } catch (err) {
    const code = (err as NodeJS.ErrnoException)?.code;
    if (code === "EEXIST") {
      throw new Error(`Failed to acquire exclusive server lock (already held): ${lockPath}`);
    }
    throw err;
  }
  try {
    await fh.writeFile(Buffer.from(`${process.pid}\n`, "utf8"));
    await fh.sync();
  } catch (err) {
    await fh.close().catch(() => undefined);
    await unlink(lockPath).catch(() => undefined);
    throw err;
  }
  return async () => {
    await fh.close().catch(() => undefined);
    await unlink(lockPath).catch(() => undefined);
  };
}
