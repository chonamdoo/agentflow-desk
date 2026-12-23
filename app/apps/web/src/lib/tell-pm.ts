import type { Session } from "@codeden/contracts";
import { useIsMutating, useMutation } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { toast } from "sonner";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useClient } from "./api";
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

export function useTellPm(session: Session) {
  const client = useClient();
  const navigate = useNavigate();
  const { lang, t } = useI18n();
  const projectArchived = useProjectArchived(session.projectId);
  const { projectId } = session;
  const openPm = () => {
    if (projectId) void navigate({ to: "/projects/$projectId/pm", params: { projectId } });
  };
  const mutationKey = ["tell-pm", session.id];
  const pending = useIsMutating({ mutationKey }) > 0;
  const tell = useMutation({
    networkMode: "always",
    retry: false,
    mutationKey,
    onMutate: () => ({ epoch: getComposerDraftAuthEpoch() }),
    mutationFn: async ({ kind, about, answer }: TellPmInput) => {
      if (isClientDisconnected()) throw createOfflineApiError(lang);
      const lead = t(kind === "task" ? "tellPm.taskLead" : "tellPm.noteLead");
      const source = t("tellPm.source", { title: about.title ?? about.purpose, id: about.id });
      const text = `${lead}\n\n${source}\n\n${quoteText(answer)}`;
      return client.orchestration.send("pm", projectId, { text }, "queue");
    },
    onSuccess: ({ status }, { kind }, { epoch }) => {
      if (kind === "note" || epoch !== getComposerDraftAuthEpoch()) return;
      toast.success(t("tellPm.taskSent"), {
        description: t(status === "queued" ? "tellPm.queued" : "tellPm.started"),
        action: { label: t("tellPm.open"), onClick: openPm },
      });
    },
    onError: (error) => toast.error(t("tellPm.error"), { description: error.message }),
  });
  return {
    available: Boolean(projectId) && !projectArchived && !session.archivedAt,
    pending,
    toldAnswerId: tell.isSuccess ? tell.variables.answerId : undefined,
    tell: (input: TellPmInput) => {
      if (!pending) tell.mutate(input);
    },
    openPm,
  };
}
