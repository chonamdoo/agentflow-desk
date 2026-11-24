import { join, resolve } from "node:path";
import {
  type BotWorktreeRecord,
  type ConflictPreviewResult,
  type DirtyInspectionResult,
  GitCommitShaSchema,
  type RetiredWorktreeSlug,
  SafeIdentifierSchema,
  WorktreeSlugSchema,
} from "../../../../../packages/contracts/src/p45-worktrees";
import { type WorktreeStore, WorktreeStoreError } from "./worktree-store";

export interface InspectionWorktreeRunnerPort {
  createLockedCheckout(params: {
    deskHome: string;
    botId: string;
    repoIdSlug: string;
    slug: string;
    sourceRepoDir: string;
    commitSha: string;
    lockReason: string;
  }): Promise<{ mirrorRepoPath: string; checkoutPath: string }>;
  removeLockedCheckout(params: {
    deskHome: string;
    botId: string;
    mirrorRepoPath: string;
    checkoutPath: string;
    expectedBaseCommitSha: string;
  }): Promise<{ removed: boolean; inspection: DirtyInspectionResult }>;
  previewMergeConflicts(params: {
    mirrorRepoPath: string;
    baseCommitSha: string;
    headCommitSha: string;
  }): Promise<ConflictPreviewResult>;
}

export class BotWorktreeManagerError extends Error {
  readonly code:
    | "E_CODING_COMMON_FORBIDDEN"
    | "E_DIRTY_WORKTREE_REMOVAL_BLOCKED"
    | "E_WORKTREE_NOT_FOUND"
    | "E_SLUG_RETIRED";

  constructor(
    code:
      | "E_CODING_COMMON_FORBIDDEN"
      | "E_DIRTY_WORKTREE_REMOVAL_BLOCKED"
      | "E_WORKTREE_NOT_FOUND"
      | "E_SLUG_RETIRED",
    message: string,
  ) {
    super(message);
    this.name = "BotWorktreeManagerError";
    this.code = code;
  }
}

export interface BotWorktreeManagerOptions {
  deskHome: string;
  store: WorktreeStore;
  runner: InspectionWorktreeRunnerPort;
}

export interface CreateInspectionWorktreeInput {
  botId: string;
  runId: string;
  repoId: string;
  slug: string;
  sourceRepoDir: string;
  commitSha: string;
  lockReason: string;
}

export interface RetireInspectionWorktreeResult {
  retired: boolean;
  tombstone?: RetiredWorktreeSlug;
  inspection: DirtyInspectionResult;
}

function isSameOrInside(parent: string, child: string): boolean {
  const p = resolve(parent).replace(/\\/g, "/").replace(/\/+$/, "");
  const c = resolve(child).replace(/\\/g, "/").replace(/\/+$/, "");
  return c === p || c.startsWith(`${p}/`);
}

export class BotWorktreeManager {
  private readonly deskHome: string;
  private readonly store: WorktreeStore;
  private readonly runner: InspectionWorktreeRunnerPort;

  constructor(options: BotWorktreeManagerOptions) {
    this.deskHome = resolve(options.deskHome);
    this.store = options.store;
    this.runner = options.runner;
  }

  private expectedCheckoutPath(botId: string, slug: string): string {
    return join(this.deskHome, "bots", botId, "inspection-checkouts", slug);
  }

  private expectedMirrorPath(botId: string, repoId: string): string {
    return join(this.deskHome, "bots", botId, "inspection-repos", `${repoId}.git`);
  }

