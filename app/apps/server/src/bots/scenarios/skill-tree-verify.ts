import {
  closeSync,
  existsSync,
  constants as fsConstants,
  fstatSync,
  lstatSync,
  openSync,
  readdirSync,
  readFileSync,
  realpathSync,
} from "node:fs";
import { dirname, join, posix, resolve, sep } from "node:path";
import {
  P45_SKILL_LIMITS,
  type SkillFileRole,
  type SkillManifestEntry,
  SkillRelPathSchema,
} from "../../../../../packages/contracts/src/p45-skills";
import {
  canonicalJson,
  type SkillTreeFileReadError,
  type SkillTreeFileReadResult,
  type SkillTreeFsPort,
  sha256Hex,
} from "./scenario-ports";

const FORBIDDEN_SKILL_SEGMENTS = new Set([".git", ".agent-flow", "agent-flow"]);
const EXECUTABLE_EXTENSIONS = new Set([
  ".sh",
  ".bash",
  ".zsh",
  ".py",
  ".rb",
  ".pl",
  ".js",
  ".mjs",
  ".cjs",
  ".ts",
  ".mts",
  ".cts",
  ".ps1",
  ".bat",
  ".cmd",
  ".exe",
  ".bin",
]);

export function classifySkillFileRole(relPath: string): SkillFileRole {
  if (relPath === "SKILL.md") return "skill_md";
  if (relPath.startsWith("references/")) return "reference";
  if (relPath.startsWith("scripts/")) return "script";
  return "asset";
}

export function isExecutableLikeFile(relPath: string, bytes: Buffer): boolean {
  if (relPath.startsWith("scripts/")) return true;
  const lower = relPath.toLowerCase();
  for (const ext of EXECUTABLE_EXTENSIONS) {
    if (lower.endsWith(ext)) return true;
  }
  return bytes.length >= 2 && bytes[0] === 0x23 && bytes[1] === 0x21;
}

export function normalizeSkillRelPath(rawPath: string): string {
  const nfc = rawPath.normalize("NFC");
  if (nfc.includes("\0") || nfc.includes("\\") || nfc.startsWith("/")) {
    throw new Error(`Unsafe skill relative path '${rawPath}'`);
  }
  const parsed = SkillRelPathSchema.safeParse(nfc);
  if (!parsed.success) {
    throw new Error(`Invalid skill relative path '${rawPath}'`);
  }
  const normalized = posix.normalize(nfc);
  if (
    normalized === "." ||
    normalized === ".." ||
    normalized.startsWith("../") ||
    normalized.startsWith("/")
  ) {
    throw new Error(`Escaping skill relative path '${rawPath}'`);
  }
  const segments = normalized.split("/");
  for (const seg of segments) {
    if (seg.length === 0 || seg === "." || seg === "..") {
      throw new Error(`Malformed segment in skill path '${rawPath}'`);
    }
    if (FORBIDDEN_SKILL_SEGMENTS.has(seg.toLowerCase())) {
      throw new Error(`Forbidden segment '${seg}' in skill path '${rawPath}'`);
    }
  }
  return normalized;
}

export function computeSkillTreeSha256(
  entries: ReadonlyArray<{
    readonly relPath: string;
    readonly role: string;
    readonly sha256: string;
    readonly bytes: number;
  }>,
): string {
  const sorted = [...entries]
    .sort((a, b) => (a.relPath < b.relPath ? -1 : a.relPath > b.relPath ? 1 : 0))
    .map((e) => [e.relPath, e.role, e.sha256, e.bytes]);
  return sha256Hex(canonicalJson(sorted));
}

export function buildSkillManifestFromBuffers(
  files: ReadonlyArray<{ readonly relPath: string; readonly bytes: Buffer }>,
): { readonly manifest: readonly SkillManifestEntry[]; readonly treeSha256: string } {
  if (files.length > P45_SKILL_LIMITS.maxFilesPerSkillTree) {
    throw new Error(`Skill tree exceeds ${P45_SKILL_LIMITS.maxFilesPerSkillTree} file limit`);
  }
  const seenLower = new Set<string>();
  const manifest: SkillManifestEntry[] = [];

  for (const file of files) {
    const relPath = normalizeSkillRelPath(file.relPath);
    const lower = relPath.toLowerCase();
    if (seenLower.has(lower)) {
      throw new Error(`Case-insensitive path collision on '${relPath}'`);
    }
    seenLower.add(lower);
    if (file.bytes.byteLength > P45_SKILL_LIMITS.maxSingleSkillFileBytes) {
      throw new Error(`Skill file '${relPath}' exceeds size limit`);
    }
    const role = classifySkillFileRole(relPath);
    const inert = role === "script" || isExecutableLikeFile(relPath, file.bytes);
    manifest.push({
      relPath,
      role,
      sha256: sha256Hex(file.bytes),
      bytes: file.bytes.byteLength,
      inert,
    });
  }

  manifest.sort((a, b) => (a.relPath < b.relPath ? -1 : a.relPath > b.relPath ? 1 : 0));
  return {
    manifest,
    treeSha256: computeSkillTreeSha256(manifest),
  };
}

