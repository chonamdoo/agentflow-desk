export type DiffAnchorSide = "additions" | "deletions" | "unified";

export type DiffScrollAnchor =
  | {
      readonly kind: "patch";
      readonly cardIndex: number;
      readonly filePath: string;
      readonly side: DiffAnchorSide;
      readonly lineNum: number;
      readonly lineType: string;
      readonly lineIndex: string;
      readonly lineHeightPx: number;
      readonly intraLineRatio: number;
      readonly gapAbovePx: number;
    }
  | {
      readonly kind: "plain";
      readonly cardIndex: number;
      readonly filePath: string;
      readonly plainLineIndex: number;
      readonly lineHeightPx: number;
      readonly intraLineRatio: number;
      readonly gapAbovePx: number;
    }
  | {
      readonly kind: "bottom";
    };

const BOTTOM_PIN_TOLERANCE_PX = 2;
const VISIBLE_EDGE_TOLERANCE_PX = 1;
const ROW_TIE_TOLERANCE_PX = 1;

function cardSearchRoot(card: Element): ParentNode {
  if (card.shadowRoot) return card.shadowRoot;
  for (const child of card.children) {
    if (child.shadowRoot) return child.shadowRoot;
  }
  return card.querySelector("diffs-container")?.shadowRoot ?? card;
}

function resolveLineSide(el: Element): DiffAnchorSide {
  if (el.closest('[data-additions], [data-side="additions"]')) return "additions";
  if (el.closest('[data-deletions], [data-side="deletions"]')) return "deletions";
  return "unified";
}

function sidePriority(side: DiffAnchorSide): number {
  if (side === "additions") return 0;
  if (side === "unified") return 1;
  return 2;
}

function verticalScale(scroller: HTMLElement, rectHeight: number): number {
  const layoutHeight = scroller.offsetHeight > 0 ? scroller.offsetHeight : scroller.clientHeight;
  if (layoutHeight <= 0 || rectHeight <= 0) return 1;
  const ratio = rectHeight / layoutHeight;
  return Number.isFinite(ratio) && ratio > 0 ? ratio : 1;
}

function measureOffset(rect: DOMRect, viewportTop: number, scale: number) {
  const offsetTop = rect.top - viewportTop;
  const lineHeightPx = rect.height / scale;
  if (offsetTop < 0) {
    return {
      lineHeightPx,
      intraLineRatio: Math.min(1, Math.max(0, -offsetTop / rect.height)),
      gapAbovePx: 0,
    };
  }
  return { lineHeightPx, intraLineRatio: 0, gapAbovePx: offsetTop / scale };
}

export function isDiffWrapReady(scroller: HTMLElement, wrap: boolean): boolean {
  const expected = wrap ? "wrap" : "scroll";
  for (const card of scroller.querySelectorAll("[data-file]")) {
    for (const el of cardSearchRoot(card).querySelectorAll("[data-overflow]")) {
      if (el.getAttribute("data-overflow") !== expected) return false;
    }
  }
  return true;
}

