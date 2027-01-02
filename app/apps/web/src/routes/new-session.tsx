import type { AutonomyLevel, NewTaskHeadroomSelection, UserInputInit } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ChevronDown, ClipboardList, FolderX, MessageSquareText, PanelRight } from "lucide-react";
import { useCallback, useId, useMemo, useRef, useState } from "react";
import { EmptyState } from "@/components/common/bits";
import { Composer } from "@/components/composer/composer";
import { canSendDraft } from "@/components/composer/composer-box";
import { DraftOptions } from "@/components/composer/draft-options";
import {
  canCycleEffort,
  createEffortCycleGuard,
  nextEffortLevel,
} from "@/components/composer/effort-shortcut";
import {
  effectiveEffort,
  resolvedEfforts,
  resolveModel,
  speedTierLabel,
  speedTiers,
} from "@/components/composer/model-picker/logic";
import { NaraOverviewCard, NaraRightStack } from "@/components/nara";
import { NewSessionStarters } from "@/components/new-session-starters";
import { useRoleSession } from "@/components/orchestration/role-chat";
import { ConflictCard } from "@/components/project/conflict-card";
import {
  DraftPolicyDetails,
  DraftPolicyNotice,
  type PolicyDetails,
} from "@/components/project/draft-policy-notice";
import { NewSessionHeader } from "@/components/project/new-session-header";
import {
  evaluateProjectSkillTrust,
  isSlashSkillAllowedForProject,
  NewSessionSkillPicker,
} from "@/components/project/project-skills-approval";
import {
  ProviderHeadroom,
  type ProviderHeadroomHandle,
} from "@/components/project/provider-headroom";
import { useDraftPolicy } from "@/components/project/use-draft-policy";
import { useStartDraft } from "@/components/project/use-start-draft";
import { MaterialDraftBanner, ProjectMaterialsPanel } from "@/components/project-materials-panel";
import {
  ExcludedMemoryHoldBanner,
  NextChatMemories,
  QuoteDraftBanner,
} from "@/components/recall/recall-panels";
import { HostLocationRow } from "@/components/shell/host-location-row";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { WorktreeConflictNotice } from "@/components/thread/worktree-conflict-notice";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { isBillingInactive } from "@/lib/account-rotation";
import { useApiOrigin, useClient } from "@/lib/api";
import { useProviderAccountsList } from "@/lib/api/provider-accounts-api";
import { useCapNote, useOwnerCap } from "@/lib/autonomy-cap";
import { useI18n } from "@/lib/i18n";
import {
  applyHeadroomProvider,
  normalizeHeadroomProvider,
  resolveDraftChoice,
} from "@/lib/new-session";
import { getStarterCopy, resolveStarterBlockKind } from "@/lib/new-session-starters";
import { isGeneralProject } from "@/lib/project-mode";
import {
  useEnabledProviders,
  useOptionalSnapshotData,
  useProject,
  useProjectChecks,
  useSnapshotData,
} from "@/lib/queries";
import {
  type RecallSendCheck,
  recallSendBlock,
  sendableExcludes,
  useQuoteChecks,
  useRecallGate,
  useRecallMemories,
  verifyRecallForSend,
} from "@/lib/recall";
import { cn } from "@/lib/utils";
import { useViewport, useWindowWidth } from "@/lib/viewport";
import { OrchestratorChatView } from "@/routes/session";
import {
  draftActionAllowed,
  getDraft,
  newSessionDraftKey,
  useComposerStore,
} from "@/stores/composer";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { getNewSessionDraft, useNewSessionStore } from "@/stores/new-session";

/**
 * New session (§13): a draft that looks and works like a session, with the session composer
 * (pickers, attachments, `@` and `/`, the send keys). Nothing exists until the first send starts
 * the session; the draft (text, options, work key) is kept in the browser until then.
 */
