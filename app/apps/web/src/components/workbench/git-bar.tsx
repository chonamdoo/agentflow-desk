import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowUp, GitBranch, GitCommitHorizontal, GitPullRequest } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Textarea } from "@/components/ui/textarea";
import { useClient } from "@/lib/api";
import { isActive } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useLivePollInterval } from "@/lib/live-poll";
import { useSession } from "@/lib/queries";
import { isNotGitRepo } from "@/lib/session-workspace";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { useAskForPullRequest, usePullRequestOffer } from "./open-pr";
import { PrRequestedButton, PushToastPrAction } from "./open-pr-controls";

/**
 * The session folder's git status, polled. Fails with `not_a_repo` (`isNotGitRepo`) when the
 * session runs in place in a folder that isn't a git repository; polling stops then, and the
 * next mount (opening the tab again) asks again.
 */
export function useGitStatus(sessionId: string) {
  const client = useClient();
  const session = useSession(sessionId);
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const pollMs = useLivePollInterval(15_000, Boolean(session && isActive(session.status)));
  return useQuery({
    queryKey: ["git-status", sessionId],
    queryFn: () => client.gitStatus(sessionId),
    enabled: !hostOriginExpired,
    retry: false,
    refetchInterval: (query) => (isNotGitRepo(query.state.error) ? false : pollMs),
    refetchIntervalInBackground: false,
    refetchOnWindowFocus: () =>
      useConnectionStore.getState().hostOriginExpired ? false : "always",
  });
}

/**
 * Branch, ahead/behind and uncommitted count for the session's folder (its worktree, or the
 * project folder it runs in place in), with commit, push and
 * **Open PR** (asks the agent; "PR requested" until the PR is open or the turn that carried the
 * request ends without one) or the session's open PR (§9).
 */
export function GitBar({ sessionId, title }: { sessionId: string; title: string }) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const [open, setOpen] = useState(false);
  const [message, setMessage] = useState("");
  const offer = usePullRequestOffer(sessionId);
  const askForPr = useAskForPullRequest(sessionId);
  const openTab = useLayoutStore((s) => s.openRightTab);
  const status = useGitStatus(sessionId);
  const refresh = () => {
    void queryClient.invalidateQueries({ queryKey: ["git-status", sessionId] });
    void queryClient.invalidateQueries({ queryKey: ["diff", sessionId] });
  };
  const commit = useMutation({
    mutationFn: () => client.gitCommit(sessionId, { message: message.trim() }),
    onSuccess: (r) => {
      setOpen(false);
      setMessage("");
      toast.success(t("git.committed", { sha: r.sha.slice(0, 7) }));
      refresh();
    },
    onError: (e) => toast.error(t("git.commitFailed"), { description: e.message }),
  });
  const push = useMutation({
    mutationFn: (branch: string) => client.gitPush(sessionId, { branch }),
    onSuccess: (r, branch) => {
      toast.success(t("git.pushed", { branch: r.branch ?? branch, remote: r.remote }), {
        action: <PushToastPrAction sessionId={sessionId} />,
      });
      refresh();
    },
    onError: (e) => toast.error(t("git.pushFailed"), { description: e.message }),
  });

  const data = status.data;
  if (!data) return null;
  const changed = data.files.length;
  return (
    <div className="flex h-9 shrink-0 items-center gap-2 overflow-x-auto border-b border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]/70 px-3 text-2xs whitespace-nowrap text-[var(--fg3,var(--muted-foreground))] scroll-thin pointer-coarse:h-auto pointer-coarse:min-h-10">
      <GitBranch className="size-3.5 shrink-0" />
      <span className="min-w-0 truncate font-mono" title={data.branch ?? undefined}>
        {data.branch ?? t("git.detached")}
      </span>
      {(data.ahead > 0 || data.behind > 0) && (
        <span className="shrink-0 tabular-nums">
          ↑{data.ahead} ↓{data.behind}
        </span>
      )}
      <span className="shrink-0">
        {changed === 0 ? t("git.clean") : t("git.uncommitted", { count: changed })}
      </span>
      <div className="ml-auto flex shrink-0 items-center gap-1">
        <Button
          size="xs"
          variant="ghost"
          disabled={changed === 0}
          onClick={() => {
            setMessage((m) => m || title);
            setOpen(true);
          }}
        >
          <GitCommitHorizontal /> {t("git.commit")}
        </Button>
        <Button
          size="xs"
          variant="ghost"
          disabled={push.isPending || !data.branch}
          onClick={() => data.branch && push.mutate(data.branch)}
        >
          <ArrowUp /> {t(push.isPending ? "git.pushing" : "git.push")}
        </Button>
        {offer.pr ? (
          <Button
            size="xs"
            variant="ghost"
            title={offer.pr.title ?? t("git.prTitleFallback", { number: offer.pr.number })}
            onClick={() => openTab("github")}
          >
            <GitPullRequest /> {t("git.prRef", { number: offer.pr.number })}
          </Button>
        ) : offer.requested ? (
          <PrRequestedButton requested={offer.requested} size="xs" variant="ghost" />
        ) : (
          offer.canAsk && (
            <Button size="xs" variant="ghost" title={t("git.openPrHint")} onClick={askForPr}>
              <GitPullRequest /> {t("inbox.factory.openPr")}
            </Button>
          )
        )}
      </div>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent className="sm:max-w-lg">
          <DialogHeader>
            <DialogTitle>{t("git.commitChangesTitle")}</DialogTitle>
            <DialogDescription>
              {changed === 1
                ? t("git.commitChangesOne")
                : t("git.commitChangesMany", { count: changed })}
            </DialogDescription>
          </DialogHeader>
          <Textarea
            value={message}
            onChange={(e) => setMessage(e.target.value)}
            className="min-h-24 font-mono text-[length:var(--t-ui)]"
            aria-label={t("git.commitMessageLabel")}
          />
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setOpen(false)}>
              {t("ambient.cancel")}
            </Button>
            <Button
              className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
              disabled={!message.trim() || commit.isPending}
              onClick={() => commit.mutate()}
            >
              {t(commit.isPending ? "git.committing" : "git.commit")}
            </Button>
          </div>
        </DialogContent>
      </Dialog>
    </div>
  );
}
