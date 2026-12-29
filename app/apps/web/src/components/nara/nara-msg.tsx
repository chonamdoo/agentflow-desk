import { AlertCircle, CheckCircle2, HelpCircle } from "lucide-react";
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export function NaraProviderMark({
  name,
  icon,
  className,
}: {
  name: string;
  icon?: ReactNode;
  className?: string;
}) {
  if (icon) {
    return (
      <span
        data-testid="nara-provider-mark"
        className={cn(
          "grid size-5 shrink-0 place-items-center overflow-hidden rounded-[var(--r-sm)]",
          className,
        )}
      >
        {icon}
      </span>
    );
  }
  const initial = name.trim().slice(0, 1).toUpperCase() || "?";
  return (
    <span
      data-testid="nara-provider-mark"
      aria-hidden="true"
      className={cn(
        "grid size-5 shrink-0 place-items-center rounded-[var(--r-sm)] bg-[var(--fg)] text-[length:var(--t-2xs)] font-semibold leading-none text-[var(--bg)]",
        className,
      )}
    >
      {initial}
    </span>
  );
}

export type NaraMsgSender = "user" | "assistant" | "bot";
export type NaraMsgState = "loading" | "streaming" | "failed" | "offline" | "done";
export type NaraEvidenceKind = "verified" | "guess";

export function NaraMsg({
  sender,
  author,
  providerIcon,
  content,
  attachments,
  state = "done",
  evidence,
  correctionLabel,
  onOpenEvidence,
  onOpenCorrection,
  onRetry,
  className,
}: {
  sender: NaraMsgSender;
  author: string;
  providerIcon?: ReactNode;
  content: ReactNode;
  attachments?: ReactNode;
  state?: NaraMsgState;
  evidence?: NaraEvidenceKind;
  correctionLabel?: string;
  onOpenEvidence?: () => void;
  onOpenCorrection?: () => void;
  onRetry?: () => void;
  className?: string;
}) {
  if (state === "loading") {
    return (
      <div
        data-part="msg"
        data-sender={sender}
        data-state="loading"
        className={cn("grid gap-2", className)}
      >
        <span className="h-3 w-4/5 rounded-[var(--r-sm)] bg-[var(--s2)]" />
        <span className="h-3 w-3/5 rounded-[var(--r-sm)] bg-[var(--s2)]" />
      </div>
    );
  }

  if (sender === "user") {
    return (
      <div
        data-part="msg"
        data-sender="user"
        data-state={state}
        className={cn(
          "ml-auto flex w-full min-w-0 max-w-[min(78%,528px)] flex-col items-end gap-1.5",
          className,
        )}
      >
        <div
          data-testid="nara-msg-user-box"
          className="min-w-0 max-w-full rounded-[var(--r-lg)] border-0 bg-[var(--s2)] px-4 py-3 text-[length:var(--t-message)] leading-[var(--lh-message)] text-[var(--fg)] shadow-none whitespace-pre-wrap [overflow-wrap:anywhere]"
        >
          {content}
          {attachments && <div className="mt-2">{attachments}</div>}
        </div>
        {(state === "failed" || state === "offline") && (
          <div className="flex items-center gap-2 text-[length:var(--t-2xs)] text-[var(--failed)]">
            <span>{state === "offline" ? "연결이 끊겨 입력창에 남겼어요" : "보내지 못했어요"}</span>
            {state === "failed" && onRetry && (
              <button
                type="button"
                onClick={onRetry}
                className="nara-focus-inset rounded-[var(--r-sm)] bg-[var(--s2)] px-2 py-0.5 text-[var(--fg)] hover:bg-[var(--s3)]"
              >
                다시 보내기
              </button>
            )}
          </div>
        )}
      </div>
    );
  }

  return (
    <article
      data-part="msg"
      data-sender={sender}
      data-state={state}
      className={cn(
        "grid grid-cols-[var(--sz-icon-lg)_minmax(0,1fr)] gap-x-3 text-[length:var(--t-message)] leading-[var(--lh-message)] text-[var(--fg)]",
        className,
      )}
    >
      <NaraProviderMark name={author} icon={providerIcon} className="mt-0.5" />
      <div className="min-w-0">
        <div className="mb-1 flex items-center gap-2">
          <span className="text-[length:var(--t-ui)] font-semibold text-[var(--fg2)]">
            {author}
          </span>
          {evidence && (
            <span
              data-testid={`nara-msg-evidence-${evidence}`}
              className="inline-flex items-center gap-1 rounded-[var(--r-sm)] bg-[var(--hov)] px-1.5 py-0.5 text-[length:var(--t-2xs)] text-[var(--fg3)]"
            >
              {evidence === "verified" ? (
                <CheckCircle2 className="size-3" aria-hidden="true" />
              ) : (
                <HelpCircle className="size-3" aria-hidden="true" />
              )}
              <span>{evidence === "verified" ? "확인함" : "추측"}</span>
            </span>
          )}
        </div>
        <div className="min-w-0 break-words">
          {content}
          {state === "streaming" && (
            <span
              aria-hidden="true"
              className="ml-0.5 inline-block h-4 w-0.5 animate-pulse bg-[var(--fg)] align-middle"
            />
          )}
        </div>
        {attachments && <div className="mt-2">{attachments}</div>}
        {(onOpenEvidence || (correctionLabel && onOpenCorrection)) && (
          <div className="mt-2 flex flex-wrap items-center gap-2">
            {onOpenEvidence && (
              <button
                type="button"
                onClick={onOpenEvidence}
                className="nara-focus-inset inline-flex h-7 items-center gap-1 rounded-[var(--r-md)] bg-[var(--s2)] px-2.5 text-[length:var(--t-ui)] font-medium text-[var(--fg2)] hover:bg-[var(--s3)] hover:text-[var(--fg)]"
              >
                근거 열기
              </button>
            )}
            {correctionLabel && onOpenCorrection && (
              <button
                type="button"
                onClick={onOpenCorrection}
                data-testid="nara-msg-correction"
                className="nara-focus-inset inline-flex h-7 items-center gap-1 rounded-[var(--r-md)] bg-[var(--hov)] px-2.5 text-[length:var(--t-ui)] font-medium text-[var(--failed)] hover:bg-[var(--sel)]"
              >
                <AlertCircle className="size-3.5" aria-hidden="true" />
                <span>{correctionLabel}</span>
              </button>
            )}
          </div>
        )}
      </div>
    </article>
  );
}
