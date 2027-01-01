import { type LucideIcon, RotateCcw } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { RequestExample, type RequestKind } from "@/components/request-example";
import { StarterOverwriteDialog } from "@/components/starter-overwrite-dialog";
import { Button } from "@/components/ui/button";
import { hasOpenModalDialog, isSafelyFocusable } from "@/lib/focus-safety";
import { useI18n } from "@/lib/i18n";
import {
  applySuggestionDraftText,
  attachmentIdsOf,
  getStarterCopy,
  hasExistingDraftContent,
  sameAttachmentIds,
} from "@/lib/new-session-starters";
import { type Draft, draftActionAllowed, getDraft, useComposerStore } from "@/stores/composer";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";

export interface SuggestionItem {
  readonly kind?: RequestKind;
  readonly icon?: LucideIcon | string;
  readonly text: string;
  readonly draft?: string;
  readonly summary?: string;
  readonly testId?: string;
  readonly onAction?: (triggerEl: HTMLButtonElement | null) => void;
}

interface PendingSuggestionChoice {
  readonly draftKey: string;
  readonly prompt: string;
  readonly hasText: boolean;
  readonly existingText: string;
  readonly attachmentCount: number;
  readonly triggerEl: HTMLButtonElement | null;
}

type PendingSuggestionDialogClose =
  | {
      readonly kind: "confirm";
      readonly draftKey: string;
    }
  | {
      readonly kind: "cancel";
      readonly draftKey: string;
      readonly triggerEl: HTMLButtonElement | null;
    };

interface SuggestionUndoSnapshot {
  readonly draftKey: string;
  readonly previousText: string;
  readonly appliedText: string;
  readonly appliedAttachmentIds: readonly string[];
  readonly appliedIssue: Draft["pmIssue"];
  readonly restore?: () => void;
}