function isWithinRoot(rootReal: string, candidateReal: string): boolean {
  if (candidateReal === rootReal) return true;
  const prefix = rootReal.endsWith(sep) ? rootReal : `${rootReal}${sep}`;
  return candidateReal.startsWith(prefix);
}

export function readSkillFileNoFollow(
  skillRoot: string,
  relPath: string,
  maxBytes: number,
): SkillTreeFileReadResult | SkillTreeFileReadError {
  let cleanRel: string;
  try {
    cleanRel = normalizeSkillRelPath(relPath);
  } catch {
    return { ok: false, code: "outside_root" };
  }

  let rootReal: string;
  let rootLstat: ReturnType<typeof lstatSync>;
  try {
    rootLstat = lstatSync(skillRoot);
    if (rootLstat.isSymbolicLink() || !rootLstat.isDirectory()) {
      return { ok: false, code: "outside_root" };
    }
    rootReal = realpathSync(skillRoot);
  } catch {
    return { ok: false, code: "not_found" };
  }

  const segments = cleanRel.split("/");
  const traversedDirs: Array<{
    readonly path: string;
    readonly dev: number;
    readonly ino: number;
  }> = [];
  let current = rootReal;
  let leafLstat: ReturnType<typeof lstatSync> | null = null;
  for (let i = 0; i < segments.length; i += 1) {
    const seg = segments[i];
    if (!seg) return { ok: false, code: "outside_root" };
    current = join(current, seg);
    let lst: ReturnType<typeof lstatSync>;
    try {
      lst = lstatSync(current);
    } catch {
      return { ok: false, code: "not_found" };
    }
    if (lst.isSymbolicLink()) {
      return { ok: false, code: "symlink" };
    }
    if (i < segments.length - 1) {
      if (!lst.isDirectory()) {
        return { ok: false, code: "not_file" };
      }
      traversedDirs.push({ path: current, dev: lst.dev, ino: lst.ino });
    } else {
      leafLstat = lst;
    }
  }

  if (!leafLstat?.isFile()) {
    return { ok: false, code: "not_file" };
  }

  let targetReal: string;
  try {
    targetReal = realpathSync(current);
  } catch {
    return { ok: false, code: "not_found" };
  }
  if (!isWithinRoot(rootReal, targetReal)) {
    return { ok: false, code: "outside_root" };
  }

  const flags =
    fsConstants.O_RDONLY |
    (typeof fsConstants.O_NOFOLLOW === "number" ? fsConstants.O_NOFOLLOW : 0);
  let fd: number | null = null;
  try {
    fd = openSync(targetReal, flags);
    const stat = fstatSync(fd);
    if (!stat.isFile()) {
      return { ok: false, code: "not_file" };
    }
    if (stat.dev !== leafLstat.dev || stat.ino !== leafLstat.ino) {
      return { ok: false, code: "symlink" };
    }
    if (stat.size > maxBytes) {
      return { ok: false, code: "io_error" };
    }
    for (const dirEntry of traversedDirs) {
      const recheck = lstatSync(dirEntry.path);
      if (
        recheck.isSymbolicLink() ||
        !recheck.isDirectory() ||
        recheck.dev !== dirEntry.dev ||
        recheck.ino !== dirEntry.ino
      ) {
        return { ok: false, code: "symlink" };
      }
    }
    const postReal = realpathSync(current);
    if (postReal !== targetReal || !isWithinRoot(rootReal, postReal)) {
      return { ok: false, code: "outside_root" };
    }
    const bytes = readFileSync(fd);
    return { ok: true, bytes, sha256: sha256Hex(bytes) };
  } catch (err) {
    const code = (err as NodeJS.ErrnoException)?.code;
    if (code === "ELOOP") return { ok: false, code: "symlink" };
    if (code === "ENOENT") return { ok: false, code: "not_found" };
    return { ok: false, code: "io_error" };
  } finally {
    if (fd !== null) {
      try {
        closeSync(fd);
      } catch {}
    }
  }
}

