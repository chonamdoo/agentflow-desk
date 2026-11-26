import { resolve } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import { P45_SKILL_LIMITS, type ScenarioSkillPin } from "@codeden/contracts/bots";
import { verifySkillManifest } from "@codeden/providers";
import {
  BUILTIN_SKILL_EXPECTED_TREES,
  BUILTIN_SKILL_GIT_COMMIT,
  type BuiltinSkillId,
  loadPinnedBuiltinSkill,
  resolveBuiltinSkillsRoot,
} from "./builtin-template-catalog";
import { SkillCatalogStore } from "./skill-catalog-store";
import {
  computeSkillTreeSha256,
  readSkillFileNoFollow,
  scanSkillTreeOnDisk,
} from "./skill-tree-verify";

export type BuiltinSkillAutoPinErrorCode =
  | "E_BUILTIN_SKILL_TREE_SHA_MISMATCH"
  | "E_BUILTIN_SKILL_COMMIT_MISMATCH"
  | "E_BUILTIN_SKILL_SCRIPTS_NOT_INERT"
  | "E_BUILTIN_SKILL_MANIFEST_MISMATCH"
  | "E_BUILTIN_SKILL_DISK_VERIFY_FAILED";

export class BuiltinSkillAutoPinError extends Error {
  readonly code: BuiltinSkillAutoPinErrorCode;

  constructor(code: BuiltinSkillAutoPinErrorCode, message: string) {
    super(message);
    this.name = "BuiltinSkillAutoPinError";
    this.code = code;
  }
}

export interface AutoPinBuiltinPackSkillsInput {
  readonly db: DatabaseSync;
  readonly botId: string;
  readonly skills: readonly ScenarioSkillPin[];
  readonly nowMs: number;
  readonly builtinSkillsRoot?: string;
}

export interface AutoPinBuiltinPackSkillsResult {
  readonly pinnedSkillIds: readonly BuiltinSkillId[];
  readonly skippedNonBuiltinSkillIds: readonly string[];
}

function isBuiltinSkillId(skillId: string): skillId is BuiltinSkillId {
  return Object.hasOwn(BUILTIN_SKILL_EXPECTED_TREES, skillId);
}

function verifyBuiltinSkillPinInput(skillId: BuiltinSkillId, skill: ScenarioSkillPin): void {
  const expected = BUILTIN_SKILL_EXPECTED_TREES[skillId];
  if (skill.scriptsInert !== true) {
    throw new BuiltinSkillAutoPinError(
      "E_BUILTIN_SKILL_SCRIPTS_NOT_INERT",
      `Builtin skill '${skillId}' must declare scriptsInert: true`,
    );
  }
  if (!skill.treeSha256 || skill.treeSha256 !== expected.treeSha256) {
    throw new BuiltinSkillAutoPinError(
      "E_BUILTIN_SKILL_TREE_SHA_MISMATCH",
      `Builtin skill '${skillId}' treeSha256 mismatch: expected ${expected.treeSha256}, got ${skill.treeSha256 ?? "null"}`,
    );
  }
  if (skill.gitCommit !== BUILTIN_SKILL_GIT_COMMIT) {
    throw new BuiltinSkillAutoPinError(
      "E_BUILTIN_SKILL_COMMIT_MISMATCH",
      `Builtin skill '${skillId}' gitCommit mismatch: expected ${BUILTIN_SKILL_GIT_COMMIT}, got ${skill.gitCommit}`,
    );
  }
  if (skill.files.length > 0) {
    if (skill.files.some((entry) => entry.role === "script" || entry.inert)) {
      throw new BuiltinSkillAutoPinError(
        "E_BUILTIN_SKILL_SCRIPTS_NOT_INERT",
        `Builtin skill '${skillId}' manifest must not include script or executable entries`,
      );
    }
    const manifestTreeSha = computeSkillTreeSha256(skill.files);
    if (manifestTreeSha !== expected.treeSha256) {
      throw new BuiltinSkillAutoPinError(
        "E_BUILTIN_SKILL_MANIFEST_MISMATCH",
        `Builtin skill '${skillId}' manifest tree digest mismatch`,
      );
    }
  }
}

