import type { Session, UserInputInit } from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ArrowUp, ChevronDown, SlidersHorizontal } from "lucide-react";
import { Fragment, type KeyboardEvent, type ReactNode, useId, useRef, useState } from "react";
import { toast } from "sonner";
import { toInputAttachments } from "@/components/composer/attachments";
import {
  ComposerBox,
  canSendDraft,
  composerPlaceholderKeys,
  isSendKey,
} from "@/components/composer/composer-box";
import { parseSideChatDraft } from "@/components/composer/side-chat-command";
import { clearSubmittedDraft } from "@/components/composer/submitted-draft";
import {
  SuggestionMenu,
  suggestionOptionId,
  suggestionStatus,
} from "@/components/composer/suggestion-menu";
import { useComposerSuggestions } from "@/components/composer/use-composer-suggestions";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { ThreadView } from "@/components/thread/thread-view";
import { WorkingCard } from "@/components/thread/working-card";
import { Button } from "@/components/ui/button";
import { HomeProjectRequestCard, HomeProjectTargetPicker } from "@/components/ui/design-system";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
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
import { type Draft, draftActionAllowed, getDraft, useComposerStore } from "@/stores/composer";
import {
  getComposerDraftAuthEpoch,
  useComposerDraftAuthEpoch,
} from "@/stores/composer-draft-storage";
import { draftsLocked, useConnectionStore } from "@/stores/connection";
import {
  formatHomeProjectRequestError,
  type HomeProjectRequestController,
  useHomeProjectRequestController,
  wasHomeProjectErrorShownInline,
} from "./home-project-request-controller";
import { RoleBadge } from "./role-badge";
import { SwarmApproval } from "./swarm-approval";

export const roleDraftKey = (role: OrchestrationRole, projectId: string | null) =>
  role === "orchestrator" ? "role:orchestrator" : `role:pm:${projectId}`;

export function useRoleSession(
  role: OrchestrationRole,
  projectId: string | null,
): Session | undefined {
  return useSnapshotData((s) => {
    const ref =
      role === "orchestrator" ? s.roleSessions?.orchestrator : s.roleSessions?.pms[projectId ?? ""];
    const matches = (item: Session) =>
      item.role === role &&
      !item.archivedAt &&
      (role === "orchestrator" || item.projectId === projectId);
    const byRef = ref ? s.sessions.find((item) => item.id === ref && matches(item)) : undefined;
    if (byRef) return byRef;
    return s.sessions
      .filter(matches)
      .sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt))[0];
  }, undefined);
}

export function usePmWorkspace(projectId: string | undefined) {
  const project = useProject(projectId);
  const session = useRoleSession("pm", projectId ?? null);
  const starterProject =
    projectId && project && !session && !project.archivedAt && !project.killSwitch
      ? project
      : undefined;
  return { session, starterProject };
}

