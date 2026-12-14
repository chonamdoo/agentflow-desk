import type { Session, UserInputInit } from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { ArrowUp, Lock } from "lucide-react";
import { type KeyboardEvent, type ReactNode, useId, useRef, useState } from "react";
import { toast } from "sonner";
import { toInputAttachments } from "@/components/composer/attachments";
import {
  ComposerBox,
  canSendDraft,
  composerPlaceholderKeys,
  isSendKey,
} from "@/components/composer/composer-box";
import { parseSideChatDraft } from "@/components/composer/side-chat-command";
import {
  SuggestionMenu,
  suggestionOptionId,
  suggestionStatus,
} from "@/components/composer/suggestion-menu";
import { applyTrigger } from "@/components/composer/trigger";
import { useSuggestions } from "@/components/composer/use-suggestions";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { ThreadView } from "@/components/thread/thread-view";
import { WorkingCard } from "@/components/thread/working-card";
import { Button } from "@/components/ui/button";
import { HomeProjectRequestCard, HomeProjectTargetPicker } from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import type { OrchestrationRole } from "@/lib/api/feature-apis";
import { useI18n } from "@/lib/i18n";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
} from "@/lib/offline-guard";
import { useProject, useSnapshot, useSnapshotData } from "@/lib/queries";
import { useViewport } from "@/lib/viewport";
import { getDraft, useComposerStore } from "@/stores/composer";
import {
  formatHomeProjectRequestError,
  type HomeProjectRequestController,
  useHomeProjectRequestController,
} from "./home-project-request-controller";
import { ReadOnlyBadge, RoleBadge } from "./role-badge";
import { SwarmApproval } from "./swarm-approval";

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
  homeController,
}: {
  kind: OrchestrationRole;
  projectId: string | null;
  homeController?: HomeProjectRequestController;
}) {
  const client = useClient();
  const project = useProject(projectId);
  const { data: snapshot } = useSnapshot();
  const isEmptyOrchestratorProjects =
    role === "orchestrator" && snapshot !== undefined && snapshot.projects.length === 0;
  const defaultProvider = useSnapshotData((s) => {
    const roleProvider = s.settings.providers[role].provider;
    return (roleProvider !== "auto" ? roleProvider : null) ?? s.runner.providers[0]?.id ?? null;
  }, null);
  const { lang, t } = useI18n();
  const { drawerNav } = useViewport();
  const fallbackHomeController = useHomeProjectRequestController();
  const activeHomeController =
    role === "orchestrator" ? (homeController ?? fallbackHomeController) : null;
  const effectiveProjectId = projectId ?? activeHomeController?.selectedProjectId ?? null;
  const key = roleDraftKey(role, projectId);
  const draft = useComposerStore((s) => getDraft(s, key));
  const { setText, addAttachments, clear } = useComposerStore.getState();
  const ref = useRef<HTMLTextAreaElement>(null);
  const sendTokenRef = useRef(0);
  const sendInFlightRef = useRef(0);
  const [caret, setCaret] = useState(0);
  const listId = useId();
  const provider = project?.defaultProvider ?? defaultProvider;
  const sideChatDisabledReason = t("composer.sideChatNeedsReply");
  const suggestions = useSuggestions(
    { kind: "role", role, projectId: effectiveProjectId, provider, sideChatDisabledReason },
    draft.text,
    caret,
  );
  const activeItem = suggestions.items[suggestions.active];
  const [startedAt, setStartedAt] = useState<number | null>(null);
  const restoreFailedDraft = (
    targetDraftKey: string,
    fallbackText: string,
    snapshot: ReturnType<typeof getDraft> | undefined,
  ) => {
    const live = getDraft(useComposerStore.getState(), targetDraftKey);
    if (!live.text) {
      setText(targetDraftKey, snapshot?.text ?? fallbackText);
    }
    if (live.attachments.length === 0 && snapshot?.attachments.length) {
      addAttachments(targetDraftKey, snapshot.attachments);
    }
  };
  const send = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({ input }: { input: UserInputInit; token: number; draftKey: string }) => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return client.orchestration.send(role, projectId, input);
    },
    onMutate: ({ draftKey: targetDraftKey }) => {
      const snapshot = getDraft(useComposerStore.getState(), targetDraftKey);
      setStartedAt(Date.now());
      clear(targetDraftKey);
      return { snapshot, draftKey: targetDraftKey };
    },
    onSettled: (_d, _e, { token }) => {
      if (sendInFlightRef.current === token) {
        sendInFlightRef.current = 0;
      }
      setStartedAt(null);
    },
    onError: (e, { input, draftKey: targetDraftKey }, context) => {
      restoreFailedDraft(context?.draftKey ?? targetDraftKey, input.text, context?.snapshot);
      toast.error(t("role.sendError"), { description: e.message });
    },
  });
  const sendHomeProject = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({ input }: { input: UserInputInit; token: number; draftKey: string }) => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return activeHomeController
        ? activeHomeController.sendTargeted(input)
        : Promise.resolve(null);
    },
    onMutate: ({ draftKey: targetDraftKey }) => {
      const snapshot = getDraft(useComposerStore.getState(), targetDraftKey);
      clear(targetDraftKey);
      return { snapshot, draftKey: targetDraftKey };
    },
    onSettled: (_d, _e, { token }) => {
      if (sendInFlightRef.current === token) {
        sendInFlightRef.current = 0;
      }
    },
    onError: (e, { input, draftKey: targetDraftKey }, context) => {
      restoreFailedDraft(context?.draftKey ?? targetDraftKey, input.text, context?.snapshot);
      toast.error(t("role.sendError"), { description: formatHomeProjectRequestError(e) });
    },
  });
  const isBusy =
    send.isPending || sendHomeProject.isPending || Boolean(activeHomeController?.isBusy);
  const canSend = canSendDraft(draft);
  const submit = () => {
    if (!canSend || isBusy || sendInFlightRef.current !== 0) return;
    if (parseSideChatDraft(draft.text)) {
      toast.error(sideChatDisabledReason);
      return;
    }
    const input: UserInputInit = {
      text: draft.text.trim(),
      attachments: toInputAttachments(draft.attachments),
    };
    const decision = activeHomeController?.checkIntercept(input);
    if (decision?.kind === "blocked") {
      activeHomeController?.reportBlocked(decision.targetLabel, decision.content, decision.message);
      toast.error(decision.message);
      return;
    }
    if (isClientDisconnected()) {
      toast.error(t("role.sendError"), { description: offlineActionErrorMessage(lang) });
      return;
    }
    const targetDraftKey = key;
    const token = ++sendTokenRef.current;
    sendInFlightRef.current = token;
    if (decision?.kind === "send") {
      sendHomeProject.mutate({ input, token, draftKey: targetDraftKey });
      return;
    }
    send.mutate({ input, token, draftKey: targetDraftKey });
  };
  const pick = (insert: string) => {
    if (!suggestions.trigger) return;
    const next = applyTrigger(draft.text, caret, suggestions.trigger, insert);
    setText(key, next.text);
    requestAnimationFrame(() => {
      ref.current?.setSelectionRange(next.caret, next.caret);
      setCaret(next.caret);
    });
  };
  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    const unmodified = !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey;
    if (suggestions.open && suggestions.items.length > 0) {
      const n = suggestions.items.length;
      if (e.key === "ArrowDown") {
        e.preventDefault();
        suggestions.setActive((suggestions.active + 1) % n);
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        suggestions.setActive((suggestions.active - 1 + n) % n);
        return;
      }
      if ((e.key === "Enter" || e.key === "Tab") && unmodified) {
        e.preventDefault();
        const s = suggestions.items[suggestions.active];
        if (s && !s.disabledReason) pick(s.insert);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        suggestions.dismiss();
        return;
      }
    }
    if (!isSendKey(e)) return;
    e.preventDefault();
    submit();
  };
  return (
    <>
      {activeHomeController ? (
        <HomeProjectRequestCard
          state={activeHomeController.state}
          onConfirmCandidate={activeHomeController.confirmCandidate}
          onDismiss={activeHomeController.dismiss}
        />
      ) : null}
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
          isEmptyOrchestratorProjects
            ? "composer.placeholder.orchestratorEmpty"
            : composerPlaceholderKeys[role],
        )}
        onKeyDown={onKeyDown}
        onCaret={setCaret}
        textareaRef={ref}
        focusOnMount={role === "orchestrator" && !drawerNav}
        combobox={
          suggestions.open
            ? {
                listId,
                open: true,
                activeId: activeItem && suggestionOptionId(listId, activeItem),
              }
            : undefined
        }
        menu={
          <>
            {suggestions.open && (
              <SuggestionMenu
                id={listId}
                title={suggestions.title}
                items={suggestions.items}
                active={suggestions.active}
                isSlash={suggestions.trigger?.kind === "command"}
                onHover={suggestions.setActive}
                onPick={(s) => {
                  if (!s.disabledReason) pick(s.insert);
                }}
              />
            )}
            <span role="status" className="sr-only">
              {suggestionStatus(
                suggestions.open,
                suggestions.loading,
                suggestions.items.length,
                suggestions.trigger,
              )}
            </span>
          </>
        }
        options={
          <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5 sm:flex-nowrap">
            {activeHomeController ? (
              <div className="shrink-0">
                <HomeProjectTargetPicker
                  projects={activeHomeController.projects}
                  selectedProjectId={activeHomeController.selectedProjectId}
                  disabled={isBusy}
                  onSelect={activeHomeController.setSelectedProjectId}
                />
              </div>
            ) : null}
            {role === "orchestrator" ? (
              <span
                className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded-full bg-[color-mix(in_oklch,var(--human,var(--status-running))_12%,transparent)] px-2 py-0.5 text-3xs font-medium text-[var(--human,var(--status-running))]"
                data-testid="execution-location-bar"
              >
                <Lock className="size-2.5 shrink-0" />
                {t("role.readonlyNoWorktree")}
              </span>
            ) : null}
            <span
              className="min-w-0 truncate px-1 text-2xs text-muted-foreground"
              title={t("role.firstMessageStarts", {
                role: role === "orchestrator" ? t("role.orchestratorLower") : t("role.pmShort"),
              })}
            >
              {t("role.firstMessageStarts", {
                role: role === "orchestrator" ? t("role.orchestratorLower") : t("role.pmShort"),
              })}
            </span>
          </div>
        }
        footer={
          role === "orchestrator" ? undefined : (
            <div
              className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5"
              data-testid="execution-location-bar"
            >
              <span className="inline-flex items-center gap-1 rounded-full bg-[color-mix(in_oklch,var(--human,var(--status-running))_12%,transparent)] px-2 py-0.5 font-medium text-[var(--human,var(--status-running))]">
                <Lock className="size-2.5" />
                {t("role.readonlyProject", {
                  project: project?.name ?? t("role.projectFallback"),
                })}
              </span>
            </div>
          )
        }
      >
        <Button
          size="icon-sm"
          className="rounded-full bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] transition-transform hover:scale-105 hover:bg-[var(--action-hover,var(--foreground))]/90"
          onClick={submit}
          disabled={!canSend || isBusy}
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
  hideDesktopHeader = false,
}: {
  /** Which role chat: the orchestrator or a project's PM. */
  kind: OrchestrationRole;
  projectId: string | null;
  /** Empty-state content; gets the composer draft key suggestions should write to. */
  empty: (draftKey: string) => ReactNode;
  hideHeader?: boolean;
  hideDesktopHeader?: boolean;
}) {
  const session = useRoleSession(role, projectId);
  const project = useProject(projectId);
  const { drawerNav } = useViewport();
  const { t } = useI18n();
  const homeController = useHomeProjectRequestController();
  const isHome = role === "orchestrator";
  const showHeader = !hideHeader && (!hideDesktopHeader || drawerNav);
  if (session) {
    return (
      <ThreadView
        sessionId={session.id}
        empty={empty(session.id)}
        aboveComposer={
          isHome ? (
            <HomeProjectRequestCard
              state={homeController.state}
              onConfirmCandidate={homeController.confirmCandidate}
              onDismiss={homeController.dismiss}
            />
          ) : projectId ? (
            <SwarmApproval projectId={projectId} updatedAt={session.updatedAt} />
          ) : undefined
        }
        composerExtraOptions={
          isHome ? (
            <HomeProjectTargetPicker
              projects={homeController.projects}
              selectedProjectId={homeController.selectedProjectId}
              disabled={homeController.isBusy}
              onSelect={homeController.setSelectedProjectId}
            />
          ) : undefined
        }
        checkInterceptSend={isHome ? homeController.checkIntercept : undefined}
        onInterceptBlocked={isHome ? homeController.reportBlocked : undefined}
        onInterceptSend={isHome ? homeController.sendTargeted : undefined}
        interceptSending={isHome ? homeController.isBusy : undefined}
      />
    );
  }
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-testid="role-chat-start">
      {showHeader && (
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
      <StartComposer
        kind={role}
        projectId={projectId}
        homeController={isHome ? homeController : undefined}
      />
    </div>
  );
}
