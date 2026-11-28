import {
  closeSync,
  fsyncSync,
  lstatSync,
  mkdirSync,
  openSync,
  readFileSync,
  realpathSync,
  renameSync,
  unlinkSync,
  writeSync,
} from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { z } from "zod";
import { readRelativeFileNoFollow } from "./fs-no-follow";
import { getReviewedRelease, type ReviewedRelease, verifyEmbeddedReleases } from "./registry";

export const MaterializeClientSchema = z.enum(["claude", "codex", "agy"]);
export type MaterializeClient = z.infer<typeof MaterializeClientSchema>;

const ClientMaterializeConfigSchema = z.strictObject({
  targetRelDir: z.string().min(1),
  projectSearchRelDirs: z.array(z.string().min(1)).min(1),
  userSearchDirs: z.array(z.string().min(1)).min(1),
});

export const MaterializeConfigSchema = z.strictObject({
  schema: z.literal(1),
  releases: z.array(z.string().min(1)).min(1),
  clients: z.strictObject({
    claude: ClientMaterializeConfigSchema,
    codex: ClientMaterializeConfigSchema,
    agy: ClientMaterializeConfigSchema,
  }),
});
export type MaterializeConfig = z.infer<typeof MaterializeConfigSchema>;

const DEFAULT_MATERIALIZE_CONFIG_PATH = fileURLToPath(
  new URL("../materialize.config.json", import.meta.url),
);

export function loadMaterializeConfig(configPath?: string): MaterializeConfig {
  const raw = readFileSync(resolve(configPath ?? DEFAULT_MATERIALIZE_CONFIG_PATH), "utf8");
  return MaterializeConfigSchema.parse(JSON.parse(raw));
}

function parseReleaseSpec(spec: string): { readonly id: string; readonly version: string } {
  const atIdx = spec.lastIndexOf("@");
  if (atIdx <= 0 || atIdx === spec.length - 1) {
    throw new Error(`Invalid release spec '${spec}'; expected <id>@<version>`);
  }
  return {
    id: spec.slice(0, atIdx),
    version: spec.slice(atIdx + 1),
  };
}

function resolveConfiguredRelease(
  config: MaterializeConfig,
  id?: string,
  version?: string,
): ReviewedRelease {
  const target =
    id && version
      ? { id, version }
      : id
        ? (() => {
            const match = config.releases.map(parseReleaseSpec).find((entry) => entry.id === id);
            if (!match) {
              throw new Error(`Skill '${id}' is not listed in materialize.config.json`);
            }
            return version ? { id, version } : match;
          })()
        : parseReleaseSpec(config.releases[0] ?? "");

  const release = getReviewedRelease(target.id, target.version);
  if (!release) {
    throw new Error(`Reviewed non-revoked release '${target.id}@${target.version}' not found`);
  }
  return release;
}

function ensureNoSymlinkDirChain(rootReal: string, relSegments: readonly string[]): string {
  let current = rootReal;
  for (const seg of relSegments) {
    current = join(current, seg);
    let exists = false;
    try {
      const lst = lstatSync(current);
      if (lst.isSymbolicLink()) {
        throw new Error(`Refusing symlink in materialize target path: ${current}`);
      }
      if (!lst.isDirectory()) {
        throw new Error(`Expected directory in materialize target path: ${current}`);
      }
      exists = true;
    } catch (err) {
      if ((err as NodeJS.ErrnoException)?.code !== "ENOENT") {
        throw err;
      }
    }
    if (!exists) {
      mkdirSync(current);
    }
  }
  return current;
}

function writeAtomicRegularFile(targetPath: string, bytes: Buffer): void {
  try {
    const existing = lstatSync(targetPath);
    if (existing.isSymbolicLink()) {
      throw new Error(`Refusing to overwrite symlink at ${targetPath}`);
    }
    if (!existing.isFile()) {
      throw new Error(`Target is not a regular file at ${targetPath}`);
    }
  } catch (err) {
    if ((err as NodeJS.ErrnoException)?.code !== "ENOENT") {
      throw err;
    }
  }

  const tmpPath = join(
    dirname(targetPath),
    `.SKILL.md.tmp.${process.pid}.${Date.now()}.${Math.random().toString(16).slice(2, 10)}`,
  );
  let fd: number | null = null;
  try {
    fd = openSync(tmpPath, "wx", 0o644);
    let offset = 0;
    while (offset < bytes.byteLength) {
      offset += writeSync(fd, bytes, offset, bytes.byteLength - offset);
    }
    fsyncSync(fd);
    closeSync(fd);
    fd = null;
    renameSync(tmpPath, targetPath);
  } catch (err) {
    if (fd !== null) {
      try {
        closeSync(fd);
      } catch (closeErr) {
        if ((closeErr as NodeJS.ErrnoException)?.code !== "EBADF") {
          throw closeErr;
        }
      }
    }
    try {
      unlinkSync(tmpPath);
    } catch (unlinkErr) {
      if ((unlinkErr as NodeJS.ErrnoException)?.code !== "ENOENT") {
        throw unlinkErr;
      }
    }
    throw err;
  }
}

export interface MaterializeSkillOptions {
  readonly client: MaterializeClient;
  readonly cwd: string;
  readonly id?: string;
  readonly version?: string;
  readonly configPath?: string;
}

export interface MaterializeSkillResult {
  readonly ok: true;
  readonly client: MaterializeClient;
  readonly cwd: string;
  readonly activePath: string;
  readonly release: string;
  readonly sha256: string;
}

