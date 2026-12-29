import type { ItemOf, RuntimeResponse } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { MessageCircleQuestion } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import {
  beginQuestionOutcomeCheck,
  classifyRespondError,
  clearQuestionOutcome,
  endQuestionOutcomeCheck,
  fromUserQuestionItem,
  isUncertainQuestionOutcomeError,
  markQuestionOutcomeUncertain,
  NaraQuestionAnsweredSummary,
  NaraQuestionClosedNotice,
  NaraQuestionDock,
  patchInboxRequestStatus,
  QUESTION_STILL_OPEN_NOTICE,
  questionOutcomeKey,
  recheckRespondQuestionOutcome,
  updateQuestionOutcomeEntry,
  useQuestionOutcomeEntry,
} from "@/components/nara";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import {
  createOfflineApiError,
  isClientDisconnected,
  useClientDisconnected,
} from "@/lib/offline-guard";
import { snapshotKey } from "@/lib/queries";
import { useReadOnlyReason } from "@/lib/view-only";

export function QuestionCard({
  item,
  sessionId,
  docked = false,
  closed: closedProp = false,
}: {
  item: ItemOf<"user_question">;
  sessionId: string;
  docked?: boolean;
  closed?: boolean;
}) {
  const client = useClient();
  const { lang } = useI18n();
  const queryClient = useQueryClient();
  const readOnlyReason = useReadOnlyReason();
  const offline = useClientDisconnected();
  const questionScopeKey = questionOutcomeKey(sessionId, `respond:${item.requestId}`);
  const outcomeEntry = useQuestionOutcomeEntry(questionScopeKey);
  const inFlightSubmitKeysRef = useRef<Set<string>>(new Set());
  const currentScopeKeyRef = useRef(questionScopeKey);
  currentScopeKeyRef.current = questionScopeKey;
  const [syncedScopeKey, setSyncedScopeKey] = useState(questionScopeKey);
  const [closed, setClosed] = useState(false);
  const [openNotice, setOpenNotice] = useState<string | null>(null);
  const [errorText, setErrorText] = useState<string | null>(null);
  const [checkedItem, setCheckedItem] = useState<{
    readonly scopeKey: string;
    readonly item: ItemOf<"user_question">;
  } | null>(null);
  const [settledScopeKey, setSettledScopeKey] = useState<string | null>(null);
  const [pendingScopeKey, setPendingScopeKey] = useState<string | null>(null);

  if (syncedScopeKey !== questionScopeKey) {
    setSyncedScopeKey(questionScopeKey);
    setClosed(false);
    setOpenNotice(null);
    setErrorText(null);
    setCheckedItem(null);
    setPendingScopeKey(null);
    setSettledScopeKey(null);
  }

  const effectiveItem =
    item.status !== "in_progress"
      ? item
      : checkedItem && checkedItem.scopeKey === questionScopeKey
        ? checkedItem.item
        : item;
  const payload = useMemo(() => fromUserQuestionItem(effectiveItem), [effectiveItem]);
  const pending = effectiveItem.status === "in_progress";
  const isClosed = closedProp || closed;
  const unknownOutcome = outcomeEntry !== null;
  const checkFirstState = outcomeEntry?.state ?? "idle";
  const checkFirstMessage = unknownOutcome ? outcomeEntry.message : openNotice;

  const submit = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      targetSessionId,
      targetRequestId,
      response,
    }: {
      targetScopeKey: string;
      targetSessionId: string;
      targetRequestId: string;
      response: RuntimeResponse;
    }) => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return client.respond(targetSessionId, targetRequestId, response);
    },
    onMutate: ({ targetScopeKey }) => {
      if (currentScopeKeyRef.current !== targetScopeKey) return;
      setPendingScopeKey(targetScopeKey);
      setErrorText(null);
      setOpenNotice(null);
    },
    onSuccess: (_data, { targetScopeKey, targetSessionId, targetRequestId }) => {
      clearQuestionOutcome(targetScopeKey);
      patchInboxRequestStatus(queryClient, targetSessionId, targetRequestId, "resolved");
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session", targetSessionId] });
      if (currentScopeKeyRef.current === targetScopeKey) {
        setSettledScopeKey(targetScopeKey);
      }
    },
    onError: (e, { targetScopeKey, targetSessionId }) => {
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session", targetSessionId] });
      const kind = classifyRespondError(e);
      if (kind === "already_settled" || kind === "turn_not_active") {
        clearQuestionOutcome(targetScopeKey);
        if (currentScopeKeyRef.current === targetScopeKey) {
          setClosed(true);
          setOpenNotice(null);
        }
        return;
      }
      if (isUncertainQuestionOutcomeError(e)) {
        markQuestionOutcomeUncertain(targetScopeKey);
        if (currentScopeKeyRef.current === targetScopeKey) {
          setErrorText(null);
          setOpenNotice(null);
        }
        return;
      }
      if (currentScopeKeyRef.current === targetScopeKey) {
        setErrorText(e.message);
      }
      toast.error("Couldn't send your answer", { description: e.message });
    },
    onSettled: (_data, _error, { targetScopeKey }) => {
      inFlightSubmitKeysRef.current.delete(targetScopeKey);
      if (currentScopeKeyRef.current === targetScopeKey) {
        setPendingScopeKey((prev) => (prev === targetScopeKey ? null : prev));
      }
    },
  });

  const handleCheckFirst = async () => {
    const targetScopeKey = questionScopeKey;
    const targetSessionId = sessionId;
    const targetItemId = item.id;
    const targetRequestId = item.requestId;
    const generation = beginQuestionOutcomeCheck(targetScopeKey);
    if (generation === null) return;
    if (currentScopeKeyRef.current === targetScopeKey) {
      setOpenNotice(null);
    }
    try {
      const result = await recheckRespondQuestionOutcome({
        client,
        queryClient,
        sessionId: targetSessionId,
        itemId: targetItemId,
        requestId: targetRequestId,
        lang,
      });
      if (result.kind === "settled") {
        const cleared = clearQuestionOutcome(targetScopeKey, generation);
        if (cleared && currentScopeKeyRef.current === targetScopeKey) {
          if (result.item) {
            setCheckedItem({ scopeKey: targetScopeKey, item: result.item });
          }
          setOpenNotice(null);
        }
        return;
      }
      if (result.kind === "missing") {
        const cleared = clearQuestionOutcome(targetScopeKey, generation);
        if (cleared && currentScopeKeyRef.current === targetScopeKey) {
          setClosed(true);
          setOpenNotice(null);
        }
        return;
      }
      if (result.kind === "open") {
        const cleared = clearQuestionOutcome(targetScopeKey, generation);
        if (cleared && currentScopeKeyRef.current === targetScopeKey) {
          setOpenNotice(QUESTION_STILL_OPEN_NOTICE);
        }
        return;
      }
      updateQuestionOutcomeEntry(targetScopeKey, generation, {
        state: "error",
        message: result.message,
      });
    } finally {
      endQuestionOutcomeCheck(targetScopeKey);
    }
  };

  if (!pending) {
    return (
      <NaraQuestionAnsweredSummary
        payload={payload}
        answers={effectiveItem.answers ?? {}}
        status={
          effectiveItem.status === "completed"
            ? "completed"
            : effectiveItem.status === "declined"
              ? "declined"
              : "cancelled"
        }
        decidedBy={effectiveItem.decidedBy}
      />
    );
  }

  if (isClosed) {
    return <NaraQuestionClosedNotice />;
  }

  if (docked) {
    return (
      <p
        data-part="run"
        data-state="waiting"
        data-testid="question-waiting-row"
        className="flex min-h-9 items-center gap-3 text-[length:var(--t-body)] text-[var(--fg3)]"
      >
        <MessageCircleQuestion className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
        <span>답을 기다리는 중</span>
      </p>
    );
  }

  const isBusyForCurrent =
    pendingScopeKey === questionScopeKey ||
    settledScopeKey === questionScopeKey ||
    inFlightSubmitKeysRef.current.has(questionScopeKey);

  const sendResponse = (response: RuntimeResponse) => {
    if (isBusyForCurrent || unknownOutcome || readOnlyReason || offline) {
      return;
    }
    inFlightSubmitKeysRef.current.add(questionScopeKey);
    submit.mutate({
      targetScopeKey: questionScopeKey,
      targetSessionId: sessionId,
      targetRequestId: item.requestId,
      response,
    });
  };

  return (
    <NaraQuestionDock
      payload={payload}
      mode="standalone"
      pending={pendingScopeKey === questionScopeKey || settledScopeKey === questionScopeKey}
      offline={offline}
      disabledReason={readOnlyReason}
      errorText={errorText}
      unknownOutcome={unknownOutcome}
      checkFirstState={checkFirstState}
      checkFirstMessage={checkFirstMessage}
      onCheckFirst={() => void handleCheckFirst()}
      onSubmit={(answers) => sendResponse({ kind: "answer", answers })}
      onCancel={item.mcpServer ? () => sendResponse({ kind: "cancel" }) : undefined}
    />
  );
}
