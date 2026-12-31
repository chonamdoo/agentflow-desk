import { FileCode2, Maximize2, X } from "lucide-react";
import { useRef, useState } from "react";
import { SafeHtmlPreviewBody } from "@/components/ui/html-preview-body";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { HtmlResultPreview } from "./page-preview";

export function HtmlResultCard({
  title,
  rawSource,
  htmlPreview,
  className,
}: {
  title: string;
  rawSource: string;
  htmlPreview: HtmlResultPreview | null;
  className?: string;
}) {
  const { lang } = useI18n();
  const ko = lang !== "en";
  const [showRaw, setShowRaw] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const dialogRef = useRef<HTMLDialogElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);

  const attachDialog = (el: HTMLDialogElement | null) => {
    dialogRef.current = el;
    if (el && !el.open && typeof el.showModal === "function") {
      el.showModal();
    }
  };

  const closeExpanded = () => {
    const dialog = dialogRef.current;
    if (dialog?.open && typeof dialog.close === "function") {
      dialog.close();
    } else {
      setExpanded(false);
      triggerRef.current?.focus({ preventScroll: true });
    }
  };

  const label = title.trim() || (ko ? "HTML 결과" : "HTML result");

  const renderCard = (isExpanded: boolean) => (
    <div
      data-testid={isExpanded ? "html-result-card-expanded" : "html-result-card"}
      className={cn(
        "min-w-0 w-full overflow-hidden rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] text-[var(--fg)]",
        isExpanded ? "max-w-none" : "max-w-[540px]",
        !isExpanded && className,
      )}
    >
      <header className="flex min-w-0 items-center gap-(--s1u) border-b border-[var(--line)] px-(--s2_5u) py-(--s1_5u) text-[length:var(--t-ui)]">
        <FileCode2
          className="size-4 shrink-0 text-[var(--fg3)] max-[420px]:hidden"
          aria-hidden="true"
        />
        <b className="min-w-0 flex-1 truncate font-medium">{label}</b>
        <button
          type="button"
          data-testid={isExpanded ? "html-result-expanded-preview" : "html-result-mode-preview"}
          aria-pressed={!showRaw}
          onClick={() => setShowRaw(false)}
          className={cn(
            "shrink-0 rounded-[var(--r-md)] px-(--s2u) py-(--s1u) text-[length:var(--t-2xs)] leading-tight transition-colors max-md:min-h-[var(--sz-control-lg)] max-md:min-w-[var(--sz-control-lg)]",
            !showRaw
              ? "bg-[var(--s3)] text-[var(--fg)]"
              : "text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
          )}
        >
          {ko ? "미리 보기" : "Preview"}
        </button>
        <button
          type="button"
          data-testid={isExpanded ? "html-result-expanded-raw" : "html-result-mode-raw"}
          aria-pressed={showRaw}
          onClick={() => setShowRaw(true)}
          className={cn(
            "shrink-0 rounded-[var(--r-md)] px-(--s2u) py-(--s1u) text-[length:var(--t-2xs)] leading-tight transition-colors max-md:min-h-[var(--sz-control-lg)] max-md:min-w-[var(--sz-control-lg)]",
            showRaw
              ? "bg-[var(--s3)] text-[var(--fg)]"
              : "text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
          )}
        >
          {ko ? "원문" : "Source"}
        </button>
        <button
          type="button"
          ref={isExpanded ? null : triggerRef}
          data-testid={isExpanded ? "html-result-expanded-close" : "html-result-expand-btn"}
          onClick={() => (isExpanded ? closeExpanded() : setExpanded(true))}
          aria-label={
            isExpanded
              ? ko
                ? "미리 보기 닫기"
                : "Close expanded preview"
              : ko
                ? "HTML 확대"
                : "Expand HTML preview"
          }
          title={isExpanded ? (ko ? "닫기" : "Close") : ko ? "확대" : "Expand"}
          className="inline-flex shrink-0 items-center justify-center rounded-[var(--r-md)] p-(--s1_5u) text-[var(--fg3)] transition-colors hover:bg-[var(--hov)] hover:text-[var(--fg)] max-md:min-h-[var(--sz-control-lg)] max-md:min-w-[var(--sz-control-lg)]"
        >
          {isExpanded ? (
            <X className="size-4" aria-hidden="true" />
          ) : (
            <Maximize2 className="size-4" aria-hidden="true" />
          )}
        </button>
      </header>
      {showRaw ? (
        <pre
          data-testid={isExpanded ? "html-result-raw-expanded" : "html-result-raw"}
          className={cn(
            "m-0 overflow-auto p-(--s4u) font-mono text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg)] whitespace-pre-wrap [overflow-wrap:anywhere]",
            isExpanded ? "max-h-[75vh]" : "max-h-[270px]",
          )}
        >
          {rawSource}
        </pre>
      ) : (
        <section
          data-testid={isExpanded ? "html-result-preview-expanded" : "html-result-preview"}
          className={cn("min-w-0 space-y-(--s3u)", isExpanded ? "p-(--s5u)" : "p-(--s4u)")}
        >
          <SafeHtmlPreviewBody htmlPreview={htmlPreview} ko={ko} />
        </section>
      )}
    </div>
  );

  return (
    <>
      {renderCard(false)}
      {expanded ? (
        <dialog
          ref={attachDialog}
          data-testid="html-result-dialog"
          aria-label={ko ? `${label} 크게 보기` : `${label} expanded view`}
          onCancel={(event) => {
            event.preventDefault();
            closeExpanded();
          }}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              closeExpanded();
            }
          }}
          onClose={() => {
            setExpanded(false);
            triggerRef.current?.focus({ preventScroll: true });
          }}
          className="m-auto w-[min(96vw,64rem)] max-w-none overflow-auto rounded-[var(--r-lg)] border-0 bg-transparent p-0 backdrop:bg-black/60"
        >
          {renderCard(true)}
        </dialog>
      ) : null}
    </>
  );
}
