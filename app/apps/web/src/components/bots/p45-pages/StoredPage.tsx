import type { PageBlock } from "@codeden/contracts/bots";
import { createElement, type ReactNode, useMemo } from "react";
import type { PagePreview } from "./page-preview";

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

function Block({ block }: { block: PageBlock }) {
  switch (block.kind) {
    case "Callout":
      return (
        <section>
          <h3>{block.title}</h3>
          <p>{block.body}</p>
        </section>
      );
    case "KpiGrid":
      return (
        <section>
          {block.title ? <h3>{block.title}</h3> : null}
          <ul>
            {block.items.map((item) => (
              <li key={item.id}>
                {item.label}: {item.value} {item.unit}
              </li>
            ))}
          </ul>
        </section>
      );
    case "SvgChart": {
      const pointKey = siblingKeys();
      return (
        <section>
          <h3>{block.title}</h3>
          <ul>
            {block.points.map((point) => (
              <li key={pointKey(point.label)}>
                {point.label}: {point.value}
              </li>
            ))}
          </ul>
        </section>
      );
    }
    case "TabsCssOnly":
      return block.tabs.map((tab) => (
        <details key={tab.id}>
          <summary>{tab.label}</summary>
          {tab.body}
        </details>
      ));
    case "SlideDeck":
      return (
        <section>
          {block.title ? <h3>{block.title}</h3> : null}
          {block.slides.map((slide) => (
            <article key={slide.id}>
              <h4>{slide.heading}</h4>
              <p>{slide.body}</p>
              {slide.caption ? <small>{slide.caption}</small> : null}
            </article>
          ))}
        </section>
      );
    case "DataTable":
      return (
        <section>
          {block.title ? <h3>{block.title}</h3> : null}
          <p>{block.columns.map((column) => column.label).join(" · ")}</p>
        </section>
      );
  }
}

export function StoredPage({ page }: { page: Extract<PagePreview, { blocks: PageBlock[] }> }) {
  const blockKey = siblingKeys();
  const content = useMemo(
    () =>
      page.sourceKind === "html_subset" && page.content
        ? inertContent(page.content)
        : page.content?.trim() || null,
    [page.content, page.sourceKind],
  );
  return (
    <div className="flex flex-col gap-3 break-words text-sm" data-testid="stored-page-content">
      {content}
      {page.blocks.map((block) => (
        <Block key={blockKey(block.kind)} block={block} />
      ))}
      {!content && !page.blocks.length && !page.dataSnapshot.columns.length && (
        <p>아직 표시할 내용이 없습니다.</p>
      )}
    </div>
  );
}