export function StartComposer({
  kind: role,
  focusedStart = false,
  projectId,
  homeController,
  pinnedBanner,
  beforeSend,
  onSendSuccess,
}: {
  kind: OrchestrationRole;
  focusedStart?: boolean;
  projectId: string | null;
  homeController?: HomeProjectRequestController;
  pinnedBanner?: ReactNode;
  beforeSend?: (input: UserInputInit) => Promise<boolean>;
  onSendSuccess?: (projectId: string | null) => void;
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
  const fallbackHomeController = useHomeProjectRequestController(roleDraftKey(role, projectId));
  const activeHomeController =
    role === "orchestrator" ? (homeController ?? fallbackHomeController) : null;
  const effectiveProjectId = projectId ?? activeHomeController?.selectedProjectId ?? null;
  const key = roleDraftKey(role, projectId);
  const draft = useComposerStore((s) => getDraft(s, key));
  const sendTokenRef = useRef(0);
  const inFlightDraftKeysRef = useRef<Set<string>>(new Set());
  const activeProjectIdRef = useRef(projectId);
  activeProjectIdRef.current = projectId;
  const activeRoleRef = useRef(role);
  activeRoleRef.current = role;
  const epoch = useComposerDraftAuthEpoch();
  const sendLocked =
    useConnectionStore((s) => draftsLocked(s) || s.hostMode !== "normal") ||
    Boolean(project?.killSwitch || project?.archivedAt);
  const [validatingSend, setValidatingSend] = useState<{
    readonly token: number;
    readonly projectId: string | null;
    readonly role: OrchestrationRole;
  } | null>(null);
  const listId = useId();
  const provider = project?.defaultProvider ?? defaultProvider;
  const roleDefaults = snapshot?.settings.providers[role];
  const configuredProvider = project?.defaultProvider ?? roleDefaults?.provider;
  const providerLabel =
    !configuredProvider || configuredProvider === "auto"
      ? t("pm.start.auto")
      : (snapshot?.runner.providers.find((item) => item.id === configuredProvider)?.displayName ??
        configuredProvider);
  const sideChatDisabledReason = t("composer.sideChatNeedsReply");
  const { ref, setCaret, suggestions, pick } = useComposerSuggestions(key, draft.text, {
    kind: "role",
    role,
    projectId: effectiveProjectId,
    provider,
    sideChatDisabledReason,
  });
  const activeItem = suggestions.items[suggestions.active];
  const [startedAt, setStartedAt] = useState<number | null>(null);
  const send = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      epoch,
      input,
      targetRole,
      targetProjectId,
    }: {
      input: UserInputInit;
      draftKey: string;
      targetRole: OrchestrationRole;
      targetProjectId: string | null;
      delivered: typeof onSendSuccess;
      epoch: number;
      submittedDraft: Draft;
    }) => {
      if (!draftActionAllowed(epoch) || isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return client.orchestration.send(targetRole, targetProjectId, input);
    },
    onMutate: ({ draftKey: targetDraftKey, submittedDraft, epoch }) => {
      setStartedAt(Date.now());
      return clearSubmittedDraft(targetDraftKey, submittedDraft, epoch);
    },
    onSuccess: (_d, { targetProjectId, delivered, epoch }) => {
      if (epoch !== getComposerDraftAuthEpoch()) return;
      delivered?.(targetProjectId);
    },
    onSettled: (_d, _e, { draftKey: targetDraftKey }) => {
      inFlightDraftKeysRef.current.delete(targetDraftKey);
      setStartedAt(null);
    },
    onError: (e, { epoch }, restore) => {
      if (epoch !== getComposerDraftAuthEpoch()) return;
      restore?.(e);
      toast.error(t("role.sendError"), { description: e.message });
    },
  });
  const sendHomeProject = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      epoch,
      input,
      sendTargeted,
    }: {
      input: UserInputInit;
      sendTargeted: (input: UserInputInit) => Promise<unknown>;
      draftKey: string;
      targetProjectId: string | null;
      delivered: typeof onSendSuccess;
      epoch: number;
      submittedDraft: Draft;
      deferClear: boolean;
    }) => {
      if (!draftActionAllowed(epoch) || isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return sendTargeted(input).then((result) => {
        if (result === null) throw createOfflineApiError(lang);
        return result;
      });
    },
    onMutate: ({ draftKey: targetDraftKey, submittedDraft, epoch, deferClear }) =>
      deferClear ? undefined : clearSubmittedDraft(targetDraftKey, submittedDraft, epoch),
    onSuccess: (
      _d,
      { targetProjectId, draftKey: targetDraftKey, submittedDraft, delivered, epoch, deferClear },
    ) => {
      if (epoch !== getComposerDraftAuthEpoch()) return;
      if (deferClear) {
        clearSubmittedDraft(targetDraftKey, submittedDraft, epoch);
      }
      delivered?.(targetProjectId);
    },
    onSettled: (_d, _e, { draftKey: targetDraftKey }) => {
      inFlightDraftKeysRef.current.delete(targetDraftKey);
    },
    onError: (e, { epoch, deferClear }, restore) => {
      if (epoch !== getComposerDraftAuthEpoch()) return;
      if (!deferClear) restore?.(e);
      if (!wasHomeProjectErrorShownInline(e)) {
        toast.error(t("role.sendError"), { description: formatHomeProjectRequestError(e) });
      }
    },
  });
  const isValidatingHere =
    validatingSend !== null &&
    validatingSend.projectId === projectId &&
    validatingSend.role === role;
  const isBusy =
    isValidatingHere ||
    send.isPending ||
    sendHomeProject.isPending ||
    Boolean(activeHomeController?.isBusy);
  const canSend = !sendLocked && canSendDraft(draft);
  const submit = async () => {
    const targetDraftKey = key;
    if (
      !canSend ||
      isBusy ||
      inFlightDraftKeysRef.current.has(targetDraftKey) ||
      !draftActionAllowed(epoch)
    )
      return;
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
      return;
    }
    if (isClientDisconnected()) {
      toast.error(t("role.sendError"), { description: offlineActionErrorMessage(lang) });
      return;
    }
    const capturedProjectId = projectId;
    const capturedRole = role;
    const token = ++sendTokenRef.current;
    inFlightDraftKeysRef.current.add(targetDraftKey);
    if (beforeSend) {
      setValidatingSend({ token, projectId: capturedProjectId, role: capturedRole });
      let allowed = false;
      try {
        allowed = await beforeSend(input);
      } finally {
        if (!allowed) inFlightDraftKeysRef.current.delete(targetDraftKey);
        if (ref.current?.isConnected) {
          setValidatingSend((prev) => (prev?.token === token ? null : prev));
        }
      }
      const isMounted = Boolean(ref.current?.isConnected);
      const isSameTarget =
        activeProjectIdRef.current === capturedProjectId && activeRoleRef.current === capturedRole;
      const isAuthLocked = !draftActionAllowed(epoch);
      const isOnline = !isClientDisconnected();
      if (!allowed || !isMounted || !isSameTarget || isAuthLocked || !isOnline) {
        inFlightDraftKeysRef.current.delete(targetDraftKey);
        if (allowed && isMounted && isSameTarget && !isAuthLocked && !isOnline) {
          toast.error(t("role.sendError"), { description: offlineActionErrorMessage(lang) });
        }
        return;
      }
    }
    if (activeHomeController && decision?.kind === "send") {
      sendHomeProject.mutate({
        input,
        sendTargeted: activeHomeController.sendTargeted,
        draftKey: targetDraftKey,
        targetProjectId: capturedProjectId,
        delivered: onSendSuccess,
        epoch,
        submittedDraft: draft,
        deferClear: Boolean(activeHomeController?.selectedMaterial),
      });
      return;
    }
    send.mutate({
      input,
      draftKey: targetDraftKey,
      targetRole: capturedRole,
      targetProjectId: capturedProjectId,
      delivered: onSendSuccess,
      epoch,
      submittedDraft: draft,
    });
  };
  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    const unmodified = !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey;
    if (suggestions.open && e.key === "Escape") {
      e.preventDefault();
      suggestions.dismiss();
      return;
    }
    if (
      suggestions.open &&
      e.key === "Enter" &&
      unmodified &&
      suggestions.trigger?.kind === "mention" &&
      !suggestions.items.length
    ) {
      e.preventDefault();
      return;
    }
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
    }
    if (!isSendKey(e)) return;
    e.preventDefault();
    if (!e.repeat) void submit();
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
        voiceSend={isBusy || sendLocked ? undefined : () => void submit()}
        draftKey={key}
        placeholder={t(
          focusedStart
            ? "pm.start.placeholder"
            : isEmptyOrchestratorProjects
              ? "composer.placeholder.orchestratorEmpty"
              : composerPlaceholderKeys[role],
        )}
        attachText={focusedStart ? t("pm.start.attach") : undefined}
        beforeAttach={
          focusedStart && project ? (
            <Button variant="ghost" size="icon" className="pm-options" asChild>
              <Link
                to="/projects/$projectId"
                params={{ projectId: project.id }}
                search={{ tab: "settings" }}
                aria-label={t("project.settingsBtn")}
              >
                <SlidersHorizontal aria-hidden="true" />
              </Link>
            </Button>
          ) : undefined
        }
        onKeyDown={onKeyDown}
        onCaret={setCaret}
        onOpenSuggestions={suggestions.reopen}
        textareaRef={ref}
        pinnedBanner={pinnedBanner}
        projectStart={focusedStart}
        focusOnMount={(role === "orchestrator" || focusedStart) && !drawerNav}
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
          focusedStart && project ? (
            <>
              <Button variant="ghost" size="sm" className="pm-provider" asChild>
                <Link to="/settings/$section" params={{ section: "providers" }}>
                  <span className="truncate">
                    {[
                      providerLabel,
                      project.defaultModel ??
                        (!project.defaultProvider ? roleDefaults?.model : null),
                      project.defaultEffort ??
                        (!project.defaultProvider ? roleDefaults?.effort : null),
                    ]
                      .filter(Boolean)
                      .join(" · ") || t("project.settingsBtn")}
                  </span>
                  <ChevronDown aria-hidden="true" />
                </Link>
              </Button>
              <Popover>
                <PopoverTrigger asChild>
                  <Button variant="ghost" size="sm" type="button" className="pm-permission">
                    {t("role.readonly")}
                    <ChevronDown aria-hidden="true" />
                  </Button>
                </PopoverTrigger>
                <PopoverContent align="start" side="top" aria-label={t("role.readonly")}>
                  {t("role.readonlyTip")}
                </PopoverContent>
              </Popover>
            </>
          ) : activeHomeController ? (
            <div className="flex min-w-0 flex-1 items-center">
              <HomeProjectTargetPicker
                projects={activeHomeController.projects}
                selectedProjectId={activeHomeController.selectedProjectId}
                disabled={isBusy}
                onSelect={activeHomeController.setSelectedProjectId}
              />
            </div>
          ) : undefined
        }
        footer={
          focusedStart ? undefined : (
            <div className="flex min-w-0 flex-1 flex-wrap items-center justify-between gap-x-[var(--s3u)] gap-y-[var(--s1u)]">
              <span
                className="min-w-0 break-keep text-2xs text-muted-foreground [overflow-wrap:anywhere]"
                data-testid="role-first-message-hint"
              >
                {t("role.firstMessageStarts", {
                  role: role === "orchestrator" ? t("role.orchestratorLower") : t("role.pmShort"),
                })}
              </span>
            </div>
          )
        }
      >
        <Button
          size="icon-sm"
          className="rounded-full bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] transition-transform hover:scale-105 hover:bg-[var(--action-hover,var(--foreground))]/90"
          data-composer-submit=""
          onClick={() => void submit()}
          disabled={!canSend || isBusy}
          aria-label={t(focusedStart ? "pm.start.send" : "role.send")}
        >
          <span className="message-submit-label">
            {t(focusedStart ? "pm.start.send" : "role.send")}
          </span>
          <ArrowUp />
        </Button>
      </ComposerBox>
    </>
  );
}

