import { existsSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import {
  type DirtyInspectionResult,
  GitCommitShaSchema,
  SafeIdentifierSchema,
  WorktreeSlugSchema,
} from "../../../../../packages/contracts/src/p45-worktrees";
import {
  assertInsideDeskPrivateRoot,
  assertNotCodingCommonRepo,
  deskInspectionCheckoutsRoot,
  deskInspectionReposRoot,
  InspectionGitError,
  inspectDirtyState,
  runInspectionGitCommand,
} from "./inspection-git";

export interface CreateLockedCheckoutInput {
  deskHome: string;
  botId: string;
  repoIdSlug: string;
  slug: string;
  sourceRepoDir: string;
  commitSha: string;
  lockReason: string;
  forbiddenCodingRepoRoots?: readonly string[];
}

export interface LockedCheckoutHandle {
  mirrorRepoPath: string;
  checkoutPath: string;
  commitSha: string;
  lockReason: string;
}

export interface RemoveLockedCheckoutInput {
  deskHome: string;
  botId: string;
  mirrorRepoPath: string;
  checkoutPath: string;
  expectedBaseCommitSha: string;
  forbiddenCodingRepoRoots?: readonly string[];
  dirtyOptions?: Omit<
    Parameters<typeof inspectDirtyState>[1],
    "mirrorRepoPath" | "expectedBaseCommitSha"
  >;
}

export interface RemoveLockedCheckoutOutcome {
  removed: boolean;
  inspection: DirtyInspectionResult;
}

export async function ensureDeskPrivateMirror(params: {
  deskHome: string;
  botId: string;
  repoIdSlug: string;
  forbiddenCodingRepoRoots?: readonly string[];
}): Promise<string> {
  const safeBotId = SafeIdentifierSchema.parse(params.botId);
  const safeRepoSlug = SafeIdentifierSchema.parse(params.repoIdSlug);
  const reposRoot = deskInspectionReposRoot(params.deskHome, safeBotId);
  mkdirSync(reposRoot, { recursive: true });
  const mirrorRepoPath = join(reposRoot, `${safeRepoSlug}.git`);
  const canonicalMirror = assertInsideDeskPrivateRoot(
    params.deskHome,
    safeBotId,
    "repos",
    mirrorRepoPath,
  );
  assertNotCodingCommonRepo(canonicalMirror, params.forbiddenCodingRepoRoots);
  if (!existsSync(join(canonicalMirror, "HEAD"))) {
    await runInspectionGitCommand(
      canonicalMirror,
      { kind: "init_bare_mirror" },
      {
        deskHome: params.deskHome,
        botId: safeBotId,
        forbiddenCodingRepoRoots: params.forbiddenCodingRepoRoots,
      },
    );
  }
  return canonicalMirror;
}

export async function createLockedInspectionCheckout(
  input: CreateLockedCheckoutInput,
): Promise<LockedCheckoutHandle> {
  const safeBotId = SafeIdentifierSchema.parse(input.botId);
  const safeSlug = WorktreeSlugSchema.parse(input.slug);
  const safeCommit = GitCommitShaSchema.parse(input.commitSha);
  const forbiddenRoots = [input.sourceRepoDir, ...(input.forbiddenCodingRepoRoots ?? [])];

  const mirrorRepoPath = await ensureDeskPrivateMirror({
    deskHome: input.deskHome,
    botId: safeBotId,
    repoIdSlug: input.repoIdSlug,
    forbiddenCodingRepoRoots: forbiddenRoots,
  });

  await runInspectionGitCommand(
    mirrorRepoPath,
    {
      kind: "transfer_pinned_commit",
      sourceRepoDir: input.sourceRepoDir,
      commitSha: safeCommit,
    },
    {
      deskHome: input.deskHome,
      botId: safeBotId,
      forbiddenCodingRepoRoots: forbiddenRoots,
    },
  );

  const checkoutsRoot = deskInspectionCheckoutsRoot(input.deskHome, safeBotId);
  mkdirSync(checkoutsRoot, { recursive: true });
  const checkoutPath = assertInsideDeskPrivateRoot(
    input.deskHome,
    safeBotId,
    "checkouts",
    join(checkoutsRoot, safeSlug),
  );
  assertNotCodingCommonRepo(checkoutPath, forbiddenRoots);

  if (existsSync(checkoutPath)) {
    throw new InspectionGitError(
      "E_INVALID_COMMAND",
      `Inspection checkout path "${checkoutPath}" already exists; refusing overwrite`,
    );
  }

  await runInspectionGitCommand(
    mirrorRepoPath,
    {
      kind: "worktree_add_locked_detached",
      worktreePath: checkoutPath,
      commitSha: safeCommit,
      lockReason: input.lockReason,
    },
    {
      deskHome: input.deskHome,
      botId: safeBotId,
      forbiddenCodingRepoRoots: forbiddenRoots,
    },
  );

  return {
    mirrorRepoPath,
    checkoutPath,
    commitSha: safeCommit,
    lockReason: input.lockReason,
  };
}

export async function removeLockedInspectionCheckout(
  input: RemoveLockedCheckoutInput,
): Promise<RemoveLockedCheckoutOutcome> {
  const safeBotId = SafeIdentifierSchema.parse(input.botId);
  const safeMirror = assertInsideDeskPrivateRoot(
    input.deskHome,
    safeBotId,
    "repos",
    input.mirrorRepoPath,
  );
  const safeCheckout = assertInsideDeskPrivateRoot(
    input.deskHome,
    safeBotId,
    "checkouts",
    input.checkoutPath,
  );
  assertNotCodingCommonRepo(safeMirror, input.forbiddenCodingRepoRoots);
  assertNotCodingCommonRepo(safeCheckout, input.forbiddenCodingRepoRoots);

  const inspection = await inspectDirtyState(safeCheckout, {
    ...input.dirtyOptions,
    mirrorRepoPath: safeMirror,
    expectedBaseCommitSha: GitCommitShaSchema.parse(input.expectedBaseCommitSha),
  });
  if (!inspection.safeToRemove) {
    return { removed: false, inspection };
  }

  await runInspectionGitCommand(
    safeMirror,
    {
      kind: "worktree_unlock_remove",
      worktreePath: safeCheckout,
    },
    {
      deskHome: input.deskHome,
      botId: safeBotId,
      forbiddenCodingRepoRoots: input.forbiddenCodingRepoRoots,
    },
  );

  await runInspectionGitCommand(
    safeMirror,
    { kind: "worktree_prune_expire_now" },
    {
      deskHome: input.deskHome,
      botId: safeBotId,
      forbiddenCodingRepoRoots: input.forbiddenCodingRepoRoots,
    },
  );

  return { removed: true, inspection };
}