export function ProjectlessNewSessionPage() {
  const { t } = useI18n();
  const { phone } = useViewport();
  const viewportWidth = useWindowWidth();
  const rightOpen = useLayoutStore((s) => s.rightOpen);
  const toggleRight = useLayoutStore((s) => s.toggleRight);
  const hasSession = Boolean(useRoleSession("orchestrator", null));
  const [narrowThreadOpen, setNarrowThreadOpen] = useState(false);
  const canDockRight = !phone && viewportWidth >= 1180;
  const threadOpen = canDockRight ? rightOpen : narrowThreadOpen;

  if (hasSession) {
    return (
      <div
        data-testid="new-session-projectless-page"
        className="relative flex min-h-0 flex-1 flex-col overflow-hidden"
      >
        <OrchestratorChatView />
      </div>
    );
  }

  const toggleThread = () => {
    if (canDockRight) toggleRight();
    else setNarrowThreadOpen((prev) => !prev);
  };

  const threadLabel = t("newChat.thread");
  const panelLabel = t("newChat.workPanel");
  const panelDisabledReason = t("newChat.workPanelDisabled");

  const threadColumn = (
    <aside
      data-testid="new-chat-thread-column"
      aria-label={threadLabel}
      className={cn(
        "flex min-h-0 flex-col overflow-y-auto border-l border-[var(--line)] bg-[var(--bg)] scroll-thin",
        canDockRight
          ? "w-[280px] shrink-0"
          : "absolute inset-y-0 right-0 z-30 w-[min(280px,100%)] shadow-[var(--lift-3)]",
      )}
    >
      <div className="flex flex-col gap-[var(--s1_5u)] p-[var(--s4u)]">
        <div className="flex items-center justify-between gap-[var(--s2u)]">
          <span className="truncate text-[length:var(--t-body)] font-semibold text-[var(--fg)]">
            {t("nav.newChat")}
          </span>
          <span className="inline-flex shrink-0 items-center gap-[var(--s1_5u)] text-[length:var(--t-2xs)] text-[var(--fg3)]">
            <span aria-hidden="true" className="size-1.5 rounded-full bg-[var(--fg3)]" />
            <span>{t("newChat.beforeStart")}</span>
          </span>
        </div>
        <HostLocationRow hideKind className="px-0" />
      </div>

      <div className="flex flex-col gap-[var(--s2u)] border-t border-[var(--line)] p-[var(--s4u)]">
        <div className="flex items-center gap-[var(--s2u)]">
          <ClipboardList className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="text-[length:var(--t-body)] font-medium text-[var(--fg)]">
            {t("newChat.tasks")}
          </span>
          <span className="ml-auto text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {t("newChat.tasksNone")}
          </span>
        </div>
        <p className="text-[length:var(--t-ui)] text-[var(--fg3)]">{t("newChat.tasksEmpty")}</p>
      </div>
    </aside>
  );

  return (
    <div
      data-testid="new-session-projectless-page"
      className="relative flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--bg)]"
    >
      <header
        data-chat-header="true"
        data-mobile-topbar="true"
        className="flex h-[52px] shrink-0 items-center gap-[var(--s2u)] border-b border-[var(--line)] bg-[var(--bg)] px-[var(--s2u)] max-md:h-12 md:pr-[var(--s3u)] md:pl-[var(--s6u)]"
      >
        <MobileNavButton />
        <h1 className="truncate text-[length:var(--t-body)] font-semibold text-[var(--fg)] max-md:flex-1 max-md:text-center max-md:text-[length:var(--t-title)]">
          {t("role.newChat")}
        </h1>
        <div className="ml-auto flex shrink-0 items-center gap-[var(--s1_5u)]">
          <Tooltip>
            <TooltipTrigger asChild>
              <button
                type="button"
                aria-disabled="true"
                data-testid="new-chat-panel-btn"
                aria-label={panelLabel}
                title={panelDisabledReason}
                onClick={(e) => e.preventDefault()}
                className="nara-focus-inset grid size-8 shrink-0 cursor-not-allowed place-items-center rounded-[var(--r-md)] text-[var(--fg4)] opacity-60 max-md:size-[var(--sz-control-lg)]"
              >
                <PanelRight className="size-4" aria-hidden="true" />
              </button>
            </TooltipTrigger>
            <TooltipContent>{panelDisabledReason}</TooltipContent>
          </Tooltip>
          <button
            type="button"
            data-testid="new-chat-thread-toggle"
            aria-label={threadLabel}
            title={threadLabel}
            aria-pressed={threadOpen}
            onClick={toggleThread}
            className={cn(
              "nara-focus-inset inline-flex h-8 shrink-0 items-center justify-center gap-[var(--s1_5u)] rounded-[var(--r-md)] border px-[var(--s2_5u)] text-[length:var(--t-ui)] font-medium transition-colors max-md:h-[var(--sz-control-lg)] max-md:min-w-[var(--sz-control-lg)] max-sm:px-0",
              threadOpen
                ? "border-[var(--line)] bg-[var(--s2)] text-[var(--fg)]"
                : "border-transparent text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
            )}
          >
            <MessageSquareText className="size-4 shrink-0" aria-hidden="true" />
            <span className="max-sm:hidden">{threadLabel}</span>
          </button>
        </div>
      </header>

      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        <div
          data-nara-content-slot="true"
          className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden"
        >
          <OrchestratorChatView hideHeader />
        </div>
        {!canDockRight && narrowThreadOpen && (
          <button
            type="button"
            aria-label={t("newChat.closeThread")}
            onClick={() => setNarrowThreadOpen(false)}
            className="absolute inset-0 z-20 cursor-default bg-[var(--sheet-scrim)]"
          />
        )}
        {threadOpen && threadColumn}
      </div>
    </div>
  );
}