export function scanSkillTreeOnDisk(skillRoot: string):
  | {
      readonly ok: true;
      readonly entries: readonly SkillManifestEntry[];
      readonly treeSha256: string;
    }
  | { readonly ok: false; readonly reason: string } {
  let rootReal: string;
  try {
    const lst = lstatSync(skillRoot);
    if (lst.isSymbolicLink() || !lst.isDirectory()) {
      return { ok: false, reason: "skill_root_not_real_directory" };
    }
    rootReal = realpathSync(skillRoot);
  } catch {
    return { ok: false, reason: "skill_root_missing" };
  }

  const collected: SkillManifestEntry[] = [];
  const seenLower = new Set<string>();

  const walk = (dirPath: string, relPrefix: string): string | null => {
    const dirEntries = readdirSync(dirPath, { withFileTypes: true }).sort((a, b) =>
      a.name < b.name ? -1 : a.name > b.name ? 1 : 0,
    );
    for (const dirent of dirEntries) {
      if (dirent.isSymbolicLink()) {
        return `symlink_forbidden:${relPrefix ? `${relPrefix}/${dirent.name}` : dirent.name}`;
      }
      const rawRel = relPrefix ? `${relPrefix}/${dirent.name}` : dirent.name;
      let cleanRel: string;
      try {
        cleanRel = normalizeSkillRelPath(rawRel);
      } catch {
        return `invalid_path:${rawRel}`;
      }
      const lower = cleanRel.toLowerCase();
      if (seenLower.has(lower)) {
        return `case_collision:${cleanRel}`;
      }
      seenLower.add(lower);

      const full = join(dirPath, dirent.name);
      if (dirent.isDirectory()) {
        const subErr = walk(full, cleanRel);
        if (subErr) return subErr;
      } else if (dirent.isFile()) {
        if (collected.length >= P45_SKILL_LIMITS.maxFilesPerSkillTree) {
          return "max_files_exceeded";
        }
        const readRes = readSkillFileNoFollow(
          rootReal,
          cleanRel,
          P45_SKILL_LIMITS.maxSingleSkillFileBytes,
        );
        if (!readRes.ok) {
          return `file_read_failed:${cleanRel}:${readRes.code}`;
        }
        const role = classifySkillFileRole(cleanRel);
        collected.push({
          relPath: cleanRel,
          role,
          sha256: readRes.sha256,
          bytes: readRes.bytes.byteLength,
          inert: role === "script" || isExecutableLikeFile(cleanRel, readRes.bytes),
        });
      } else {
        return `non_regular_entry:${cleanRel}`;
      }
    }
    return null;
  };

  const err = walk(rootReal, "");
  if (err) return { ok: false, reason: err };

  collected.sort((a, b) => (a.relPath < b.relPath ? -1 : a.relPath > b.relPath ? 1 : 0));
  return {
    ok: true,
    entries: collected,
    treeSha256: computeSkillTreeSha256(collected),
  };
}

export function createFsSkillTreeReader(botsHomeDir: string): SkillTreeFsPort {
  return {
    resolveSkillRoot(botId: string, skillId: string): string | null {
      const safeBot = botId.trim();
      const safeSkill = skillId.trim();
      if (
        !safeBot ||
        !safeSkill ||
        safeBot.includes("/") ||
        safeBot.includes("\\") ||
        safeBot.includes("..") ||
        safeSkill.includes("/") ||
        safeSkill.includes("\\") ||
        safeSkill.includes("..")
      ) {
        return null;
      }
      return resolve(botsHomeDir, safeBot, "skills", safeSkill);
    },
    verifyTree(skillRoot, expectedTreeSha256, expectedFiles) {
      const scan = scanSkillTreeOnDisk(skillRoot);
      if (!scan.ok) {
        return { ok: false, reason: scan.reason };
      }
      if (scan.treeSha256 !== expectedTreeSha256) {
        return { ok: false, reason: "tree_sha256_mismatch" };
      }
      if (scan.entries.length !== expectedFiles.length) {
        return { ok: false, reason: "manifest_length_mismatch" };
      }
      return { ok: true };
    },
    readFileNoFollow(skillRoot, relPath, maxBytes) {
      return readSkillFileNoFollow(skillRoot, relPath, maxBytes);
    },
  };
}

const REPO_MARKERS = [".git", ".agent-flow", "agent-flow"] as const;

export function assertNonRepoScratchCwd(
  cwd: string,
  scratchRoot: string,
):
  | { readonly ok: true; readonly realCwd: string }
  | { readonly ok: false; readonly reason: string } {
  let realScratch: string;
  let realCwd: string;
  try {
    realScratch = realpathSync(scratchRoot);
    const lst = lstatSync(cwd);
    if (lst.isSymbolicLink() || !lst.isDirectory()) {
      return { ok: false, reason: "cwd_not_real_directory" };
    }
    realCwd = realpathSync(cwd);
  } catch {
    return { ok: false, reason: "cwd_or_scratch_missing" };
  }
  if (!isWithinRoot(realScratch, realCwd)) {
    return { ok: false, reason: "cwd_outside_scratch_root" };
  }

  let cursor = realCwd;
  for (let depth = 0; depth < 64; depth += 1) {
    for (const marker of REPO_MARKERS) {
      if (existsSync(join(cursor, marker))) {
        return { ok: false, reason: `repo_marker_found:${marker}` };
      }
    }
    const parent = dirname(cursor);
    if (parent === cursor) break;
    cursor = parent;
  }
  return { ok: true, realCwd };
}
