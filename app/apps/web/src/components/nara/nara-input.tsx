import { ArrowUp, Mic, Paperclip, Square } from "lucide-react";
import { type KeyboardEvent, useRef, useState } from "react";
import { cn } from "@/lib/utils";

export type NaraInputQueueMode = "now" | "after";

export function NaraInput({
  value,
  onChange,
  onSend,
  onStop,
  onAttach,
  onVoice,
  placeholder = "할 일을 적어 주세요",
  suggestion,
  suggestionIndex,
  suggestionTotal,
  onCycleSuggestion,
  recipientLabel,
  modelLabel,
  busy = false,
  offline = false,
  blocked = false,
  errorText,
  uploadPercent,
  queueMode = "after",
  onQueueModeChange,
  className,
}: {
  value: string;
  onChange: (next: string) => void;
  onSend: () => void;
  onStop?: () => void;
  onAttach?: () => void;
  onVoice?: () => void;
  placeholder?: string;
  suggestion?: string;
  suggestionIndex?: number;
  suggestionTotal?: number;
  onCycleSuggestion?: (delta: 1 | -1) => void;
  recipientLabel?: string;
  modelLabel?: string;
  busy?: boolean;
  offline?: boolean;
  blocked?: boolean;
  errorText?: string;
  uploadPercent?: number;
  queueMode?: NaraInputQueueMode;
  onQueueModeChange?: (mode: NaraInputQueueMode) => void;
  className?: string;
}) {
  const [composing, setComposing] = useState(false);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const canShowSuggestion =
    Boolean(suggestion) && value.length === 0 && !busy && !offline && !blocked;
  const sendDisabled = offline || blocked || value.trim().length === 0;

  const insertSuggestion = () => {
    if (!suggestion || composing || value.length > 0) return;
    onChange(suggestion);
    textareaRef.current?.focus();
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.nativeEvent.isComposing || composing) return;
    if (event.key === "Tab" && canShowSuggestion) {
      event.preventDefault();
      insertSuggestion();
      return;
    }
    if (event.key === "ArrowDown" && canShowSuggestion && onCycleSuggestion) {
      event.preventDefault();
      onCycleSuggestion(1);
      return;
    }
    if (event.key === "ArrowUp" && canShowSuggestion && onCycleSuggestion) {
      event.preventDefault();
      onCycleSuggestion(-1);
      return;
    }
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      if (!sendDisabled && !busy) onSend();
    }
  };

  return (
    <div
      data-part="input"
      data-busy={busy ? "true" : undefined}
      data-offline={offline ? "true" : undefined}
      className={cn("rounded-[var(--r-xl)] bg-[var(--card)] p-2 shadow-[var(--lift-2)]", className)}
    >
      {errorText && (
        <p role="alert" className="px-2 pb-1 text-[length:var(--t-2xs)] text-[var(--failed)]">
          {errorText}
        </p>
      )}
      {offline && (
        <p className="px-2 pb-1 text-[length:var(--t-2xs)] text-[var(--fg3)]">
          연결이 끊겨 보낼 수 없어요. 적은 글은 그대로 보관해요.
        </p>
      )}
      {typeof uploadPercent === "number" && (
        <div className="mb-1.5 flex items-center gap-2 px-2">
          <div className="h-1 flex-1 overflow-hidden rounded-[var(--r-pill)] bg-[var(--s3)]">
            <div
              className="h-full bg-[var(--fg2)]"
              style={{ width: `${Math.min(100, Math.max(0, uploadPercent))}%` }}
            />
          </div>
          <span className="text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
            {Math.round(uploadPercent)}%
          </span>
        </div>
      )}
      {busy && onQueueModeChange && (
        <div className="mb-1.5 flex items-center gap-1 px-2">
          <button
            type="button"
            aria-pressed={queueMode === "now"}
            onClick={() => onQueueModeChange("now")}
            className={cn(
              "nara-focus-inset rounded-[var(--r-sm)] px-2 py-0.5 text-[length:var(--t-2xs)]",
              queueMode === "now" ? "bg-[var(--sel)] text-[var(--fg)]" : "text-[var(--fg3)]",
            )}
          >
            지금 반영
          </button>
          <button
            type="button"
            aria-pressed={queueMode === "after"}
            onClick={() => onQueueModeChange("after")}
            className={cn(
              "nara-focus-inset rounded-[var(--r-sm)] px-2 py-0.5 text-[length:var(--t-2xs)]",
              queueMode === "after" ? "bg-[var(--sel)] text-[var(--fg)]" : "text-[var(--fg3)]",
            )}
          >
            끝난 뒤
          </button>
        </div>
      )}
      <div className="relative">
        <textarea
          ref={textareaRef}
          value={value}
          onChange={(event) => onChange(event.target.value)}
          onKeyDown={handleKeyDown}
          onCompositionStart={() => setComposing(true)}
          onCompositionEnd={() => setComposing(false)}
          placeholder={canShowSuggestion ? "" : placeholder}
          aria-label="메시지"
          className="block min-h-11 max-h-40 w-full resize-none border-0 bg-transparent px-2 py-2 text-[length:var(--t-message)] leading-[var(--lh-message)] text-[var(--fg)] outline-none placeholder:text-[var(--fg4)]"
        />
        {canShowSuggestion && suggestion && (
          <div className="pointer-events-none absolute inset-x-2 top-2 flex items-center gap-1.5 text-[length:var(--t-message)] text-[var(--fg3)]">
            <p className="min-w-0 flex-1 truncate">{suggestion}</p>
            {typeof suggestionIndex === "number" && typeof suggestionTotal === "number" && (
              <span className="shrink-0 text-[length:var(--t-2xs)] tabular-nums">
                {suggestionIndex + 1}/{suggestionTotal}
              </span>
            )}
            <button
              type="button"
              onClick={insertSuggestion}
              data-testid="nara-input-insert-suggestion"
              className="pointer-events-auto nara-focus-inset shrink-0 rounded-[var(--r-sm)] bg-[var(--s2)] px-2 py-0.5 text-[length:var(--t-2xs)] text-[var(--fg)] hover:bg-[var(--s3)]"
            >
              넣기
            </button>
          </div>
        )}
      </div>
      <div className="mt-1 flex items-center gap-1">
        {onAttach && (
          <button
            type="button"
            onClick={onAttach}
            aria-label="파일 붙이기"
            className="nara-focus-inset grid size-9 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] max-md:size-11"
          >
            <Paperclip className="size-4" aria-hidden="true" />
          </button>
        )}
        {recipientLabel && (
          <span className="truncate px-2 text-[length:var(--t-ui)] text-[var(--fg3)]">
            {recipientLabel}
          </span>
        )}
        {modelLabel && (
          <span className="truncate px-2 text-[length:var(--t-ui)] text-[var(--fg3)]">
            {modelLabel}
          </span>
        )}
        <span className="flex-1" />
        {onVoice && (
          <button
            type="button"
            onClick={onVoice}
            aria-label="말하기"
            className="nara-focus-inset grid size-9 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] max-md:size-11"
          >
            <Mic className="size-4" aria-hidden="true" />
          </button>
        )}
        {busy && value.trim().length === 0 && onStop ? (
          <button
            type="button"
            onClick={onStop}
            aria-label="멈추기"
            className="nara-focus-inset grid size-9 shrink-0 place-items-center rounded-[var(--r-pill)] bg-[var(--action)] text-[var(--action-ink)] max-md:size-11"
          >
            <Square className="size-3.5 fill-current" aria-hidden="true" />
          </button>
        ) : (
          <button
            type="button"
            onClick={onSend}
            disabled={sendDisabled}
            aria-label="보내기"
            data-testid="nara-input-send"
            className="nara-focus-inset grid size-9 shrink-0 place-items-center rounded-[var(--r-pill)] bg-[var(--action)] text-[var(--action-ink)] disabled:cursor-default disabled:bg-[var(--s2)] disabled:text-[var(--fg4)] max-md:size-11"
          >
            <ArrowUp className="size-4" aria-hidden="true" />
          </button>
        )}
      </div>
    </div>
  );
}
