import {
  isSideChatSession,
  type MaterialRef,
  type Session,
  type UpdateSessionRequest,
  type UserInputInit,
} from "@codeden/contracts";
import { useIsMutating, useMutation, useQueryClient } from "@tanstack/react-query";
import { Archive, ArchiveRestore, ListPlus, Shield, Square, X, Zap } from "lucide-react";
import { type KeyboardEvent, type ReactNode, useCallback, useId, useRef, useState } from "react";
import { toast } from "sonner";
import {
  formatHomeProjectRequestError,
  type HomeProjectInterceptDecision,
  wasHomeProjectErrorShownInline,
} from "@/components/orchestration/home-project-request-controller";
import { Button } from "@/components/ui/button";
import { DropdownMenuLabel } from "@/components/ui/dropdown-menu";
import { usageKeys } from "@/components/usage/api";
import { type SendMode, useClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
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
} from "@/lib/offline-guard";
import { isGeneralProject } from "@/lib/project-mode";
import { useProjectArchived, useSnapshotData } from "@/lib/queries";
import { sendToSession } from "@/lib/send-to-session";
import { useSessionActions } from "@/lib/session-actions";
import { matchesCombo, shortcut } from "@/lib/shortcuts";
import { useOpenSideChat, useSideChatEntry } from "@/lib/side-chat";
import { cn } from "@/lib/utils";
import { latestTurnIdOf, useCompactionStatusStore } from "@/stores/compaction-status";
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
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";
import { useUiStore } from "@/stores/ui";
import {
  AccountUnavailableNotice,
  reportAccountUnavailable,
  useAccountBlocked,
} from "./account-unavailable";
import {
  ComposerBox,
  canSendDraft,
  composerPlaceholderKeys,
  draftInput,
  isSendKey,
} from "./composer-box";
import { ComposerSubmitButton } from "./composer-frame";
import {
  canCycleEffort,
  createEffortCycleGuard,
  detectEffortOverlayOwner,
  isExactShiftArrowUp,
  nextEffortLevel,
} from "./effort-shortcut";
import { type FollowupControl, FollowupSuggestionRow } from "./followup-suggestion";
import { effectiveEffort, resolvedEfforts, resolveModel } from "./model-picker/logic";
import {
  applySession,
  useAccountRecovery,
  useIsSwitchingAccount,
  useSessionOptionsKeys,
} from "./session-account";
import { SessionOptions } from "./session-options";
import { parseSideChatDraft } from "./side-chat-command";
import { SideChatMenuItem } from "./side-chat-item";
import { hasUnappliedTrailingSlashSkill, promoteInlineSlashSkills } from "./skill-selection";
import {
  COMPACT_FOCUS_MAX_BYTES,
  measureCompactFocusBytes,
  normalizeSlashCommandProvider,
  parseCompactSlashDraft,
} from "./slash-command-compat";
import { clearSubmittedDraft } from "./submitted-draft";
import { SuggestionMenu, suggestionOptionId, suggestionStatus } from "./suggestion-menu";
import { useComposerSuggestions } from "./use-composer-suggestions";
import type { SuggestionSource } from "./use-suggestions";

/**
 * The composer (§13): text, attachments, `@` mentions, `/` commands, the options slot (pickers),
 * queue or steer and stop while a turn runs, dictation and the send keys. The same component
 * serves a session (`SessionComposer`) and the New session draft, where nothing runs yet; the
 * draft lives in the composer store under `draftKey`, and `onSend` decides what sending does.
 */
