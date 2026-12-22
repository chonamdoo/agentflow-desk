import { getDraft, useComposerStore } from "@/stores/composer";

export function startDraft(draftKey: string, opening: string): void {
  const store = useComposerStore.getState();
  const written = getDraft(store, draftKey).text;
  if (!written.startsWith(opening)) store.setText(draftKey, `${opening}${written}`);
  store.focus();
}
