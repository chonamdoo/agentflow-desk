import { type EmbeddedReviewedRelease, REVIEWED_RELEASES } from "./generated/reviewed-releases";
import { type ValidatedDeskSkillDocument, validateDeskSkillDocument } from "./skill-md";
import { classifySkillFileRole, computeSkillTreeSha256, sha256Hex } from "./tree";

export interface ReviewedRelease extends EmbeddedReviewedRelease {
  readonly rawBytes: Buffer;
  readonly document: ValidatedDeskSkillDocument;
}

export type VerifyEmbeddedReleasesResult =
  | { readonly ok: true; readonly count: number }
  | { readonly ok: false; readonly reason: string };

function hydrateEmbeddedRelease(entry: EmbeddedReviewedRelease): ReviewedRelease {
  const rawBytes = Buffer.from(entry.skillMdBase64, "base64");
  const document = validateDeskSkillDocument(rawBytes, entry.id, entry.version);
  return {
    ...entry,
    rawBytes,
    document,
  };
}

export function verifyEmbeddedReleases(
  releases: readonly EmbeddedReviewedRelease[] = REVIEWED_RELEASES,
): VerifyEmbeddedReleasesResult {
  const seen = new Set<string>();
  for (const entry of releases) {
    const releaseKey = `${entry.id}@${entry.version}`;
    if (seen.has(releaseKey)) {
      return { ok: false, reason: `duplicate_embedded_release:${releaseKey}` };
    }
    seen.add(releaseKey);

    if (entry.files.length !== 1 || entry.files[0]?.relPath !== "SKILL.md") {
      return { ok: false, reason: `invalid_embedded_files:${releaseKey}` };
    }
    const rawBytes = Buffer.from(entry.skillMdBase64, "base64");
    const actualSha = sha256Hex(rawBytes);
    const actualBytes = rawBytes.byteLength;
    const expectedFile = entry.files[0];
    if (actualSha !== expectedFile.sha256 || actualBytes !== expectedFile.bytes) {
      return { ok: false, reason: `embedded_file_digest_mismatch:${releaseKey}` };
    }

    const expectedTreeSha = computeSkillTreeSha256([
      {
        relPath: "SKILL.md",
        role: classifySkillFileRole("SKILL.md"),
        sha256: actualSha,
        bytes: actualBytes,
      },
    ]);
    if (entry.tree.algo !== "desk-tree-v1" || entry.tree.sha256 !== expectedTreeSha) {
      return { ok: false, reason: `embedded_tree_digest_mismatch:${releaseKey}` };
    }

    let doc: ValidatedDeskSkillDocument;
    try {
      doc = validateDeskSkillDocument(rawBytes, entry.id, entry.version);
    } catch (err) {
      return {
        ok: false,
        reason: `embedded_document_invalid:${releaseKey}:${err instanceof Error ? err.message : String(err)}`,
      };
    }

    if (
      doc.body.algo !== entry.body.algo ||
      doc.body.sha256 !== entry.body.sha256 ||
      doc.body.bytes !== entry.body.bytes
    ) {
      return { ok: false, reason: `embedded_body_digest_mismatch:${releaseKey}` };
    }
  }

  return { ok: true, count: releases.length };
}

export function listReviewedReleases(options?: {
  readonly includeRevoked?: boolean;
}): readonly ReviewedRelease[] {
  const check = verifyEmbeddedReleases();
  if (!check.ok) {
    throw new Error(`Embedded reviewed releases failed verification: ${check.reason}`);
  }
  const includeRevoked = options?.includeRevoked ?? false;
  return REVIEWED_RELEASES.filter((r) => includeRevoked || !r.revoked).map(hydrateEmbeddedRelease);
}

export function getReviewedRelease(
  id: string,
  version: string,
  options?: { readonly includeRevoked?: boolean },
): ReviewedRelease | null {
  const check = verifyEmbeddedReleases();
  if (!check.ok) {
    throw new Error(`Embedded reviewed releases failed verification: ${check.reason}`);
  }
  const entry = REVIEWED_RELEASES.find((r) => r.id === id && r.version === version);
  if (!entry) return null;
  if (!options?.includeRevoked && entry.revoked) return null;
  return hydrateEmbeddedRelease(entry);
}