export function NewSessionPage({ projectId }: { projectId: string }) {
  const loaded = useSnapshotData(() => true, false);
  const project = useProject(projectId);
  const providers = useEnabledProviders();
  const providerDescriptors = useOptionalSnapshotData((s) => s.providers, undefined);
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const generalProject = isGeneralProject(project, capabilities);
  const { lang, t } = useI18n();
  const { drawerNav, phone } = useViewport();
  const viewportWidth = useWindowWidth();
  const rightOpen = useLayoutStore((s) => s.rightOpen);
  const showRightHost = !phone && viewportWidth >= 1180 && rightOpen;
  const starterCopy = useMemo(() => getStarterCopy(lang), [lang]);
  const draftKey = newSessionDraftKey(projectId);
  const draftEffortGuardRef = useRef(createEffortCycleGuard(draftKey));
  const auth = useConnectionStore((s) => s.auth);
  const checkingDrafts = useConnectionStore((s) => s.checkingDrafts);
  const draftEpoch = useComposerDraftAuthEpoch();
  const hostMode = useConnectionStore((s) => s.hostMode);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId ?? "");
  const accountScope = useConnectionStore((s) => s.accountScope ?? "");
  const apiOrigin = useApiOrigin();
  const capNote = useCapNote(useOwnerCap());
  const defaultAutonomy = useSnapshotData<AutonomyLevel>(
    (s) => s.settings.autonomy.default,
    "auto",
  );
  // Settings → Providers → Agent sessions: provider, model and effort.
  const agent = useSnapshotData((s) => s.settings.providers.agent, null);
  const draft = useNewSessionStore((s) => getNewSessionDraft(s, projectId));
  const { setChoice, setMaterialRef, setPinnedSkills, setWorkKey, togglePinnedSkill } =
    useNewSessionStore.getState();
  const accounts = useProviderAccountsList().data?.accounts;
  const billingStopped = Boolean(
    accounts?.some((item) => item.account.id === draft.choice.accountId && isBillingInactive(item)),
  );
  const liveChoice = useMemo(
    () => (billingStopped ? { ...draft.choice, accountId: null } : draft.choice),
    [billingStopped, draft.choice],
  );
  const resolved = useMemo(
    () =>
      resolveDraftChoice(liveChoice, {
        providers,
        project,
        agent,
        defaultAutonomy,
      }),
    [liveChoice, providers, project, agent, defaultAutonomy],
  );
  const policy = useDraftPolicy(
    projectId,
    resolved,
    liveChoice.provider ?? project?.defaultProvider ?? agent?.provider,
    !!project,
  );
  const quoteGate = useRecallGate("sessions.conversation_quote");
  const quoteRefs = draft.quoteRefs ?? [];
  const quoteChecks = useQuoteChecks(quoteRefs);
  const quotesReady = quoteChecks.every((check) => check.state === "ok");
  const { gate: memoryGate, memories } = useRecallMemories(projectId);
  const memoryPlan = memories.data?.nextSession;
  const memoryState = memories.isError ? "error" : memories.isSuccess ? "ready" : "loading";
  const wantedExcludes = draft.excludedMemoryIds ?? [];
  const excludeMemoryIds = memoryGate.ok
    ? sendableExcludes(wantedExcludes, memoryPlan?.memoryIds)
    : [];
  const excludesReady = !memoryGate.ok || wantedExcludes.length === 0 || memoryState === "ready";
  const client = useClient();
  const queryClient = useQueryClient();
  const projectSkillsQuery = useQuery({
    queryKey: ["agent-config-skills", projectId, "project-trust"],
    queryFn: () => client.agentConfig.listSkills(projectId),
    retry: false,
    staleTime: 30_000,
  });
  const projectSkillTrust = useMemo(
    () =>
      evaluateProjectSkillTrust(
        projectSkillsQuery.data,
        projectSkillsQuery.isError || projectSkillsQuery.isPending,
      ),
    [projectSkillsQuery.data, projectSkillsQuery.isError, projectSkillsQuery.isPending],
  );
  const check: RecallSendCheck = {
    refs: quoteRefs,
    quoteGate,
    excludes: wantedExcludes,
    memoryGate,
    memoryState,
  };
  const verifyRecall = quoteGate.ok
    ? () => verifyRecallForSend(client, queryClient, check)
    : async () => recallSendBlock(check);
  const [headroomState, setHeadroomState] = useState<{
    projectId: string;
    selection: NewTaskHeadroomSelection | null;
  }>({ projectId, selection: null });
  const controlsId = useId();
  const [details, setDetails] = useState<
    (PolicyDetails & { projectId: string; epoch: number }) | null
  >(null);
  const [picked, setPicked] = useState<{
    projectId: string;
    model: string;
    provider: string;
    account: string;
    epoch: number;
  } | null>(null);
  const [panel, setPanel] = useState<{ projectId: string; name: "settings" | "tools" } | null>(
    null,
  );
  const openPanel = panel?.projectId === projectId ? panel.name : null;
  const settingsPanel = useRef<HTMLDivElement>(null);
  const headroomRef = useRef<ProviderHeadroomHandle | null>(null);
  const activeHeadroomSelection =
    headroomState.projectId === projectId && !billingStopped ? headroomState.selection : null;
  const clearHeadroomSelection = useCallback(() => {
    setHeadroomState({ projectId, selection: null });
  }, [projectId]);
  const start = useStartDraft(
    projectId,
    resolved,
    draft.workKey,
    policy,
    {
      quoteRefs,
      excludeMemoryIds,
      verify: verifyRecall,
    },
    {
      selection: activeHeadroomSelection,
      onInvalidated: clearHeadroomSelection,
    },
  );
  const checks = useProjectChecks(projectId);
  const [composingProjectId, setComposingProjectId] = useState<string | null>(null);
  const draftRoot = useRef<HTMLDivElement>(null);
  const detailsButton = useRef<HTMLButtonElement>(null);
  const activeProjectIdRef = useRef(projectId);
  const pageEpochRef = useRef(1);
  const permissionGenerationRef = useRef(1);
  const prevPermissionSigRef = useRef("");
  const composingProjectIdRef = useRef<string | null>(null);
  const starterPress = useRef<string | null>(null);

  if (activeProjectIdRef.current !== projectId) {
    activeProjectIdRef.current = projectId;
    pageEpochRef.current += 1;
    permissionGenerationRef.current += 1;
  }

  if (details && (details.projectId !== projectId || details.epoch !== draftEpoch)) {
    setDetails(null);
  }
  if (picked && (picked.projectId !== projectId || picked.epoch !== draftEpoch)) {
    setPicked(null);
  }

  const draftResolvedModel = resolveModel(resolved.provider, resolved.model);
  const { levels: draftEffortLevels, defaultEffort: draftDefaultEffort } = resolvedEfforts(
    resolved.provider,
    draftResolvedModel,
  );
  const currentDraftEffort = effectiveEffort(
    draftEffortLevels,
    resolved.effort,
    draftDefaultEffort,
  );
  const draftEffortTargetKey = `new:${projectId}|${resolved.provider?.id ?? ""}|${resolved.model ?? ""}`;
  const narrowed = policy.permissionScope.status === "confirmed" && policy.permissionScope.narrowed;
  const blockKind = project
    ? resolveStarterBlockKind({
        policyMessage: policy.message,
        authLocked: auth === "unauthorized" || checkingDrafts,
        killSwitch: project.killSwitch,
        archived: project.archivedAt !== null,
        hostHeld: hostMode !== "normal",
        hasProvider: resolved.provider !== null,
      })
    : null;

  const blockedNotice =
    blockKind && blockKind !== "policy_blocked" ? starterCopy.blockNotices[blockKind] : null;
  const showPicked =
    picked?.projectId === projectId &&
    picked.provider === resolved.provider?.id &&
    picked.model === resolved.model &&
    picked.account === (resolved.accountId ?? "default") &&
    openPanel !== "settings" &&
    !policy.message;

  const permissionSig = [
    projectId,
    draftEpoch,
    blockKind ?? "ok",
    auth,
    checkingDrafts,
    hostMode,
    project?.killSwitch ? "1" : "0",
    project?.archivedAt ?? "",
    resolved.provider?.id ?? "",
    resolved.model ?? "",
    resolved.accountId ?? "",
    resolved.autonomy,
    start.sending ? "1" : "0",
    start.conflict ? "1" : "0",
  ].join("|");
  if (prevPermissionSigRef.current !== permissionSig) {
    prevPermissionSigRef.current = permissionSig;
    permissionGenerationRef.current += 1;
  }

  const blockKindRef = useRef(blockKind);
  blockKindRef.current = blockKind;
  composingProjectIdRef.current = composingProjectId;

  const activeComposing = composingProjectId === projectId;
  const capturedEpoch = pageEpochRef.current;
  const capturedGeneration = permissionGenerationRef.current;

  const handleSend = (input: UserInputInit) => {
    if (!draftRoot.current) return;
    if (activeProjectIdRef.current !== projectId) return;
    if (pageEpochRef.current !== capturedEpoch) return;
    if (permissionGenerationRef.current !== capturedGeneration) return;
    if (composingProjectIdRef.current === projectId) return;
    if (blockKindRef.current !== null) return;
    if (!draftActionAllowed(draftEpoch)) return;
    if (!project || project.archivedAt !== null || project.killSwitch) return;
    if (!quotesReady || !excludesReady) return;
    const liveDraft = getDraft(useComposerStore.getState(), draftKey);
    if (!canSendDraft(liveDraft)) return;
    start.send(input);
  };

  // Nothing until the snapshot has loaded, so a cold start never flashes "not found".
  if (!loaded) return null;
  if (!project) {
    return (
      <EmptyState icon={<FolderX />} title={t("newSession.notFoundTitle")} className="flex-1">
        {t("newSession.notFoundBody")}
      </EmptyState>
    );
  }

  return (
    <div
      ref={draftRoot}
      inert={checkingDrafts}
      data-nara-stack-host={showRightHost ? "true" : undefined}
      className="relative flex min-h-0 flex-1 flex-col overflow-hidden"
      data-testid="new-session"
      data-project-id={project.id}
      onMouseDownCapture={(event) => {
        if (!(event.target instanceof Element)) return;
        if (event.detail === 1) {
          starterPress.current = event.target.closest("[data-starter-example]") ? project.id : null;
          return;
        }
        if (event.detail < 2 || starterPress.current !== project.id) return;
        const focused = event.currentTarget.ownerDocument.activeElement;
        if (focused?.matches("[data-composer-editor]") && event.currentTarget.contains(focused)) {
          event.preventDefault();
        } else {
          starterPress.current = null;
        }
      }}
      onClickCapture={(event) => {
        if (event.detail >= 2 && starterPress.current === project.id) {
          event.preventDefault();
          event.stopPropagation();
        }
      }}
      onCompositionStart={() => setComposingProjectId(projectId)}
      onCompositionEnd={() => setComposingProjectId(null)}
    >
      <div
        data-nara-content-slot="true"
        className="new-session-content flex min-h-0 flex-1 flex-col overflow-y-auto"
      >
        <NewSessionHeader
          project={project}
          workKey={draft.workKey}
          onWorkKey={(key) => {
            if (key.trim().length > 0) {
              clearHeadroomSelection();
            }
            setWorkKey(projectId, key);
          }}
        />
        <div className="new-session-body flex min-w-0 flex-1 flex-col overflow-y-auto px-[var(--s4u)] scroll-thin sm:px-[var(--s6u)]">
          <div
            className="mx-auto flex w-full shrink-0 flex-col items-center text-center"
            data-expanded={openPanel !== null}
          >
            <div className="new-session-intro flex max-w-full items-center">
              <h2 className="font-semibold text-[var(--fg)]">{t("pm.title")}</h2>
              <div className="flex max-w-full flex-wrap items-center justify-center gap-[var(--s1u)]">
                {(["settings", "tools"] as const).map((name) => (
                  <Button
                    key={name}
                    type="button"
                    variant="ghost"
                    size="sm"
                    className="text-xs"
                    data-testid={
                      name === "settings"
                        ? "new-session-settings-toggle"
                        : "new-session-tools-toggle"
                    }
                    aria-expanded={openPanel === name}
                    aria-controls={`${controlsId}${name}`}
                    onClick={() => setPanel(openPanel === name ? null : { projectId, name })}
                  >
                    {name === "settings"
                      ? t("newSession.taskSettings")
                      : t("newSession.startTools")}
                    <ChevronDown
                      aria-hidden="true"
                      className={cn(openPanel === name && "rotate-180")}
                    />
                  </Button>
                ))}
              </div>
            </div>
            {showPicked && (
              <span
                role="status"
                data-testid="new-session-picked-model"
                className="max-w-full wrap-anywhere text-xs text-[var(--fg2)]"
              >
                {picked.model} · {picked.account}
              </span>
            )}
            <WorktreeConflictNotice
              projectId={project.id}
              className="mt-[var(--s2u)] w-full rounded-[var(--r-md)] border border-[var(--line)]"
            />
            {openPanel !== "settings" && (narrowed || activeHeadroomSelection) && (
              <p className="mt-[var(--s2u)] text-xs text-[var(--fg2)]">
                {policy.permissionScope.status === "confirmed" &&
                  policy.permissionScope.narrowed &&
                  t("composer.capLowers", {
                    level: t(`composer.level.${policy.permissionScope.effectiveAutonomy}`),
                  })}
                {activeHeadroomSelection && (
                  <span className="block">{t("newSession.usageChoice")}</span>
                )}
              </p>
            )}
            <div
              ref={settingsPanel}
              className="w-full min-w-0 wrap-anywhere"
              id={`${controlsId}settings`}
              hidden={openPanel !== "settings"}
            >
              <p className="mt-3 text-[length:var(--t-body)] leading-[1.55] text-[var(--fg3)]">
                {project.isGitRepo === false
                  ? t("newSession.descRepoRoot")
                  : resolved.workspace === "repo_root"
                    ? t("newSession.descProjectFolder")
                    : t("newSession.descWorktree")}
              </p>
              <div className="mt-2 flex flex-wrap items-center justify-center gap-2 text-[length:var(--t-2xs)] text-[var(--fg4)]">
                <span data-testid="new-session-canvas-project" data-project-id={project.id}>
                  {project.name}
                </span>
                <Link
                  to="/new"
                  data-testid="new-session-projectless"
                  className="nara-focus-inset underline-offset-2 hover:text-[var(--fg2)] hover:underline"
                >
                  {t("nav.projectless")}
                </Link>
              </div>
              <div
                data-testid="new-session-preflight"
                className="mt-3 flex flex-wrap items-center justify-center gap-2"
              >
                <span className="chip t-3xs font-mono" data-preflight="location">
                  {resolved.workspace === "repo_root"
                    ? t("newSession.projectFolder")
                    : t("newSession.newWorktree")}
                </span>
                <span className="chip t-3xs font-mono" data-preflight="model">
                  {resolved.provider
                    ? `${resolved.model === "default" ? t("composer.model.defaultShort") : (resolved.model ?? resolved.provider.displayName)}${resolved.effort ? ` · ${t(`composer.effort.${resolved.effort}`)}` : ""}${resolved.serviceTier ? ` · ${speedTierLabel(resolved.serviceTier, speedTiers(resolveModel(resolved.provider, resolved.model).model), lang)}` : ""}`
                    : t("newSession.noProvider")}
                </span>
                <span className="chip t-3xs font-mono" data-preflight="permission">
                  {client.kind === "mock"
                    ? `${t(`composer.level.${resolved.autonomy}`)}${capNote(resolved.autonomy) ? ` · ${capNote(resolved.autonomy)}` : ""}`
                    : policy.permissionScope.status === "confirmed"
                      ? `${t(`composer.level.${policy.permissionScope.requestedAutonomy}`)}${policy.permissionScope.narrowed ? ` · ${t("composer.capLowers", { level: t(`composer.level.${policy.permissionScope.effectiveAutonomy}`) })}` : ""}`
                      : policy.permissionScope.status === "denied"
                        ? `${t(`composer.level.${policy.permissionScope.requestedAutonomy}`)} · ${t("settings.permScope.badge.denied")}`
                        : `${t(`composer.level.${resolved.autonomy}`)} · ${t("settings.permScope.value.unconfirmed")}`}
                </span>
                <span
                  className={
                    resolved.planMode
                      ? "chip t-3xs font-mono text-[var(--fg)] [box-shadow:inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line-2)]"
                      : "chip t-3xs font-mono text-[var(--fg3)]"
                  }
                  data-preflight="plan"
                  data-active={resolved.planMode || undefined}
                >
                  {resolved.planMode ? t("newSession.planFirst") : t("newSession.planOff")}
                </span>
                <span
                  className={
                    resolved.untilChecksPass
                      ? "chip t-3xs font-mono text-[var(--fg)] [box-shadow:inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line-2)]"
                      : "chip t-3xs font-mono text-[var(--fg3)]"
                  }
                  data-preflight="checks"
                  data-active={resolved.untilChecksPass || undefined}
                >
                  {resolved.untilChecksPass
                    ? t("newSession.checksCount", { rounds: resolved.checkRounds })
                    : t("newSession.checksOff")}
                </span>
              </div>
              <ProviderHeadroom
                ref={headroomRef}
                key={`headroom-${project.id}`}
                projectId={project.id}
                providers={providers}
                currentAccountId={resolved.accountId ?? null}
                appliedSelection={activeHeadroomSelection}
                hasWorkKey={draft.workKey.trim().length > 0}
                disabled={start.sending || Boolean(start.conflict)}
                onApply={(selection) => {
                  const targetNorm = normalizeHeadroomProvider(
                    selection.provider,
                    providerDescriptors,
                  );
                  const matchedProvider = providers.find(
                    (p) => normalizeHeadroomProvider(p.id, providerDescriptors) === targetNorm,
                  );
                  const nextProviderId = matchedProvider?.id ?? selection.provider;
                  const nextChoice = applyHeadroomProvider(
                    liveChoice,
                    nextProviderId,
                    resolved.provider?.id ?? null,
                    providerDescriptors,
                  );
                  setChoice(projectId, nextChoice);
                  setHeadroomState({ projectId, selection });
                  start.clearStartNotice();
                }}
                onClearSelection={() => {
                  clearHeadroomSelection();
                }}
                onKeepCurrent={() => {
                  clearHeadroomSelection();
                  start.clearStartNotice();
                }}
              />
            </div>
            <div
              id={`${controlsId}tools`}
              className="w-full min-w-0"
              hidden={openPanel !== "tools"}
            >
              <NewSessionStarters
                key={project.id}
                project={project}
                lang={lang}
                supportsSlashCommands={resolved.provider !== null}
                isComposing={activeComposing}
                hasConflict={Boolean(start.conflict)}
                sending={start.sending}
                blockKind={blockKind}
                draftEpoch={draftEpoch}
                liveStarterIssue={draft.starterIssue ?? null}
                selectedMaterial={draft.materialRef ?? null}
                permissionGeneration={capturedGeneration}
                onDraftIssueChanged={start.clearIssueBlocked}
              />
              <ProjectMaterialsPanel
                key={`materials-${project.id}`}
                project={project}
                draftKey={draftKey}
                lang={lang}
                isComposing={activeComposing}
                disabled={blockKind !== null || start.sending || Boolean(start.conflict)}
                selectedMaterial={draft.materialRef ?? null}
                onSelectMaterial={(material) => {
                  setMaterialRef(projectId, material);
                  start.clearMaterialBlocked();
                }}
                testIdPrefix="new-session-materials"
              />
            </div>
            <div
              className="w-full min-w-0"
              hidden={
                openPanel !== "tools" &&
                !memoryPlan?.memoryIds.length &&
                !memoryPlan?.skipped.length &&
                (memoryGate.ok || quoteRefs.length === 0) &&
                !(memories.isFetching && !memories.data && memories.errorUpdateCount > 0) &&
                !wantedExcludes.length &&
                !memories.isError
              }
            >
              <NextChatMemories
                projectId={project.id}
                excluded={draft.excludedMemoryIds ?? []}
                busy={start.sending}
              />
            </div>
          </div>
        </div>
        {start.conflict && (
          <div className="mx-auto w-full max-w-215 px-3 pb-4 sm:px-6">
            <ConflictCard
              conflict={start.conflict}
              decideWith={start.decide}
              onResolved={start.onConflictResolved}
              startBlocked={start.startBlocked}
              replace
            />
          </div>
        )}
        <div className="w-full px-3 sm:px-6">
          <NewSessionSkillPicker
            key={`skills-${project.id}`}
            projectId={project.id}
            provider={resolved.provider?.id ?? null}
            selectedSkills={draft.pinnedSkills ?? []}
            disabled={blockKind !== null || start.sending || Boolean(start.conflict)}
            onToggleSkill={(skillId) => togglePinnedSkill(projectId, skillId)}
            onPruneBlockedSkills={(nextSkills) => setPinnedSkills(projectId, nextSkills)}
          />
        </div>
        <Composer
          draftKey={newSessionDraftKey(projectId)}
          source={{
            kind: "project",
            projectId,
            provider: resolved.provider?.id ?? null,
            allowBots: generalProject,
          }}
          placeholder={t("newSession.placeholder")}
          newConversation
          focusOnMount={!drawerNav}
          selectedSkills={draft.pinnedSkills}
          onRemoveSkill={(skillId) => togglePinnedSkill(projectId, skillId)}
          canPromoteSkill={(skillId) => isSlashSkillAllowedForProject(skillId, projectSkillTrust)}
          onPromoteInlineSkills={(nextSkillIds, nextText) => {
            setPinnedSkills(projectId, nextSkillIds);
            useComposerStore.getState().setText(draftKey, nextText);
          }}
          effortCycle={{
            enabled: canCycleEffort({
              focused: true,
              overlayOwner: "none",
              imeComposing: false,
              locked: Boolean(start.sending || blockKind !== null),
              rawTextLength: 0,
              attachmentCount: 0,
              pendingAttachmentCount: 0,
              selectionCollapsed: true,
              pendingChange: false,
              levels: draftEffortLevels,
              currentEffort: currentDraftEffort,
            }),
            onCycle: () => {
              const next = nextEffortLevel(draftEffortLevels, currentDraftEffort);
              if (!next) return;
              draftEffortGuardRef.current.syncTarget(draftEffortTargetKey);
              const token = draftEffortGuardRef.current.beginPress();
              if (!token) return;
              setChoice(projectId, { ...liveChoice, effort: next });
              draftEffortGuardRef.current.settle(token);
            },
            onKeyUp: () => draftEffortGuardRef.current.releaseKey(),
            onBlur: () => draftEffortGuardRef.current.blur(),
          }}
          options={
            <DraftOptions
              providers={providers}
              accounts={policy.accounts}
              projectDefaultAccounts={project?.defaultAccounts}
              choice={liveChoice}
              resolved={resolved}
              checks={checks}
              projectPath={project.path}
              sending={start.sending || blockKind !== null}
              onChange={(choice) => {
                const prevProvider = liveChoice.provider ?? resolved.provider?.id ?? null;
                const nextProvider = choice.provider ?? resolved.provider?.id ?? null;
                const prevAccount = liveChoice.accountId ?? resolved.accountId ?? null;
                const nextAccount = choice.accountId ?? null;
                if (prevProvider !== nextProvider || prevAccount !== nextAccount) {
                  clearHeadroomSelection();
                  start.clearStartNotice();
                }
                setChoice(projectId, choice);
              }}
            />
          }
          pinnedBanner={
            blockedNotice ||
            policy.message ||
            start.startNotice ||
            start.issueBlocked ||
            draft.starterIssue ||
            start.materialBlocked ||
            draft.materialRef ||
            quoteChecks.length > 0 ||
            !excludesReady ||
            start.recallBlocked ? (
              <div className="flex flex-col divide-y divide-[var(--line)]">
                {!excludesReady && <ExcludedMemoryHoldBanner memories={memories} />}
                {start.startNotice && (
                  <div
                    role="status"
                    data-testid="new-session-start-notice"
                    data-notice-kind={start.startNotice.kind}
                    className="flex flex-wrap items-center justify-between gap-[var(--s2u)] px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--fg)]"
                  >
                    <div className="min-w-0 flex-1">
                      <p className="font-medium text-[var(--needs)]">
                        {start.startNotice.kind === "account_selection_required"
                          ? t("newSession.headroom.accountSelectionTitle")
                          : start.startNotice.kind === "invalid_headroom_selection"
                            ? t("newSession.headroom.invalidTitle")
                            : t("newSession.headroom.changedTitle")}
                      </p>
                      <p className="mt-0.5 text-[var(--fg2)]">
                        {start.startNotice.kind === "account_selection_required"
                          ? t("newSession.headroom.accountSelectionBody")
                          : start.startNotice.kind === "invalid_headroom_selection"
                            ? t("newSession.headroom.invalidBody")
                            : t("newSession.headroom.changedBody")}
                      </p>
                    </div>
                    {(start.startNotice.kind === "headroom_changed" ||
                      start.startNotice.kind === "invalid_headroom_selection") && (
                      <div className="flex shrink-0 flex-wrap items-center gap-2">
                        <button
                          type="button"
                          data-testid="headroom-recheck-from-notice-btn"
                          className="chip min-h-9 px-3 text-xs"
                          disabled={start.sending}
                          onClick={() => {
                            start.clearStartNotice();
                            setPanel({ projectId, name: "settings" });
                            headroomRef.current?.recheck();
                            requestAnimationFrame(() =>
                              settingsPanel.current?.scrollIntoView?.({ block: "end" }),
                            );
                          }}
                        >
                          {t("newSession.headroom.recheck")}
                        </button>
                      </div>
                    )}
                  </div>
                )}
                {blockedNotice && (
                  <div
                    role="status"
                    data-testid="new-session-blocked"
                    className="px-[var(--s3u)] py-[var(--s2u)] text-xs wrap-anywhere text-[var(--fg2)]"
                  >
                    {blockedNotice}
                  </div>
                )}
                <DraftPolicyNotice
                  policy={policy}
                  detailsRef={detailsButton}
                  onDetails={(content) => setDetails({ ...content, projectId, epoch: draftEpoch })}
                  sending={start.sending}
                  onSelect={({ provider, model, account }) => {
                    setPicked({ projectId, provider, model, account, epoch: draftEpoch });
                    clearHeadroomSelection();
                    start.clearStartNotice();
                    setChoice(projectId, {
                      ...liveChoice,
                      provider,
                      accountId: account === "default" ? null : account,
                      model,
                      effort: null,
                    });
                  }}
                />
                {start.issueBlocked && (
                  <div
                    role="status"
                    data-testid="starter-issue-send-blocked"
                    data-revalidation-status={start.issueBlocked.reason}
                    className="flex flex-wrap items-center justify-between gap-[var(--s2u)] px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--fg)]"
                  >
                    <div className="min-w-0 flex-1">
                      <p className="font-medium text-[var(--needs)]">
                        {starterCopy.issueSendBlockedTitle} (#{start.issueBlocked.issue.number})
                      </p>
                      <p className="mt-0.5 text-[var(--fg2)]">
                        {starterCopy.issueSendBlockedNotices[start.issueBlocked.reason]}
                      </p>
                    </div>
                    <div className="flex shrink-0 flex-wrap items-center gap-2">
                      <button
                        type="button"
                        data-testid="starter-issue-blocked-unlink"
                        className="chip min-h-11 px-3 text-xs"
                        disabled={start.sending}
                        onClick={start.unlinkStarterIssue}
                      >
                        {starterCopy.issueDraftUnlink}
                      </button>
                    </div>
                  </div>
                )}
                {!start.issueBlocked && draft.starterIssue && (
                  <div
                    role="status"
                    data-testid="starter-issue-draft-pill"
                    data-issue-number={draft.starterIssue.number}
                    className="flex flex-wrap items-center justify-between gap-[var(--s2u)] px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--fg2)]"
                  >
                    <span className="min-w-0 flex-1">
                      {starterCopy.issueDraftBanner(draft.starterIssue.number)}
                    </span>
                    <button
                      type="button"
                      data-testid="starter-issue-unlink"
                      className="chip min-h-11 px-3 text-xs"
                      disabled={start.sending}
                      onClick={start.unlinkStarterIssue}
                    >
                      {starterCopy.issueDraftUnlink}
                    </button>
                  </div>
                )}
                <QuoteDraftBanner
                  projectId={projectId}
                  checks={quoteChecks}
                  blocked={start.recallBlocked}
                  busy={start.sending}
                />
                <MaterialDraftBanner
                  lang={lang}
                  material={draft.materialRef ?? null}
                  blocked={start.materialBlocked}
                  busy={start.sending}
                  refreshing={start.refreshingMaterial}
                  onUnlink={start.unlinkMaterial}
                  onRefresh={() => void start.refreshMaterial()}
                  testIdPrefix="new-session-material"
                />
              </div>
            ) : null
          }
          hasOverflowOptions={resolved.provider !== null}
          sending={start.sending || blockKind !== null}
          onSend={handleSend}
        />
      </div>
      {details && details.projectId === projectId && details.epoch === draftEpoch && (
        <DraftPolicyDetails
          details={details}
          scopeKey={`${projectId}:${draftEpoch}:${apiOrigin}:${hostInstanceId}:${accountScope}`}
          onRecovered={() => {
            useComposerStore.getState().requestPendingFocus(draftKey, "install_origin_recovery");
            policy.refresh();
          }}
          focusTarget={() =>
            detailsButton.current ??
            draftRoot.current?.querySelector<HTMLElement>("[data-composer-editor]") ??
            null
          }
          recoveredFocusTarget={() =>
            draftRoot.current?.querySelector<HTMLElement>("[data-composer-editor]") ?? null
          }
          onClose={() => setDetails(null)}
        />
      )}
      {showRightHost && (
        <NaraRightStack>
          <NaraOverviewCard
            headerContent={
              <section
                data-overview-section="host-resources"
                className="flex flex-col gap-[var(--s2u)]"
              >
                <HostLocationRow />
              </section>
            }
            sections={[]}
            expandLabel={(count) => `더 보기 (${count})`}
            collapseLabel="접기"
          />
        </NaraRightStack>
      )}
    </div>
  );
}
