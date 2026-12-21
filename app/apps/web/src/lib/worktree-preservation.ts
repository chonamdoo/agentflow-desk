import type { WorktreePreservationReason } from "@codeden/contracts";
import type { MessageKey } from "./i18n";

const NON_REMOVABLE_PRESERVATION_REASONS = new Set<WorktreePreservationReason>([
  "unapproved_repository",
  "unsafe_worktree",
  "session_unarchived",
  "already_removed",
  "missing",
  "identity_unavailable",
]);

export const PRESERVATION_REASON_KEY: Record<WorktreePreservationReason, MessageKey> = {
  external_origin: "worktree.removal.external",
  unknown_origin: "worktree.removal.unknown",
  unapproved_repository: "worktree.removal.preservedSafe",
  unsafe_worktree: "worktree.removal.preservedSafe",
  identity_unavailable: "worktree.removal.identityUnavailable",
  identity_mismatch: "worktree.removal.changed",
  path_changed: "worktree.removal.changed",
  active_session: "worktree.removal.activeSession",
  open_terminal: "worktree.removal.terminal",
  dirty_files: "worktree.removal.dirty",
  ignored_files: "worktree.removal.ignored",
  git_locked: "worktree.removal.locked",
  cleanup_busy: "worktree.removal.locked",
  open_handles: "worktree.removal.locked",
  missing: "worktree.removal.missing",
  inspection_failed: "worktree.removal.inspectionFailed",
  session_unarchived: "worktree.removal.notArchived",
  already_removed: "worktree.removal.alreadyRemoved",
};

export function canReviewPreservedWorktree(
  reason: WorktreePreservationReason | null | undefined,
): boolean {
  return !reason || !NON_REMOVABLE_PRESERVATION_REASONS.has(reason);
}

export function describeWorktreePreservationReason(
  status: "skipped_external" | "kept_changes",
  reason: WorktreePreservationReason | null | undefined,
  translateFn: (key: MessageKey) => string,
): string {
  if (reason && reason in PRESERVATION_REASON_KEY) {
    return translateFn(PRESERVATION_REASON_KEY[reason]);
  }
  if (status === "skipped_external") {
    return translateFn("worktree.removal.external");
  }
  return translateFn("worktree.removal.dirty");
}
