import type { Session } from "@codeden/contracts";
import {
  useIsMutating,
  useMutation,
  useMutationState,
  useQueryClient,
} from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { toast } from "sonner";
import {
  getComposerDraftAuthEpoch,
  useComposerDraftAuthEpoch,
} from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useClient } from "./api";
import { ApiRequestError } from "./api/http";
import { createClientMessageId, shouldPreserveClientMessageIdOnError } from "./client-message-id";
import { useI18n } from "./i18n";
import { createOfflineApiError, isClientDisconnected } from "./offline-guard";
import { useProjectArchived } from "./queries";
import { quoteText } from "./quote";
import type { TranscriptState } from "./transcript/reducer";

export type TellPmKind = "task" | "note";

export interface TellPmInput {
  kind: TellPmKind;
  about: Pick<Session, "id" | "title" | "purpose">;
  answer: string;
  answerId?: string;
}

export function lastFinishedAnswer(
  transcript: TranscriptState | undefined,
): { id: string; text: string } | null {
  const thread = transcript?.threads[transcript.rootThreadId ?? ""];
  for (const id of [...(thread?.itemIds ?? [])].reverse()) {
    const entry = transcript?.items[id];
    if (entry?.item.kind !== "assistant_message" || !entry.item.text.trim()) continue;
    if (transcript?.turns[entry.turnId]?.status !== "completed") continue;
    return { id, text: entry.item.text };
  }
  return null;
}

const failedTellIds = new Map<string, string>();

useComposerDraftAuthEpoch.subscribe(() => {
  failedTellIds.clear();
});

export function useTellPm(session: Session) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const { lang, t } = useI18n();
  const projectArchived = useProjectArchived(session.projectId);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const { projectId } = session;
  const openPm = () => {
    if (projectId) void navigate({ to: "/projects/$projectId/pm", params: { projectId } });
  };
  const mutationKey = ["tell-pm", session.id];
  const pending = useIsMutating({ mutationKey }) > 0;
  const told = useMutationState({
    filters: { mutationKey, status: "success" },
    select: (sent) => (sent.state.variables as TellPmInput).answerId,
  });
  const tell = useMutation({
    networkMode: "always",
    retry: false,
    mutationKey,
    gcTime: Number.POSITIVE_INFINITY,
    onMutate: () => ({ epoch: getComposerDraftAuthEpoch() }),
    mutationFn: async ({ kind, about, answer, answerId }: TellPmInput) => {
      if (isClientDisconnected()) throw createOfflineApiError(lang);
      if (useConnectionStore.getState().viewOnly) {
        throw new ApiRequestError(403, "readonly_forbidden", t("connection.viewOnlyReadonly"));
      }
      const epoch = getComposerDraftAuthEpoch();
      const lead = t(kind === "task" ? "tellPm.taskLead" : "tellPm.noteLead");
      const source = t("tellPm.source", { title: about.title ?? about.purpose, id: about.id });
      const text = `${lead}\n\n${source}\n\n${quoteText(answer)}`;
      const retryKey = JSON.stringify([
        session.id,
        projectId ?? null,
        kind,
        about.id,
        answerId ?? null,
        text,
      ]);
      const clientMessageId = failedTellIds.get(retryKey) ?? createClientMessageId();
      failedTellIds.delete(retryKey);
      try {
        return await client.orchestration.send("pm", projectId, { text }, "queue", {
          clientMessageId,
        });
      } catch (error) {
        if (epoch === getComposerDraftAuthEpoch() && shouldPreserveClientMessageIdOnError(error)) {
          failedTellIds.set(retryKey, clientMessageId);
        }
        throw error;
      }
    },
    onSuccess: ({ status }, { kind }, { epoch }) => {
      if (epoch !== getComposerDraftAuthEpoch()) return;
      toast.success(t(kind === "task" ? "tellPm.taskSent" : "tellPm.noteSent"), {
        description: t(status === "queued" ? "tellPm.queued" : "tellPm.started"),
        action: { label: t("tellPm.open"), onClick: openPm },
      });
    },
    onError: (error, _input, started) => {
      if (started?.epoch !== getComposerDraftAuthEpoch()) return;
      toast.error(t("tellPm.error"), { description: error.message });
    },
  });
  return {
    available: Boolean(projectId) && !projectArchived && !session.archivedAt && !viewOnly,
    pending,
    hasTold: (answerId: string) => told.includes(answerId),
    tell: (input: TellPmInput) => {
      if (queryClient.isMutating({ mutationKey }) === 0) tell.mutate(input);
    },
    openPm,
  };
}
