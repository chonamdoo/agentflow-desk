import type { Project, RefreshProjectResponse } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, RefreshCw } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { snapshotKey } from "@/lib/queries";
import { cn } from "@/lib/utils";

const connected = (r: RefreshProjectResponse) =>
  r.outcome === "github_connected" || r.outcome === "github_changed";

/**
 * Detect a project's git checkout and GitHub remote again (§9): for a folder that got `git init`
 * or a GitHub `origin` after it was added. The project itself updates through the snapshot;
 * the result line ("Connected to owner/repo", "Still no GitHub remote on origin") shows next to
 * the button, and a toast confirms a new connection (the button's view usually goes away then).
 */
export function CheckRemoteButton({
  projectId,
  layout = "stacked",
  className,
}: {
  projectId: string;
  /** `stacked`: centred under the button (empty states); `inline`: on one line (lists). */
  layout?: "stacked" | "inline";
  className?: string;
}) {
  const { t } = useI18n();
  const client = useClient();
  const check = useMutation({
    mutationFn: () => client.refreshProject(projectId),
    onSuccess: (res) => {
      if (connected(res) && res.changed) toast.success(res.message);
    },
  });
  const result = check.data;
  const text = check.isError
    ? t("github.checkFailed", { message: check.error.message })
    : result?.message;
  return (
    <span
      className={cn(
        "flex gap-1.5",
        layout === "stacked" ? "flex-col items-center" : "flex-wrap items-center",
        className,
      )}
    >
      <Button
        size="xs"
        variant="outline"
        onClick={() => check.mutate()}
        disabled={check.isPending}
        data-testid="check-remote"
      >
        <RefreshCw className={cn(check.isPending && "animate-spin")} />
        {t(check.isPending ? "github.checking" : "github.checkAgain")}
      </Button>
      <span
        role="status"
        aria-live="polite"
        className={cn(
          "text-2xs",
          check.isError
            ? "text-status-failed"
            : result && connected(result)
              ? "text-status-done"
              : "text-muted-foreground",
        )}
      >
        {text}
      </span>
    </span>
  );
}

/**
 * A GitHub project whose folder lost its GitHub `origin` (§9): CodeDen never downgrades it on
 * its own. The user restores the remote and checks again, or makes the project local-only.
 */
export function RemoteWarningBanner({ project }: { project: Project }) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const disconnect = useMutation({
    mutationFn: () => client.disconnectGithub(project.id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      toast.success(t("github.disconnectedSuccess", { name: project.name }));
    },
    onError: (e) => toast.error(t("github.disconnectFailed"), { description: e.message }),
  });
  if (project.kind !== "github" || !project.remoteWarning) return null;
  const { owner, repo } = project.github;
  const { remoteUrl } = project.remoteWarning;
  return (
    <div
      role="alert"
      className="flex items-start gap-3 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--needs)_36%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-4 py-3 shadow-[var(--lift-1)]"
      data-testid="remote-warning"
    >
      <AlertTriangle className="mt-0.5 size-4 shrink-0 text-[var(--needs)]" />
      <div className="min-w-0 flex-1 space-y-1">
        <p className="text-[length:var(--t-ui)] font-medium">{t("github.remoteMissingTitle")}</p>
        <p className="text-xs leading-relaxed text-muted-foreground">
          {remoteUrl ? (
            <>
              <code className="font-mono">origin</code> now points to{" "}
              <code className="font-mono">{remoteUrl}</code>
            </>
          ) : (
            <>
              This folder has no GitHub <code className="font-mono">origin</code> any more
            </>
          )}
          , so AgentFlow still uses {owner}/{repo} for issues and pull requests. Restore the remote
          and check again, or make the project local-only (synced issues and PRs are kept).
        </p>
        <div className="flex flex-wrap items-center gap-2 pt-1">
          <CheckRemoteButton projectId={project.id} layout="inline" />
          <Button
            size="xs"
            variant="ghost"
            onClick={() => disconnect.mutate()}
            disabled={disconnect.isPending}
          >
            {t("github.makeLocalOnly")}
          </Button>
        </div>
      </div>
    </div>
  );
}