export function captureDiffScrollAnchor(scroller: HTMLElement): DiffScrollAnchor | null {
  if (scroller.scrollTop <= 0) return null;

  const maxScrollTop = Math.max(0, scroller.scrollHeight - scroller.clientHeight);
  if (maxScrollTop > 0 && maxScrollTop - scroller.scrollTop <= BOTTOM_PIN_TOLERANCE_PX) {
    return { kind: "bottom" };
  }

  const sRect = scroller.getBoundingClientRect();
  const scale = verticalScale(scroller, sRect.height);
  const cards = scroller.querySelectorAll("[data-file]");
  let best: { top: number; sideRank: number; anchor: DiffScrollAnchor } | null = null;

  for (let cardIndex = 0; cardIndex < cards.length; cardIndex += 1) {
    const card = cards.item(cardIndex);
    if (!card) continue;
    const cardRect = card.getBoundingClientRect();
    if (
      cardRect.height > 0 &&
      (cardRect.bottom <= sRect.top + VISIBLE_EDGE_TOLERANCE_PX || cardRect.top >= sRect.bottom)
    ) {
      continue;
    }

    const filePath = card.getAttribute("data-file") ?? "";
    const patchLines = cardSearchRoot(card).querySelectorAll("[data-line]");

    if (patchLines.length > 0) {
      for (const el of patchLines) {
        const lineNum = Number.parseInt(el.getAttribute("data-line") ?? "", 10);
        if (!Number.isSafeInteger(lineNum) || lineNum <= 0) continue;
        const rect = el.getBoundingClientRect();
        if (
          rect.height <= 0 ||
          rect.bottom <= sRect.top + VISIBLE_EDGE_TOLERANCE_PX ||
          rect.top >= sRect.bottom
        ) {
          continue;
        }
        const side = resolveLineSide(el);
        const sideRank = sidePriority(side);
        const isHigher = best === null || rect.top < best.top - ROW_TIE_TOLERANCE_PX;
        const isBetterTie =
          best !== null &&
          Math.abs(rect.top - best.top) <= ROW_TIE_TOLERANCE_PX &&
          sideRank < best.sideRank;
        if (!isHigher && !isBetterTie) continue;

        best = {
          top: rect.top,
          sideRank,
          anchor: {
            kind: "patch",
            cardIndex,
            filePath,
            side,
            lineNum,
            lineType: el.getAttribute("data-line-type") ?? "",
            lineIndex: el.getAttribute("data-line-index") ?? "",
            ...measureOffset(rect, sRect.top, scale),
          },
        };
      }
      continue;
    }

    const plainLines = card.querySelectorAll("pre > div");
    for (let plainLineIndex = 0; plainLineIndex < plainLines.length; plainLineIndex += 1) {
      const el = plainLines.item(plainLineIndex);
      if (!el) continue;
      const rect = el.getBoundingClientRect();
      if (
        rect.height <= 0 ||
        rect.bottom <= sRect.top + VISIBLE_EDGE_TOLERANCE_PX ||
        rect.top >= sRect.bottom
      ) {
        continue;
      }
      if (best !== null && rect.top >= best.top) continue;
      best = {
        top: rect.top,
        sideRank: 1,
        anchor: {
          kind: "plain",
          cardIndex,
          filePath,
          plainLineIndex,
          ...measureOffset(rect, sRect.top, scale),
        },
      };
    }
  }

  return best?.anchor ?? null;
}

function resolveAnchoredCard(
  scroller: HTMLElement,
  cardIndex: number,
  filePath: string,
): Element | null {
  const cards = scroller.querySelectorAll("[data-file]");
  const byIndex = cards.item(cardIndex);
  if (byIndex && (filePath === "" || byIndex.getAttribute("data-file") === filePath)) {
    return byIndex;
  }
  if (filePath !== "") {
    for (const card of cards) {
      if (card.getAttribute("data-file") === filePath) return card;
    }
  }
  return byIndex;
}

function findAnchoredElement(
  scroller: HTMLElement,
  anchor: Exclude<DiffScrollAnchor, { kind: "bottom" }>,
): Element | null {
  const card = resolveAnchoredCard(scroller, anchor.cardIndex, anchor.filePath);
  if (!card) return null;

  if (anchor.kind === "plain") {
    return card.querySelectorAll("pre > div").item(anchor.plainLineIndex);
  }

  const candidates = cardSearchRoot(card).querySelectorAll(`[data-line="${anchor.lineNum}"]`);
  let bySideAndType: Element | null = null;
  let bySide: Element | null = null;
  let fallback: Element | null = null;

  for (const el of candidates) {
    const side = resolveLineSide(el);
    if (
      anchor.lineIndex !== "" &&
      side === anchor.side &&
      (el.getAttribute("data-line-index") ?? "") === anchor.lineIndex
    ) {
      return el;
    }
    if (
      !bySideAndType &&
      side === anchor.side &&
      (el.getAttribute("data-line-type") ?? "") === anchor.lineType
    ) {
      bySideAndType = el;
    }
    if (!bySide && side === anchor.side) bySide = el;
    if (!fallback) fallback = el;
  }

  return bySideAndType ?? bySide ?? fallback;
}

export function restoreDiffScrollAnchor(
  scroller: HTMLElement,
  anchor: DiffScrollAnchor,
): number | null {
  const maxScrollTop = Math.max(0, scroller.scrollHeight - scroller.clientHeight);
  if (anchor.kind === "bottom") {
    scroller.scrollTop = maxScrollTop;
    return scroller.scrollTop;
  }

  const el = findAnchoredElement(scroller, anchor);
  if (!el) return null;

  const sRect = scroller.getBoundingClientRect();
  const rect = el.getBoundingClientRect();
  if (rect.height <= 0) return null;

  const scale = verticalScale(scroller, sRect.height);
  const desiredTop =
    anchor.intraLineRatio > 0 &&
    rect.height / scale >= anchor.lineHeightPx - VISIBLE_EDGE_TOLERANCE_PX
      ? sRect.top - anchor.intraLineRatio * rect.height
      : sRect.top + anchor.gapAbovePx * scale;
  const nextScrollTop = scroller.scrollTop + (rect.top - desiredTop) / scale;
  scroller.scrollTop = Math.min(maxScrollTop, Math.max(0, nextScrollTop));
  return scroller.scrollTop;
}
