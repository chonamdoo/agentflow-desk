import { existsSync } from "node:fs";
import { join, resolve } from "node:path";
import type { DirtyInspectionResult } from "../../../../../packages/contracts/src/p45-worktrees";
import type { InspectionWorktreeRunnerPort } from "./bot-worktree-manager";
import type { WorktreeStore } from "./worktree-store";

export interface BootReconcileAction {
  worktreeId: string;
  previousStatus: string;
  outcome:
    | "retired_clean"
    | "retired_missing_path"
    | "quarantined_dirty"
    | "quarantined_foreign_path"
    | "quarantined_error"
    | "kept_quarantined";
  reason: string;
  inspection?: DirtyInspectionResult;
}

export interface BootReconcileReport {
  scanned: number;
  retiredCount: number;
  quarantinedCount: number;
  actions: BootReconcileAction[];
}

function isStrictlyInsideBotCheckoutsRoot(
  deskHome: string,
  botId: string,
  candidatePath: string,
): boolean {
  const root = join(resolve(deskHome), "bots", botId, "inspection-checkouts")
    .replace(/\\/g, "/")
    .replace(/\/+$/, "");
  const target = resolve(candidatePath).replace(/\\/g, "/").replace(/\/+$/, "");
  return target !== root && target.startsWith(`${root}/`);
}

export async function reconcileWorktreesOnBoot(params: {
  deskHome: string;
  store: WorktreeStore;
  runner: InspectionWorktreeRunnerPort;
  pathExists?: (p: string) => boolean;
}): Promise<BootReconcileReport> {
  const pathExists = params.pathExists ?? existsSync;
  const allRows = params.store.listWorktrees();
  const actions: BootReconcileAction[] = [];
  let retiredCount = 0;
  let quarantinedCount = 0;

  for (const row of allRows) {
    if (row.status === "RESTORE_QUARANTINE") {
      quarantinedCount += 1;
      actions.push({
        worktreeId: row.worktreeId,
        previousStatus: row.status,
        outcome: "kept_quarantined",
        reason: "Awaiting explicit owner inspection after restore or dirty failure",
      });
      continue;
    }

    if (row.status !== "PREPARING" && row.status !== "RELEASING") {
      continue;
    }

    if (!isStrictlyInsideBotCheckoutsRoot(params.deskHome, row.botId, row.canonicalPath)) {
      params.store.transitionWorktreeStatus(row.worktreeId, [row.status], "RESTORE_QUARANTINE");
      quarantinedCount += 1;
      actions.push({
        worktreeId: row.worktreeId,
        previousStatus: row.status,
        outcome: "quarantined_foreign_path",
        reason: "Refusing automatic cleanup outside Desk-private inspection-checkouts root",
      });
      continue;
    }

    if (!pathExists(row.canonicalPath)) {
      params.store.retireWorktree(
        row.worktreeId,
        `boot_reconcile_missing_${row.status.toLowerCase()}`,
      );
      retiredCount += 1;
      actions.push({
        worktreeId: row.worktreeId,
        previousStatus: row.status,
        outcome: "retired_missing_path",
        reason: "Checkout path absent on disk; slug permanently retired",
      });
      continue;
    }

    try {
      const removal = await params.runner.removeLockedCheckout({
        deskHome: params.deskHome,
        botId: row.botId,
        mirrorRepoPath: row.mirrorRepoPath,
        checkoutPath: row.canonicalPath,
        expectedBaseCommitSha: row.commitSha,
      });

      if (removal.removed && removal.inspection.safeToRemove) {
        params.store.retireWorktree(
          row.worktreeId,
          `boot_reconcile_clean_${row.status.toLowerCase()}`,
        );
        retiredCount += 1;
        actions.push({
          worktreeId: row.worktreeId,
          previousStatus: row.status,
          outcome: "retired_clean",
          reason: "Interrupted checkout verified clean, removed, and tombstoned",
          inspection: removal.inspection,
        });
      } else {
        params.store.transitionWorktreeStatus(row.worktreeId, [row.status], "RESTORE_QUARANTINE");
        quarantinedCount += 1;
        actions.push({
          worktreeId: row.worktreeId,
          previousStatus: row.status,
          outcome: "quarantined_dirty",
          reason: `Preserved dirty/mutated checkout (${removal.inspection.reason})`,
          inspection: removal.inspection,
        });
      }
    } catch (err) {
      params.store.transitionWorktreeStatus(row.worktreeId, [row.status], "RESTORE_QUARANTINE");
      quarantinedCount += 1;
      actions.push({
        worktreeId: row.worktreeId,
        previousStatus: row.status,
        outcome: "quarantined_error",
        reason: `Runner inspection failed: ${err instanceof Error ? err.message : String(err)}`,
      });
    }
  }

  return {
    scanned: allRows.length,
    retiredCount,
    quarantinedCount,
    actions,
  };
}
