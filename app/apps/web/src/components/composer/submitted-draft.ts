import { ApiRequestError } from "@/lib/api/http";
import { createOfflineApiError } from "@/lib/offline-guard";
import {
  type Draft,
  draftActionAllowed,
  getDraft,
  restoreFailedDraft,
  useComposerStore,
} from "@/stores/composer";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";

export function clearSubmittedDraft(key: string, submitted: Draft, epoch: number) {
  const store = useComposerStore.getState();
  const current = getDraft(store, key);
  if (
    !draftActionAllowed(epoch) ||
    current.recipient !== submitted.recipient ||
    current.pmIssue !== submitted.pmIssue
  ) {
    throw createOfflineApiError();
  }
  const text = current.text === submitted.text ? submitted.text : "";
  const removed =
    current.attachments === submitted.attachments
      ? submitted.attachments
      : current.attachments.filter((file) => submitted.attachments.some((a) => a.id === file.id));
  if (!current.pmIssue && current.text === text && current.attachments.length === removed.length) {
    store.clear(key);
  } else {
    if (text) store.setText(key, "");
    for (const file of removed) store.removeAttachment(key, file.id);
  }
  return (error: unknown) => {
    if (
      epoch !== getComposerDraftAuthEpoch() ||
      (error instanceof ApiRequestError && error.status === 401)
    )
      return;
    restoreFailedDraft(key, { ...submitted, text, attachments: removed });
  };
}
