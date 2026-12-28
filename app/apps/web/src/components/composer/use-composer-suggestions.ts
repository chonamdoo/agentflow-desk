import {
  type Dispatch,
  type SetStateAction,
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { type ComposerAttachment, getDraft, useComposerStore } from "@/stores/composer";
import {
  type ComposerSegment,
  replaceRangeAtomic,
  resolveDocument,
  serializeSegments,
  triggerSliceAtCaret,
} from "./composer-document";
import { setDomSelection } from "./inline-chip-editor";
import { applyTrigger } from "./trigger";
import { type SuggestionSource, useSuggestions } from "./use-suggestions";

export function useComposerSuggestions(
  draftKey: string,
  text: string,
  source: SuggestionSource,
  docParts?: {
    readonly segments?: readonly ComposerSegment[];
    readonly attachments?: readonly ComposerAttachment[];
  },
) {
  const { setText, setDocument } = useComposerStore.getState();
  const ref = useRef<HTMLTextAreaElement | HTMLElement | null>(null);
  const pendingCaretRef = useRef<{ draftKey: string; text: string; caret: number } | null>(null);
  const [caret, setCaretState] = useState(0);
  const setCaret: Dispatch<SetStateAction<number>> = useCallback(
    (nextCaret) => {
      const pending = pendingCaretRef.current;
      if (pending && pending.draftKey === draftKey) return;
      setCaretState(nextCaret);
    },
    [draftKey],
  );
  const slice =
    docParts?.segments !== undefined
      ? triggerSliceAtCaret(docParts.segments, caret)
      : { text, caret, segmentStart: 0 };
  const suggestions = useSuggestions(source, slice.text, slice.caret, {
    allowCommand: slice.segmentStart === 0,
  });

  useLayoutEffect(() => {
    const pending = pendingCaretRef.current;
    if (!pending) return;
    pendingCaretRef.current = null;
    const el = ref.current;
    if (!el || draftKey !== pending.draftKey || text !== pending.text) return;
    if (el instanceof HTMLTextAreaElement) {
      if (el.value === pending.text) {
        el.setSelectionRange(pending.caret, pending.caret);
      }
    } else {
      setDomSelection(el, { anchor: pending.caret, focus: pending.caret });
    }
  }, [draftKey, text]);

  const pick = (insert: string) => {
    if (!suggestions.trigger) return;
    const localNext = applyTrigger(slice.text, slice.caret, suggestions.trigger, insert);
    if (docParts?.segments !== undefined) {
      const doc = resolveDocument(text, docParts.attachments ?? [], docParts.segments);
      const suffix = slice.text.slice(slice.caret);
      const separator = suggestions.trigger.kind === "command" && /^\s/.test(suffix) ? "" : " ";
      const replacement = `${insert}${separator}`;
      const nextDoc = replaceRangeAtomic(
        doc,
        slice.segmentStart + suggestions.trigger.start,
        slice.segmentStart + slice.caret,
        replacement,
      );
      const nextText = serializeSegments(nextDoc.segments, nextDoc.attachments);
      const nextCaret = nextDoc.selection.focus;
      if (nextText === text) {
        pendingCaretRef.current = null;
        const el = ref.current;
        if (el instanceof HTMLTextAreaElement) {
          el.setSelectionRange(nextCaret, nextCaret);
        } else if (el) {
          setDomSelection(el, { anchor: nextCaret, focus: nextCaret });
        }
      } else {
        pendingCaretRef.current = { draftKey, text: nextText, caret: nextCaret };
        setDocument(draftKey, [...nextDoc.segments], [...nextDoc.attachments]);
        if (getDraft(useComposerStore.getState(), draftKey).text !== nextText) {
          pendingCaretRef.current = null;
          return;
        }
      }
      setCaretState(nextCaret);
      return;
    }
    if (localNext.text === text) {
      pendingCaretRef.current = null;
      const el = ref.current;
      if (el instanceof HTMLTextAreaElement) {
        el.setSelectionRange(localNext.caret, localNext.caret);
      } else if (el) {
        setDomSelection(el, { anchor: localNext.caret, focus: localNext.caret });
      }
    } else {
      pendingCaretRef.current = { draftKey, ...localNext };
      setText(draftKey, localNext.text);
      if (getDraft(useComposerStore.getState(), draftKey).text !== localNext.text) {
        pendingCaretRef.current = null;
        return;
      }
    }
    setCaretState(localNext.caret);
  };

  return { ref, setCaret, suggestions, pick };
}