  async createInspectionWorktree(input: CreateInspectionWorktreeInput): Promise<BotWorktreeRecord> {
    const botId = SafeIdentifierSchema.parse(input.botId);
    const runId = SafeIdentifierSchema.parse(input.runId);
    const repoId = SafeIdentifierSchema.parse(input.repoId);
    const slug = WorktreeSlugSchema.parse(input.slug);
    const commitSha = GitCommitShaSchema.parse(input.commitSha);

    const plannedCheckoutPath = this.expectedCheckoutPath(botId, slug);
    const plannedMirrorPath = this.expectedMirrorPath(botId, repoId);

    if (
      isSameOrInside(input.sourceRepoDir, plannedCheckoutPath) ||
      isSameOrInside(input.sourceRepoDir, plannedMirrorPath)
    ) {
      throw new BotWorktreeManagerError(
        "E_CODING_COMMON_FORBIDDEN",
        "Desk inspection paths must never overlap the source coding repository",
      );
    }

    if (this.store.isSlugOrPathRetired(slug, plannedCheckoutPath)) {
      throw new BotWorktreeManagerError(
        "E_SLUG_RETIRED",
        `Slug "${slug}" or path "${plannedCheckoutPath}" is permanently retired`,
      );
    }

    const allocated = this.store.allocateWorktree({
      botId,
      runId,
      repoId,
      slug,
      canonicalPath: plannedCheckoutPath,
      mirrorRepoPath: plannedMirrorPath,
      commitSha,
      lockReason: input.lockReason,
    });

    try {
      const created = await this.runner.createLockedCheckout({
        deskHome: this.deskHome,
        botId,
        repoIdSlug: repoId,
        slug,
        sourceRepoDir: input.sourceRepoDir,
        commitSha,
        lockReason: input.lockReason,
      });
      if (
        isSameOrInside(input.sourceRepoDir, created.checkoutPath) ||
        isSameOrInside(input.sourceRepoDir, created.mirrorRepoPath)
      ) {
        throw new BotWorktreeManagerError(
          "E_CODING_COMMON_FORBIDDEN",
          "Runner returned checkout or mirror path inside source coding repository",
        );
      }
      return this.store.transitionWorktreeStatus(allocated.worktreeId, ["PREPARING"], "ACTIVE");
    } catch (err) {
      if (this.store.getWorktree(allocated.worktreeId)?.status === "PREPARING") {
        this.store.transitionWorktreeStatus(allocated.worktreeId, ["PREPARING"], "FAILED");
      }
      throw err;
    }
  }

  async previewConflicts(
    worktreeId: string,
    baseCommitSha: string,
    headCommitSha: string,
  ): Promise<ConflictPreviewResult> {
    const record = this.store.getWorktree(worktreeId);
    if (!record) {
      throw new BotWorktreeManagerError(
        "E_WORKTREE_NOT_FOUND",
        `Worktree "${worktreeId}" not found`,
      );
    }
    return this.runner.previewMergeConflicts({
      mirrorRepoPath: record.mirrorRepoPath,
      baseCommitSha: GitCommitShaSchema.parse(baseCommitSha),
      headCommitSha: GitCommitShaSchema.parse(headCommitSha),
    });
  }

  async retireInspectionWorktree(
    worktreeId: string,
    retiredReason: string,
  ): Promise<RetireInspectionWorktreeResult> {
    const record = this.store.getWorktree(worktreeId);
    if (!record) {
      throw new BotWorktreeManagerError(
        "E_WORKTREE_NOT_FOUND",
        `Worktree "${worktreeId}" not found`,
      );
    }
    if (record.status === "RELEASED") {
      throw new WorktreeStoreError(
        "E_RETIRED_SLUG_OR_PATH_REUSE",
        `Worktree "${worktreeId}" is already retired`,
      );
    }

    this.store.transitionWorktreeStatus(
      worktreeId,
      ["ACTIVE", "RESTORE_QUARANTINE", "FAILED"],
      "RELEASING",
    );

    let outcome: { removed: boolean; inspection: DirtyInspectionResult };
    try {
      outcome = await this.runner.removeLockedCheckout({
        deskHome: this.deskHome,
        botId: record.botId,
        mirrorRepoPath: record.mirrorRepoPath,
        checkoutPath: record.canonicalPath,
        expectedBaseCommitSha: record.commitSha,
      });
    } catch (err) {
      this.store.transitionWorktreeStatus(worktreeId, ["RELEASING"], "RESTORE_QUARANTINE");
      throw err;
    }

    if (!outcome.removed || !outcome.inspection.safeToRemove) {
      this.store.transitionWorktreeStatus(worktreeId, ["RELEASING"], "RESTORE_QUARANTINE");
      return {
        retired: false,
        inspection: outcome.inspection,
      };
    }

    const tombstone = this.store.retireWorktree(worktreeId, retiredReason);
    return {
      retired: true,
      tombstone,
      inspection: outcome.inspection,
    };
  }
}