export function Composer({
  draftKey,
  source,
  placeholder,
  options,
  hasOverflowOptions = false,
  contextSession,
  toolItems,
  pinnedBanner,
  selectedSkills,
  onRemoveSkill,
  onPromoteInlineSkills,
  canPromoteSkill,
  followup,
  focusOnMount,
  newConversation = false,
  running = false,
  stoppable = false,
  stopping = false,
  canSteer = false,
  readOnly = false,
  sending,
  effortCycle,
  onSend,
  onStop,
}: {
  draftKey: string;
  source: SuggestionSource;
  placeholder: string;
  options: ReactNode;
  hasOverflowOptions?: boolean;
  contextSession?: Session;
  toolItems?: ReactNode;
  pinnedBanner?: ReactNode;
  selectedSkills?: readonly string[];
  onRemoveSkill?: (skillId: string) => void;
  onPromoteInlineSkills?: (skillIds: readonly string[], nextText: string) => void;
  canPromoteSkill?: (skillId: string) => boolean;
  followup?: FollowupControl;
  focusOnMount?: boolean;
  newConversation?: boolean;
  running?: boolean;
  stoppable?: boolean;
  stopping?: boolean;
  canSteer?: boolean;
  readOnly?: boolean;
  sending: boolean;
  effortCycle?: {
    enabled: boolean;
    onCycle: () => void;
    onKeyUp?: () => void;
    onBlur?: () => void;
  };
  onSend: (input: UserInputInit, mode: SendMode) => void;
  onStop?: () => void;
}) {
  const { t } = useI18n();
  const draft = useComposerStore((s) => getDraft(s, draftKey));
  const [mode, setMode] = useState<Exclude<SendMode, "send">>("queue");
  const [pendingAttachmentCount, setPendingAttachmentCount] = useState(0);
  const { ref, setCaret, suggestions, pick } = useComposerSuggestions(
    draftKey,
    draft.text,
    source,
    {
      segments: draft.segments,
      attachments: draft.attachments,
    },
  );
  const listId = useId();
  const activeItem = suggestions.items[suggestions.active];
  const followupBlocked = useConnectionStore(
    (s) => s.disconnected || s.viewOnly || draftsLocked(s),
  );
  const [followupState, setFollowupState] = useState<{
    readonly signature: string;
    readonly index: number;
    readonly dismissed: boolean;
  }>({ signature: "", index: 0, dismissed: false });
  const followupList = followup?.suggestions ?? [];
  const followupSignature = followupList.map((item) => item.prompt).join("\0");
  if (followupState.signature !== followupSignature) {
    setFollowupState({ signature: followupSignature, index: 0, dismissed: false });
  }
  const followupIndex =
    followupState.signature === followupSignature && followupList.length > 0
      ? followupState.index % followupList.length
      : 0;
  const followupDismissed =
    followupState.signature === followupSignature && followupState.dismissed;
  const activeFollowup =
    followup &&
    followupList.length > 0 &&
    !running &&
    !sending &&
    !pinnedBanner &&
    !followupBlocked &&
    !suggestions.open &&
    !followupDismissed &&
    draft.text.length === 0 &&
    draft.attachments.length === 0
      ? (followupList[followupIndex] ?? null)
      : null;
  const setText = useComposerStore((s) => s.setText);
  const focusComposer = useComposerStore((s) => s.focus);

  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const writeBlocked = Boolean(readOnly) || viewOnly;
  const canSend = canSendDraft(draft);
  const submit = (override?: SendMode) => {
    if (!canSend || sending || writeBlocked || useConnectionStore.getState().viewOnly) return;
    onSend(draftInput(draft), override ?? (running ? (canSteer ? mode : "queue") : "send"));
  };

  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    if (e.nativeEvent.isComposing || e.keyCode === 229 || e.key === "Process") return;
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
      if (e.key === "Enter" || e.key === "Tab") {
        e.preventDefault();
        const s = suggestions.items[suggestions.active];
        if (s && !s.disabledReason && !s.withdrawn) pick(s.insert);
        return;
      }
    }
    if (activeFollowup && unmodified) {
      if (e.key === "Tab") {
        e.preventDefault();
        setText(draftKey, activeFollowup.prompt);
        focusComposer();
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        setFollowupState({ signature: followupSignature, index: followupIndex, dismissed: true });
        return;
      }
      if (followupList.length > 1 && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
        e.preventDefault();
        const delta = e.key === "ArrowDown" ? 1 : -1;
        setFollowupState({
          signature: followupSignature,
          index: (followupIndex + delta + followupList.length) % followupList.length,
          dismissed: false,
        });
        return;
      }
    }
    if (
      effortCycle?.enabled &&
      !activeFollowup &&
      isExactShiftArrowUp(e.nativeEvent) &&
      detectEffortOverlayOwner(suggestions.open) === "none" &&
      (typeof document === "undefined" || document.activeElement === ref.current) &&
      draft.text.length === 0 &&
      draft.attachments.length === 0 &&
      pendingAttachmentCount === 0 &&
      (typeof window === "undefined" || window.getSelection()?.isCollapsed !== false)
    ) {
      e.preventDefault();
      effortCycle.onCycle();
      return;
    }
    if (matchesCombo(e.nativeEvent, shortcut("stop").combo) && (running || stoppable) && onStop) {
      e.preventDefault();
      if (!e.repeat && !stopping && !writeBlocked && !useConnectionStore.getState().viewOnly) {
        onStop();
      }
      return;
    }
    if (isSendKey(e)) {
      e.preventDefault();
      if (e.repeat) return;
      submit(running && canSteer && (e.ctrlKey || e.metaKey) ? "steer" : undefined);
    }
  };

  const hasUnappliedSlash = hasUnappliedTrailingSlashSkill(draft.text);
  const inlinePromotion = hasUnappliedSlash
    ? promoteInlineSlashSkills(draft.text, selectedSkills ?? [], canPromoteSkill)
    : null;
  const hasSelectedSkills = Boolean(selectedSkills && selectedSkills.length > 0);
  const skillBanner =
    hasUnappliedSlash || hasSelectedSkills ? (
      <div className="flex flex-col gap-1.5 px-3 py-2 text-2xs">
        {hasUnappliedSlash ? (
          <div
            role="status"
            data-testid="composer-multi-slash-skill-notice"
            className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-md)] border border-[var(--needs)]/40 bg-[var(--needs)]/10 px-2.5 py-1.5 text-[var(--fg)]"
          >
            <span className="min-w-0 flex-1 break-words">
              {onPromoteInlineSkills
                ? "슬래시 스킬을 연달아 쓰면 첫 항목만 고정되고 두 번째 이후는 적용되지 않아요. 선택한 스킬로 옮기면 모두 한 번씩 전달됩니다."
                : "슬래시 스킬은 맨 앞 1개만 고정돼요. 두 번째 슬래시 스킬은 적용되지 않고 일반 글로 전송됩니다."}
            </span>
            {onPromoteInlineSkills &&
            inlinePromotion &&
            (inlinePromotion.promotedSkills.length > 0 ||
              inlinePromotion.nextText !== draft.text) ? (
              <Button
                type="button"
                size="xs"
                variant="outline"
                data-testid="composer-promote-slash-skills-btn"
                onClick={() =>
                  onPromoteInlineSkills(
                    inlinePromotion.nextSelectedSkills,
                    inlinePromotion.nextText,
                  )
                }
              >
                선택한 스킬로 옮기기
              </Button>
            ) : null}
          </div>
        ) : null}
        {hasSelectedSkills && selectedSkills ? (
          <div
            data-testid="composer-selected-skills"
            className="flex flex-wrap items-center gap-1.5"
          >
            <span className="font-medium text-[var(--fg3)]">직접 지정 스킬</span>
            {selectedSkills.map((skillId) => (
              <span
                key={skillId}
                data-testid={`composer-selected-skill-${skillId}`}
                className="inline-flex items-center gap-1 rounded-[var(--r-pill)] border border-[var(--line)] bg-[var(--s2)] px-2 py-0.5 font-mono text-3xs text-[var(--fg)]"
              >
                <span>{skillId}</span>
                {onRemoveSkill ? (
                  <button
                    type="button"
                    aria-label={`${skillId} 제외`}
                    data-testid={`composer-remove-skill-${skillId}`}
                    onClick={() => onRemoveSkill(skillId)}
                    className="rounded-full p-0.5 text-[var(--fg3)] hover:text-[var(--fg)]"
                  >
                    <X className="size-3" />
                  </button>
                ) : null}
              </span>
            ))}
          </div>
        ) : null}
      </div>
    ) : null;
  const combinedPinnedBanner =
    skillBanner && pinnedBanner ? (
      <div className="flex flex-col divide-y divide-[var(--line)]">
        {skillBanner}
        {pinnedBanner}
      </div>
    ) : (
      (skillBanner ?? pinnedBanner)
    );

  return (
    <ComposerBox
      voiceSend={sending || writeBlocked ? undefined : () => submit()}
      voiceBusy={running || stoppable}
      voiceStop={writeBlocked ? undefined : onStop}
      voiceStopping={stopping || writeBlocked}
      draftKey={draftKey}
      placeholder={placeholder}
      onKeyDown={onKeyDown}
      onKeyUp={
        effortCycle
          ? (e) => {
              if (e.key === "ArrowUp" || e.key === "Shift") effortCycle.onKeyUp?.();
            }
          : undefined
      }
      onEditorBlur={effortCycle?.onBlur}
      onPendingAttachmentsChange={setPendingAttachmentCount}
      onCaret={setCaret}
      onOpenSuggestions={suggestions.reopen}
      onPrefetchSuggestions={suggestions.prefetch}
      textareaRef={ref}
      focusOnMount={focusOnMount}
      newConversation={newConversation}
      combobox={{
        listId,
        open: suggestions.open,
        activeId: activeItem && suggestionOptionId(listId, activeItem),
      }}
      pinnedBanner={combinedPinnedBanner}
      suggestionRow={
        activeFollowup && followup ? (
          <FollowupSuggestionRow
            suggestion={activeFollowup}
            index={followupIndex}
            total={followupList.length}
            sendOnClick={followup.sendOnClick}
            busy={followup.busy}
            onApply={() => {
              if (followup.sendOnClick) {
                followup.onSend(activeFollowup.prompt);
              } else {
                setText(draftKey, activeFollowup.prompt);
                focusComposer();
              }
            }}
          />
        ) : undefined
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
                if (!s.disabledReason && !s.withdrawn) pick(s.insert);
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
      options={options}
      hasOverflow={hasOverflowOptions || Boolean(running && canSteer)}
      contextSession={contextSession}
      toolItems={toolItems}
      actions={
        running &&
        canSteer && (
          <div
            className="mr-1 flex h-7 items-center rounded-lg bg-[var(--hov)] p-0.5 text-2xs pointer-coarse:h-10"
            title={t("composer.whileRunning")}
          >
            {(["queue", "steer"] as const).map((m) => (
              <button
                key={m}
                type="button"
                aria-pressed={mode === m}
                onClick={() => setMode(m)}
                className={cn(
                  "flex h-full items-center gap-1 rounded-md px-2 capitalize text-muted-foreground transition-colors",
                  mode === m && "bg-[var(--sel)] text-foreground",
                )}
              >
                {m === "queue" ? <ListPlus className="size-3" /> : <Zap className="size-3" />}
                {t(m === "queue" ? "composer.mode.queue" : "composer.mode.steer")}
              </button>
            ))}
          </div>
        )
      }
    >
      {(running || stoppable) && !canSend && onStop ? (
        <Button
          size="icon-sm"
          variant="secondary"
          data-composer-stop=""
          className="rounded-full"
          disabled={stopping || writeBlocked}
          onClick={onStop}
          aria-label="답변 멈추기"
        >
          <Square className="size-3 fill-current" />
        </Button>
      ) : (
        <ComposerSubmitButton
          onClick={() => submit()}
          disabled={!canSend || sending || writeBlocked}
          aria-label={
            running
              ? canSteer && mode === "steer"
                ? t("composer.steerMessage")
                : t("composer.queueMessage")
              : t("role.send")
          }
        />
      )}
    </ComposerBox>
  );
}

