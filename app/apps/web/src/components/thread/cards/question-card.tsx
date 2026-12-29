import type { ItemOf, RuntimeResponse } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { MessageCircleQuestion } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import {
  classifyRespondError,
  fromUserQuestionItem,
  isUncertainQuestionOutcomeError,
  NaraQuestionAnsweredSummary,
  NaraQuestionClosedNotice,
  NaraQuestionDock,
  patchInboxRequestStatus,
  QUESTION_STILL_OPEN_NOTICE,
  type QuestionCheckFirstState,
  recheckRespondQuestionOutcome,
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
  const inFlightRef = useRef(false);
  const checkInFlightRef = useRef(false);
  const [syncedRequestId, setSyncedRequestId] = useState(item.requestId);
  const [closed, setClosed] = useState(false);
  const [unknownOutcome, setUnknownOutcome] = useState(false);
  const [checkFirstState, setCheckFirstState] = useState<QuestionCheckFirstState>("idle");
  const [checkFirstMessage, setCheckFirstMessage] = useState<string | null>(null);
  const [errorText, setErrorText] = useState<string | null>(null);
  const [checkedItem, setCheckedItem] = useState<ItemOf<"user_question"> | null>(null);

  if (syncedRequestId !== item.requestId) {
    setSyncedRequestId(item.requestId);
    setClosed(false);
    setUnknownOutcome(false);
    setCheckFirstState("idle");
    setCheckFirstMessage(null);
    setErrorText(null);
    setCheckedItem(null);
  }

  const effectiveItem =
    item.status !== "in_progress"
      ? item
      : checkedItem && checkedItem.requestId === item.requestId
        ? checkedItem
        : item;
  const payload = useMemo(() => fromUserQuestionItem(effectiveItem), [effectiveItem]);
  const pending = effectiveItem.status === "in_progress";
  const isClosed = closedProp || closed;

  const submit = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: (response: RuntimeResponse) => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return client.respond(sessionId, item.requestId, response);
    },
    onMutate: () => {
      setErrorText(null);
      setCheckFirstMessage(null);
    },
    onSuccess: () => {
      patchInboxRequestStatus(queryClient, sessionId, item.requestId, "resolved");
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session", sessionId] });
    },
    onError: (e) => {
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session", sessionId] });
      const kind = classifyRespondError(e);
      if (kind === "already_settled" || kind === "turn_not_active") {
        setClosed(true);
        setUnknownOutcome(false);
        setCheckFirstState("idle");
        setCheckFirstMessage(null);
        return;
      }
      if (isUncertainQuestionOutcomeError(e)) {
        setUnknownOutcome(true);
        setCheckFirstState("idle");
        setCheckFirstMessage(null);
        setErrorText(null);
        return;
      }
      setErrorText(e.message);
      toast.error("Couldn't send your answer", { description: e.message });
    },
    onSettled: () => {
      inFlightRef.current = false;
    },
  });

  const handleCheckFirst = async () => {
    if (checkInFlightRef.current) return;
    checkInFlightRef.current = true;
    setCheckFirstState("checking");
    setCheckFirstMessage(null);
    try {
      const result = await recheckRespondQuestionOutcome({
        client,
        queryClient,
        sessionId,
        itemId: item.id,
        requestId: item.requestId,
        lang,
      });
      if (result.kind === "settled") {
        if (result.item) setCheckedItem(result.item);
        setUnknownOutcome(false);
        setCheckFirstState("idle");
        setCheckFirstMessage(null);
        return;
      }
      if (result.kind === "missing") {
        setClosed(true);
        setUnknownOutcome(false);
        setCheckFirstState("idle");
        setCheckFirstMessage(null);
        return;
      }
      if (result.kind === "open") {
        setUnknownOutcome(false);
        setCheckFirstState("idle");
        setCheckFirstMessage(QUESTION_STILL_OPEN_NOTICE);
        return;
      }
      setCheckFirstState("error");
      setCheckFirstMessage(result.message);
    } finally {
      checkInFlightRef.current = false;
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

  const sendResponse = (response: RuntimeResponse) => {
    if (
      inFlightRef.current ||
      submit.isPending ||
      submit.isSuccess ||
      unknownOutcome ||
      readOnlyReason ||
      offline
    ) {
      return;
    }
    inFlightRef.current = true;
    submit.mutate(response);
  };

  return (
    <NaraQuestionDock
      payload={payload}
      mode="standalone"
      pending={submit.isPending || submit.isSuccess}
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
