import { FileCode2, Maximize2, X } from "lucide-react";
import { useRef, useState } from "react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { HtmlPreviewNode, HtmlResultPreview } from "./page-preview";

function unsupportedMessage(reason: string | undefined, ko: boolean): string {
  switch (reason) {
    case "html_too_large":
      return ko
        ? "파일 크기가 커서 안전한 미리 보기를 만들지 못했습니다. 원문에서 텍스트로 확인해 주세요."
        : "This HTML result is too large for safe preview. Switch to source to inspect it as plain text.";
    case "no_renderable_content":
      return ko
        ? "실행 요소나 지원되지 않는 태그를 제외하고 표시할 읽기 전용 내용이 없습니다."
        : "No safe read-only content remains after stripping active or unsupported HTML.";
    default:
      return ko
        ? "서버가 허용한 읽기 전용 구조가 없어 미리 보기를 표시할 수 없습니다. 원문만 볼 수 있습니다."
        : "No server-sanitized structure is available for preview. Only plain source is shown.";
  }
}

function headingClass(level: number): string {
  switch (level) {
    case 1:
      return "text-[length:var(--t-h2)] font-semibold leading-snug text-[var(--fg)]";
    case 2:
      return "text-[length:var(--t-title)] font-semibold leading-snug text-[var(--fg)]";
    case 3:
      return "text-[length:var(--t-body)] font-semibold leading-snug text-[var(--fg)]";
    default:
      return "text-[length:var(--t-ui)] font-semibold leading-snug text-[var(--fg)]";
  }
}

function renderHeading(level: number, text: string, key: string) {
  const cls = headingClass(level);
  switch (level) {
    case 1:
      return (
        <h1 key={key} className={cls}>
          {text}
        </h1>
      );
    case 2:
      return (
        <h2 key={key} className={cls}>
          {text}
        </h2>
      );
    case 3:
      return (
        <h3 key={key} className={cls}>
          {text}
        </h3>
      );
    case 4:
      return (
        <h4 key={key} className={cls}>
          {text}
        </h4>
      );
    case 5:
      return (
        <h5 key={key} className={cls}>
          {text}
        </h5>
      );
    default:
      return (
        <h6 key={key} className={cls}>
          {text}
        </h6>
      );
  }
}

function keyedEntries<T>(items: readonly T[], labelOf: (item: T) => string) {
  const seen = new Map<string, number>();
  return items.map((item) => {
    const base = labelOf(item);
    const count = seen.get(base) ?? 0;
    seen.set(base, count + 1);
    return { key: `${base}#${count}`, item };
  });
}

function previewNodeLabel(node: HtmlPreviewNode): string {
  switch (node.kind) {
    case "heading":
      return `h${node.level}:${node.text.slice(0, 24)}`;
    case "paragraph":
      return `p:${node.text.slice(0, 24)}`;
    case "quote":
      return `q:${node.text.slice(0, 24)}`;
    case "code":
      return `c:${node.text.slice(0, 24)}`;
    case "list":
      return `l:${node.ordered ? "o" : "u"}:${node.items.length}`;
    case "table":
      return `t:${node.caption ?? ""}:${node.headers.join("|")}:${node.rows.length}`;
    case "divider":
      return "hr";
  }
}

