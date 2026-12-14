import { ApiRequestError } from "@/lib/api/http";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";

export function clearSubmittedDraft(
  key: string,
  submittedText: string,
  submittedAttachmentIds: readonly string[],
) {
  const store = useComposerStore.getState();
  const current = getDraft(store, key);
  const text = current.text === submittedText ? submittedText : "";
  const removed = current.attachments.filter((file) => submittedAttachmentIds.includes(file.id));
  const connection = useConnectionStore.getState();
  let expired = connection.auth === "unauthorized";
  const unsubscribe = useConnectionStore.subscribe(({ auth, hostInstanceId }) => {
    if (auth !== connection.auth || hostInstanceId !== connection.hostInstanceId) expired = true;
  });
  if (!current.pmIssue && current.text === text && current.attachments.length === removed.length) {
    store.clear(key);
  } else {
    if (text) store.setText(key, "");
    for (const file of removed) store.removeAttachment(key, file.id);
  }
  return {
    unsubscribe,
    restore(error: unknown) {
      if (expired || (error instanceof ApiRequestError && error.status === 401)) return;
      const live = getDraft(useComposerStore.getState(), key);
      if (text && !live.text) store.setText(key, text);
      const missing = removed.filter((file) => !live.attachments.some((item) => item.id === file.id));
      if (missing.length) store.addAttachments(key, missing);
    },
  };
}