export function autoPinBuiltinPackSkills(
  input: AutoPinBuiltinPackSkillsInput,
): AutoPinBuiltinPackSkillsResult {
  if (input.skills.length === 0) {
    return { pinnedSkillIds: [], skippedNonBuiltinSkillIds: [] };
  }

  const verifiedPins: ScenarioSkillPin[] = [];
  const skippedNonBuiltinSkillIds: string[] = [];
  const seenBuiltinIds = new Set<BuiltinSkillId>();
  const skillsRoot = input.builtinSkillsRoot ?? resolveBuiltinSkillsRoot();

  for (const skill of input.skills) {
    if (!isBuiltinSkillId(skill.skillId)) {
      skippedNonBuiltinSkillIds.push(skill.skillId);
      continue;
    }
    const skillId = skill.skillId;
    verifyBuiltinSkillPinInput(skillId, skill);
    if (seenBuiltinIds.has(skillId)) {
      continue;
    }
    seenBuiltinIds.add(skillId);

    let verifiedOnDisk: ScenarioSkillPin;
    try {
      verifiedOnDisk = loadPinnedBuiltinSkill(skillId, skillsRoot);
      verifySkillManifest(resolve(skillsRoot, skillId), {
        resources: verifiedOnDisk.files.map((entry) => ({
          uri: entry.relPath,
          digest: `sha256:${entry.sha256}`,
          size: entry.bytes,
        })),
      });
    } catch (err) {
      const detail = err instanceof Error ? err.message : String(err);
      throw new BuiltinSkillAutoPinError(
        "E_BUILTIN_SKILL_DISK_VERIFY_FAILED",
        `On-disk verification failed for builtin skill '${skillId}': ${detail}`,
      );
    }
    if (!verifiedOnDisk.treeSha256) {
      throw new BuiltinSkillAutoPinError(
        "E_BUILTIN_SKILL_DISK_VERIFY_FAILED",
        `On-disk builtin skill '${skillId}' is missing verified treeSha256`,
      );
    }
    verifiedPins.push(verifiedOnDisk);
  }

  if (verifiedPins.length === 0) {
    return { pinnedSkillIds: [], skippedNonBuiltinSkillIds };
  }

  const catalogStore = new SkillCatalogStore(input.db);
  const pinnedSkillIds: BuiltinSkillId[] = [];

  for (const pin of verifiedPins) {
    const skillId = pin.skillId as BuiltinSkillId;
    const treeSha256 = pin.treeSha256;
    if (!treeSha256) {
      throw new BuiltinSkillAutoPinError(
        "E_BUILTIN_SKILL_DISK_VERIFY_FAILED",
        `Verified builtin skill '${skillId}' has empty treeSha256`,
      );
    }
    const existing = catalogStore.getSkill(input.botId, skillId);
    if (existing && existing.treeSha256 === treeSha256 && existing.gitCommit === pin.gitCommit) {
      pinnedSkillIds.push(skillId);
      continue;
    }
    catalogStore.pinSkillMetadata({
      botId: input.botId,
      skillId,
      gitCommit: pin.gitCommit,
      treeSha256,
      name: pin.name,
      description: pin.description,
      triggers: pin.triggers,
      allowedTools: [],
      manifest: pin.files,
      instructionsBytes: pin.instructionsBytes,
      origin: "owner",
      pinnedAt: input.nowMs,
    });
    pinnedSkillIds.push(skillId);
  }

  return { pinnedSkillIds, skippedNonBuiltinSkillIds };
}

export function readVerifiedBuiltinSkillMd(input: {
  readonly skillId: string;
  readonly expectedTreeSha256: string;
  readonly expectedSkillMdSha256: string;
  readonly builtinSkillsRoot?: string;
}):
  | { readonly ok: true; readonly bytes: Buffer }
  | { readonly ok: false; readonly reason: "not_builtin" | "pin_mismatch" } {
  if (!isBuiltinSkillId(input.skillId)) {
    return { ok: false, reason: "not_builtin" };
  }
  const expected = BUILTIN_SKILL_EXPECTED_TREES[input.skillId];
  if (input.expectedTreeSha256 !== expected.treeSha256) {
    return { ok: false, reason: "pin_mismatch" };
  }
  const skillsRoot = input.builtinSkillsRoot ?? resolveBuiltinSkillsRoot();
  const skillDir = resolve(skillsRoot, input.skillId);
  const scan = scanSkillTreeOnDisk(skillDir);
  if (!scan.ok || scan.treeSha256 !== expected.treeSha256) {
    return { ok: false, reason: "pin_mismatch" };
  }
  if (scan.entries.some((entry) => entry.role === "script" || entry.inert)) {
    return { ok: false, reason: "pin_mismatch" };
  }
  try {
    verifySkillManifest(skillDir, {
      resources: scan.entries.map((entry) => ({
        uri: entry.relPath,
        digest: `sha256:${entry.sha256}`,
        size: entry.bytes,
      })),
    });
  } catch {
    return { ok: false, reason: "pin_mismatch" };
  }
  const readRes = readSkillFileNoFollow(
    skillDir,
    "SKILL.md",
    P45_SKILL_LIMITS.maxFrontmatterBytes + P45_SKILL_LIMITS.maxInstructionsBytes + 1024,
  );
  if (!readRes.ok || readRes.sha256 !== input.expectedSkillMdSha256) {
    return { ok: false, reason: "pin_mismatch" };
  }
  return { ok: true, bytes: readRes.bytes };
}
