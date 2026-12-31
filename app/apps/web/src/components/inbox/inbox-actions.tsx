import {
  type GithubPrDetails,
  githubPrId,
  type InboxItem,
  isKnownInboxItemKind,
  type Snapshot,
  type UiLanguage,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import {
  ExternalLink,
  Eye,
  FolderX,
  GitMerge,
  GitPullRequest,
  Play,
  RotateCcw,
} from "lucide-react";
import { toast } from "sonner";
import { SPOT_CHECKS_ANCHOR } from "@/components/factory/spot-checks";
import { ChecksBadge, ReviewDecisionBadge } from "@/components/github/github-bits";
import { Button } from "@/components/ui/button";
import { PrFeedbackFixButton } from "@/components/work-assist/pr-feedback-fix-button";
import { ApiRequestError, type ArchiveSessionResult, useClient } from "@/lib/api";
import {
  type ArchiveConnectionGuard,
  captureArchiveConnectionGuard,
} from "@/lib/api/http-orchestration";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { isAfInboxItem, isComputedPrOutageItem } from "@/lib/inbox";
import {
  isClientDisconnected,
  offlineActionErrorMessage,
  useClientDisconnected,
} from "@/lib/offline-guard";
import { platform } from "@/lib/platform";
import { snapshotKey } from "@/lib/queries";
import {
  type ArchiveExecutionOutcome,
  announceArchiveStatusUnknown,
  formatArchiveErrorMessage,
  recheckArchivedSession,
  runArchiveWithRecovery,
} from "@/lib/session-actions";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import {
  canReviewPreservedWorktree,
  describeWorktreePreservationReason,
} from "@/lib/worktree-preservation";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { useUiStore } from "@/stores/ui";
import { RunFailedActions } from "./run-failed-actions";

const prIdOf = (item: InboxItem) =>
  item.projectId && item.pr ? githubPrId(item.projectId, item.pr.number) : null;

/** Live checks and review state of a `pr_review` item's PR. */
export function PrReviewStatus({ item }: { item: InboxItem }) {
  const client = useClient();
  const prId = prIdOf(item);
  const { data } = useQuery({
    queryKey: ["github", "pr", prId],
    queryFn: () => client.github.pr(prId ?? ""),
    enabled: Boolean(prId),
  });
  if (!data) return null;
  return (
    <div className="mt-2.5 flex flex-wrap items-center gap-2 text-2xs text-muted-foreground">
      <ChecksBadge checks={data.checks} />
      <ReviewDecisionBadge decision={data.reviewDecision} />
      <span
        className="rounded-full px-2 py-px font-mono text-3xs font-semibold tabular-nums"
        style={{
          color: "var(--diff-add)",
          background: "color-mix(in oklch, var(--diff-add) 14%, transparent)",
          boxShadow: "inset 0 0 0 1px color-mix(in oklch, var(--diff-add) 28%, transparent)",
        }}
      >
        +{data.additions}
      </span>
      <span
        className="rounded-full px-2 py-px font-mono text-3xs font-semibold tabular-nums"
        style={{
          color: "var(--diff-del)",
          background: "color-mix(in oklch, var(--diff-del) 14%, transparent)",
          boxShadow: "inset 0 0 0 1px color-mix(in oklch, var(--diff-del) 28%, transparent)",
        }}
      >
        −{data.deletions}
      </span>
      <span className="font-mono text-3xs tabular-nums">{data.files.length} files</span>
      {data.mergeable === "conflicting" && (
        <span className="font-medium text-[var(--failed,var(--status-failed))]">
          Merge conflicts
        </span>
      )}
    </div>
  );
}

export function announceInboxWorktreeRemovalResult(
  res: ArchiveSessionResult,
  actions: {
    readonly sessionId: string | null;
    readonly translate: (key: MessageKey) => string;
    readonly lang: UiLanguage;
    readonly onForceDelete: () => void;
    readonly onReviewRemoval: (sessionId: string) => void;
  },
): void {
  const { status, reason, message, unpushed } = res.worktree;
  if (status === "removed") {
    toast.success(unpushed ? "Container deleted" : "Worktree removed", {
      description: message ?? undefined,
    });
  } else if (status === "none") {
    toast.success(
      reason === "already_removed"
        ? actions.translate("worktree.removal.alreadyRemoved")
        : actions.translate("worktree.removal.none"),
      {
        description: message ?? undefined,
      },
    );
  } else if (status === "kept_changes" && unpushed) {
    toast.warning("The container was kept: it holds work that isn't pushed", {
      description: [message, "Delete anyway deletes this work for good."]
        .filter(Boolean)
        .join(". "),
      action: {
        label: "Delete anyway",
        onClick: (event?: { preventDefault?: () => void }) => {
          if (isClientDisconnected()) {
            event?.preventDefault?.();
            toast.error(offlineActionErrorMessage(actions.lang));
            return;
          }
          actions.onForceDelete();
        },
      },
      duration: 20_000,
    });
  } else if (status === "skipped_external" || status === "kept_changes") {
    const title = describeWorktreePreservationReason(status, reason, actions.translate);
    const reviewSessionId = actions.sessionId;
    toast(title, {
      description: message ?? undefined,
      action:
        reviewSessionId && canReviewPreservedWorktree(reason)
          ? {
              label: actions.translate("worktree.removal.review"),
              onClick: () => actions.onReviewRemoval(reviewSessionId),
            }
          : undefined,
      duration: 10_000,
    });
  } else if (status === "failed") {
    toast.error("Couldn't remove the worktree", { description: message ?? undefined });
  } else {
    toast.warning(actions.translate("worktree.removal.outcomeUnknown"), {
      description: message ?? undefined,
    });
  }
}

/** The in-place answer for non-mirrored inbox items (§11.1); triage has its own card. */
export function InboxActions({ item }: { item: InboxItem }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const openTab = useLayoutStore((s) => s.openRightTab);
  const setWorktreeRemovalSessionId = useUiStore((s) => s.setWorktreeRemovalSessionId);
  const { t, lang } = useI18n();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useClientDisconnected();
  const mergeBlockedReason = viewOnly
    ? VIEW_ONLY_CHANGE_REASON
    : disconnected
      ? offlineActionErrorMessage(lang)
      : null;
  const prId = prIdOf(item);
  const fail = (e: Error) => toast.error("Couldn't update the item", { description: e.message });
  const settleItem = (status: "resolved" | "dismissed") => {
    queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
      s
        ? {
            ...s,
            inbox: s.inbox.map((entry) => (entry.id === item.id ? { ...entry, status } : entry)),
          }
        : s,
    );
    void queryClient.invalidateQueries({ queryKey: snapshotKey });
  };
  const dismiss = useMutation({
    mutationFn: () => client.resolveInbox(item.id, { status: "dismissed" }),
    onError: fail,
    onSuccess: () => {
      settleItem("dismissed");
      toast.success("Dismissed");
    },
  });
  // Changed setup commands (#390): resolving allows them in new worktrees from then on.
  const allowSetup = useMutation({
    mutationFn: () => client.resolveInbox(item.id, { status: "resolved" }),
    onError: fail,
    onSuccess: () => {
      settleItem("resolved");
      toast.success("New worktrees run these setup commands from now on");
    },
  });
  const merge = useMutation({
    mutationFn: async () => {
      if (!prId) throw new Error("This item has no pull request");
      const cached = queryClient.getQueryData<GithubPrDetails>(["github", "pr", prId]);
      const pr = cached?.headSha?.trim() ? cached : await client.github.pr(prId);
      const headSha = pr.headSha?.trim();
      if (!headSha) throw new Error("Couldn't verify the pull request head commit");
      const res = await client.github.merge(prId, {
        method: "squash",
        sha: headSha,
      });
      if (!res.merged) throw new Error("GitHub did not merge the pull request");
      let resolveError: Error | null = null;
      try {
        await client.resolveInbox(item.id, { status: "resolved" });
      } catch (err) {
        resolveError = err instanceof Error ? err : new Error(String(err));
      }
      return { res, resolveError };
    },
    onError: (e) => {
      toast.error("Couldn't merge", { description: e.message });
      if (
        prId &&
        e instanceof ApiRequestError &&
        (e.code === "head_sha_mismatch" || e.code === "missing_head_sha")
      ) {
        void queryClient.invalidateQueries({ queryKey: ["github", "pr", prId] });
      }
    },
    onSuccess: ({ resolveError }) => {
      if (resolveError) {
        toast.warning(`Merged #${item.pr?.number}, but couldn't resolve the inbox item`, {
          description: resolveError.message,
        });
        void queryClient.invalidateQueries({ queryKey: snapshotKey });
      } else {
        settleItem("resolved");
        toast.success(`Merged #${item.pr?.number}`);
      }
      void queryClient.invalidateQueries({ queryKey: ["github"] });
    },
  });
  // Archiving again retries the worktree removal; the server resolves the item when it works.
  // A container kept for work it hasn't pushed (#337) can be deleted anyway from here.
  const announceWorktreeRemovalResult = (res: ArchiveSessionResult) => {
    announceInboxWorktreeRemovalResult(res, {
      sessionId: item.sessionId,
      translate: t,
      lang,
      onForceDelete: () => removeAgain.mutate(true),
      onReviewRemoval: (sessionId) => setWorktreeRemovalSessionId(sessionId),
    });
  };
  const handleRemoveAgainOutcome = (
    outcome: ArchiveExecutionOutcome,
    guard: ArchiveConnectionGuard,
    sessionId: string,
  ) => {
    switch (outcome.kind) {
      case "archived":
      case "recovered_archived":
        void queryClient.invalidateQueries({ queryKey: snapshotKey });
        announceWorktreeRemovalResult(outcome.result);
        return;
      case "server_switched":
        toast.warning(t("sidebar.archiveChatServerSwitched"));
        return;
      case "status_unknown":
        announceArchiveStatusUnknown(() => {
          void recheckArchivedSession({
            client,
            queryClient,
            sessionId,
            guard,
            wasArchived: true,
            error: outcome.error,
          }).then((rechecked) => {
            if (rechecked.kind === "recovered_unarchived") {
              toast(t("sidebar.archiveChatNotArchived"));
              return;
            }
            handleRemoveAgainOutcome(rechecked, guard, sessionId);
          });
        });
        return;
      case "recovered_unarchived":
        toast.error("Couldn't remove the worktree", {
          description: formatArchiveErrorMessage(outcome.error),
        });
        return;
      case "rejected":
        toast.error("Couldn't update the item", {
          description: formatArchiveErrorMessage(outcome.error),
        });
        return;
    }
  };
  const removeAgain = useMutation({
    retry: false,
    mutationFn: async (force: boolean) => {
      if (!item.sessionId) throw new Error("This item has no session");
      const guard = captureArchiveConnectionGuard();
      const outcome = await runArchiveWithRecovery({
        client,
        queryClient,
        sessionId: item.sessionId,
        opts: { force },
        guard,
        wasArchived: true,
      });
      return { outcome, guard, sessionId: item.sessionId };
    },
    onError: (error) =>
      toast.error("Couldn't update the item", {
        description: formatArchiveErrorMessage(error),
      }),
    onSuccess: ({ outcome, guard, sessionId }) => {
      handleRemoveAgainOutcome(outcome, guard, sessionId);
    },
  });
  const busy =
    dismiss.isPending || merge.isPending || removeAgain.isPending || allowSetup.isPending;
  const dismissButton = (
    <Button
      size="sm"
      variant="ghost"
      className="text-muted-foreground"
      onClick={() => dismiss.mutate()}
      disabled={busy}
    >
      Dismiss
    </Button>
  );

  if (isAfInboxItem(item)) return null;

  switch (item.kind) {
    case "pr_review": {
      const openPr = () => {
        if (item.sessionId) {
          openTab("github");
          void navigate({ to: "/sessions/$sessionId", params: { sessionId: item.sessionId } });
        } else if (item.pr) platform.openExternal(item.pr.url);
      };
      return (
        <>
          {prId && (
            <Button
              size="sm"
              className="bg-foreground text-background hover:bg-foreground/90"
              onClick={() => merge.mutate()}
              disabled={busy || Boolean(mergeBlockedReason)}
              title={mergeBlockedReason ?? undefined}
            >
              <GitMerge /> {merge.isPending ? "Merging…" : "Merge"}
            </Button>
          )}
          <PrFeedbackFixButton item={item} />
          {(item.sessionId || item.pr) && (
            <Button size="sm" variant="outline" onClick={openPr}>
              <GitPullRequest /> Open PR
            </Button>
          )}
          {item.pr && (
            <Button
              size="sm"
              variant="ghost"
              onClick={() => item.pr && platform.openExternal(item.pr.url)}
            >
              <ExternalLink /> GitHub
            </Button>
          )}
          {prId && mergeBlockedReason && (
            <span
              role="status"
              data-testid="inbox-merge-blocked-reason"
              className="w-full text-2xs text-muted-foreground"
            >
              {mergeBlockedReason}
            </span>
          )}
        </>
      );
    }
    case "run_failed":
      if (isComputedPrOutageItem(item)) return null;
      return <RunFailedActions item={item} busy={busy} dismissButton={dismissButton} />;
    case "cleanup_failed":
      return (
        <>
          {item.sessionId ? (
            <Button
              size="sm"
              className="bg-foreground text-background hover:bg-foreground/90"
              onClick={() => setWorktreeRemovalSessionId(item.sessionId)}
              disabled={busy}
            >
              <FolderX /> {t("worktree.removal.review")}
            </Button>
          ) : (
            <Button
              size="sm"
              className="bg-foreground text-background hover:bg-foreground/90"
              onClick={() => removeAgain.mutate(false)}
              disabled={busy}
            >
              <RotateCcw /> {removeAgain.isPending ? "Removing…" : "Try again"}
            </Button>
          )}
          {dismissButton}
        </>
      );
    case "spot_check":
      return (
        <>
          {item.projectId && (
            <Button
              size="sm"
              className="bg-foreground text-background hover:bg-foreground/90"
              onClick={() =>
                void navigate({
                  to: "/projects/$projectId",
                  params: { projectId: item.projectId as string },
                  hash: SPOT_CHECKS_ANCHOR,
                })
              }
            >
              <Eye /> Open spot-checks
            </Button>
          )}
          {dismissButton}
        </>
      );
    case "setup_change":
      return (
        <>
          <Button
            size="sm"
            className="bg-foreground text-background hover:bg-foreground/90"
            onClick={() => allowSetup.mutate()}
            disabled={busy}
          >
            <Play /> {allowSetup.isPending ? "Allowing…" : "Run them"}
          </Button>
          <Button size="sm" variant="ghost" onClick={() => dismiss.mutate()} disabled={busy}>
            Don't run
          </Button>
        </>
      );
    case "automation_result":
    case "message":
      return dismissButton;
    default:
      return isKnownInboxItemKind(item.kind) ? null : dismissButton;
  }
}