export function RoleChat({
  kind: role,
  focusedStart = false,
  projectId,
  empty,
  hideHeader = false,
  hideDesktopHeader = false,
  pinnedBanner,
  beforeSend,
  onSendSuccess,
  homeController: providedHomeController,
}: {
  kind: OrchestrationRole;
  projectId: string | null;
  focusedStart?: boolean;
  empty: (draftKey: string, isComposing: boolean) => ReactNode;
  hideHeader?: boolean;
  hideDesktopHeader?: boolean;
  pinnedBanner?: ReactNode;
  beforeSend?: (input: UserInputInit) => Promise<boolean>;
  onSendSuccess?: (projectId: string | null) => void;
  homeController?: HomeProjectRequestController;
}) {
  const session = useRoleSession(role, projectId);
  const project = useProject(projectId);
  const { drawerNav } = useViewport();
  const { t } = useI18n();
  const activeDraftKey = session ? session.id : roleDraftKey(role, projectId);
  const fallbackHomeController = useHomeProjectRequestController(activeDraftKey);
  const homeController = providedHomeController ?? fallbackHomeController;
  const [composingState, setComposingState] = useState<{
    readonly key: string;
    readonly active: boolean;
  }>({ key: activeDraftKey, active: false });
  const composing = composingState.key === activeDraftKey && composingState.active;
  const epoch = useComposerDraftAuthEpoch();
  const locked = useConnectionStore((s) => draftsLocked(s) || s.hostMode !== "normal");
  const starters = locked ? null : (
    <Fragment key={`${epoch}:${activeDraftKey}`}>{empty(activeDraftKey, composing)}</Fragment>
  );
  const isHome = role === "orchestrator";
  const showHeader = !hideHeader && (!hideDesktopHeader || drawerNav);
  if (session) {
    return (
      <div
        className="flex min-h-0 flex-1 flex-col"
        onCompositionStart={() => setComposingState({ key: activeDraftKey, active: true })}
        onCompositionEnd={() => setComposingState({ key: activeDraftKey, active: false })}
      >
        <ThreadView
          sessionId={session.id}
          empty={starters}
          pinnedBanner={pinnedBanner}
          beforeSend={beforeSend}
          onSendSuccess={onSendSuccess}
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
          deferClearOnIntercept={isHome ? Boolean(homeController.selectedMaterial) : undefined}
        />
      </div>
    );
  }
  return (
    <div
      className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden"
      data-testid="role-chat-start"
      onCompositionStart={() => setComposingState({ key: activeDraftKey, active: true })}
      onCompositionEnd={() => setComposingState({ key: activeDraftKey, active: false })}
    >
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
        </header>
      )}
      <div
        className="flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto scroll-py-3 scroll-thin sm:min-h-28"
        data-testid="role-chat-starters"
      >
        {starters}
      </div>
      <StartComposer
        focusedStart={focusedStart}
        kind={role}
        projectId={projectId}
        homeController={isHome ? homeController : undefined}
        pinnedBanner={pinnedBanner}
        beforeSend={beforeSend}
        onSendSuccess={onSendSuccess}
      />
    </div>
  );
}
