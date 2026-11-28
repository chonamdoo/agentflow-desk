import {
  closeSync,
  constants as fsConstants,
  fstatSync,
  lstatSync,
  openSync,
  readdirSync,
  readFileSync,
  realpathSync,
} from "node:fs";
import { join, sep } from "node:path";
import { P45_SKILL_LIMITS } from "@codeden/contracts/bots";
import { normalizeSkillRelPath, sha256Hex } from "./tree";

export type SkillFsReadErrorCode =
  | "not_found"
  | "symlink"
  | "outside_root"
  | "not_file"
  | "not_dir"
  | "not_single_skill_file"
  | "oversize"
  | "io_error";

export type SkillFsReadResult =
  | { readonly ok: true; readonly bytes: Buffer; readonly sha256: string }
  | { readonly ok: false; readonly code: SkillFsReadErrorCode; readonly detail: string };

export function isWithinRoot(rootReal: string, candidateReal: string): boolean {
  if (candidateReal === rootReal) return true;
  const prefix = rootReal.endsWith(sep) ? rootReal : `${rootReal}${sep}`;
  return candidateReal.startsWith(prefix);
}

function closeFdSafely(fd: number): string | null {
  try {
    closeSync(fd);
    return null;
  } catch (err) {
    return (err as NodeJS.ErrnoException)?.code ?? "close_error";
  }
}

function readVerifiedRegularFileNoFollow(
  rootReal: string,
  segments: readonly string[],
  maxBytes: number,
  requireSingleSkillMdInLeafDir: boolean,
): SkillFsReadResult {
  const traversedDirs: Array<{
    readonly path: string;
    readonly dev: number;
    readonly ino: number;
  }> = [];
  let current = rootReal;
  let leafLstat: ReturnType<typeof lstatSync> | null = null;

  for (let i = 0; i < segments.length; i += 1) {
    const seg = segments[i];
    if (!seg) return { ok: false, code: "outside_root", detail: "Empty path segment" };
    current = join(current, seg);
    let lst: ReturnType<typeof lstatSync>;
    try {
      lst = lstatSync(current);
    } catch {
      return { ok: false, code: "not_found", detail: `Missing path segment '${seg}'` };
    }
    if (lst.isSymbolicLink()) {
      return { ok: false, code: "symlink", detail: `Symlink forbidden at '${seg}'` };
    }
    if (i < segments.length - 1) {
      if (!lst.isDirectory()) {
        return { ok: false, code: "not_dir", detail: `Expected directory at '${seg}'` };
      }
      traversedDirs.push({ path: current, dev: lst.dev, ino: lst.ino });
    } else {
      leafLstat = lst;
    }
  }

  if (!leafLstat?.isFile()) {
    return { ok: false, code: "not_file", detail: "Target is not a regular file" };
  }

  if (requireSingleSkillMdInLeafDir && traversedDirs.length > 0) {
    const parentDir = traversedDirs[traversedDirs.length - 1];
    if (!parentDir) {
      return { ok: false, code: "not_dir", detail: "Missing skill version directory" };
    }
    const entries = readdirSync(parentDir.path, { withFileTypes: true });
    if (
      entries.length !== 1 ||
      entries[0]?.name !== "SKILL.md" ||
      entries[0].isSymbolicLink() ||
      !entries[0].isFile()
    ) {
      return {
        ok: false,
        code: "not_single_skill_file",
        detail: "Desk skill directory must contain only a single regular file named SKILL.md",
      };
    }
  }

  let targetReal: string;
  try {
    targetReal = realpathSync(current);
  } catch {
    return { ok: false, code: "not_found", detail: "Target disappeared before open" };
  }
  if (!isWithinRoot(rootReal, targetReal)) {
    return { ok: false, code: "outside_root", detail: "Resolved path escapes root" };
  }

  const flags =
    fsConstants.O_RDONLY |
    (typeof fsConstants.O_NOFOLLOW === "number" ? fsConstants.O_NOFOLLOW : 0);
  let fd: number | null = null;
  try {
    fd = openSync(targetReal, flags);
    const stat = fstatSync(fd);
    if (!stat.isFile()) {
      return { ok: false, code: "not_file", detail: "Opened descriptor is not a regular file" };
    }
    if (stat.dev !== leafLstat.dev || stat.ino !== leafLstat.ino) {
      return { ok: false, code: "symlink", detail: "File identity changed during open" };
    }
    if (stat.size > maxBytes) {
      return { ok: false, code: "oversize", detail: `File exceeds ${maxBytes} byte limit` };
    }
    for (const dirEntry of traversedDirs) {
      const recheck = lstatSync(dirEntry.path);
      if (
        recheck.isSymbolicLink() ||
        !recheck.isDirectory() ||
        recheck.dev !== dirEntry.dev ||
        recheck.ino !== dirEntry.ino
      ) {
        return { ok: false, code: "symlink", detail: "Directory segment changed during open" };
      }
    }
    const postReal = realpathSync(current);
    if (postReal !== targetReal || !isWithinRoot(rootReal, postReal)) {
      return { ok: false, code: "outside_root", detail: "Post-open path escaped root" };
    }
    const bytes = readFileSync(fd);
    const closeErrCode = closeFdSafely(fd);
    fd = null;
    if (closeErrCode !== null && closeErrCode !== "EBADF") {
      return { ok: false, code: "io_error", detail: `Close failed: ${closeErrCode}` };
    }
    return { ok: true, bytes, sha256: sha256Hex(bytes) };
  } catch (err) {
    const code = (err as NodeJS.ErrnoException)?.code;
    if (code === "ELOOP") return { ok: false, code: "symlink", detail: "ELOOP opening file" };
    if (code === "ENOENT") return { ok: false, code: "not_found", detail: "File not found" };
    return { ok: false, code: "io_error", detail: code ?? "I/O error reading skill file" };
  } finally {
    if (fd !== null) {
      closeFdSafely(fd);
    }
  }
}