function PreviewNode({ node, nodeKey }: { node: HtmlPreviewNode; nodeKey: string }) {
  switch (node.kind) {
    case "heading":
      return renderHeading(node.level, node.text, nodeKey);
    case "paragraph":
      return (
        <p className="whitespace-pre-wrap text-[length:var(--t-ui)] leading-relaxed text-[var(--fg2)] [overflow-wrap:anywhere]">
          {node.text}
        </p>
      );
    case "quote":
      return (
        <blockquote className="border-l-2 border-[var(--line)] pl-(--s3u) whitespace-pre-wrap text-[length:var(--t-ui)] text-[var(--fg2)] [overflow-wrap:anywhere]">
          {node.text}
        </blockquote>
      );
    case "code":
      return (
        <pre className="max-h-[270px] overflow-auto rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] p-(--s3u) font-mono text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg)] whitespace-pre-wrap [overflow-wrap:anywhere]">
          {node.text}
        </pre>
      );
    case "list":
      if (node.ordered) {
        return (
          <ol className="list-decimal space-y-(--s1u) pl-(--s5u) text-[length:var(--t-ui)] text-[var(--fg2)]">
            {keyedEntries(node.items, (s) => s).map(({ key, item }) => (
              <li
                key={`${nodeKey}:${key}`}
                className="whitespace-pre-wrap [overflow-wrap:anywhere]"
              >
                {item}
              </li>
            ))}
          </ol>
        );
      }
      return (
        <ul className="list-disc space-y-(--s1u) pl-(--s5u) text-[length:var(--t-ui)] text-[var(--fg2)]">
          {keyedEntries(node.items, (s) => s).map(({ key, item }) => (
            <li key={`${nodeKey}:${key}`} className="whitespace-pre-wrap [overflow-wrap:anywhere]">
              {item}
            </li>
          ))}
        </ul>
      );
    case "table":
      return (
        <div
          data-testid="html-result-table-scroll"
          className="w-full min-w-0 max-w-full overflow-x-auto rounded-[var(--r-md)] border border-[var(--line)]"
        >
          <table className="w-full border-collapse text-left text-[length:var(--t-ui)]">
            {node.caption ? (
              <caption className="px-(--s3u) py-(--s2u) text-left text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {node.caption}
              </caption>
            ) : null}
            {node.headers.length > 0 ? (
              <thead className="bg-[var(--s2)]">
                <tr>
                  {keyedEntries(node.headers, (s) => s).map(({ key, item: header }) => (
                    <th
                      key={`${nodeKey}:h:${key}`}
                      scope="col"
                      className="border-b border-[var(--line)] px-(--s3u) py-(--s2u) text-[length:var(--t-2xs)] font-semibold whitespace-nowrap text-[var(--fg3)]"
                    >
                      {header}
                    </th>
                  ))}
                </tr>
              </thead>
            ) : null}
            <tbody>
              {keyedEntries(node.rows, (row) => row.join("|")).map(({ key: rowKey, item: row }) => {
                const cells = keyedEntries(row, (s) => s);
                return (
                  <tr
                    key={`${nodeKey}:r:${rowKey}`}
                    className="border-b border-[var(--line)] last:border-b-0"
                  >
                    {cells.map(({ key: cellKey, item: cell }, colIdx) =>
                      colIdx === 0 && node.headers.length > 0 ? (
                        <th
                          key={`${nodeKey}:r:${rowKey}:c:${cellKey}`}
                          scope="row"
                          className="px-(--s3u) py-(--s2u) font-medium whitespace-nowrap text-[var(--fg)]"
                        >
                          {cell}
                        </th>
                      ) : (
                        <td
                          key={`${nodeKey}:r:${rowKey}:c:${cellKey}`}
                          className="px-(--s3u) py-(--s2u) text-[var(--fg2)] tabular-nums"
                        >
                          {cell}
                        </td>
                      ),
                    )}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      );
    case "divider":
      return <hr className="border-0 border-t border-[var(--line)]" />;
  }
}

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
  const strippedCount = htmlPreview?.strippedCount ?? 0;
  const truncated = Boolean(htmlPreview?.truncated);
  const canRenderPreview = Boolean(htmlPreview?.supported && htmlPreview.nodes.length > 0);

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
          {strippedCount > 0 ? (
            <p
              data-testid="html-result-stripped-notice"
              role="status"
              className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] px-(--s3u) py-(--s2u) text-[length:var(--t-2xs)] text-[var(--fg3)]"
            >
              {ko
                ? `보안상 허용되지 않은 요소 ${strippedCount}개를 표시에서 제외했어요.`
                : `Removed ${strippedCount} disallowed HTML element(s) for safety.`}
            </p>
          ) : null}
          {truncated ? (
            <p
              data-testid="html-result-truncated-notice"
              role="status"
              className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] px-(--s3u) py-(--s2u) text-[length:var(--t-2xs)] text-[var(--fg3)]"
            >
              {ko
                ? "일부만 표시해요. 전체는 원문에서 확인하세요."
                : "Showing a partial preview. Switch to source to inspect the full text."}
            </p>
          ) : null}
          {canRenderPreview && htmlPreview ? (
            keyedEntries(htmlPreview.nodes, previewNodeLabel).map(({ key, item: node }) => (
              <PreviewNode key={key} node={node} nodeKey={key} />
            ))
          ) : (
            <div
              data-testid="html-result-unsupported"
              role="status"
              className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] px-(--s3u) py-(--s3u) text-[length:var(--t-ui)] text-[var(--fg2)]"
            >
              <p className="font-medium text-[var(--fg)]">
                {ko ? "지원하지 않는 HTML 결과입니다" : "Unsupported HTML result"}
              </p>
              <p className="mt-(--s1u) text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {unsupportedMessage(htmlPreview?.unsupportedReason, ko)}
              </p>
            </div>
          )}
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