export function SuggestionGrid({
  draftKey,
  items,
  isComposing = false,
  onAfterApply,
}: {
  draftKey: string;
  items: readonly SuggestionItem[];
  isComposing?: boolean;
  onAfterApply?: (mode: "fill" | "append" | "replace") => (() => void) | undefined;
}) {
  const { lang } = useI18n();
  const copy = getStarterCopy(lang);
  const epoch = useComposerDraftAuthEpoch();
  const [pendingChoice, setPendingChoice] = useState<PendingSuggestionChoice | null>(null);
  const [undoSnapshot, setUndoSnapshot] = useState<SuggestionUndoSnapshot | null>(null);
  const pendingDialogCloseRef = useRef<PendingSuggestionDialogClose | null>(null);
  const mountedRef = useRef(true);
  const draftKeyRef = useRef(draftKey);
  draftKeyRef.current = draftKey;
  const isComposingRef = useRef(isComposing);
  isComposingRef.current = isComposing;
  useLayoutEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      pendingDialogCloseRef.current = null;
    };
  }, []);
  const draft = useComposerStore((s) => getDraft(s, draftKey));
  const visiblePendingChoice =
    !isComposing && pendingChoice !== null && pendingChoice.draftKey === draftKey
      ? pendingChoice
      : null;

  if (undoSnapshot && draft.pmIssue !== undoSnapshot.appliedIssue) {
    setUndoSnapshot(null);
  }
  const canUndo =
    !isComposing &&
    undoSnapshot !== null &&
    undoSnapshot.draftKey === draftKey &&
    draft.text === undoSnapshot.appliedText &&
    sameAttachmentIds(draft.attachments, undoSnapshot.appliedAttachmentIds);

  const applyDraftNow = (
    prompt: string,
    mode: "fill" | "append" | "replace",
    expectedDraftKey: string,
  ) => {
    if (isComposing || expectedDraftKey !== draftKey || !draftActionAllowed(epoch)) return;
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    const nextText = applySuggestionDraftText(liveDraft.text, prompt, mode);
    store.setText(draftKey, nextText);
    const appliedText = getDraft(useComposerStore.getState(), draftKey).text;
    const restoreAfterApply = onAfterApply?.(mode);
    if (mode === "append" || mode === "replace") {
      setUndoSnapshot({
        draftKey,
        previousText: liveDraft.text,
        appliedText,
        appliedAttachmentIds: attachmentIdsOf(liveDraft),
        appliedIssue: getDraft(useComposerStore.getState(), draftKey).pmIssue,
        restore: typeof restoreAfterApply === "function" ? restoreAfterApply : undefined,
      });
    } else {
      setUndoSnapshot(null);
    }
    store.focus();
  };

  const handleSelect = (item: SuggestionItem, triggerEl: HTMLButtonElement | null) => {
    if (isComposing || !draftActionAllowed(epoch)) return;
    if (item.onAction) {
      item.onAction(triggerEl);
      return;
    }
    const prompt = item.draft ?? item.text;
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    if (hasExistingDraftContent(liveDraft)) {
      pendingDialogCloseRef.current = null;
      setPendingChoice({
        draftKey,
        prompt,
        hasText: liveDraft.text.length > 0,
        existingText: liveDraft.text,
        attachmentCount: liveDraft.attachments.length,
        triggerEl,
      });
      return;
    }
    applyDraftNow(prompt, "fill", draftKey);
  };

  const handleConfirmPending = (mode: "append" | "replace") => {
    const choice = visiblePendingChoice;
    pendingDialogCloseRef.current = {
      kind: "confirm",
      draftKey: choice?.draftKey ?? draftKey,
    };
    setPendingChoice(null);
    if (!choice || choice.draftKey !== draftKey || isComposing) return;
    applyDraftNow(choice.prompt, mode, choice.draftKey);
  };

  const handleCancelPending = () => {
    if (pendingDialogCloseRef.current !== null) return;
    const choice = visiblePendingChoice;
    pendingDialogCloseRef.current = {
      kind: "cancel",
      draftKey: choice?.draftKey ?? draftKey,
      triggerEl: choice?.triggerEl ?? null,
    };
    setPendingChoice(null);
  };

  const handleUndo = () => {
    if (!undoSnapshot || isComposing || !draftActionAllowed(epoch)) return;
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    if (
      undoSnapshot.draftKey !== draftKey ||
      liveDraft.pmIssue !== undoSnapshot.appliedIssue ||
      liveDraft.text !== undoSnapshot.appliedText ||
      !sameAttachmentIds(liveDraft.attachments, undoSnapshot.appliedAttachmentIds)
    ) {
      setUndoSnapshot(null);
      return;
    }
    store.setText(draftKey, undoSnapshot.previousText);
    undoSnapshot.restore?.();
    store.focus();
    setUndoSnapshot(null);
  };

  return (
    <>
      {canUndo && (
        <div
          role="status"
          data-testid="starter-undo-banner"
          className="mt-[var(--s4u)] flex flex-wrap items-center justify-between gap-[var(--s2u)] rounded-[var(--r-lg)] bg-[var(--s2)] px-[var(--s4u)] py-[var(--s3u)] text-left text-xs text-[var(--fg2)]"
        >
          <span>{copy.undoAppliedNotice}</span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            data-testid="starter-undo-replace"
            className="h-11 min-h-11"
            onClick={handleUndo}
          >
            <RotateCcw className="size-3.5" />
            {copy.undoReplace}
          </Button>
        </div>
      )}
      <div className="request-grid" data-count={items.length} data-testid="starter-grid">
        {items.map((item) => (
          <RequestExample
            key={item.testId ?? item.text}
            icon={item.icon}
            kind={item.kind}
            summary={item.summary}
            data-testid={item.testId}
            onClick={(event) => handleSelect(item, event.currentTarget)}
          >
            {item.text}
          </RequestExample>
        ))}
      </div>
      <StarterOverwriteDialog
        open={visiblePendingChoice !== null}
        copy={copy}
        lang={lang}
        hasText={Boolean(visiblePendingChoice?.hasText)}
        existingText={visiblePendingChoice?.existingText ?? ""}
        attachmentCount={visiblePendingChoice?.attachmentCount ?? 0}
        onOpenChange={(open) => {
          if (!open && pendingDialogCloseRef.current === null) {
            handleCancelPending();
          }
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          const pending = pendingDialogCloseRef.current;
          pendingDialogCloseRef.current = null;
          if (!pending || !mountedRef.current) return;
          if (draftKeyRef.current !== pending.draftKey) return;
          if (isComposingRef.current || hasOpenModalDialog() || !draftActionAllowed(epoch)) return;
          if (pending.kind === "confirm") {
            useComposerStore.getState().focus();
            return;
          }
          if (isSafelyFocusable(pending.triggerEl)) {
            pending.triggerEl.focus();
          }
        }}
        onAppend={() => handleConfirmPending("append")}
        onReplace={() => handleConfirmPending("replace")}
        onKeep={handleCancelPending}
      />
    </>
  );
}
