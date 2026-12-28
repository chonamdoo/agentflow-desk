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
  const fullMatch =
    current.text === text && current.attachments.length === removed.length;
  const segments = fullMatch ? submitted.segments : undefined;
  if (!current.pmIssue && fullMatch) {
    store.clear(key);
  } else {
    if (text) store.setText(key, "");
    for (const file of removed) store.removeAttachment(key, file.id);
    store.bumpClearVersion(key);
  }
  return (error: unknown) => {
    if (
      epoch !== getComposerDraftAuthEpoch() ||
      (error instanceof ApiRequestError && error.status === 401)
    )
      return;
    const restored: Draft = { ...submitted, text, attachments: removed };
    if (segments !== undefined) {
      restored.segments = segments;
    } else {
      delete restored.segments;
    }
    restoreFailedDraft(key, restored);
  };
}
