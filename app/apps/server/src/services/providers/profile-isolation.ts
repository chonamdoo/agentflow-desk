import {
  chmodSync,
  closeSync,
  existsSync,
  constants as fsConstants,
  lstatSync,
  mkdirSync,
  openSync,
  rmSync,
} from "node:fs";
import { basename, join, resolve } from "node:path";
import { badRequest, conflict } from "../errors";

const PROVIDER_PROFILES_DIR = "provider-profiles";
const SAFE_ACCOUNT_ID_RE = /^[a-z0-9][a-z0-9:_-]{0,79}$/;

function assertNoSymlinkComponent(targetPath: string, stopAt?: string): void {
  const resolvedTarget = resolve(targetPath);
  const resolvedStop = stopAt ? resolve(stopAt) : undefined;
  const parts: string[] = [];
  let cursor = resolvedTarget;
  while (true) {
    parts.push(cursor);
    if (resolvedStop && cursor === resolvedStop) break;
    const parent = resolve(cursor, "..");
    if (parent === cursor) break;
    cursor = parent;
  }
  for (const dir of parts.reverse()) {
    if (!existsSync(dir)) continue;
    const st = lstatSync(dir);
    if (st.isSymbolicLink()) {
      throw conflict(`Refusing symlink in provider profile path: ${dir}`, "symlink_not_allowed");
    }
  }
}

function profileRootDir(home: string): string {
  return resolve(home, PROVIDER_PROFILES_DIR);
}

function deriveIsolatedProfileDir(home: string, accountId: string): string {
  if (!SAFE_ACCOUNT_ID_RE.test(accountId) || accountId.includes("/") || accountId.includes("\\")) {
    throw badRequest("Invalid provider account id", "invalid_account_id");
  }
  const root = profileRootDir(home);
  const dir = resolve(root, accountId);
  if (dir !== join(root, basename(accountId))) {
    throw badRequest("Invalid provider profile path", "invalid_profile_dir");
  }
  return dir;
}

export function ensureIsolatedProfileDir(home: string, accountId: string): string {
  const root = profileRootDir(home);
  assertNoSymlinkComponent(home, home);
  mkdirSync(root, { recursive: true, mode: 0o700 });
  chmodSync(root, 0o700);
  assertNoSymlinkComponent(root, home);

  const dir = deriveIsolatedProfileDir(home, accountId);
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  chmodSync(dir, 0o700);
  assertNoSymlinkComponent(dir, home);

  const noFollowFlag = typeof fsConstants.O_NOFOLLOW === "number" ? fsConstants.O_NOFOLLOW : 0;
  const fd = openSync(dir, fsConstants.O_RDONLY | noFollowFlag);
  closeSync(fd);
  return dir;
}

export function removeIsolatedProfileDir(home: string, profileDir: string | null): void {
  if (!profileDir) return;
  const root = profileRootDir(home);
  const resolved = resolve(profileDir);
  if (!resolved.startsWith(`${root}/`)) {
    throw conflict("Refusing to remove directory outside provider-profiles", "invalid_profile_dir");
  }
  if (!existsSync(resolved)) return;
  assertNoSymlinkComponent(resolved, home);
  rmSync(resolved, { recursive: true, force: true });
}
