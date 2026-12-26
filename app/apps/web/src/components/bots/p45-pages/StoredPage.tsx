import type { PageBlock } from "@codeden/contracts/bots";
import { AlertCircle, CheckCircle2, Info, TriangleAlert } from "lucide-react";
import { createElement, type ReactNode, useMemo } from "react";
import { cn } from "@/lib/utils";
import { AF_SURFACE_WELL, toneSurfaceStyle } from "../bot-design-tokens";
import type { ProjectedSnapshotRow } from "./BotPagesViewer";
import type { PagePreview } from "./page-preview";
import { SnapshotTable } from "./SnapshotTable";
import { StoredChart } from "./StoredChart";

const CALLOUT_ICONS = {
  info: Info,
  warn: TriangleAlert,
  danger: AlertCircle,
  success: CheckCircle2,
} as const;

const ALLOWED_TAGS: Record<string, true> = {
  article: true,
  section: true,
  header: true,
  footer: true,
  main: true,
  aside: true,
  div: true,
  span: true,
  p: true,
  br: true,
  hr: true,
  h1: true,
  h2: true,
  h3: true,
  h4: true,
  h5: true,
  h6: true,
  strong: true,
  em: true,
  b: true,
  i: true,
  small: true,
  blockquote: true,
  code: true,
  pre: true,
  ul: true,
  ol: true,
  li: true,
  dl: true,
  dt: true,
  dd: true,
  table: true,
  caption: true,
  thead: true,
  tbody: true,
  tfoot: true,
  tr: true,
  th: true,
  td: true,
};

function inertContent(html: string): ReactNode | null {
  const template = document.createElement("template");
  template.innerHTML = html;
  let hasText = false;
  function project(node: Node, index: number): ReactNode {
    if (node.nodeType === Node.TEXT_NODE) {
      if (node.textContent?.trim()) hasText = true;
      return node.textContent;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return null;
    const tag = (node as Element).localName;
    if (tag === "a") return Array.from(node.childNodes, project);
    if (!Object.hasOwn(ALLOWED_TAGS, tag)) return null;
    if (tag === "br" || tag === "hr") return createElement(tag, { key: index });
    return createElement(tag, { key: index }, Array.from(node.childNodes, project));
  }
  const nodes = Array.from(template.content.childNodes, project);
  return hasText ? nodes : null;
}

function siblingKeys() {
  const counts = new Map<string, number>();
  return (name: string) => {
    const count = counts.get(name) ?? 0;
    counts.set(name, count + 1);
    return `${name}:${count}`;
  };
}

function BlockContent({ block, rows }: { block: PageBlock; rows: ProjectedSnapshotRow[] }) {
  switch (block.kind) {
    case "Callout": {
      const Icon = CALLOUT_ICONS[block.tone];
      return (
        <div
          className="flex items-start gap-3 rounded-[var(--r-lg)] p-3"
          style={toneSurfaceStyle()}
        >
          <Icon
            className={cn(
              "mt-0.5 size-4 shrink-0",
              block.tone === "danger" ? "text-[var(--failed)]" : "text-[var(--fg3)]",
            )}
            aria-hidden="true"
          />
          <p className="min-w-0 flex-1 whitespace-pre-wrap">{block.body}</p>
        </div>
      );
    }
    case "KpiGrid":
      return (
        <dl className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,5rem),1fr))] gap-2">
          {block.items.map((item) => (
            <div
              className="min-w-0 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] px-2 py-3 @sm:px-3"
              key={item.id}
            >
              <dt className="text-xs text-muted-foreground">{item.label}: </dt>
              <dd className="mt-1 text-lg font-bold tabular-nums">
                {item.value}
                {item.unit}
              </dd>
            </div>
          ))}
        </dl>
      );
    case "SvgChart":
      return <StoredChart chart={block} />;
    case "TabsCssOnly":
      return block.tabs.map((tab) => (
        <details key={tab.id}>
          <summary className="cursor-pointer py-2 font-semibold">{tab.label}</summary>
          <p className="whitespace-pre-wrap">{tab.body}</p>
        </details>
      ));
    case "SlideDeck":
      return block.slides.map((slide, i) => (
        <article
          className="space-y-2 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] p-3"
          key={slide.id}
        >
          <h4 className="font-semibold">
            {i + 1} / {block.slides.length} · {slide.heading}
          </h4>
          <p className="whitespace-pre-wrap">{slide.body}</p>
          {slide.caption ? <small className="text-muted-foreground">{slide.caption}</small> : null}
        </article>
      ));
    case "DataTable":
      return (
        <SnapshotTable
          title={block.title ?? "저장 자료"}
          columns={block.columns}
          rows={rows.slice(0, block.maxPreviewRows)}
        />
      );
  }
}

export function StoredPage({
  page,
  rows,
}: {
  page: Extract<PagePreview, { blocks: PageBlock[] }>;
  rows: ProjectedSnapshotRow[];
}) {
  const blockKey = siblingKeys();
  const content = useMemo(
    () =>
      page.sourceKind === "html_subset" && page.content
        ? inertContent(page.content)
        : page.content?.trim() || null,
    [page.content, page.sourceKind],
  );
  return (
    <div
      className="@container min-w-0 space-y-3 text-sm [overflow-wrap:anywhere]"
      data-testid="stored-page-content"
    >
      {content}
      {page.blocks.length > 0 && (
        <div className="grid min-w-0 grid-cols-1 items-start gap-3 @2xl:grid-cols-2">
          {page.blocks.map((block) => (
            <section
              key={blockKey(block.kind)}
              className={`${AF_SURFACE_WELL} min-w-0 space-y-2 p-3 sm:px-3.5 ${block.kind === "DataTable" || block.kind === "TabsCssOnly" || page.blocks.length === 1 ? "col-span-full" : ""}`}
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                {"title" in block && block.title ? (
                  <h3 className="min-w-0 font-semibold">{block.title}</h3>
                ) : null}
                <span className="ml-auto rounded-full bg-muted px-2 py-0.5 font-mono text-[length:var(--t-2xs)] font-semibold text-muted-foreground">
                  {block.kind}
                </span>
              </div>
              <BlockContent block={block} rows={rows} />
            </section>
          ))}
        </div>
      )}
      {!content && !page.blocks.length && !page.dataSnapshot.columns.length && (
        <p>아직 표시할 내용이 없습니다.</p>
      )}
    </div>
  );
}
