import type { Session, UserInputInit } from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { ArrowUp, Lock } from "lucide-react";
import { type ReactNode, useState } from "react";
import { toast } from "sonner";
import { toInputAttachments } from "@/components/composer/attachments";
import {
  ComposerBox,
  canSendDraft,
  composerPlaceholderKeys,
  isSendKey,
} from "@/components/composer/composer-box";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { ThreadView } from "@/components/thread/thread-view";
import { WorkingCard } from "@/components/thread/working-card";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import type { OrchestrationRole } from "@/lib/api/feature-apis";
import { useI18n } from "@/lib/i18n";
import { useProject, useSnapshotData } from "@/lib/queries";
import { getDraft, useComposerStore } from "@/stores/composer";
import { ReadOnlyBadge, RoleBadge } from "./role-badge";

/** Composer draft key while the role session does not exist yet. */
export const roleDraftKey = (role: OrchestrationRole, projectId: string | null) =>
  role === "orchestrator" ? "role:orchestrator" : `role:pm:${projectId}`;

/**
 * The orchestrator or a project's PM session from the snapshot (`roleSessions` first). A retired
 * one (archived when the role moved to another provider, §8.1) doesn't count: the role shows as
 * not started until its next message starts a fresh session.
 */
export function useRoleSession(
  role: OrchestrationRole,
  projectId: string | null,
): Session | undefined {
  return useSnapshotData((s) => {
    const ref =
      role === "orchestrator" ? s.roleSessions?.orchestrator : s.roleSessions?.pms[projectId ?? ""];
    const byRef = ref ? s.sessions.find((x) => x.id === ref && !x.archivedAt) : undefined;
    if (byRef) return byRef;
    return s.sessions
      .filter(
        (x) =>
          x.role === role &&
          !x.archivedAt &&
          (role === "orchestrator" || x.projectId === projectId),
      )
      .sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt))[0];
  }, undefined);
}

/**
 * Composer for a role session that does not exist yet: the first message, with any pasted or
 * attached images and files, creates it. Session controls (options, queue/steer, stop) come
 * with the session's own composer. Also the Factory view's quick chat before the PM exists.
 */
export function StartComposer({
  kind: role,
  projectId,
}: {
  kind: OrchestrationRole;
  projectId: string | null;
}) {
  const client = useClient();
  const project = useProject(projectId);
  const projects = useSnapshotData((s) => s.projects, []);
  const { t } = useI18n();
  const key = roleDraftKey(role, projectId);
  const draft = useComposerStore((s) => getDraft(s, key));
  const { setText, addAttachments, clear } = useComposerStore.getState();
  // The input is captured at submit time: `onMutate` clears the draft before `mutationFn` runs.
  const [startedAt, setStartedAt] = useState<number | null>(null);
  const send = useMutation({
    mutationFn: (input: UserInputInit) => client.orchestration.send(role, projectId, input),
    onMutate: () => {
      const snapshot = getDraft(useComposerStore.getState(), key);
      setStartedAt(Date.now());
      clear(key);
      return { snapshot };
    },
    onSettled: () => setStartedAt(null),
    onError: (e, input, context) => {
      setText(key, context?.snapshot.text ?? input.text);
      if (context?.snapshot.attachments.length) {
        addAttachments(key, context.snapshot.attachments);
      }
      toast.error(t("role.sendError"), { description: e.message });
    },
  });
  const canSend = canSendDraft(draft);
  const submit = () => {
    if (!canSend || send.isPending) return;
    send.mutate({ text: draft.text.trim(), attachments: toInputAttachments(draft.attachments) });
  };
  return (
    <>
      {send.isPending ? (
        <div className="mx-auto w-full max-w-[46rem] px-6 pb-3">
          <WorkingCard
            stage="thinking"
            startedAt={startedAt ?? Date.now()}
            steps={[
              {
                id: `role-start-${role}`,
                label: t("role.startingChat"),
                status: "running",
                icon: "think",
              },
            ]}
            testId="role-chat-starting"
          />
        </div>
      ) : null}
      <ComposerBox
        draftKey={key}
        placeholder={t(
          role === "orchestrator" && projects.length === 0
            ? "composer.placeholder.orchestratorEmpty"
            : composerPlaceholderKeys[role],
        )}
        onKeyDown={(e) => {
          if (!isSendKey(e)) return;
          e.preventDefault();
          submit();
        }}
        options={
          <span className="px-2 text-2xs text-muted-foreground">
            {t("role.firstMessageStarts", {
              role: role === "orchestrator" ? t("role.orchestratorLower") : t("role.pmShort"),
            })}
          </span>
        }
        footer={
          <div
            className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5"
            data-testid="execution-location-bar"
          >
            <span className="inline-flex items-center gap-1 rounded-full bg-[color-mix(in_oklch,var(--human,var(--status-running))_12%,transparent)] px-2 py-0.5 font-medium text-[var(--human,var(--status-running))]">
              <Lock className="size-2.5" />
              {role === "orchestrator"
                ? t("role.readonlyNoWorktree")
                : t("role.readonlyProject", {
                    project: project?.name ?? t("role.projectFallback"),
                  })}
            </span>
          </div>
        }
      >
        <Button
          size="icon-sm"
          className="rounded-full bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] transition-transform hover:scale-105 hover:bg-[var(--action-hover,var(--foreground))]/90"
          onClick={submit}
          disabled={!canSend || send.isPending}
          aria-label={t("role.send")}
        >
          <ArrowUp />
        </Button>
      </ComposerBox>
    </>
  );
}

/**
 * The orchestrator chat or a project's PM chat (§8.1). Uses the role session when it exists;
 * otherwise the first message creates it through `/api/orchestration`.
 */
export function RoleChat({
  kind: role,
  projectId,
  empty,
  hideHeader = false,
}: {
  /** Which role chat: the orchestrator or a project's PM. */
  kind: OrchestrationRole;
  projectId: string | null;
  /** Empty-state content; gets the composer draft key suggestions should write to. */
  empty: (draftKey: string) => ReactNode;
  hideHeader?: boolean;
}) {
  const session = useRoleSession(role, projectId);
  const project = useProject(projectId);
  const { t } = useI18n();
  if (session) return <ThreadView sessionId={session.id} empty={empty(session.id)} />;
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-testid="role-chat-start">
      {!hideHeader && (
        <header className="flex h-12 shrink-0 items-center gap-2.5 border-b border-[var(--line,var(--border))] bg-[var(--s1,var(--card))]/70 px-4">
          <MobileNavButton />
          <RoleBadge role={role} />
          <h1 className="truncate text-[14px] font-medium tracking-[-0.01em] text-[var(--fg,var(--foreground))]">
            {role === "orchestrator"
              ? t("role.orchestrator")
              : t("role.projectPmTitle", { project: project?.name ?? t("role.projectFallback") })}
          </h1>
          <span className="rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] px-2 py-0.5 text-3xs font-medium text-[var(--fg3,var(--muted-foreground))]">
            {t("role.notStarted")}
          </span>
          <ReadOnlyBadge className="ml-auto" />
        </header>
      )}
      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-pb-10 scroll-thin">
        {empty(roleDraftKey(role, projectId))}
      </div>
      <StartComposer kind={role} projectId={projectId} />
    </div>
  );
}
