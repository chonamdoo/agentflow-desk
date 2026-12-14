import {
  isEverydaySession,
  isSideChatSession,
  type Session,
  type UserInputInit,
} from "@codeden/contracts";
import { useIsMutating, useMutation } from "@tanstack/react-query";
import {
  Archive,
  ArrowUp,
  FolderTree,
  GitBranch,
  ListPlus,
  Lock,
  Shield,
  Square,
  Zap,
} from "lucide-react";
import {
  type KeyboardEvent,
  type ReactNode,
  useCallback,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { toast } from "sonner";
import {
  formatHomeProjectRequestError,
  type HomeProjectInterceptDecision,
} from "@/components/orchestration/home-project-request-controller";
import { Button } from "@/components/ui/button";
import { type SendMode, useClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
} from "@/lib/offline-guard";
import { useProjectArchived, useSnapshotData } from "@/lib/queries";
import { sendToSession } from "@/lib/send-to-session";
import { matchesCombo, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { type ComposerAttachment, getDraft, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";
import {
  ComposerBox,
  canSendDraft,
  composerPlaceholderKeys,
  draftInput,
  isSendKey,
} from "./composer-box";
import { useAccountRecovery } from "./session-account";
import { SessionOptions } from "./session-options";
import { hasCompletedAssistantReply, parseSideChatDraft } from "./side-chat-command";
import { SuggestionMenu, suggestionOptionId, suggestionStatus } from "./suggestion-menu";
import { applyTrigger } from "./trigger";
import { type SuggestionSource, useSuggestions } from "./use-suggestions";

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
  pinnedBanner,
  footer,
  running = false,
  stoppable = false,
  stopping = false,
  canSteer = false,
  sending,
  onSend,
  onStop,
}: {
  draftKey: string;
  source: SuggestionSource;
  placeholder: string;
  options: ReactNode;
  pinnedBanner?: ReactNode;
  footer?: ReactNode;
  running?: boolean;
  stoppable?: boolean;
  stopping?: boolean;
  canSteer?: boolean;
  sending: boolean;
  onSend: (input: UserInputInit, mode: SendMode) => void;
  onStop?: () => void;
}) {
  const { t } = useI18n();
  const draft = useComposerStore((s) => getDraft(s, draftKey));
  const { setText } = useComposerStore.getState();
  const ref = useRef<HTMLTextAreaElement>(null);
  const pendingCaretRef = useRef<{ text: string; caret: number } | null>(null);
  const [caret, setCaret] = useState(0);
  const [mode, setMode] = useState<Exclude<SendMode, "send">>("queue");
  const suggestions = useSuggestions(source, draft.text, caret);
  const listId = useId();
  const activeItem = suggestions.items[suggestions.active];

  useLayoutEffect(() => {
    const pending = pendingCaretRef.current;
    if (!pending) return;
    pendingCaretRef.current = null;
    const el = ref.current;
    if (el && draft.text === pending.text && el.value === pending.text) {
      el.setSelectionRange(pending.caret, pending.caret);
    }
  }, [draft.text]);

  const canSend = canSendDraft(draft);
  const submit = (override?: SendMode) => {
    if (!canSend || sending) return;
    onSend(draftInput(draft), override ?? (running ? (canSteer ? mode : "queue") : "send"));
  };

  const pick = (insert: string) => {
    if (!suggestions.trigger) return;
    const next = applyTrigger(draft.text, caret, suggestions.trigger, insert);
    if (next.text === draft.text) {
      pendingCaretRef.current = null;
      ref.current?.setSelectionRange(next.caret, next.caret);
    } else {
      pendingCaretRef.current = next;
      setText(draftKey, next.text);
    }
    setCaret(next.caret);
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
    if (matchesCombo(e.nativeEvent, shortcut("stop").combo) && (running || stoppable) && onStop) {
      e.preventDefault();
      if (!stopping) onStop();
      return;
    }
    if (isSendKey(e)) {
      e.preventDefault();
      submit(running && canSteer && (e.ctrlKey || e.metaKey) ? "steer" : undefined);
    }
  };

  return (
    <ComposerBox
      draftKey={draftKey}
      placeholder={placeholder}
      onKeyDown={onKeyDown}
      onCaret={setCaret}
      textareaRef={ref}
      combobox={{
        listId,
        open: suggestions.open,
        activeId: activeItem && suggestionOptionId(listId, activeItem),
      }}
      pinnedBanner={pinnedBanner}
      footer={footer}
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
      options={options}
      actions={
        running &&
        canSteer && (
          <div
            className="mr-1 flex h-7 items-center rounded-lg border border-border p-0.5 text-2xs pointer-coarse:h-10"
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
                  mode === m && "bg-accent text-foreground",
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
          className="rounded-full"
          disabled={stopping}
          onClick={onStop}
          aria-label="답변 멈추기"
        >
          <Square className="size-3 fill-current" />
        </Button>
      ) : (
        <Button
          size="icon-sm"
          className="rounded-full bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] transition-transform hover:scale-105 hover:bg-[var(--action-hover,var(--foreground))]/90"
          onClick={() => submit()}
          disabled={!canSend || sending}
          aria-label={
            running
              ? canSteer && mode === "steer"
                ? t("composer.steerMessage")
                : t("composer.queueMessage")
              : t("role.send")
          }
        >
          {running ? mode === "steer" && canSteer ? <Zap /> : <ListPlus /> : <ArrowUp />}
        </Button>
      )}
    </ComposerBox>
  );
}

function ExecutionLocationBar({ session }: { session: Session }) {
  const { t } = useI18n();
  const everyday = isEverydaySession(session);
  const worktreeName = session.worktreePath?.split(/[\\/]/).at(-1);
  const folderName = session.cwd?.split(/[\\/]/).at(-1);
  const readOnly =
    session.role === "orchestrator" || session.role === "pm" || session.autonomy === "read_only";
  return (
    <div
      className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5"
      data-testid="execution-location-bar"
    >
      {readOnly ? (
        <span className="inline-flex items-center gap-1 rounded-full bg-[color-mix(in_oklch,var(--human,var(--status-running))_12%,transparent)] px-2 py-0.5 font-medium text-[var(--human,var(--status-running))]">
          <Lock className="size-2.5" />
          {session.role === "orchestrator"
            ? t("role.readonlyNoWorktree")
            : session.role === "pm"
              ? t("role.readonlyProjectScope")
              : everyday
                ? t("role.readonlyScratch")
                : t("role.readonly")}
        </span>
      ) : (
        <span className="inline-flex max-w-48 items-center gap-1 rounded-full bg-[var(--s2,var(--muted))] px-2 py-0.5 font-mono text-[var(--fg2,var(--foreground))]">
          <FolderTree className="size-2.5 shrink-0 text-[var(--fg3,var(--muted-foreground))]" />
          <span className="truncate">
            {everyday
              ? t("role.scratchWorkspace")
              : (worktreeName ?? folderName ?? t("composer.workspaceFallback"))}
          </span>
        </span>
      )}
      {session.branch && (
        <span
          className="inline-flex max-w-56 items-center gap-1 rounded-full bg-[var(--s2,var(--muted))] px-2 py-0.5 font-mono text-[var(--fg3,var(--muted-foreground))]"
          title={
            session.baseBranch ? `${session.branch} from ${session.baseBranch}` : session.branch
          }
        >
          <GitBranch className="size-2.5 shrink-0" />
          <span className="truncate">{session.branch}</span>
          {session.baseBranch && <span className="opacity-65">→ {session.baseBranch}</span>}
        </span>
      )}
      {session.scope.paths && session.scope.paths.length > 0 && (
        <span className="inline-flex max-w-44 items-center gap-1 rounded-full bg-[var(--s2,var(--muted))] px-2 py-0.5 font-mono text-[var(--fg3,var(--muted-foreground))]">
          <Shield className="size-2.5 shrink-0" />
          <span className="truncate">{session.scope.paths.join(", ")}</span>
        </span>
      )}
    </div>
  );
}

export function SessionComposer({
  session,
  running,
  checking = false,
  pinnedBanner,
  extraOptions,
  allowSideChat,
  compact = false,
  onMessageSent,
  beforeSend,
  onSendSuccess,
  checkInterceptSend,
  onInterceptBlocked,
  onInterceptSend,
  interceptSending = false,
}: {
  session: Session;
  running: boolean;
  checking?: boolean;
  pinnedBanner?: ReactNode;
  extraOptions?: ReactNode;
  allowSideChat?: boolean;
  compact?: boolean;
  onMessageSent?: () => void;
  beforeSend?: (input: UserInputInit) => Promise<boolean>;
  onSendSuccess?: (projectId: string | null) => void;
  checkInterceptSend?: (input: UserInputInit) => HomeProjectInterceptDecision;
  onInterceptBlocked?: (targetLabel: string, content: string, message: string) => void;
  onInterceptSend?: (input: UserInputInit) => Promise<unknown>;
  interceptSending?: boolean;
}) {
  const client = useClient();
  const { lang, t } = useI18n();
  const providers = useSnapshotData((s) => s.runner.providers, []);
  const projects = useSnapshotData((s) => s.projects, []);
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const sideChatAvailable = isCapabilityAvailable(capabilities, "sessions.side_chat");
  const archived = useProjectArchived(session.projectId);
  const switchingAccount = useIsMutating({ mutationKey: ["session-account", session.id] }) > 0;
  const recovery = useAccountRecovery(session.id);
  const accountLocked = switchingAccount || recovery.data === true;
  const { setText, addAttachments, removeAttachment, clear } = useComposerStore.getState();
  const openSideChat = useLayoutStore((s) => s.openSideChat);
  const hasCompletedReply = useTranscriptsStore((s) =>
    hasCompletedAssistantReply(s.byId[session.id]),
  );
  const [sideChatPending, setSideChatPending] = useState(false);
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
  const onSendSuccessRef = useRef(onSendSuccess);
  onSendSuccessRef.current = onSendSuccess;
  const inFlightSendSessionsRef = useRef<Set<string>>(new Set());
  const inFlightStopSessionsRef = useRef<Set<string>>(new Set());
  const provider = providers.find((p) => p.id === session.provider);
  const sideChatDisabledReason =
    allowSideChat === false || isSideChatSession(session)
      ? t("composer.sideChatNested")
      : !hasCompletedReply
        ? t("composer.sideChatNeedsReply")
        : !sideChatAvailable
          ? t("composer.sideChatNested")
          : null;

  type ClearedDraftSnapshot = {
    readonly sessionId: string;
    readonly submittedText: string;
    readonly removedAttachments: ComposerAttachment[];
  };

  const clearSubmittedDraft = (
    targetSessionId: string,
    submittedText: string,
    submittedAttachmentIds: readonly string[],
  ): ClearedDraftSnapshot => {
    const currentDraft = getDraft(useComposerStore.getState(), targetSessionId);
    const submittedIdSet = new Set(submittedAttachmentIds);
    const textUnchanged = currentDraft.text === submittedText;
    const removedAttachments = currentDraft.attachments.filter((attachment) =>
      submittedIdSet.has(attachment.id),
    );
    const remainingCount = currentDraft.attachments.length - removedAttachments.length;
    if (textUnchanged && remainingCount === 0) {
      clear(targetSessionId);
    } else {
      if (textUnchanged) {
        setText(targetSessionId, "");
      }
      for (const attachment of removedAttachments) {
        removeAttachment(targetSessionId, attachment.id);
      }
    }
    return {
      sessionId: targetSessionId,
      submittedText,
      removedAttachments,
    };
  };

  const restoreFailedDraft = (
    targetSessionId: string,
    fallbackText: string,
    snapshot: ClearedDraftSnapshot | undefined,
  ) => {
    const live = getDraft(useComposerStore.getState(), targetSessionId);
    const canRestoreText = !live.text;
    if (canRestoreText) {
      const textToRestore = snapshot ? snapshot.submittedText : fallbackText;
      if (textToRestore) {
        setText(targetSessionId, textToRestore);
      }
    }
    const removedAttachments = snapshot?.removedAttachments ?? [];
    if (removedAttachments.length > 0 && (canRestoreText || live.attachments.length === 0)) {
      const existingIds = new Set(live.attachments.map((attachment) => attachment.id));
      const missing = removedAttachments.filter((attachment) => !existingIds.has(attachment.id));
      if (missing.length > 0) {
        addAttachments(targetSessionId, missing);
      }
    }
  };

  const send = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      sendMode,
      input,
      targetSession,
    }: {
      sendMode: SendMode;
      input: UserInputInit;
      sessionId: string;
      targetProjectId: string | null;
      targetSession: Session;
      submittedText: string;
      submittedAttachmentIds: readonly string[];
    }) => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return sendToSession(client, targetSession, input, sendMode);
    },
    onMutate: ({ sessionId: targetSessionId, submittedText, submittedAttachmentIds }) =>
      clearSubmittedDraft(targetSessionId, submittedText, submittedAttachmentIds),
    onSuccess: (_d, { sendMode, targetProjectId }) => {
      if (sendMode === "steer") toast(t("composer.sentToRunningTurn"));
      onSendSuccessRef.current?.(targetProjectId);
    },
    onError: (e, { submittedText, sessionId: targetSessionId }, context) => {
      restoreFailedDraft(context?.sessionId ?? targetSessionId, submittedText, context);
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
      input,
    }: {
      input: UserInputInit;
      sessionId: string;
      targetProjectId: string | null;
      submittedText: string;
      submittedAttachmentIds: readonly string[];
    }) => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return onInterceptSend ? onInterceptSend(input) : Promise.resolve();
    },
    onMutate: ({ sessionId: targetSessionId, submittedText, submittedAttachmentIds }) =>
      clearSubmittedDraft(targetSessionId, submittedText, submittedAttachmentIds),
    onSuccess: (_d, { targetProjectId }) => {
      onSendSuccessRef.current?.(targetProjectId);
    },
    onError: (e, { submittedText, sessionId: targetSessionId }, context) => {
      restoreFailedDraft(context?.sessionId ?? targetSessionId, submittedText, context);
      toast.error(t("role.sendError"), { description: formatHomeProjectRequestError(e) });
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
    onError: (e) => toast.error(t("composer.stopError"), { description: e.message }),
    onSettled: (_d, _e, targetSessionId) => {
      inFlightStopSessionsRef.current.delete(targetSessionId);
    },
  });

  const isValidatingHere = validatingSession !== null && validatingSession.sessionId === session.id;
  const sending =
    isValidatingHere ||
    send.isPending ||
    sideChatPending ||
    interceptedSend.isPending ||
    interceptSending;

  const submitSessionInput = async (input: UserInputInit, sendMode: SendMode) => {
    const targetSession = session;
    const targetSessionId = session.id;
    const targetProjectId = session.projectId;
    if (inFlightSendSessionsRef.current.has(targetSessionId) || sending || accountLocked) return;
    const parsed = parseSideChatDraft(input.text);
    if (parsed) {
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
      clear(targetSessionId);
      setSideChatPending(true);
      void client
        .startSideChat(targetSessionId, parsed.question ? { question: parsed.question } : {})
        .then((res) => openSideChat(targetSessionId, res.sessionId))
        .catch((e: Error) => {
          restoreFailedDraft(targetSessionId, input.text, undefined);
          toast.error(t("composer.sideChatStartError"), { description: e.message });
        })
        .finally(() => {
          inFlightSendSessionsRef.current.delete(targetSessionId);
          setSideChatPending(false);
        });
      return;
    }
    const interceptDecision = checkInterceptSend?.(input);
    if (interceptDecision?.kind === "blocked") {
      onInterceptBlocked?.(
        interceptDecision.targetLabel,
        interceptDecision.content,
        interceptDecision.message,
      );
      toast.error(interceptDecision.message);
      return;
    }
    if (isClientDisconnected()) {
      toast.error(t("role.sendError"), { description: offlineActionErrorMessage(lang) });
      return;
    }
    const submittedDraft = getDraft(useComposerStore.getState(), targetSessionId);
    const submittedText = submittedDraft.text;
    const submittedAttachmentIds = submittedDraft.attachments.map((attachment) => attachment.id);
    inFlightSendSessionsRef.current.add(targetSessionId);
    if (beforeSend) {
      const token = ++validateTokenRef.current;
      setValidatingSession({ token, sessionId: targetSessionId });
      let allowed = false;
      try {
        allowed = await beforeSend(input);
      } finally {
        if (mountedRef.current) {
          setValidatingSession((prev) => (prev?.token === token ? null : prev));
        }
      }
      const isMounted = mountedRef.current;
      const isSameTarget =
        activeSessionIdRef.current === targetSessionId &&
        activeProjectIdRef.current === targetProjectId;
      const isAuthLocked = useConnectionStore.getState().auth === "unauthorized";
      const isOnline =
        !isClientDisconnected() && (typeof navigator === "undefined" || navigator.onLine !== false);
      if (!allowed || !isMounted || !isSameTarget || isAuthLocked || !isOnline) {
        inFlightSendSessionsRef.current.delete(targetSessionId);
        if (allowed && isMounted && isSameTarget && !isAuthLocked && !isOnline) {
          toast.error(t("role.sendError"), { description: offlineActionErrorMessage(lang) });
        }
        return;
      }
    }
    if (onInterceptSend && interceptDecision?.kind === "send") {
      interceptedSend.mutate({
        input,
        sessionId: targetSessionId,
        targetProjectId,
        submittedText,
        submittedAttachmentIds,
      });
      return;
    }
    onMessageSent?.();
    send.mutate({
      sendMode,
      input,
      sessionId: targetSessionId,
      targetProjectId,
      targetSession,
      submittedText,
      submittedAttachmentIds,
    });
  };

  const handleStop = () => {
    const targetSessionId = session.id;
    if (inFlightStopSessionsRef.current.has(targetSessionId) || stop.isPending) return;
    if (isClientDisconnected()) {
      toast.error(t("composer.stopError"), { description: offlineActionErrorMessage(lang) });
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
          className="flex items-center gap-2 rounded-2xl border border-border bg-muted/40 px-4 py-3 text-sm text-muted-foreground"
        >
          <Archive className="size-4 shrink-0" />
          <span>{t("composer.archivedProjectReadonly")}</span>
        </div>
      </div>
    );
  }

  return (
    <div ref={attachMountRef} className="contents">
      <Composer
        draftKey={session.id}
        source={{ kind: "session", sessionId: session.id, sideChatDisabledReason }}
        placeholder={
          compact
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
            <div className="flex flex-wrap items-center gap-1.5">
              {extraOptions}
              <SessionOptions
                session={session}
                running={running}
                sending={sending || accountLocked}
              />
            </div>
          )
        }
        pinnedBanner={
          recovery.data ? (
            <>
              {pinnedBanner}
              <div role="alert" className="flex items-center justify-between gap-2 text-sm">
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
          ) : (
            pinnedBanner
          )
        }
        footer={compact ? undefined : <ExecutionLocationBar session={session} />}
        running={running}
        stoppable={checking}
        stopping={stop.isPending}
        canSteer={provider?.capabilities.steer ?? false}
        sending={accountLocked || sending}
        onSend={(input, sendMode) => void submitSessionInput(input, sendMode)}
        onStop={handleStop}
      />
    </div>
  );
}
