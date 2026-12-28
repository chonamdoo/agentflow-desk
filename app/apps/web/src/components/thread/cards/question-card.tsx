import type { ItemOf, RuntimeResponse, Snapshot } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { MessageCircleQuestion } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import {
  classifyRespondError,
  fromUserQuestionItem,
  NaraQuestionAnsweredSummary,
  NaraQuestionClosedNotice,
  NaraQuestionDock,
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
  const [closed, setClosed] = useState(false);
  const payload = useMemo(() => fromUserQuestionItem(item), [item]);
  const pending = item.status === "in_progress";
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
    onSuccess: () => {
      queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
        s
          ? {
              ...s,
              inbox: s.inbox.map((entry) =>
                entry.sessionId === sessionId &&
                entry.requestId === item.requestId &&
                entry.status === "open"
                  ? { ...entry, status: "resolved" }
                  : entry,
              ),
            }
          : s,
      );
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session", sessionId] });
    },
    onError: (e) => {
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session", sessionId] });
      const kind = classifyRespondError(e);
      if (kind === "already_settled" || kind === "turn_not_active") {
        setClosed(true);
        return;
      }
      toast.error("Couldn't send your answer", { description: e.message });
    },
    onSettled: () => {
      inFlightRef.current = false;
    },
  });

  if (!pending) {
    return (
      <NaraQuestionAnsweredSummary
        payload={payload}
        answers={item.answers ?? {}}
        status={item.status === "completed" ? "completed" : item.status === "declined" ? "declined" : "cancelled"}
        decidedBy={item.decidedBy}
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
    if (inFlightRef.current || submit.isPending || submit.isSuccess || readOnlyReason || offline) {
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
      onSubmit={(answers) => sendResponse({ kind: "answer", answers })}
      onCancel={item.mcpServer ? () => sendResponse({ kind: "cancel" }) : undefined}
    />
  );
}