export function materializeSkill(options: MaterializeSkillOptions): MaterializeSkillResult {
  const embedded = verifyEmbeddedReleases();
  if (!embedded.ok) {
    throw new Error(`Embedded releases failed verification: ${embedded.reason}`);
  }
  const client = MaterializeClientSchema.parse(options.client);
  const config = loadMaterializeConfig(options.configPath);
  const release = resolveConfiguredRelease(config, options.id, options.version);

  const cwdLstat = lstatSync(options.cwd);
  if (cwdLstat.isSymbolicLink() || !cwdLstat.isDirectory()) {
    throw new Error(`cwd must be a real non-symlink directory: ${options.cwd}`);
  }
  const cwdReal = realpathSync(options.cwd);
  const clientCfg = config.clients[client];
  const relSegments = [...clientCfg.targetRelDir.split("/").filter(Boolean), release.id];
  const targetDir = ensureNoSymlinkDirChain(cwdReal, relSegments);
  const activePath = join(targetDir, "SKILL.md");

  writeAtomicRegularFile(activePath, release.rawBytes);

  return {
    ok: true,
    client,
    cwd: cwdReal,
    activePath,
    release: `${release.id}@${release.version}`,
    sha256: release.files[0]?.sha256 ?? "",
  };
}

function pathExistsOrSymlink(filePath: string): boolean {
  try {
    lstatSync(filePath);
    return true;
  } catch {
    return false;
  }
}

function expandUserDir(rawDir: string, homeDir: string): string {
  if (rawDir === "~") return homeDir;
  if (rawDir.startsWith("~/")) return join(homeDir, rawDir.slice(2));
  return resolve(rawDir);
}

export interface VerifyMaterializedOptions {
  readonly client: MaterializeClient;
  readonly cwd: string;
  readonly clientVersion?: string | null;
  readonly id?: string;
  readonly version?: string;
  readonly homeDir?: string;
  readonly configPath?: string;
}

export interface VerifyMaterializedResult {
  readonly ok: boolean;
  readonly client: MaterializeClient;
  readonly clientVersion: string | null;
  readonly cwd: string;
  readonly activePath: string;
  readonly selectedSha256: string | null;
  readonly release: string;
  readonly shadowedBy: readonly string[];
  readonly reason?: string;
}

export function verifyMaterialized(options: VerifyMaterializedOptions): VerifyMaterializedResult {
  const embedded = verifyEmbeddedReleases();
  if (!embedded.ok) {
    throw new Error(`Embedded releases failed verification: ${embedded.reason}`);
  }
  const client = MaterializeClientSchema.parse(options.client);
  const config = loadMaterializeConfig(options.configPath);
  const release = resolveConfiguredRelease(config, options.id, options.version);
  const releaseLabel = `${release.id}@${release.version}`;
  const clientVersion = options.clientVersion ?? null;

  const cwdLstat = lstatSync(options.cwd);
  if (cwdLstat.isSymbolicLink() || !cwdLstat.isDirectory()) {
    return {
      ok: false,
      client,
      clientVersion,
      cwd: options.cwd,
      activePath: join(options.cwd, config.clients[client].targetRelDir, release.id, "SKILL.md"),
      selectedSha256: null,
      release: releaseLabel,
      shadowedBy: [],
      reason: "cwd_not_real_directory",
    };
  }
  const cwdReal = realpathSync(options.cwd);
  const clientCfg = config.clients[client];
  const activeRelPath = join(clientCfg.targetRelDir, release.id, "SKILL.md");
  const activePath = join(cwdReal, activeRelPath);

  const readRes = readRelativeFileNoFollow(cwdReal, activeRelPath);
  const expectedSha256 = release.files[0]?.sha256 ?? "";
  const selectedSha256 = readRes.ok ? readRes.sha256 : null;

  const shadowedBy: string[] = [];
  const seenShadow = new Set<string>();
  const recordShadow = (candidate: string) => {
    if (candidate === activePath || seenShadow.has(candidate)) return;
    if (pathExistsOrSymlink(candidate)) {
      seenShadow.add(candidate);
      shadowedBy.push(candidate);
    }
  };

  for (const searchRelDir of clientCfg.projectSearchRelDirs) {
    recordShadow(join(cwdReal, searchRelDir, release.id, "SKILL.md"));
  }

  let cursor = dirname(cwdReal);
  while (true) {
    for (const searchRelDir of clientCfg.projectSearchRelDirs) {
      recordShadow(join(cursor, searchRelDir, release.id, "SKILL.md"));
    }
    const parent = dirname(cursor);
    if (parent === cursor) break;
    cursor = parent;
  }

  const resolvedHome = options.homeDir ? resolve(options.homeDir) : homedir();
  for (const userDir of clientCfg.userSearchDirs) {
    recordShadow(join(expandUserDir(userDir, resolvedHome), release.id, "SKILL.md"));
  }

  if (!readRes.ok) {
    return {
      ok: false,
      client,
      clientVersion,
      cwd: cwdReal,
      activePath,
      selectedSha256: null,
      release: releaseLabel,
      shadowedBy,
      reason: `active_skill_unreadable:${readRes.code}`,
    };
  }

  if (selectedSha256 !== expectedSha256) {
    return {
      ok: false,
      client,
      clientVersion,
      cwd: cwdReal,
      activePath,
      selectedSha256,
      release: releaseLabel,
      shadowedBy,
      reason: "active_skill_digest_drift",
    };
  }

  if (shadowedBy.length > 0) {
    return {
      ok: false,
      client,
      clientVersion,
      cwd: cwdReal,
      activePath,
      selectedSha256,
      release: releaseLabel,
      shadowedBy,
      reason: "shadowed_by_higher_precedence_or_sibling_skill",
    };
  }

  return {
    ok: true,
    client,
    clientVersion,
    cwd: cwdReal,
    activePath,
    selectedSha256,
    release: releaseLabel,
    shadowedBy,
  };
}
