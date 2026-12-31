import type { Session, SettingsPatch, UserInputInit } from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { Fragment, type KeyboardEvent, type ReactNode, useId, useRef, useState } from "react";
import { toast } from "sonner";
import { toInputAttachments } from "@/components/composer/attachments";
import {
  ComposerBox,
  canSendDraft,
  composerPlaceholderKeys,
  isSendKey,
} from "@/components/composer/composer-box";
import { ComposerSubmitButton } from "@/components/composer/composer-frame";
import {
  canCycleEffort,
  createEffortCycleGuard,
  detectEffortOverlayOwner,
  getEffortShortcutLabel,
  isExactShiftArrowUp,
  nextEffortLevel,
} from "@/components/composer/effort-shortcut";
import { PickerFooterAction, PickerFooterChoice } from "@/components/composer/model-picker/footer";
import {
  effectiveEffort,
  type ModelChoice,
  resolvedEfforts,
  resolveModel,
} from "@/components/composer/model-picker/logic";
import { ModelPicker } from "@/components/composer/model-picker/model-picker";
import { parseSideChatDraft } from "@/components/composer/side-chat-command";
import { clearSubmittedDraft } from "@/components/composer/submitted-draft";
import {
  SuggestionMenu,
  suggestionOptionId,
  suggestionStatus,
} from "@/components/composer/suggestion-menu";
import { useComposerSuggestions } from "@/components/composer/use-composer-suggestions";
import { useSettings } from "@/components/settings/settings-ui";
import { useHostControlLocks } from "@/components/shell/host-mode-banner";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { ThreadView } from "@/components/thread/thread-view";
import { WorkingCard } from "@/components/thread/working-card";
import { HomeProjectRequestCard, HomeProjectTargetPicker } from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import type { OrchestrationRole } from "@/lib/api/feature-apis";
import { ApiRequestError } from "@/lib/api/http";
import {
  createClientMessageId,
  draftSendFingerprint,
  shouldPreserveClientMessageIdOnError,
} from "@/lib/client-message-id";
import { useI18n } from "@/lib/i18n";
import {
  createOfflineApiError,
  isClientDisconnected,
  isDuplicateHostReauthError,
  offlineActionErrorMessage,
  useClientDisconnected,
} from "@/lib/offline-guard";
import { isGeneralProject } from "@/lib/project-mode";
import { useEnabledProviders, useProject, useSnapshot, useSnapshotData } from "@/lib/queries";
import { useViewport } from "@/lib/viewport";
import {
  clearFailedDraftSend,
  type Draft,
  draftActionAllowed,
  getDraft,
  getLiveDraft,
  peekFailedDraftClientMessageId,
  recordFailedDraftSend,
  useComposerStore,
} from "@/stores/composer";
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
import { PmWorkTasksMobileTrigger } from "./pm-work-tasks-panel";
import { RoleBadge } from "./role-badge";
import { SwarmApproval, useHasProposedSwarmBatch } from "./swarm-approval";

export const roleDraftKey = (role: OrchestrationRole, projectId: string | null) =>
  role === "orchestrator" ? "role:orchestrator" : `role:pm:${projectId}`;

function newestCreatedFirst(a: Session, b: Session) {
  if (a.createdAt !== b.createdAt) return a.createdAt < b.createdAt ? 1 : -1;
  return a.id < b.id ? 1 : -1;
}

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
    return s.sessions.filter(matches).sort(newestCreatedFirst)[0];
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

