import type { AutonomyLevel } from "@codeden/contracts";
import { FolderX, MessageSquareDashed } from "lucide-react";
import { useEffect, useMemo } from "react";
import { EmptyState } from "@/components/common/bits";
import { Composer } from "@/components/composer/composer";
import { DraftOptions } from "@/components/composer/draft-options";
import { ConflictCard } from "@/components/project/conflict-card";
import { NewSessionHeader } from "@/components/project/new-session-header";
import { useStartDraft } from "@/components/project/use-start-draft";
import { resolveDraftChoice } from "@/lib/new-session";
import {
  useEnabledProviders,
  useProject,
  useProjectChecks,
  useSnapshot,
  useSnapshotData,
} from "@/lib/queries";
import { newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { getNewSessionDraft, useNewSessionStore } from "@/stores/new-session";

/**
 * New session (§13): a draft that looks and works like a session, with the session composer
 * (pickers, attachments, `@` and `/`, the send keys). Nothing exists until the first send starts
 * the session; the draft (text, options, work key) is kept in the browser until then.
 */
export function NewSessionPage({ projectId }: { projectId: string }) {
  const loaded = useSnapshot().data !== undefined;
  const project = useProject(projectId);
  const providers = useEnabledProviders();
  const defaultAutonomy = useSnapshotData<AutonomyLevel>(
    (s) => s.settings.autonomy.default,
    "auto",
  );
  // Settings → Providers → Agent sessions: provider, model and effort.
  const agent = useSnapshotData((s) => s.settings.providers.agent, null);
  const draft = useNewSessionStore((s) => getNewSessionDraft(s, projectId));
  const { setChoice, setWorkKey } = useNewSessionStore.getState();
  const resolved = useMemo(
    () =>
      resolveDraftChoice(draft.choice, {
        providers,
        project,
        agent,
        defaultAutonomy,
      }),
    [draft.choice, providers, project, agent, defaultAutonomy],
  );
  const start = useStartDraft(projectId, resolved, draft.workKey);
  const checks = useProjectChecks(projectId);

  // Open ready to type, like a session.
  useEffect(() => useComposerStore.getState().focus(), []);

  // Nothing until the snapshot has loaded, so a cold start never flashes "not found".
  if (!loaded) return null;
  if (!project) {
    return (
      <EmptyState icon={<FolderX />} title="Project not found" className="flex-1">
        It may have been archived.
      </EmptyState>
    );
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col" data-testid="new-session">
      <NewSessionHeader
        project={project}
        workKey={draft.workKey}
        onWorkKey={(key) => setWorkKey(projectId, key)}
      />
      <div className="flex min-h-0 flex-1 flex-col justify-end overflow-y-auto px-4 pb-6 sm:px-6">
        <div className="mx-auto flex w-full max-w-2xl flex-col items-center py-8 text-center">
          <div className="mb-4 flex size-12 items-center justify-center rounded-[var(--r-xl,16px)] bg-[var(--s1,var(--card))] text-muted-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line,var(--border)),var(--lift-1,0_1px_2px_oklch(0_0_0/22%))]">
            <MessageSquareDashed className="size-5" />
          </div>
          <h2 className="text-[27px] leading-[34px] font-bold tracking-[-0.024em] text-foreground">
            New session
          </h2>
          <p className="mt-2.5 max-w-md text-[14px] leading-[22px] text-muted-foreground">
            {resolved.workspace === "repo_root"
              ? "Describe the task. The agent works in the project folder itself: it isn't a git repository, so there is no worktree."
              : "Describe the task. The agent works in its own worktree and branch."}{" "}
            Nothing is created until you send.
          </p>
          <div
            data-testid="new-session-preflight"
            className="mt-5 flex flex-wrap items-center justify-center gap-1.5"
          >
            <span className="rounded-full bg-[var(--s2,var(--secondary))] px-2.5 py-0.5 font-mono text-3xs text-muted-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line,var(--border))]">
              {resolved.workspace === "repo_root" ? "Project folder" : "New worktree"}
            </span>
            {resolved.provider && (
              <span className="rounded-full bg-[var(--s2,var(--secondary))] px-2.5 py-0.5 font-mono text-3xs text-muted-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line,var(--border))]">
                {resolved.model ?? resolved.provider.displayName}
                {resolved.effort ? ` · ${resolved.effort}` : ""}
              </span>
            )}
            <span className="rounded-full bg-[var(--s2,var(--secondary))] px-2.5 py-0.5 font-mono text-3xs text-muted-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line,var(--border))]">
              {resolved.autonomy}
            </span>
            {resolved.planMode && (
              <span className="rounded-full bg-[var(--s2,var(--secondary))] px-2.5 py-0.5 font-mono text-3xs text-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line-2,var(--border))]">
                Plan first
              </span>
            )}
            {resolved.untilChecksPass && (
              <span className="rounded-full bg-[var(--s2,var(--secondary))] px-2.5 py-0.5 font-mono text-3xs text-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line-2,var(--border))]">
                Checks ×{resolved.checkRounds}
              </span>
            )}
          </div>
        </div>
      </div>
      {start.conflict && (
        <div className="mx-auto w-full max-w-[46rem] px-3 pb-2 sm:px-6">
          <div className="rounded-[var(--r-xl,16px)] shadow-[0_0_0_1px_color-mix(in_oklch,var(--needs,var(--status-waiting))_38%,transparent)]">
            <ConflictCard
              conflict={start.conflict}
              decideWith={start.decide}
              onResolved={start.onConflictResolved}
              startBlocked={start.startBlocked}
              replace
            />
          </div>
        </div>
      )}
      <Composer
        draftKey={newSessionDraftKey(projectId)}
        source={{ kind: "project", projectId, provider: resolved.provider?.id ?? null }}
        placeholder="Describe the task — @ to mention files, / for commands and skills"
        options={
          <DraftOptions
            providers={providers}
            choice={draft.choice}
            resolved={resolved}
            checks={checks}
            projectPath={project.path}
            onChange={(choice) => setChoice(projectId, choice)}
          />
        }
        sending={start.sending}
        onSend={(input) => start.send(input)}
      />
    </div>
  );
}
