import { readFileSync } from "node:fs";
import {
  type EmbeddedReviewedRelease,
  getReviewedRelease,
  REVIEWED_RELEASES,
  sha256Hex,
  verifyEmbeddedReleases,
} from "@codeden/skill-bundle";
import type { Skill, SkillFrontmatter } from "@modelcontextprotocol/server/ext/skills";
import { parseRawSkillFrontmatter } from "./frontmatter";

export interface PublishConfig {
  readonly schema: 1;
  readonly releases: readonly string[];
}

export interface PublishedSkillEntry {
  readonly id: string;
  readonly version: string;
  readonly skillMdUri: string;
  readonly rawBytes: Buffer;
  readonly sha256Hex: string;
  readonly digest: string;
  readonly size: number;
  readonly frontmatter: SkillFrontmatter;
  readonly wireSkill: Skill;
  readonly wireResource: {
    readonly uri: string;
    readonly name: string;
    readonly description: string;
    readonly mimeType: "text/markdown";
    readonly size: number;
  };
}

export interface AllowlistRegistry {
  readonly entries: readonly PublishedSkillEntry[];
  readonly byUri: ReadonlyMap<string, PublishedSkillEntry>;
}

export interface BuildAllowlistOptions {
  readonly onlyId?: string;
  readonly publishConfig?: unknown;
  readonly embeddedReleases?: readonly EmbeddedReviewedRelease[];
}

export class AllowlistStartupError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "AllowlistStartupError";
  }
}

const RELEASE_SPEC_RE =
  /^([a-z0-9][a-z0-9-]{0,63})@(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?)$/;

export function loadDefaultPublishConfig(): unknown {
  const raw = readFileSync(new URL("../../publish.config.json", import.meta.url), "utf8");
  return JSON.parse(raw) as unknown;
}

function parsePublishConfig(raw: unknown): PublishConfig {
  if (raw === null || typeof raw !== "object" || Array.isArray(raw)) {
    throw new AllowlistStartupError("publish.config.json must be a JSON object");
  }
  const record = raw as Record<string, unknown>;
  for (const key of Object.keys(record)) {
    if (key !== "schema" && key !== "releases") {
      throw new AllowlistStartupError(`Unexpected key '${key}' in publish.config.json`);
    }
  }
  if (record.schema !== 1) {
    throw new AllowlistStartupError("publish.config.json schema must equal 1");
  }
  if (!Array.isArray(record.releases) || record.releases.length === 0) {
    throw new AllowlistStartupError("publish.config.json releases must be a non-empty array");
  }
  const releases: string[] = [];
  const seenIds = new Set<string>();
  for (const item of record.releases) {
    if (typeof item !== "string") {
      throw new AllowlistStartupError("publish.config.json releases must contain strings");
    }
    const match = RELEASE_SPEC_RE.exec(item);
    if (!match?.[1] || !match[2]) {
      throw new AllowlistStartupError(`Invalid release specifier '${item}' in publish.config.json`);
    }
    if (seenIds.has(match[1])) {
      throw new AllowlistStartupError(`Duplicate skill id '${match[1]}' in publish.config.json`);
    }
    seenIds.add(match[1]);
    releases.push(item);
  }
  return { schema: 1, releases };
}

function resolveEmbeddedRelease(
  id: string,
  version: string,
  embeddedReleases: readonly EmbeddedReviewedRelease[] | undefined,
): EmbeddedReviewedRelease | null {
  if (embeddedReleases === undefined) {
    return getReviewedRelease(id, version, { includeRevoked: false });
  }
  const match = embeddedReleases.find((entry) => entry.id === id && entry.version === version);
  if (!match || match.revoked) return null;
  return match;
}

export function buildAllowlist(options: BuildAllowlistOptions = {}): AllowlistRegistry {
  const verifyResult = verifyEmbeddedReleases(options.embeddedReleases ?? REVIEWED_RELEASES);
  if (!verifyResult.ok) {
    throw new AllowlistStartupError(
      `Embedded reviewed releases failed startup verification: ${verifyResult.reason}`,
    );
  }

  const config = parsePublishConfig(options.publishConfig ?? loadDefaultPublishConfig());
  const requestedSpecs = config.releases.map((spec) => {
    const match = RELEASE_SPEC_RE.exec(spec);
    if (!match?.[1] || !match[2]) {
      throw new AllowlistStartupError(`Invalid release specifier '${spec}'`);
    }
    return { spec, id: match[1], version: match[2] };
  });

  const filteredSpecs =
    options.onlyId === undefined
      ? requestedSpecs
      : requestedSpecs.filter((item) => item.id === options.onlyId);

  if (options.onlyId !== undefined && filteredSpecs.length === 0) {
    throw new AllowlistStartupError(
      `--only skill id '${options.onlyId}' is not in publish.config.json`,
    );
  }

  const entries: PublishedSkillEntry[] = [];
  const byUri = new Map<string, PublishedSkillEntry>();

  for (const item of filteredSpecs) {
    const release = resolveEmbeddedRelease(item.id, item.version, options.embeddedReleases);
    if (!release) {
      throw new AllowlistStartupError(
        `Release '${item.spec}' is missing or revoked in embedded reviewed releases`,
      );
    }
    if (release.files.length !== 1 || release.files[0]?.relPath !== "SKILL.md") {
      throw new AllowlistStartupError(`Release '${item.spec}' must contain exactly SKILL.md`);
    }
    const rawBytes = Buffer.from(release.skillMdBase64, "base64");
    const actualSha = sha256Hex(rawBytes);
    const expectedFile = release.files[0];
    if (actualSha !== expectedFile.sha256 || rawBytes.byteLength !== expectedFile.bytes) {
      throw new AllowlistStartupError(
        `Embedded digest mismatch for published release '${item.spec}'`,
      );
    }

    const frontmatter = parseRawSkillFrontmatter(rawBytes);
    if (frontmatter.name !== release.id) {
      throw new AllowlistStartupError(
        `Frontmatter name '${frontmatter.name}' does not match release id '${release.id}'`,
      );
    }

    const skillMdUri = `skill://${release.id}/SKILL.md`;
    const digest = `sha256:${actualSha}`;
    const size = rawBytes.byteLength;
    const entry: PublishedSkillEntry = {
      id: release.id,
      version: release.version,
      skillMdUri,
      rawBytes,
      sha256Hex: actualSha,
      digest,
      size,
      frontmatter,
      wireSkill: {
        uri: skillMdUri,
        frontmatter,
        resources: [
          {
            uri: skillMdUri,
            digest,
            size,
          },
        ],
      },
      wireResource: {
        uri: skillMdUri,
        name: frontmatter.name,
        description: frontmatter.description,
        mimeType: "text/markdown",
        size,
      },
    };

    entries.push(entry);
    byUri.set(skillMdUri, entry);
  }

  if (entries.length === 0) {
    throw new AllowlistStartupError("Published skill allowlist resolved to 0 releases");
  }

  entries.sort((a, b) => (a.skillMdUri < b.skillMdUri ? -1 : a.skillMdUri > b.skillMdUri ? 1 : 0));

  return {
    entries,
    byUri,
  };
}
