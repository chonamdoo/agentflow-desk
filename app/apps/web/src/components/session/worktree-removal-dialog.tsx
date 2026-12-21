import type { RemoveSessionWorktreeRequest, WorktreeOrigin } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, FolderX, Loader2, RefreshCw } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { ApiRequestError, useClient } from "@/lib/api";
import { archivedSessionsKey } from "@/lib/archived-sessions";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { snapshotKey } from "@/lib/queries";
import { useUiStore } from "@/stores/ui";

const ORIGIN_KEY: Record<WorktreeOrigin, MessageKey> = {
  desk_created: "worktree.removal.origin.desk_created",
  external: "worktree.removal.origin.external",
  unknown: "worktree.removal.origin.unknown",
};

const ERROR_CODE_KEY: Record<string, MessageKey> = {
  invalid_worktree_removal: "worktree.removal.invalidRequest",
  session_not_found: "worktree.removal.sessionNotFound",
  worktree_identity_mismatch: "worktree.removal.changed",
  worktree_binding_mismatch: "worktree.removal.changed",
  worktree_ignored_files: "worktree.removal.ignored",
  worktree_dirty_files: "worktree.removal.dirty",
  worktree_open_terminal: "worktree.removal.terminal",
  worktree_active_session: "worktree.removal.activeSession",
  worktree_git_locked: "worktree.removal.locked",
  worktree_retiring: "worktree.removal.locked",
  worktree_open_handles: "worktree.removal.locked",
  worktree_missing: "worktree.removal.missing",
  worktree_removed: "worktree.removal.alreadyRemoved",
  worktree_identity_unavailable: "worktree.removal.identityUnavailable",
  worktree_unapproved_repository: "worktree.removal.forbidden",
  worktree_unsafe: "worktree.removal.forbidden",
  af_worktree_forbidden: "worktree.removal.forbidden",
  session_not_archived: "worktree.removal.notArchived",
  owner_required: "worktree.removal.ownerRequired",
  worktree_inspection_failed: "worktree.removal.inspectionFailed",
  worktree_removal_failed: "worktree.removal.failed",
};

export function describeWorktreeRemovalError(
  error: unknown,
  translateFn: (key: MessageKey) => string,
): string {
  if (error instanceof ApiRequestError) {
    const mapped = error.code ? ERROR_CODE_KEY[error.code] : undefined;
    if (mapped) return translateFn(mapped);
    if (error.status === 404 && !error.code) {
      return translateFn("worktree.removal.unsupported");
    }
    if (error.status === 501 || error.status === 405) {
      return translateFn("worktree.removal.unsupported");
    }
  }
  return error instanceof Error ? error.message : String(error);
}

export function WorktreeRemovalDialog() {
  const sessionId = useUiStore((s) => s.worktreeRemovalSessionId);
  const setSessionId = useUiStore((s) => s.setWorktreeRemovalSessionId);
  const [submitting, setSubmitting] = useState(false);
  const open = Boolean(sessionId);

  const closeFor = (targetSessionId: string) => {
    setSubmitting(false);
    if (useUiStore.getState().worktreeRemovalSessionId === targetSessionId) {
      setSessionId(null);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next && !submitting) {
          setSessionId(null);
        }
      }}
    >
      {sessionId && (
        <WorktreeRemovalDialogBody
          key={sessionId}
          sessionId={sessionId}
          onSubmittingChange={setSubmitting}
          onClose={() => closeFor(sessionId)}
        />
      )}
    </Dialog>
  );
}

