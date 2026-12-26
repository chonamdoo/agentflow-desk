import { Download, MessageSquareQuote } from "lucide-react";
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export type NaraViewKind =
  | "text"
  | "image"
  | "audio"
  | "video"
  | "table"
  | "diff"
  | "code"
  | "live"
  | "document"
  | "model3d"
  | "app"
  | "file"
  | "chart"
  | "map"
  | "score";

export type NaraViewState =
  | "ready"
  | "empty"
  | "loading"
  | "running"
  | "waiting"
  | "failed"
  | "offline";

export function NaraView({
  title,
  kind,
  state = "ready",
  subtitle,
  controllerLabel,
  emptyText = "볼 것이 없어요.",
  errorText,
  onQuote,
  onDownload,
  onTakeOver,
  children,
  className,
}: {
  title: string;
  kind: NaraViewKind;
  state?: NaraViewState;
  subtitle?: string;
  controllerLabel?: string;
  emptyText?: string;
  errorText?: string;
  onQuote?: () => void;
  onDownload?: () => void;
  onTakeOver?: () => void;
  children?: ReactNode;
  className?: string;
}) {
  return (
    <section
      data-part="view"
      data-view-kind={kind}
      data-state={state}
      className={cn("flex min-h-0 flex-1 flex-col", className)}
    >
      <div className="flex min-h-9 shrink-0 items-center gap-2 border-b border-[var(--line)] px-3">
        <div className="min-w-0 flex-1">
          <b className="block truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
            {title}
          </b>
          {(subtitle || controllerLabel) && (
            <small className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {controllerLabel ?? subtitle}
            </small>
          )}
        </div>
        {state === "waiting" && onTakeOver && (
          <button
            type="button"
            onClick={onTakeOver}
            className="nara-focus-inset rounded-[var(--r-md)] bg-[var(--s3)] px-2.5 py-1 text-[length:var(--t-2xs)] font-medium text-[var(--fg)]"
          >
            넘겨받기
          </button>
        )}
        {onQuote && state === "ready" && (
          <button
            type="button"
            onClick={onQuote}
            aria-label="골라서 말하기"
            data-testid="nara-view-quote"
            className="nara-focus-inset inline-flex h-8 items-center gap-1 rounded-[var(--r-md)] px-2 text-[length:var(--t-2xs)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
          >
            <MessageSquareQuote className="size-3.5" aria-hidden="true" />
            <span>인용</span>
          </button>
        )}
        {onDownload && (
          <button
            type="button"
            onClick={onDownload}
            aria-label="내려받기"
            className="nara-focus-inset grid size-8 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
          >
            <Download className="size-3.5" aria-hidden="true" />
          </button>
        )}
      </div>
      <div className="min-h-0 flex-1 overflow-auto p-3">
        {state === "loading" ? (
          <div className="grid gap-2" aria-busy="true">
            <span className="h-32 w-full rounded-[var(--r-md)] bg-[var(--s2)]" />
          </div>
        ) : state === "empty" ? (
          <p className="text-[length:var(--t-ui)] text-[var(--fg3)]">{emptyText}</p>
        ) : state === "failed" ? (
          <div className="space-y-2 text-[length:var(--t-ui)] text-[var(--failed)]">
            <p>{errorText ?? "열지 못했어요."}</p>
            {onDownload && (
              <button
                type="button"
                onClick={onDownload}
                className="nara-focus-inset rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-1.5 text-[var(--fg)]"
              >
                내려받기
              </button>
            )}
          </div>
        ) : (
          children
        )}
      </div>
    </section>
  );
}
