import { useLayoutEffect, useRef, useState } from "react";
import { useComposerStore } from "@/stores/composer";
import { applyTrigger } from "./trigger";
import { type SuggestionSource, useSuggestions } from "./use-suggestions";

export function useComposerSuggestions(draftKey: string, text: string, source: SuggestionSource) {
  const { setText } = useComposerStore.getState();
  const ref = useRef<HTMLTextAreaElement>(null);
  const pendingCaretRef = useRef<{ draftKey: string; text: string; caret: number } | null>(null);
  const [caret, setCaret] = useState(0);
  const suggestions = useSuggestions(source, text, caret);

  useLayoutEffect(() => {
    const pending = pendingCaretRef.current;
    if (!pending) return;
    pendingCaretRef.current = null;
    const el = ref.current;
    if (el && draftKey === pending.draftKey && text === pending.text && el.value === pending.text) {
      el.setSelectionRange(pending.caret, pending.caret);
    }
  }, [draftKey, text]);

  const pick = (insert: string) => {
    if (!suggestions.trigger) return;
    const next = applyTrigger(text, caret, suggestions.trigger, insert);
    if (next.text === text) {
      pendingCaretRef.current = null;
      ref.current?.setSelectionRange(next.caret, next.caret);
    } else {
      pendingCaretRef.current = { draftKey, ...next };
      setText(draftKey, next.text);
    }
    setCaret(next.caret);
  };

  return { ref, setCaret, suggestions, pick };
}