function renderHomeTargetSelector(
  controller: HomeProjectRequestController | null,
  disabled: boolean,
) {
  if (
    !controller ||
    !controller.showTargetPicker ||
    (controller.projects.length === 0 && !controller.selectedProjectId)
  ) {
    return undefined;
  }
  return (
    <div
      data-testid="home-target-bar"
      className="flex shrink-0 items-center border-b border-[var(--line)] px-[var(--s4u)] py-[var(--s2u)]"
    >
      <HomeProjectTargetPicker
        projects={controller.projects}
        selectedProjectId={controller.selectedProjectId}
        disabled={disabled}
        onSelect={controller.setSelectedProjectId}
      />
    </div>
  );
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
  const navigate = useNavigate();
  const project = useProject(projectId);
  const { data: snapshot } = useSnapshot();
  const { settings, updateAsync, isPending: savingModel } = useSettings();
  const hostLocks = useHostControlLocks();
  const disconnected = useClientDisconnected();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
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
  const [settingsDeniedEpoch, setSettingsDeniedEpoch] = useState<number | null>(null);
  const settingsDenied = settingsDeniedEpoch === epoch;
  const sendLocked =
    useConnectionStore((s) => draftsLocked(s) || s.hostMode !== "normal") ||
    Boolean(project?.killSwitch || project?.archivedAt);
  const [validatingSend, setValidatingSend] = useState<{
    readonly token: number;
    readonly projectId: string | null;
    readonly role: OrchestrationRole;
  } | null>(null);
  const listId = useId();
  const roleDefaults = settings.providers[role];
  const projectPmOverride =
    role === "pm" && projectId ? settings.providers.projects[projectId]?.pm : undefined;
  const hasProjectOverride = Boolean(
    projectPmOverride &&
      (projectPmOverride.provider !== undefined ||
        projectPmOverride.model !== undefined ||
        projectPmOverride.effort !== undefined ||
        projectPmOverride.accountId !== undefined),
  );
  const selectedModel: ModelChoice | null = (() => {
    if (role === "pm" && projectId && projectPmOverride) {
      if (projectPmOverride.provider === "auto") return null;
      if (projectPmOverride.provider) {
        return {
          provider: projectPmOverride.provider,
          model: projectPmOverride.model ?? null,
          effort: projectPmOverride.effort ?? null,
          ...(projectPmOverride.accountId !== undefined
            ? { accountId: projectPmOverride.accountId }
            : {}),
        };
      }
      if (roleDefaults.provider !== "auto") {
        return {
          provider: roleDefaults.provider,
          model:
            projectPmOverride.model !== undefined ? projectPmOverride.model : roleDefaults.model,
          effort:
            projectPmOverride.effort !== undefined ? projectPmOverride.effort : roleDefaults.effort,
          ...(projectPmOverride.accountId !== undefined
            ? { accountId: projectPmOverride.accountId }
            : {}),
        };
      }
      return null;
    }
    if (roleDefaults.provider === "auto") return null;
    return {
      provider: roleDefaults.provider,
      model: roleDefaults.model,
      effort: roleDefaults.effort,
    };
  })();
  const enabledProviders = useEnabledProviders(selectedModel?.provider ?? undefined);
  const provider = selectedModel?.provider ?? enabledProviders[0]?.id ?? defaultProvider;
  const providerInfo = enabledProviders.find((p) => p.id === provider);
  const startResolvedModel = resolveModel(providerInfo, selectedModel?.model ?? null);
  const { levels: startEffortLevels, defaultEffort: startDefaultEffort } = resolvedEfforts(
    providerInfo,
    startResolvedModel,
  );
  const currentStartEffort = effectiveEffort(
    startEffortLevels,
    selectedModel?.effort ?? null,
    startDefaultEffort,
  );
  const startEffortTargetKey = `${key}|${provider ?? ""}|${selectedModel?.model ?? ""}`;
  const startEffortGuardRef = useRef(createEffortCycleGuard(startEffortTargetKey));
  const [pendingAttachmentCount, setPendingAttachmentCount] = useState(0);
  const sideChatDisabledReason = t("composer.sideChatNeedsReply");
  const { ref, setCaret, suggestions, pick } = useComposerSuggestions(
    key,
    draft.text,
    {
      kind: "role",
      role,
      projectId: effectiveProjectId,
      provider,
      allowBots: isGeneralProject(project, snapshot?.capabilities),
      sideChatDisabledReason,
    },
    {
      segments: draft.segments,
      attachments: draft.attachments,
    },
  );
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
      clientMessageId,
    }: {
      input: UserInputInit;
      draftKey: string;
      targetRole: OrchestrationRole;
      targetProjectId: string | null;
      delivered: typeof onSendSuccess;
      epoch: number;
      submittedDraft: Draft;
      retryKey: string;
      clientMessageId: string;
    }) => {
      if (!draftActionAllowed(epoch) || isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return client.orchestration.send(targetRole, targetProjectId, input, "queue", {
        clientMessageId,
      });
    },
    onMutate: ({ draftKey: targetDraftKey, submittedDraft, epoch }) => {
      setStartedAt(Date.now());
      const restore = clearSubmittedDraft(targetDraftKey, submittedDraft, epoch);
      clearFailedDraftSend(targetDraftKey);
      return restore;
    },
    onSuccess: (
      _d,
      { draftKey: targetDraftKey, targetProjectId, delivered, epoch, clientMessageId },
    ) => {
      if (epoch !== getComposerDraftAuthEpoch()) return;
      clearFailedDraftSend(targetDraftKey, clientMessageId);
      delivered?.(targetProjectId);
    },
    onSettled: (_d, _e, { draftKey: targetDraftKey }) => {
      inFlightDraftKeysRef.current.delete(targetDraftKey);
      setStartedAt(null);
    },
    onError: (e, { draftKey: targetDraftKey, epoch, retryKey, clientMessageId }, restore) => {
      if (epoch !== getComposerDraftAuthEpoch()) return;
      restore?.(e);
      if (
        shouldPreserveClientMessageIdOnError(e) &&
        draftSendFingerprint(getLiveDraft(targetDraftKey)) === retryKey
      ) {
        recordFailedDraftSend(targetDraftKey, {
          fingerprint: retryKey,
          clientMessageId,
          epoch,
        });
      } else {
        clearFailedDraftSend(targetDraftKey, clientMessageId);
      }
      if (isDuplicateHostReauthError(e)) return;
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
      if (!wasHomeProjectErrorShownInline(e) && !isDuplicateHostReauthError(e)) {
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
    Boolean(activeHomeController?.isBusy) ||
    savingModel;
  const modelLocked =
    !snapshot ||
    sendLocked ||
    viewOnly ||
    disconnected ||
    hostLocks.mutationsLocked ||
    settingsDenied ||
    isBusy;
  const saveModelPatch = (patch: SettingsPatch) => {
    if (
      !snapshot ||
      !draftActionAllowed(epoch) ||
      sendLocked ||
      viewOnly ||
      hostLocks.mutationsLocked ||
      settingsDenied ||
      isBusy ||
      inFlightDraftKeysRef.current.has(key)
    ) {
      return;
    }
    if (isClientDisconnected()) {
      toast.error(t("settings.saveError"), { description: offlineActionErrorMessage(lang) });
      return;
    }
    void updateAsync(patch).catch((error: unknown) => {
      if (
        error instanceof ApiRequestError &&
        (error.status === 403 || error.code === "forbidden" || error.code === "readonly_forbidden")
      ) {
        setSettingsDeniedEpoch(epoch);
      }
    });
  };
  const handleModelChange = (next: ModelChoice) => {
    const model = next.model || null;
    const effort = next.effort ?? null;
    if (role === "pm" && projectId) {
      const currentProvider =
        projectPmOverride?.provider && projectPmOverride.provider !== "auto"
          ? projectPmOverride.provider
          : roleDefaults.provider !== "auto"
            ? roleDefaults.provider
            : null;
      const accountId =
        next.accountId !== undefined
          ? next.accountId
          : projectPmOverride?.accountId && next.provider !== currentProvider
            ? null
            : undefined;
      if (
        projectPmOverride &&
        projectPmOverride.provider === next.provider &&
        (projectPmOverride.model ?? null) === model &&
        (projectPmOverride.effort ?? null) === effort &&
        (accountId === undefined || (projectPmOverride.accountId ?? null) === accountId)
      ) {
        return;
      }
      saveModelPatch({
        providers: {
          projects: {
            [projectId]: {
              pm: {
                provider: next.provider,
                model,
                effort,
                ...(accountId !== undefined ? { accountId } : {}),
              },
            },
          },
        },
      });
      return;
    }
    if (
      roleDefaults.provider === next.provider &&
      roleDefaults.model === model &&
      roleDefaults.effort === effort
    ) {
      return;
    }
    saveModelPatch({
      providers: {
        [role]: {
          provider: next.provider,
          model,
          effort,
        },
      },
    });
  };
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
    const submittedDraft = getDraft(useComposerStore.getState(), targetDraftKey);
    const input: UserInputInit = {
      text: submittedDraft.text.trim(),
      attachments: toInputAttachments(submittedDraft.attachments),
    };
    const decision = activeHomeController?.checkIntercept(input);
    if (decision?.kind === "blocked") {
      activeHomeController?.reportBlocked(decision.targetLabel, decision.content, decision.message);
      return;
    }
    if (isClientDisconnected()) {
      if (!isDuplicateHostReauthError()) {
        toast.error(t("role.sendError"), { description: offlineActionErrorMessage(lang) });
      }
      return;
    }
    const retryKey = draftSendFingerprint(submittedDraft);
    const clientMessageId =
      peekFailedDraftClientMessageId(targetDraftKey, retryKey, epoch) ?? createClientMessageId();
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
          if (!isDuplicateHostReauthError()) {
            toast.error(t("role.sendError"), { description: offlineActionErrorMessage(lang) });
          }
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
        submittedDraft,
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
      submittedDraft,
      retryKey,
      clientMessageId,
    });
  };
  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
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
    if (suggestions.open && suggestions.items.length > 0 && unmodified) {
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
    if (
      isExactShiftArrowUp(e.nativeEvent) &&
      canCycleEffort({
        focused: typeof document === "undefined" || document.activeElement === ref.current,
        overlayOwner: detectEffortOverlayOwner(suggestions.open),
        imeComposing: Boolean(e.nativeEvent.isComposing),
        locked: modelLocked,
        rawTextLength: draft.text.length,
        attachmentCount: draft.attachments.length,
        pendingAttachmentCount,
        selectionCollapsed:
          typeof window === "undefined" || window.getSelection()?.isCollapsed !== false,
        pendingChange: savingModel,
        levels: startEffortLevels,
        currentEffort: currentStartEffort,
      })
    ) {
      e.preventDefault();
      const next = nextEffortLevel(startEffortLevels, currentStartEffort);
      if (next && provider) {
        startEffortGuardRef.current.syncTarget(startEffortTargetKey);
        const token = startEffortGuardRef.current.beginPress();
        if (token) {
          handleModelChange({
            provider,
            model: selectedModel?.model ?? null,
            effort: next,
          });
          startEffortGuardRef.current.settle(token);
        }
      }
      return;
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
          isLocked={activeHomeController.isLocked}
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
            : role === "orchestrator" || isEmptyOrchestratorProjects
              ? "composer.placeholder.orchestratorEmpty"
              : composerPlaceholderKeys[role],
        )}
        onKeyDown={onKeyDown}
        onKeyUp={(e) => {
          if (e.key === "ArrowUp" || e.key === "Shift") {
            startEffortGuardRef.current.releaseKey();
          }
        }}
        onEditorBlur={() => startEffortGuardRef.current.blur()}
        onPendingAttachmentsChange={setPendingAttachmentCount}
        onCaret={setCaret}
        onOpenSuggestions={suggestions.reopen}
        onPrefetchSuggestions={suggestions.prefetch}
        textareaRef={ref}
        pinnedBanner={pinnedBanner}
        newConversation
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
                loading={suggestions.loading}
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
          <div className="message-options message-role-options flex flex-nowrap items-center justify-end gap-1.5">
            <ModelPicker
              providers={enabledProviders}
              requireReadOnly
              accounts={role === "pm" && projectId ? undefined : []}
              trackAccountSelection={role === "pm" && Boolean(projectId)}
              align="end"
              disabled={modelLocked}
              placeholder={lang === "ko" ? "기본 모델" : "Auto"}
              value={selectedModel}
              shortcut
              effortShortcutLabel={modelLocked ? null : getEffortShortcutLabel()}
              onChange={handleModelChange}
              footer={(close) => (
                <div className="flex w-full flex-col gap-1">
                  {role === "pm" && projectId ? (
                    <PickerFooterChoice
                      active={!hasProjectOverride}
                      onClick={() => {
                        if (hasProjectOverride) {
                          saveModelPatch({
                            providers: { projects: { [projectId]: { pm: null } } },
                          } as unknown as SettingsPatch);
                        }
                        close();
                      }}
                    >
                      {lang === "ko"
                        ? "프로젝트 기본 설정 따르기"
                        : "Use default project manager model"}
                    </PickerFooterChoice>
                  ) : (
                    <PickerFooterChoice
                      active={roleDefaults.provider === "auto"}
                      onClick={() => {
                        if (
                          roleDefaults.provider !== "auto" ||
                          roleDefaults.model !== null ||
                          roleDefaults.effort !== null
                        ) {
                          saveModelPatch({
                            providers: {
                              [role]: { provider: "auto", model: null, effort: null },
                            },
                          });
                        }
                        close();
                      }}
                    >
                      {lang === "ko"
                        ? "사용 가능한 첫 프로바이더의 기본 모델"
                        : "Auto: the first ready provider and its default model"}
                    </PickerFooterChoice>
                  )}
                  {project ? (
                    <PickerFooterAction
                      note={project.name}
                      action={t("project.settingsBtn")}
                      onClick={() => {
                        close();
                        void navigate({
                          to: "/projects/$projectId",
                          params: { projectId: project.id },
                          search: { tab: "settings" },
                        });
                      }}
                    />
                  ) : null}
                </div>
              )}
            />
          </div>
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
        <ComposerSubmitButton
          onClick={() => void submit()}
          disabled={!canSend || isBusy}
          aria-label={t(focusedStart ? "pm.start.send" : "role.send")}
        />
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
  headerEnd,
  focusItemId,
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
  headerEnd?: ReactNode;
  focusItemId?: string;
  pinnedBanner?: ReactNode;
  beforeSend?: (input: UserInputInit) => Promise<boolean>;
  onSendSuccess?: (projectId: string | null) => void;
  homeController?: HomeProjectRequestController;
}) {
  const session = useRoleSession(role, projectId);
  const project = useProject(projectId);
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
  const hasProposedSwarm = useHasProposedSwarmBatch(
    !isHome && projectId ? projectId : undefined,
    session?.updatedAt,
  );
  const homeTargetBar = isHome
    ? renderHomeTargetSelector(homeController, homeController.isBusy)
    : undefined;
  const showHeader = !hideHeader;
  if (session) {
    return (
      <div
        className="flex min-h-0 flex-1 flex-col"
        onCompositionStart={() => setComposingState({ key: activeDraftKey, active: true })}
        onCompositionEnd={() => setComposingState({ key: activeDraftKey, active: false })}
      >
        <ThreadView
          sessionId={session.id}
          focusItemId={focusItemId}
          hideProjectMenu={hideHeader}
          headerEnd={headerEnd}
          empty={starters}
          pinnedBanner={pinnedBanner}
          suppressFollowups={isHome ? homeController.state.phase === "ambiguous" : hasProposedSwarm}
          beforeSend={beforeSend}
          onSendSuccess={onSendSuccess}
          aboveComposer={
            isHome ? (
              <HomeProjectRequestCard
                state={homeController.state}
                isLocked={homeController.isLocked}
                onConfirmCandidate={homeController.confirmCandidate}
                onDismiss={homeController.dismiss}
              />
            ) : (
              <>
                {projectId ? (
                  <SwarmApproval projectId={projectId} updatedAt={session.updatedAt} />
                ) : null}
                <PmWorkTasksMobileTrigger sessionId={session.id} />
              </>
            )
          }
          belowHeader={isHome ? homeTargetBar : undefined}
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
      className="flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto scroll-thin overscroll-y-contain"
      data-testid="role-chat-start"
      onCompositionStart={() => setComposingState({ key: activeDraftKey, active: true })}
      onCompositionEnd={() => setComposingState({ key: activeDraftKey, active: false })}
    >
      {showHeader && (
        <header
          data-chat-header="true"
          data-mobile-topbar="true"
          className="flex h-[52px] shrink-0 items-center gap-2 border-b border-[var(--line)] bg-[var(--bg)] px-2 max-md:h-12 md:pr-3 md:pl-6"
        >
          <MobileNavButton />
          <h1 className="truncate text-[length:var(--t-body)] font-semibold text-[var(--fg)] max-md:flex-1 max-md:text-center max-md:text-[length:var(--t-title)]">
            {role === "orchestrator"
              ? t("role.newChat")
              : t("role.projectPmTitle", { project: project?.name ?? t("role.projectFallback") })}
          </h1>
          {project?.name && role !== "orchestrator" && (
            <span className="shrink-0 text-[length:var(--t-ui)] font-normal text-[var(--fg4)] max-md:hidden">
              {project.name}
            </span>
          )}
          {headerEnd ? (
            <div className="ml-auto flex min-w-0 shrink-0 items-center">{headerEnd}</div>
          ) : (
            <span aria-hidden="true" className="hidden w-11 shrink-0 max-md:block" />
          )}
        </header>
      )}
      {homeTargetBar}
      <div
        className="flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto scroll-py-3 scroll-thin sm:min-h-28"
        data-testid="role-chat-starters"
      >
        {isHome ? (
          <div className="mx-auto mt-auto flex w-full max-w-[var(--sz-composer-max-width)] shrink-0 flex-col px-[var(--s6u)] pt-[var(--s4u)] pb-[var(--s6u)] max-sm:px-[var(--s4u)]">
            {starters}
          </div>
        ) : (
          starters
        )}
      </div>
      <div className="role-chat-composer-wrap shrink-0">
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
    </div>
  );
}