function WorktreeRemovalDialogBody({
  sessionId,
  onSubmittingChange,
  onClose,
}: {
  sessionId: string;
  onSubmittingChange: (submitting: boolean) => void;
  onClose: () => void;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const [confirmedFingerprint, setConfirmedFingerprint] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<unknown>(null);
  const [staleTarget, setStaleTarget] = useState(false);

  const targetQuery = useQuery({
    queryKey: ["session-worktree-removal", sessionId],
    queryFn: () => client.getSessionWorktreeRemoval(sessionId),
    retry: false,
    gcTime: 0,
    staleTime: 0,
  });

  const removal = useMutation({
    mutationFn: (request: RemoveSessionWorktreeRequest) =>
      client.removeSessionWorktree(request.sessionId, request),
    retry: false,
    onMutate: () => {
      onSubmittingChange(true);
    },
    onSuccess: (res) => {
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      if (res.session.projectId) {
        void queryClient.invalidateQueries({
          queryKey: archivedSessionsKey(res.session.projectId),
        });
      }
      toast.success(t("worktree.removal.removed"));
      onClose();
    },
    onError: (error) => {
      setSubmitError(error);
      setConfirmedFingerprint(null);
      setStaleTarget(true);
    },
    onSettled: () => {
      onSubmittingChange(false);
    },
  });

  const target = targetQuery.isError ? undefined : targetQuery.data;
  const isConfirmed =
    target !== undefined &&
    confirmedFingerprint !== null &&
    confirmedFingerprint === target.expectedFingerprint;
  const activeError = submitError ?? targetQuery.error;
  const canSubmit =
    Boolean(target) &&
    isConfirmed &&
    !staleTarget &&
    !targetQuery.isFetching &&
    !targetQuery.isError &&
    !removal.isPending;

  const handleReviewAgain = () => {
    setSubmitError(null);
    setStaleTarget(false);
    setConfirmedFingerprint(null);
    void targetQuery.refetch();
  };

  const handleSubmit = () => {
    if (!target || !canSubmit) return;
    removal.mutate({
      sessionId: target.sessionId,
      projectId: target.projectId,
      worktreePath: target.worktreePath,
      expectedFingerprint: target.expectedFingerprint,
      confirm: true,
    });
  };

  return (
    <DialogContent
      className="sm:max-w-lg"
      data-testid="worktree-removal-dialog"
      onEscapeKeyDown={(event) => {
        if (removal.isPending) event.preventDefault();
      }}
      onPointerDownOutside={(event) => {
        if (removal.isPending) event.preventDefault();
      }}
      onInteractOutside={(event) => {
        if (removal.isPending) event.preventDefault();
      }}
    >
      <DialogHeader>
        <DialogTitle className="flex items-center gap-2">
          <FolderX className="size-4 text-destructive" aria-hidden />
          {t("worktree.removal.title")}
        </DialogTitle>
        <DialogDescription>{t("worktree.removal.description")}</DialogDescription>
      </DialogHeader>

      <div className="flex flex-col gap-3">
        {targetQuery.isPending && (
          <div className="flex items-center gap-2 rounded-lg border border-border bg-muted/40 px-3 py-3 text-xs text-muted-foreground">
            <Loader2 className="size-3.5 animate-spin" aria-hidden />
            <span>{t("worktree.removal.loading")}</span>
          </div>
        )}

        {target && (
          <div className="flex flex-col gap-2 rounded-lg border border-border bg-muted/30 p-3 text-xs">
            <div className="flex items-center justify-between gap-2">
              <span className="text-muted-foreground">{t("worktree.removal.originLabel")}</span>
              <Badge data-testid="worktree-removal-origin">{t(ORIGIN_KEY[target.origin])}</Badge>
            </div>
            <div className="flex items-center justify-between gap-2">
              <span className="text-muted-foreground">{t("worktree.removal.projectLabel")}</span>
              <span className="font-mono text-foreground" data-testid="worktree-removal-project">
                {target.projectId}
              </span>
            </div>
            <div className="flex items-center justify-between gap-2">
              <span className="text-muted-foreground">{t("worktree.removal.sessionLabel")}</span>
              <span className="font-mono text-foreground" data-testid="worktree-removal-session">
                {target.sessionId}
              </span>
            </div>
            <div className="flex flex-col gap-1 pt-1">
              <span className="text-muted-foreground">{t("worktree.removal.pathLabel")}</span>
              <code
                className="break-all rounded bg-muted px-2 py-1.5 font-mono text-xs text-foreground"
                data-testid="worktree-removal-path"
              >
                {target.worktreePath}
              </code>
            </div>
          </div>
        )}

        {activeError !== null && activeError !== undefined && (
          <div
            role="alert"
            data-testid="worktree-removal-error"
            className="flex items-start gap-2 rounded-lg border border-destructive/40 bg-destructive/10 px-3 py-2.5 text-xs text-destructive"
          >
            <AlertTriangle className="mt-0.5 size-3.5 shrink-0" aria-hidden />
            <span>{describeWorktreeRemovalError(activeError, t)}</span>
          </div>
        )}

        {target && !staleTarget && !targetQuery.isError && (
          <div className="flex items-center gap-2.5 rounded-lg border border-border px-3 py-2.5 text-xs">
            <input
              id="worktree-removal-confirm"
              type="checkbox"
              data-testid="worktree-removal-confirm-checkbox"
              className="size-4 accent-destructive"
              checked={isConfirmed}
              disabled={removal.isPending || targetQuery.isFetching}
              onChange={(event) =>
                setConfirmedFingerprint(event.target.checked ? target.expectedFingerprint : null)
              }
            />
            <Label htmlFor="worktree-removal-confirm" className="cursor-pointer text-xs">
              {t("worktree.removal.confirm")}
            </Label>
          </div>
        )}
      </div>

      <DialogFooter>
        <Button
          type="button"
          variant="ghost"
          onClick={onClose}
          disabled={removal.isPending}
          data-testid="worktree-removal-cancel-btn"
        >
          {t("worktree.removal.cancel")}
        </Button>
        {(staleTarget || targetQuery.isError) && (
          <Button
            type="button"
            variant="outline"
            onClick={handleReviewAgain}
            disabled={targetQuery.isFetching || removal.isPending}
            data-testid="worktree-removal-review-again-btn"
          >
            <RefreshCw
              className={targetQuery.isFetching ? "animate-spin" : undefined}
              aria-hidden
            />
            {t("worktree.removal.reviewAgain")}
          </Button>
        )}
        <Button
          type="button"
          variant="destructive"
          onClick={handleSubmit}
          disabled={!canSubmit}
          data-testid="worktree-removal-submit-btn"
        >
          {removal.isPending && <Loader2 className="animate-spin" aria-hidden />}
          {removal.isPending ? t("worktree.removal.submitting") : t("worktree.removal.submit")}
        </Button>
      </DialogFooter>
    </DialogContent>
  );
}