function ArchivedSessionNotice({ session, compact }: { session: Session; compact: boolean }) {
  const { t } = useI18n();
  const actions = useSessionActions(session);
  const blockedReason = actions.unarchiveBlockedReason;
  return (
    <div
      className={cn(
        "mx-auto w-full max-w-[46rem]",
        compact ? "px-3 pb-3" : "px-3 pb-3 sm:px-6 sm:pb-5",
      )}
    >
      <div
        role="status"
        className="flex flex-col gap-2 rounded-2xl bg-[var(--hov)] px-4 py-3 text-sm text-muted-foreground"
      >
        <div className="flex flex-wrap items-center gap-2">
          <Archive className="size-4 shrink-0" />
          <span className="min-w-0 flex-1">{t("composer.archivedSessionReadonly")}</span>
          {session.role === "agent" && (
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={actions.unarchivePending || blockedReason !== null}
              onClick={actions.unarchive}
              className="shrink-0 pointer-coarse:min-h-11"
            >
              <ArchiveRestore className="size-3.5" />
              {t("thread.unarchive")}
            </Button>
          )}
        </div>
        {session.role === "agent" && blockedReason && (
          <p className="text-2xs text-muted-foreground">{blockedReason}</p>
        )}
      </div>
    </div>
  );
}

export function SessionComposer({
  session,
  running,
  checking = false,
  pinnedBanner,
  followup,
  extraOptions,
  allowSideChat,
  compact = false,
  questionFollowUp = false,
  onMessageSent,
  beforeSend,
  onSendSuccess,
  onSendError,
  materialRef,
  checkInterceptSend,
  onInterceptBlocked,
  onInterceptSend,
  interceptSending = false,
  deferClearOnIntercept = false,
  readOnly = false,
  readOnlyNotice,
  placeholderOverride,
}: {
  session: Session;
  running: boolean;
  checking?: boolean;
  pinnedBanner?: ReactNode;
  followup?: FollowupControl;
  extraOptions?: ReactNode;
  allowSideChat?: boolean;
  compact?: boolean;
  questionFollowUp?: boolean;
  onMessageSent?: () => void;
  beforeSend?: (input: UserInputInit) => Promise<boolean>;
  onSendSuccess?: (projectId: string | null) => void;
  onSendError?: (error: unknown) => void;
  materialRef?: MaterialRef | null;
  checkInterceptSend?: (input: UserInputInit) => HomeProjectInterceptDecision;
  onInterceptBlocked?: (targetLabel: string, content: string, message: string) => void;
  onInterceptSend?: (input: UserInputInit) => Promise<unknown>;
  interceptSending?: boolean;
  deferClearOnIntercept?: boolean;
  readOnly?: boolean;
  readOnlyNotice?: string | null;
  placeholderOverride?: string;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { lang, t } = useI18n();
  const providers = useSnapshotData((s) => s.runner.providers, []);
  const descriptors = useSnapshotData((s) => s.providers, undefined);
  const projects = useSnapshotData((s) => s.projects, []);
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const sideChatAvailable = isCapabilityAvailable(capabilities, "sessions.side_chat");
  const archived = useProjectArchived(session.projectId);
  const sessionArchived = Boolean(session.archivedAt);
  const switchingAccount = useIsSwitchingAccount(session.id);
  const { scope: optionsScope, mutationKey: optionsMutationKey } = useSessionOptionsKeys(
    session.id,
  );
  const updatingOptions =
    useIsMutating({
      mutationKey: optionsMutationKey,
    }) > 0;
  const recovery = useAccountRecovery(session.id);
  const accountLocked = switchingAccount || recovery.data === true;
  const setAccountBlocked = useUiStore((s) => s.setAccountBlocked);
  const accountGone = useAccountBlocked(session);
  const currentProject = projects.find((p) => p.id === session.projectId);
  const generalProject = isGeneralProject(currentProject, capabilities);
  const homeMentions = useComposerStore(
    (s) =>
      generalProject || (session.role === "orchestrator" && !getDraft(s, session.id).recipient),
  );
  const missingContext = useComposerStore((s) => {
    const { recipient, pmIssue } = getDraft(s, session.id);
    if (recipient && !(checkInterceptSend && onInterceptSend)) return "composer.reviewHomeTarget";
    if (pmIssue && !beforeSend) return "composer.reviewPmIssue";
    return null;
  });
  const epoch = useComposerDraftAuthEpoch();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const readOnlyLocked = Boolean(readOnly) || viewOnly;
  const readOnlyLockedRef = useRef(readOnlyLocked);
  readOnlyLockedRef.current = readOnlyLocked;
  const sendLocked =
    useConnectionStore((s) => draftsLocked(s) || s.hostMode !== "normal") ||
    readOnlyLocked ||
    !!missingContext ||
    sessionArchived ||
    projects.some((p) => p.id === session.projectId && (p.killSwitch || p.archivedAt));
  const goToSideChat = useOpenSideChat();
  const sideChatEntry = useSideChatEntry(session);
  const [sideChatPending, setSideChatPending] = useState(false);
  const [compactPending, setCompactPending] = useState(false);
  const [validatingSession, setValidatingSession] = useState<{
    readonly token: number;
    readonly sessionId: string;
  } | null>(null);
  const mountedRef = useRef(false);
  const attachMountRef = useCallback((node: HTMLDivElement | null) => {
    mountedRef.current = node !== null;
  }, []);
  const validateTokenRef = useRef(0);
  const activeSessionIdRef = useRef(session.id);
  activeSessionIdRef.current = session.id;
  const activeProjectIdRef = useRef(session.projectId);
  activeProjectIdRef.current = session.projectId;
  const onSendErrorRef = useRef(onSendError);
  onSendErrorRef.current = onSendError;
  const inFlightSendSessionsRef = useRef<Set<string>>(new Set());
  const inFlightStopSessionsRef = useRef<Set<string>>(new Set());
  const providerId = normalizeSlashCommandProvider(session.provider, descriptors);
  const provider = providers.find((p) => p.id === providerId);
  const effortTargetKey = `${session.id}|${session.accountId ?? ""}|${session.model ?? ""}`;
  const currentEffortTargetKeyRef = useRef(effortTargetKey);
  currentEffortTargetKeyRef.current = effortTargetKey;
  const effortGuardRef = useRef(createEffortCycleGuard(effortTargetKey));
  effortGuardRef.current.syncTarget(effortTargetKey);
  const [pendingEffortKey, setPendingEffortKey] = useState<string | null>(null);
  const effortCyclePending = pendingEffortKey === effortTargetKey;
  const updateEffort = useMutation({
    scope: optionsScope,
    mutationKey: optionsMutationKey,
    mutationFn: (patch: UpdateSessionRequest) => client.updateSession(session.id, patch),
  });
  const resolvedModel = resolveModel(provider, session.model);
  const { levels: sessionEffortLevels, defaultEffort: sessionDefaultEffort } = resolvedEfforts(
    provider,
    resolvedModel,
  );
  const currentSessionEffort = effectiveEffort(
    sessionEffortLevels,
    session.effort,
    sessionDefaultEffort,
  );
  const sideChatDisabledReason =
    allowSideChat === false || isSideChatSession(session)
      ? t("composer.sideChatNested")
      : (sideChatEntry.reason ?? (sideChatAvailable ? null : t("composer.sideChatNested")));

  const send = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      epoch,
      sendMode,
      input,
      targetSession,
      attachedMaterialRef,
      clientMessageId,
    }: {
      sendMode: SendMode;
      input: UserInputInit;
      sessionId: string;
      targetProjectId: string | null;
      delivered: typeof onSendSuccess;
      targetSession: Session;
      epoch: number;
      submittedDraft: Draft;
      attachedMaterialRef?: MaterialRef | null;
      deferClear: boolean;
      retryKey: string;
      clientMessageId: string;
    }) => {
      if (readOnlyLockedRef.current || !draftActionAllowed(epoch) || isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return sendToSession(client, targetSession, input, sendMode, {
        clientMessageId,
        ...(attachedMaterialRef ? { materialRef: attachedMaterialRef } : {}),
        ...(targetSession.serviceTier !== undefined
          ? { serviceTier: targetSession.serviceTier }
          : {}),
      });
    },
    onMutate: ({ sessionId: targetSessionId, submittedDraft, epoch, deferClear }) => {
      const restore = deferClear
        ? undefined
        : clearSubmittedDraft(targetSessionId, submittedDraft, epoch);
      clearFailedDraftSend(targetSessionId);
      return restore;
    },
    onSuccess: (
      _d,
      {
        sendMode,
        targetProjectId,
        sessionId: targetSessionId,
        submittedDraft,
        delivered,
        epoch,
        deferClear,
        clientMessageId,
      },
    ) => {
      if (epoch !== getComposerDraftAuthEpoch()) return;
      setAccountBlocked(targetSessionId, undefined);
      clearFailedDraftSend(targetSessionId, clientMessageId);
      if (deferClear) {
        clearSubmittedDraft(targetSessionId, submittedDraft, epoch);
      }
      if (sendMode === "steer") toast(t("composer.sentToRunningTurn"));
      delivered?.(targetProjectId);
    },
    onError: (
      e,
      {
        sessionId: targetSessionId,
        epoch,
        deferClear,
        retryKey,
        clientMessageId,
        attachedMaterialRef,
        targetSession,
      },
      restore,
    ) => {
      if (epoch !== getComposerDraftAuthEpoch()) return;
      if (!deferClear) restore?.(e);
      if (
        shouldPreserveClientMessageIdOnError(e) &&
        draftSendFingerprint(getLiveDraft(targetSessionId), attachedMaterialRef) === retryKey
      ) {
        recordFailedDraftSend(targetSessionId, {
          fingerprint: retryKey,
          clientMessageId,
          epoch,
        });
      } else {
        clearFailedDraftSend(targetSessionId, clientMessageId);
      }
      onSendErrorRef.current?.(e);
      if (
        reportAccountUnavailable(queryClient, targetSessionId, targetSession.accountId ?? null, e)
      )
        return;
      if (isDuplicateHostReauthError(e)) return;
      toast.error(t("role.sendError"), { description: e.message });
    },
    onSettled: (_d, _e, { sessionId: targetSessionId }) => {
      inFlightSendSessionsRef.current.delete(targetSessionId);
    },
  });
  const interceptedSend = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      epoch,
      input,
      sendTargeted,
    }: {
      input: UserInputInit;
      sendTargeted: (input: UserInputInit) => Promise<unknown>;
      sessionId: string;
      targetProjectId: string | null;
      delivered: typeof onSendSuccess;
      epoch: number;
      submittedDraft: Draft;
      deferClear: boolean;
    }) => {
      if (readOnlyLockedRef.current || !draftActionAllowed(epoch) || isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return sendTargeted(input).then((result) => {
        if (result === null) throw createOfflineApiError(lang);
        return result;
      });
    },
    onMutate: ({ sessionId: targetSessionId, submittedDraft, epoch, deferClear }) =>
      deferClear ? undefined : clearSubmittedDraft(targetSessionId, submittedDraft, epoch),
    onSuccess: (
      _d,
      { targetProjectId, sessionId: targetSessionId, submittedDraft, delivered, epoch, deferClear },
    ) => {
      if (epoch !== getComposerDraftAuthEpoch()) return;
      if (deferClear) {
        clearSubmittedDraft(targetSessionId, submittedDraft, epoch);
      }
      delivered?.(targetProjectId);
    },
    onError: (e, { epoch, deferClear }, restore) => {
      if (epoch !== getComposerDraftAuthEpoch()) return;
      if (!deferClear) restore?.(e);
      onSendErrorRef.current?.(e);
      if (!wasHomeProjectErrorShownInline(e) && !isDuplicateHostReauthError(e)) {
        toast.error(t("role.sendError"), { description: formatHomeProjectRequestError(e) });
      }
    },
    onSettled: (_d, _e, { sessionId: targetSessionId }) => {
      inFlightSendSessionsRef.current.delete(targetSessionId);
    },
  });
  const stop = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: (targetSessionId: string) => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return client.interrupt(targetSessionId);
    },
    onError: (e) => {
      if (isDuplicateHostReauthError(e)) return;
      toast.error(t("composer.stopError"), { description: e.message });
    },
    onSettled: (_d, _e, targetSessionId) => {
      inFlightStopSessionsRef.current.delete(targetSessionId);
    },
  });

  const isValidatingHere = validatingSession !== null && validatingSession.sessionId === session.id;
  const sending =
    isValidatingHere ||
    send.isPending ||
    sideChatPending ||
    compactPending ||
    interceptedSend.isPending ||
    interceptSending ||
    updatingOptions;

  const sessionEffortCycleReady = canCycleEffort({
    focused: true,
    overlayOwner: "none",
    imeComposing: false,
    locked: Boolean(running || sending || accountLocked || sendLocked || updatingOptions),
    rawTextLength: 0,
    attachmentCount: 0,
    pendingAttachmentCount: 0,
    selectionCollapsed: true,
    pendingChange: effortCyclePending || updateEffort.isPending || updatingOptions,
    levels: sessionEffortLevels,
    currentEffort: currentSessionEffort,
  });
  const cycleSessionEffort = () => {
    const next = nextEffortLevel(sessionEffortLevels, currentSessionEffort);
    if (!next) return;
    effortGuardRef.current.syncTarget(effortTargetKey);
    const token = effortGuardRef.current.beginPress();
    if (!token) return;
    const capturedTargetKey = effortTargetKey;
    setPendingEffortKey(capturedTargetKey);
    void updateEffort
      .mutateAsync({ effort: next })
      .then((updated) => {
        if (!effortGuardRef.current.isCurrent(token, currentEffortTargetKeyRef.current)) return;
        applySession(queryClient, updated);
      })
      .catch(() => {
        if (!effortGuardRef.current.isCurrent(token, currentEffortTargetKeyRef.current)) return;
        toast.error(
          lang === "ko" ? "생각하는 정도를 바꾸지 못했어요" : "Couldn't change reasoning effort",
        );
      })
      .finally(() => {
        effortGuardRef.current.settle(token);
        if (mountedRef.current) {
          setPendingEffortKey((prev) => (prev === capturedTargetKey ? null : prev));
        }
      });
  };

  const submitSessionInput = async (input: UserInputInit, sendMode: SendMode) => {
    const targetSession = session;
    const targetSessionId = session.id;
    const targetProjectId = session.projectId;
    if (
      readOnlyLocked ||
      useConnectionStore.getState().viewOnly ||
      inFlightSendSessionsRef.current.has(targetSessionId) ||
      sending ||
      accountLocked ||
      sendLocked ||
      !draftActionAllowed(epoch)
    )
      return;
    const submittedDraft = getDraft(useComposerStore.getState(), targetSessionId);
    const parsed = parseSideChatDraft(input.text);
    if (parsed) {
      if (submittedDraft.pmIssue || submittedDraft.recipient) {
        toast.error(t("composer.unlinkBeforeSideChat"));
        return;
      }
      if (!sideChatAvailable || sideChatDisabledReason) {
        toast.error(sideChatDisabledReason ?? t("composer.sideChatNested"));
        return;
      }
      if (input.attachments && input.attachments.length > 0) {
        toast.error(t("composer.sideChatNoAttachments"));
        return;
      }
      if (isClientDisconnected()) {
        toast.error(t("composer.sideChatStartError"), {
          description: offlineActionErrorMessage(lang),
        });
        return;
      }
      inFlightSendSessionsRef.current.add(targetSessionId);
      const restore = clearSubmittedDraft(targetSessionId, submittedDraft, epoch);
      setSideChatPending(true);
      const askedFrom = window.location.pathname + window.location.search;
      void client
        .startSideChat(targetSessionId, parsed.question ? { question: parsed.question } : {})
        .then((res) => {
          if (epoch !== getComposerDraftAuthEpoch()) return;
          const onThatChat = useLayoutStore.getState().shellSessionId === targetSessionId;
          if (onThatChat || window.location.pathname + window.location.search === askedFrom)
            goToSideChat(targetSessionId, res.sessionId);
        })
        .catch((e: Error) => {
          if (epoch !== getComposerDraftAuthEpoch()) return;
          restore(e);
          toast.error(t("composer.sideChatStartError"), { description: e.message });
        })
        .finally(() => {
          inFlightSendSessionsRef.current.delete(targetSessionId);
          setSideChatPending(false);
        });
      return;
    }
    const compactDraft = parseCompactSlashDraft(input.text);
    if (compactDraft) {
      if (useConnectionStore.getState().viewOnly) {
        toast.error(t("connection.viewOnlyReadonly"));
        return;
      }
      if (submittedDraft.pmIssue || submittedDraft.recipient) {
        toast.error(
          lang === "ko"
            ? "압축하기 전에 대상 연결을 해제해 주세요"
            : "Clear the linked target before compacting",
        );
        return;
      }
      if (input.attachments && input.attachments.length > 0) {
        toast.error(
          lang === "ko"
            ? "문맥 압축에는 파일을 첨부할 수 없어요"
            : "Compaction does not support attachments",
        );
        return;
      }
      if (provider && provider.capabilities.compact !== true) {
        toast.error(
          lang === "ko"
            ? "이 프로바이더는 수동 문맥 압축을 지원하지 않아요"
            : "This provider does not support manual compaction",
        );
        return;
      }
      if (
        compactDraft.focus &&
        measureCompactFocusBytes(compactDraft.focus) > COMPACT_FOCUS_MAX_BYTES
      ) {
        toast.error(
          lang === "ko"
            ? `압축 초점은 ${COMPACT_FOCUS_MAX_BYTES}바이트 이하여야 해요`
            : `Compact focus must be ${COMPACT_FOCUS_MAX_BYTES} bytes or less`,
        );
        return;
      }
      if (isClientDisconnected()) {
        useCompactionStatusStore
          .getState()
          .recordRefusal(targetSessionId, offlineActionErrorMessage(lang));
        return;
      }
      inFlightSendSessionsRef.current.add(targetSessionId);
      const restore = clearSubmittedDraft(targetSessionId, submittedDraft, epoch);
      setCompactPending(true);
      const compactFocus = compactDraft.focus ?? null;
      const body = compactFocus ? { focus: compactFocus } : undefined;
      const initialTranscript = useTranscriptsStore.getState().byId[targetSessionId];
      const initialThreadId = initialTranscript?.rootThreadId ?? session.rootThreadId;
      const initialAnchorTurnId = latestTurnIdOf(initialTranscript, initialThreadId);
      const requestSeq = useCompactionStatusStore
        .getState()
        .begin(targetSessionId, compactFocus, initialAnchorTurnId);
      void client
        .compactSession(targetSessionId, body)
        .then(() => {
          if (epoch !== getComposerDraftAuthEpoch()) {
            useCompactionStatusStore.getState().interrupt(targetSessionId, requestSeq);
            return;
          }
          const transcript = useTranscriptsStore.getState().byId[targetSessionId];
          const threadId = transcript?.rootThreadId ?? session.rootThreadId;
          const anchorTurnId = latestTurnIdOf(transcript, threadId);
          useCompactionStatusStore.getState().succeed(targetSessionId, requestSeq, anchorTurnId);
          void queryClient.invalidateQueries({ queryKey: usageKeys.session(targetSessionId) });
          onMessageSent?.();
        })
        .catch((e: unknown) => {
          if (epoch !== getComposerDraftAuthEpoch()) {
            useCompactionStatusStore.getState().interrupt(targetSessionId, requestSeq);
            return;
          }
          useCompactionStatusStore
            .getState()
            .fail(targetSessionId, requestSeq, e instanceof Error ? e.message : String(e));
          restore(e);
          onSendErrorRef.current?.(e);
        })
        .finally(() => {
          inFlightSendSessionsRef.current.delete(targetSessionId);
          setCompactPending(false);
        });
      return;
    }
    const interceptDecision = checkInterceptSend?.(input);
    if (interceptDecision?.kind === "blocked") {
      if (onInterceptBlocked) {
        onInterceptBlocked(
          interceptDecision.targetLabel,
          interceptDecision.content,
          interceptDecision.message,
        );
      } else {
        toast.error(interceptDecision.message);
      }
      return;
    }
    if (isClientDisconnected()) {
      if (!isDuplicateHostReauthError()) {
        toast.error(t("role.sendError"), { description: offlineActionErrorMessage(lang) });
      }
      return;
    }
    const prevCompaction = useCompactionStatusStore.getState().bySession[targetSessionId];
    if (prevCompaction && prevCompaction.phase !== "busy") {
      useCompactionStatusStore.getState().dismiss(targetSessionId);
    }
    const attachedMaterialRef = materialRef ?? null;
    const retryKey = draftSendFingerprint(submittedDraft, attachedMaterialRef);
    const clientMessageId =
      peekFailedDraftClientMessageId(targetSessionId, retryKey, epoch) ?? createClientMessageId();
    inFlightSendSessionsRef.current.add(targetSessionId);
    if (beforeSend) {
      const token = ++validateTokenRef.current;
      setValidatingSession({ token, sessionId: targetSessionId });
      let allowed = false;
      try {
        allowed = await beforeSend(input);
      } finally {
        if (!allowed) inFlightSendSessionsRef.current.delete(targetSessionId);
        if (mountedRef.current) {
          setValidatingSession((prev) => (prev?.token === token ? null : prev));
        }
      }
      const isMounted = mountedRef.current;
      const isSameTarget =
        activeSessionIdRef.current === targetSessionId &&
        activeProjectIdRef.current === targetProjectId;
      const isReadOnlyNow = readOnlyLockedRef.current || useConnectionStore.getState().viewOnly;
      const isAuthLocked = isReadOnlyNow || !draftActionAllowed(epoch);
      const isOnline = !isClientDisconnected();
      if (!allowed || !isMounted || !isSameTarget || isAuthLocked || !isOnline) {
        inFlightSendSessionsRef.current.delete(targetSessionId);
        if (allowed && isMounted && isSameTarget && !isAuthLocked && !isOnline) {
          if (!isDuplicateHostReauthError()) {
            toast.error(t("role.sendError"), { description: offlineActionErrorMessage(lang) });
          }
        }
        return;
      }
    }
    if (
      readOnlyLockedRef.current ||
      useConnectionStore.getState().viewOnly ||
      !draftActionAllowed(epoch)
    ) {
      inFlightSendSessionsRef.current.delete(targetSessionId);
      return;
    }
    if (onInterceptSend && interceptDecision?.kind === "send") {
      interceptedSend.mutate({
        input,
        sendTargeted: onInterceptSend,
        sessionId: targetSessionId,
        targetProjectId,
        delivered: onSendSuccess,
        epoch,
        submittedDraft,
        deferClear: deferClearOnIntercept,
      });
      return;
    }
    onMessageSent?.();
    send.mutate({
      sendMode,
      input,
      sessionId: targetSessionId,
      targetProjectId,
      delivered: onSendSuccess,
      targetSession,
      epoch,
      submittedDraft,
      attachedMaterialRef,
      deferClear: Boolean(attachedMaterialRef),
      retryKey,
      clientMessageId,
    });
  };

  const handleStop = () => {
    const targetSessionId = session.id;
    if (
      readOnlyLocked ||
      useConnectionStore.getState().viewOnly ||
      inFlightStopSessionsRef.current.has(targetSessionId) ||
      stop.isPending
    )
      return;
    if (isClientDisconnected()) {
      if (!isDuplicateHostReauthError()) {
        toast.error(t("composer.stopError"), { description: offlineActionErrorMessage(lang) });
      }
      return;
    }
    inFlightStopSessionsRef.current.add(targetSessionId);
    stop.mutate(targetSessionId);
  };

  // The server refuses input to an archived project's sessions: say so instead of a composer.
  if (archived) {
    return (
      <div className="mx-auto w-full max-w-[46rem] px-3 pb-3 sm:px-6 sm:pb-5">
        <div
          role="status"
          className="flex items-center gap-2 rounded-2xl bg-[var(--hov)] px-4 py-3 text-sm text-muted-foreground"
        >
          <Archive className="size-4 shrink-0" />
          <span>{t("composer.archivedProjectReadonly")}</span>
        </div>
      </div>
    );
  }
  if (sessionArchived) {
    return <ArchivedSessionNotice session={session} compact={compact} />;
  }
  if (readOnlyNotice) {
    return (
      <div className="mx-auto w-full max-w-[46rem] px-3 pb-3 sm:px-6 sm:pb-5">
        <div
          role="status"
          data-testid="work-task-readonly-notice"
          className="flex items-center gap-2 rounded-2xl bg-[var(--hov)] px-4 py-3 text-sm text-muted-foreground"
        >
          <Shield className="size-4 shrink-0" aria-hidden="true" />
          <span className="min-w-0 break-words">{readOnlyNotice}</span>
        </div>
      </div>
    );
  }

  const showSideChatEntry =
    !compact &&
    session.role !== "orchestrator" &&
    session.role !== "pm" &&
    allowSideChat !== false &&
    sideChatEntry.available;
  const scope = session.scope.paths?.join(", ");
  const showLocation = !compact && Boolean(session.branch || scope);
  return (
    <div ref={attachMountRef} className="contents">
      <Composer
        draftKey={session.id}
        source={{
          kind: "session",
          sessionId: session.id,
          provider: session.provider,
          sideChatDisabledReason,
          homeMentions,
        }}
        placeholder={
          placeholderOverride
            ? placeholderOverride
            : compact || questionFollowUp
              ? t("composer.sideChatPlaceholder")
              : running
                ? t("composer.placeholder.running")
                : t(
                    session.role === "orchestrator" && projects.length === 0
                      ? "composer.placeholder.orchestratorEmpty"
                      : composerPlaceholderKeys[session.role],
                  )
        }
        options={
          compact ? null : (
            <div
              className={cn(
                "message-options flex flex-wrap items-center gap-1.5",
                (session.role === "pm" || session.role === "orchestrator") &&
                  "message-role-options",
              )}
            >
              {extraOptions}
              <SessionOptions
                session={session}
                running={running}
                sending={sending || accountLocked}
              />
            </div>
          )
        }
        hasOverflowOptions={!compact && session.role !== "orchestrator" && session.role !== "pm"}
        contextSession={
          !compact && session.role !== "orchestrator" && session.role !== "pm" ? session : undefined
        }
        toolItems={
          showSideChatEntry || showLocation ? (
            <>
              {showSideChatEntry && (
                <SideChatMenuItem entry={sideChatEntry} label="sideChat.ask" showIcon />
              )}
              {showLocation && (
                <DropdownMenuLabel className="max-w-56 whitespace-normal [overflow-wrap:anywhere]">
                  {session.branch && (
                    <div>
                      {t("details.field.branch")} {session.branch}
                      {session.baseBranch && <> → {session.baseBranch}</>}
                    </div>
                  )}
                  {scope && (
                    <div>
                      {t("details.field.scope")} {scope}
                    </div>
                  )}
                </DropdownMenuLabel>
              )}
            </>
          ) : undefined
        }
        pinnedBanner={
          missingContext ? (
            <div role="alert" className="px-[var(--s3u)] py-[var(--s2u)] text-sm">
              {t(missingContext)}
            </div>
          ) : recovery.data ? (
            <>
              {pinnedBanner}
              <div
                role="alert"
                className="flex items-center justify-between gap-[var(--s2u)] px-[var(--s3u)] py-[var(--s2u)] text-sm"
              >
                전송 전에 서버에서 계정을 확인해 주세요.
                <Button
                  type="button"
                  size="sm"
                  disabled={recovery.isFetching}
                  onClick={() => void recovery.refetch()}
                >
                  계정 다시 확인
                </Button>
              </div>
            </>
          ) : accountGone ? (
            <>
              {pinnedBanner}
              <AccountUnavailableNotice sessionId={session.id} />
            </>
          ) : (
            pinnedBanner
          )
        }
        running={running}
        stoppable={checking}
        stopping={stop.isPending || readOnlyLocked}
        canSteer={provider?.capabilities.steer ?? false}
        readOnly={readOnlyLocked}
        sending={accountLocked || sending || sendLocked}
        effortCycle={{
          enabled: sessionEffortCycleReady,
          onCycle: cycleSessionEffort,
          onKeyUp: () => effortGuardRef.current.releaseKey(),
          onBlur: () => effortGuardRef.current.blur(),
        }}
        followup={followup}
        onSend={(input, sendMode) => void submitSessionInput(input, sendMode)}
        onStop={handleStop}
      />
    </div>
  );
}
