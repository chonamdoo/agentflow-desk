import {
  type ComposerSegment,
  rebuildSegmentsWithChips,
  serializeSegments,
  syncSegmentsWithAttachments,
} from "@/components/composer/composer-document";
import { applySuggestionDraftText, attachmentIdsOf } from "@/lib/new-session-starters";
import { getDraft, useComposerStore } from "@/stores/composer";

export interface AppliedDraftText {
  readonly previousText: string;
  readonly previousSegments?: readonly ComposerSegment[];
  readonly appliedText: string;
  readonly appliedAttachmentIds: readonly string[];
}

export function applyDraftText(
  draftKey: string,
  prompt: string,
  mode: "fill" | "append" | "replace",
): AppliedDraftText {
  const store = useComposerStore.getState();
  const previous = getDraft(store, draftKey);
  const existing = previous.segments
    ? syncSegmentsWithAttachments(previous.segments, previous.attachments)
    : rebuildSegmentsWithChips(previous.text, previous.attachments);
  let appliedText = applySuggestionDraftText(previous.text, prompt, mode);
  if (existing?.some((segment) => segment.kind === "chip")) {
    const added: ComposerSegment = {
      kind: "text",
      text: mode === "append" && previous.text.length > 0 ? `\n${prompt}` : prompt,
    };
    const kept = mode === "append" ? existing : existing.filter((seg) => seg.kind === "chip");
    const next = added.text.length > 0 ? [...kept, added] : kept;
    appliedText = serializeSegments(next, previous.attachments);
    store.setDocument(draftKey, next, previous.attachments);
  } else {
    store.setText(draftKey, appliedText);
  }
  return {
    previousText: previous.text,
    ...(previous.segments ? { previousSegments: previous.segments } : {}),
    appliedText,
    appliedAttachmentIds: attachmentIdsOf(previous),
  };
}

export function restoreDraftText(
  draftKey: string,
  applied: Pick<AppliedDraftText, "previousText" | "previousSegments">,
): void {
  const store = useComposerStore.getState();
  const { attachments } = getDraft(store, draftKey);
  const segments = applied.previousSegments ?? [
    { kind: "text" as const, text: applied.previousText },
  ];
  store.setDocument(draftKey, syncSegmentsWithAttachments(segments, attachments), attachments);
}
