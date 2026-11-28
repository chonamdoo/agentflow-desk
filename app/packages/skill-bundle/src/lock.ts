import {
  existsSync,
  lstatSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";
import {
  type SkillLock,
  type SkillLockRelease,
  SkillLockSchema,
  type SkillLockSkill,
} from "@codeden/contracts";
import { readSingleSkillMdNoFollow } from "./fs-no-follow";
import { type EmbeddedReviewedRelease, REVIEWED_RELEASES } from "./generated/reviewed-releases";
import { verifyEmbeddedReleases } from "./registry";
import { validateDeskSkillDocument } from "./skill-md";
import { canonicalJson, classifySkillFileRole, computeSkillTreeSha256 } from "./tree";

export type LockVerifyErrorCode =
  | "lock_missing"
  | "lock_invalid"
  | "base_lock_invalid"
  | "source_read_failed"
  | "document_invalid"
  | "digest_mismatch"
  | "release_rewritten"
  | "generated_mismatch";

export type LockVerifyResult =
  | { readonly ok: true; readonly lock: SkillLock; readonly releaseCount: number }
  | { readonly ok: false; readonly code: LockVerifyErrorCode; readonly message: string };

export interface LockSkillsRepoOptions {
  readonly repoRoot: string;
  readonly baseCommit?: string;
  readonly defaultLicense?: string;
  readonly defaultToolPolicy?: readonly string[];
  readonly writeFiles?: boolean;
}

export interface LockSkillsRepoResult {
  readonly lock: SkillLock;
  readonly lockJson: string;
  readonly generatedModuleSource: string;
  readonly lockPath: string;
  readonly generatedPath: string;
}

const DEFAULT_LOCK_REL = "skills/skills.lock.json";
const DEFAULT_GENERATED_REL = "app/packages/skill-bundle/src/generated/reviewed-releases.ts";

export function parseAndValidateSkillLock(rawJson: string): SkillLock {
  const parsed: unknown = JSON.parse(rawJson);
  return SkillLockSchema.parse(parsed);
}

function listNonSymlinkSubdirs(dirPath: string): string[] {
  const lst = lstatSync(dirPath);
  if (lst.isSymbolicLink() || !lst.isDirectory()) {
    throw new Error(`Expected non-symlink directory at ${dirPath}`);
  }
  return readdirSync(dirPath, { withFileTypes: true })
    .filter((entry) => {
      if (entry.isSymbolicLink()) {
        throw new Error(`Symlink forbidden inside skills tree: ${join(dirPath, entry.name)}`);
      }
      return entry.isDirectory();
    })
    .map((entry) => entry.name)
    .sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
}

export function generateReviewedReleasesModule(
  lock: SkillLock,
  bytesByReleaseKey: ReadonlyMap<string, Buffer>,
): string {
  const entries: EmbeddedReviewedRelease[] = [];
  for (const skill of lock.skills) {
    for (const release of skill.releases) {
      const key = `${skill.id}@${release.version}`;
      const rawBytes = bytesByReleaseKey.get(key);
      if (!rawBytes) {
        throw new Error(`Missing raw SKILL.md bytes for ${key}`);
      }
      entries.push({
        id: skill.id,
        tier: skill.tier,
        version: release.version,
        source: release.source,
        files: release.files,
        tree: release.tree,
        body: release.body,
        toolPolicy: release.toolPolicy,
        license: release.license,
        provenance: release.provenance,
        revoked: release.revoked,
        skillMdBase64: rawBytes.toString("base64"),
      });
    }
  }

  const formatEntries = entries
    .map((entry) =>
      [
        `  {`,
        `    id: ${JSON.stringify(entry.id)},`,
        `    tier: ${JSON.stringify(entry.tier)},`,
        `    version: ${JSON.stringify(entry.version)},`,
        `    source: {`,
        `      path: ${JSON.stringify(entry.source.path)},`,
        `      baseCommit: ${JSON.stringify(entry.source.baseCommit)},`,
        `    },`,
        `    files: [`,
        ...entry.files.map((file) =>
          [
            `      {`,
            `        relPath: ${JSON.stringify(file.relPath)},`,
            `        sha256: ${JSON.stringify(file.sha256)},`,
            `        bytes: ${String(file.bytes)},`,
            `      },`,
          ].join("\n"),
        ),
        `    ],`,
        `    tree: {`,
        `      algo: ${JSON.stringify(entry.tree.algo)},`,
        `      sha256: ${JSON.stringify(entry.tree.sha256)},`,
        `    },`,
        `    body: {`,
        `      algo: ${JSON.stringify(entry.body.algo)},`,
        `      sha256: ${JSON.stringify(entry.body.sha256)},`,
        `      bytes: ${String(entry.body.bytes)},`,
        `    },`,
        `    toolPolicy: ${JSON.stringify(entry.toolPolicy).replaceAll('","', '", "')},`,
        `    license: ${JSON.stringify(entry.license)},`,
        `    provenance: {`,
        `      origin: ${JSON.stringify(entry.provenance.origin)},`,
        `      upstream: ${JSON.stringify(entry.provenance.upstream)},`,
        `    },`,
        `    revoked: ${String(entry.revoked)},`,
        `    skillMdBase64:`,
        `      ${JSON.stringify(entry.skillMdBase64)},`,
        `  },`,
      ].join("\n"),
    )
    .join("\n");

  return [
    `import type {`,
    `  SkillLockBody,`,
    `  SkillLockFileEntry,`,
    `  SkillLockProvenance,`,
    `  SkillLockSource,`,
    `  SkillLockTree,`,
    `} from "@codeden/contracts";`,
    ``,
    `export interface EmbeddedReviewedRelease {`,
    `  readonly id: string;`,
    `  readonly tier: "desk";`,
    `  readonly version: string;`,
    `  readonly source: SkillLockSource;`,
    `  readonly files: readonly SkillLockFileEntry[];`,
    `  readonly tree: SkillLockTree;`,
    `  readonly body: SkillLockBody;`,
    `  readonly toolPolicy: readonly string[];`,
    `  readonly license: string;`,
    `  readonly provenance: SkillLockProvenance;`,
    `  readonly revoked: boolean;`,
    `  readonly skillMdBase64: string;`,
    `}`,
    ``,
    `export const REVIEWED_RELEASES: readonly EmbeddedReviewedRelease[] = [`,
    formatEntries,
    `];`,
    ``,
  ].join("\n");
}

function resolveDefaultToolPolicy(skillId: string, override?: readonly string[]): string[] {
  if (override) return [...override];
  if (skillId === "qa-summary") return ["get_qa_request"];
  return [];
}

export function lockSkillsRepo(options: LockSkillsRepoOptions): LockSkillsRepoResult {
  const repoRoot = resolve(options.repoRoot);
  const lockPath = join(repoRoot, DEFAULT_LOCK_REL);
  const generatedPath = join(repoRoot, DEFAULT_GENERATED_REL);
  const deskRoot = join(repoRoot, "skills", "desk");

  const existingByKey = new Map<string, SkillLockRelease>();
  if (existsSync(lockPath)) {
    const existingLock = parseAndValidateSkillLock(readFileSync(lockPath, "utf8"));
    for (const skill of existingLock.skills) {
      for (const rel of skill.releases) {
        existingByKey.set(`${skill.id}@${rel.version}`, rel);
      }
    }
  }

  const skillIds = existsSync(deskRoot) ? listNonSymlinkSubdirs(deskRoot) : [];
  const bytesByReleaseKey = new Map<string, Buffer>();
  const skills: SkillLockSkill[] = [];

  for (const id of skillIds) {
    const versions = listNonSymlinkSubdirs(join(deskRoot, id));
    const releases: SkillLockRelease[] = [];

    for (const version of versions) {
      const sourceRelPath = `skills/desk/${id}/${version}`;
      const readRes = readSingleSkillMdNoFollow(repoRoot, sourceRelPath);
      if (!readRes.ok) {
        throw new Error(
          `Failed reading ${sourceRelPath}/SKILL.md: ${readRes.code} (${readRes.detail})`,
        );
      }

      const doc = validateDeskSkillDocument(readRes.bytes, id, version);
      const fileEntry = {
        relPath: "SKILL.md",
        sha256: readRes.sha256,
        bytes: readRes.bytes.byteLength,
      };
      const treeSha256 = computeSkillTreeSha256([
        {
          relPath: "SKILL.md",
          role: classifySkillFileRole("SKILL.md"),
          sha256: fileEntry.sha256,
          bytes: fileEntry.bytes,
        },
      ]);

      const key = `${id}@${version}`;
      const existing = existingByKey.get(key);
      const baseCommit = options.baseCommit ?? existing?.source.baseCommit;
      if (!baseCommit) {
        throw new Error(`Missing --base-commit for new release ${key}`);
      }

      const release: SkillLockRelease = {
        version,
        source: {
          path: sourceRelPath,
          baseCommit,
        },
        files: [fileEntry],
        tree: {
          algo: "desk-tree-v1",
          sha256: treeSha256,
        },
        body: doc.body,
        toolPolicy: existing
          ? [...existing.toolPolicy]
          : resolveDefaultToolPolicy(id, options.defaultToolPolicy),
        license: options.defaultLicense ?? existing?.license ?? doc.metadata.license,
        provenance: existing?.provenance ?? {
          origin: "agentflow-desk",
          upstream: null,
        },
        revoked: existing?.revoked ?? false,
      };

      bytesByReleaseKey.set(key, readRes.bytes);
      releases.push(release);
    }

    if (releases.length > 0) {
      skills.push({
        id,
        tier: "desk",
        releases,
      });
    }
  }

  const lock = SkillLockSchema.parse({
    schema: 1,
    skills,
  });
  const lockJson = `${JSON.stringify(lock, null, 2)}\n`;
  const generatedModuleSource = generateReviewedReleasesModule(lock, bytesByReleaseKey);

  if (options.writeFiles !== false) {
    mkdirSync(dirname(lockPath), { recursive: true });
    writeFileSync(lockPath, lockJson, "utf8");
    mkdirSync(dirname(generatedPath), { recursive: true });
    writeFileSync(generatedPath, generatedModuleSource, "utf8");
  }

  return {
    lock,
    lockJson,
    generatedModuleSource,
    lockPath,
    generatedPath,
  };
}

function indexLockReleases(lock: SkillLock): Map<string, SkillLockRelease> {
  const map = new Map<string, SkillLockRelease>();
  for (const skill of lock.skills) {
    for (const release of skill.releases) {
      map.set(`${skill.id}@${release.version}`, release);
    }
  }
  return map;
}

function releaseIdentitySnapshot(release: SkillLockRelease): string {
  return canonicalJson({
    sourcePath: release.source.path,
    files: release.files,
    tree: release.tree,
    body: release.body,
    toolPolicy: release.toolPolicy,
  });
}

export interface VerifyLockOptions {
  readonly repoRoot: string;
  readonly lockPath?: string;
  readonly baseLockPath?: string;
  readonly checkGenerated?: boolean;
}

export function verifyLock(options: VerifyLockOptions): LockVerifyResult {
  const repoRoot = resolve(options.repoRoot);
  const lockPath = resolve(options.lockPath ?? join(repoRoot, DEFAULT_LOCK_REL));

  if (!existsSync(lockPath)) {
    return { ok: false, code: "lock_missing", message: `Lockfile not found at ${lockPath}` };
  }

  let lock: SkillLock;
  try {
    lock = parseAndValidateSkillLock(readFileSync(lockPath, "utf8"));
  } catch (err) {
    return {
      ok: false,
      code: "lock_invalid",
      message: err instanceof Error ? err.message : String(err),
    };
  }

  let releaseCount = 0;
  const bytesByReleaseKey = new Map<string, Buffer>();

  for (const skill of lock.skills) {
    for (const release of skill.releases) {
      releaseCount += 1;
      const key = `${skill.id}@${release.version}`;
      const expectedPath = `skills/desk/${skill.id}/${release.version}`;
      if (release.source.path !== expectedPath) {
        return {
          ok: false,
          code: "lock_invalid",
          message: `${key}: source.path '${release.source.path}' must equal '${expectedPath}'`,
        };
      }

      const readRes = readSingleSkillMdNoFollow(repoRoot, release.source.path);
      if (!readRes.ok) {
        return {
          ok: false,
          code: "source_read_failed",
          message: `${key}: ${readRes.code} (${readRes.detail})`,
        };
      }

      if (release.files.length !== 1 || release.files[0]?.relPath !== "SKILL.md") {
        return {
          ok: false,
          code: "lock_invalid",
          message: `${key}: desk tier must lock exactly one file ('SKILL.md')`,
        };
      }
      const lockedFile = release.files[0];
      if (readRes.sha256 !== lockedFile.sha256 || readRes.bytes.byteLength !== lockedFile.bytes) {
        return {
          ok: false,
          code: "digest_mismatch",
          message: `${key}: SKILL.md digest mismatch against lockfile`,
        };
      }

      const computedTreeSha = computeSkillTreeSha256([
        {
          relPath: "SKILL.md",
          role: classifySkillFileRole("SKILL.md"),
          sha256: readRes.sha256,
          bytes: readRes.bytes.byteLength,
        },
      ]);
      if (release.tree.sha256 !== computedTreeSha) {
        return {
          ok: false,
          code: "digest_mismatch",
          message: `${key}: desk-tree-v1 digest mismatch`,
        };
      }

      let docBody: SkillLockRelease["body"];
      try {
        const doc = validateDeskSkillDocument(readRes.bytes, skill.id, release.version);
        docBody = doc.body;
      } catch (err) {
        return {
          ok: false,
          code: "document_invalid",
          message: `${key}: ${err instanceof Error ? err.message : String(err)}`,
        };
      }

      if (
        docBody.sha256 !== release.body.sha256 ||
        docBody.bytes !== release.body.bytes ||
        docBody.algo !== release.body.algo
      ) {
        return {
          ok: false,
          code: "digest_mismatch",
          message: `${key}: desk-body-v1 digest mismatch`,
        };
      }

      bytesByReleaseKey.set(key, readRes.bytes);
    }
  }

  if (options.baseLockPath) {
    const baseLockPath = resolve(options.baseLockPath);
    let baseLock: SkillLock;
    try {
      baseLock = parseAndValidateSkillLock(readFileSync(baseLockPath, "utf8"));
    } catch (err) {
      return {
        ok: false,
        code: "base_lock_invalid",
        message: err instanceof Error ? err.message : String(err),
      };
    }

    const currentReleases = indexLockReleases(lock);
    const baseReleases = indexLockReleases(baseLock);
    for (const [key, baseRel] of baseReleases.entries()) {
      const currentRel = currentReleases.get(key);
      if (!currentRel) {
        return {
          ok: false,
          code: "release_rewritten",
          message: `release_rewritten: existing release ${key} removed from lock`,
        };
      }
      if (releaseIdentitySnapshot(currentRel) !== releaseIdentitySnapshot(baseRel)) {
        return {
          ok: false,
          code: "release_rewritten",
          message: `release_rewritten: ${key} changed immutable fields (files, tree, body, toolPolicy, or source.path)`,
        };
      }
    }
  }

  if (options.checkGenerated) {
    const embeddedCheck = verifyEmbeddedReleases(REVIEWED_RELEASES);
    if (!embeddedCheck.ok) {
      return {
        ok: false,
        code: "generated_mismatch",
        message: embeddedCheck.reason,
      };
    }
    const expectedGenerated = generateReviewedReleasesModule(lock, bytesByReleaseKey);
    const generatedPath = join(repoRoot, DEFAULT_GENERATED_REL);
    const actualGenerated = existsSync(generatedPath) ? readFileSync(generatedPath, "utf8") : "";
    if (actualGenerated !== expectedGenerated) {
      return {
        ok: false,
        code: "generated_mismatch",
        message: "src/generated/reviewed-releases.ts is out of sync with skills.lock.json",
      };
    }
  }

  return { ok: true, lock, releaseCount };
}