export function readRelativeFileNoFollow(
  rootDir: string,
  relPath: string,
  maxBytes: number = P45_SKILL_LIMITS.maxSingleSkillFileBytes,
): SkillFsReadResult {
  let cleanRel: string;
  try {
    cleanRel = normalizeSkillRelPath(relPath);
  } catch (err) {
    return {
      ok: false,
      code: "outside_root",
      detail: err instanceof Error ? err.message : "Invalid relative path",
    };
  }

  let rootReal: string;
  try {
    const rootLstat = lstatSync(rootDir);
    if (rootLstat.isSymbolicLink() || !rootLstat.isDirectory()) {
      return { ok: false, code: "symlink", detail: "Root directory must be a non-symlink dir" };
    }
    rootReal = realpathSync(rootDir);
  } catch {
    return { ok: false, code: "not_found", detail: "Root directory missing" };
  }

  return readVerifiedRegularFileNoFollow(rootReal, cleanRel.split("/"), maxBytes, false);
}

export function readSingleSkillMdNoFollow(
  repoRoot: string,
  sourceDirRelPath: string,
  maxBytes: number = P45_SKILL_LIMITS.maxSingleSkillFileBytes,
): SkillFsReadResult {
  let cleanDirRel: string;
  try {
    cleanDirRel = normalizeSkillRelPath(sourceDirRelPath);
  } catch (err) {
    return {
      ok: false,
      code: "outside_root",
      detail: err instanceof Error ? err.message : "Invalid source directory path",
    };
  }

  let rootReal: string;
  try {
    const rootLstat = lstatSync(repoRoot);
    if (rootLstat.isSymbolicLink() || !rootLstat.isDirectory()) {
      return {
        ok: false,
        code: "symlink",
        detail: "Repository root must be a non-symlink directory",
      };
    }
    rootReal = realpathSync(repoRoot);
  } catch {
    return { ok: false, code: "not_found", detail: "Repository root missing" };
  }

  return readVerifiedRegularFileNoFollow(
    rootReal,
    [...cleanDirRel.split("/"), "SKILL.md"],
    maxBytes,
    true,
  );
}
