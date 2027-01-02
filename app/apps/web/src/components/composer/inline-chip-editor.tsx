import {
  type ClipboardEvent,
  type DragEvent,
  type FormEvent,
  type KeyboardEvent,
  type Ref,
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { ComposerDropCaret } from "@/components/ui/composer-inline-chip";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { ComposerAttachment } from "@/stores/composer";
import {
  type ComposerDocument,
  type ComposerSegment,
  type ComposerSelection,
  clampBoundary,
  deleteBackwardAtomic,
  deleteForwardAtomic,
  docLength,
  imageRankMap,
  replaceRangeAtomic,
  segmentLength,
  serializeSegments,
} from "./composer-document";

export interface DropCaretPosition {
  readonly boundary: number;
  readonly left: number;
  readonly top: number;
  readonly height: number;
}

export interface InlineChipEditorProps {
  doc: ComposerDocument;
  onDocChange: (next: ComposerDocument, recordHistory: boolean) => void;
  onDropFiles: (files: File[], boundary: number) => void;
  onUndo?: () => boolean;
  onRedo?: () => boolean;
  onKeyDown?: (event: KeyboardEvent<HTMLElement>) => void;
  onSelectionChange?: (selection: ComposerSelection) => void;
  onFocus?: () => void;
  onBlur?: (relatedTarget: EventTarget | null) => void;
  onPointerDown?: () => void;
  onClick?: () => void;
  onCompositionChange?: (
    composing: boolean,
    liveText?: string,
    liveCaret?: number,
    liveSegments?: readonly ComposerSegment[],
  ) => void;
  onCompositionUpdate?: (
    liveText: string,
    liveCaret: number,
    liveSegments?: readonly ComposerSegment[],
  ) => void;
  onImeDropBlocked?: () => void;
  onPasteFiles?: (files: File[], boundary: number) => void;
  onOpenSuggestions?: () => void;
  editorRef?: Ref<HTMLElement | null>;
  placeholder?: string;
  ariaLabel: string;
  testId?: string;
  className?: string;
  disabled?: boolean;
  readOnly?: boolean;
  combobox?: { listId: string; open: boolean; activeId?: string };
}

function isChipElement(node: Node): node is HTMLElement {
  return node.nodeType === 1 && (node as HTMLElement).hasAttribute("data-composer-chip");
}

function chipAriaLabel(rank: number, name: string, lang: string): string {
  return lang === "ko" ? `이미지 ${rank}, ${name}` : `Image ${rank}, ${name}`;
}

function createChipElement(
  rank: number,
  name: string,
  attachmentId: string,
  lang: string,
): HTMLSpanElement {
  const el = document.createElement("span");
  el.contentEditable = "false";
  el.setAttribute("data-composer-chip", "");
  el.setAttribute("data-attachment-id", attachmentId);
  el.setAttribute("data-image-rank", String(rank));
  el.setAttribute("aria-label", chipAriaLabel(rank, name, lang));
  el.title = name;
  el.className =
    "composer-inline-chip mx-[var(--s0_5u)] inline-flex h-5 items-center rounded-[var(--r-sm)] bg-[var(--s3)] px-[var(--s1_5u)] align-middle text-[length:var(--t-2xs)] leading-[var(--lh-2xs)] font-medium text-[var(--fg)] select-none whitespace-nowrap";
  el.textContent = `[Image #${rank}]`;
  return el;
}

function renderSegmentsIntoRoot(
  root: HTMLElement,
  segments: readonly ComposerSegment[],
  attachments: readonly ComposerAttachment[],
  lang: string,
): void {
  const ranks = imageRankMap(attachments);
  const attMap = new Map<string, ComposerAttachment>();
  for (const att of attachments) attMap.set(att.id, att);

  const frag = document.createDocumentFragment();
  if (docLength(segments) === 0) {
    const br = document.createElement("br");
    br.setAttribute("data-composer-sentinel", "");
    frag.appendChild(br);
  } else {
    for (const seg of segments) {
      if (seg.kind === "text") {
        const lines = seg.text.split("\n");
        for (let i = 0; i < lines.length; i += 1) {
          if (i > 0) {
            frag.appendChild(document.createElement("br"));
          }
          const part = lines[i];
          if (part && part.length > 0) {
            frag.appendChild(document.createTextNode(part));
          }
        }
      } else {
        const att = attMap.get(seg.id);
        const rank = ranks.get(seg.id);
        if (att && rank !== undefined) {
          frag.appendChild(createChipElement(rank, att.name, seg.id, lang));
        }
      }
    }
    const last = frag.lastChild;
    if (last && last.nodeType === 1 && (last as HTMLElement).tagName === "BR") {
      const sentinel = document.createElement("br");
      sentinel.setAttribute("data-composer-sentinel", "");
      frag.appendChild(sentinel);
    }
  }
  root.replaceChildren(frag);
}

function isDomCanonical(
  root: HTMLElement,
  segments: readonly ComposerSegment[],
  attachments: readonly ComposerAttachment[],
  lang: string,
): boolean {
  const ranks = imageRankMap(attachments);
  const attMap = new Map<string, ComposerAttachment>();
  for (const att of attachments) attMap.set(att.id, att);
  const expectedChips: Array<{ id: string; rank: number; name: string }> = [];
  for (const seg of segments) {
    if (seg.kind === "chip") {
      const att = attMap.get(seg.id);
      const rank = ranks.get(seg.id);
      if (att && rank !== undefined) {
        expectedChips.push({ id: seg.id, rank, name: att.name });
      }
    }
  }
  let chipIndex = 0;
  for (const child of Array.from(root.childNodes)) {
    if (child.nodeType === 3) continue;
    if (child.nodeType !== 1) return false;
    const el = child as HTMLElement;
    if (el.tagName === "BR") continue;
    if (!isChipElement(el)) return false;
    const expected = expectedChips[chipIndex];
    if (!expected) return false;
    if (el.getAttribute("data-attachment-id") !== expected.id) return false;
    if (el.getAttribute("data-image-rank") !== String(expected.rank)) return false;
    if (el.textContent !== `[Image #${expected.rank}]`) return false;
    if (el.getAttribute("aria-label") !== chipAriaLabel(expected.rank, expected.name, lang)) {
      return false;
    }
    chipIndex += 1;
  }
  return chipIndex === expectedChips.length;
}

function readSegmentsFromDom(root: HTMLElement): ComposerSegment[] {
  const segments: ComposerSegment[] = [];
  const pushText = (text: string) => {
    if (text.length === 0) return;
    const last = segments[segments.length - 1];
    if (last && last.kind === "text") {
      segments[segments.length - 1] = { kind: "text", text: last.text + text };
    } else {
      segments.push({ kind: "text", text });
    }
  };
  const walk = (parent: Node) => {
    for (const child of Array.from(parent.childNodes)) {
      if (child.nodeType === 3) {
        pushText(child.textContent ?? "");
      } else if (isChipElement(child)) {
        const id = child.getAttribute("data-attachment-id");
        if (id) segments.push({ kind: "chip", id });
      } else if (child.nodeType === 1) {
        const el = child as HTMLElement;
        if (el.tagName === "BR") {
          if (!el.hasAttribute("data-composer-sentinel")) {
            pushText("\n");
          }
        } else if (el.tagName === "DIV" || el.tagName === "P") {
          if (segments.length > 0) {
            const last = segments[segments.length - 1];
            if (!last || last.kind !== "text" || !last.text.endsWith("\n")) {
              pushText("\n");
            }
          }
          walk(el);
        } else {
          walk(el);
        }
      }
    }
  };
  walk(root);
  return segments;
}

function domPointToBoundary(root: HTMLElement, targetNode: Node, targetOffset: number): number {
  let cursor = 0;
  let lastWasNewline = false;
  let found: number | null = null;
  const walk = (parent: Node) => {
    const children = Array.from(parent.childNodes);
    for (let i = 0; i < children.length; i += 1) {
      if (parent === targetNode && i === targetOffset) {
        found = cursor;
        return;
      }
      const child = children[i];
      if (!child) continue;
      if (child === targetNode) {
        if (child.nodeType === 3) {
          const len = (child.textContent ?? "").length;
          found = cursor + Math.max(0, Math.min(len, targetOffset));
          return;
        }
        if (isChipElement(child)) {
          found = targetOffset <= 0 ? cursor : cursor + 1;
          return;
        }
      }
      if (child.nodeType === 3) {
        const text = child.textContent ?? "";
        if (text.length > 0) {
          cursor += text.length;
          lastWasNewline = text.endsWith("\n");
        }
      } else if (isChipElement(child)) {
        if (child.contains(targetNode)) {
          found = targetOffset <= 0 ? cursor : cursor + 1;
          return;
        }
        cursor += 1;
        lastWasNewline = false;
      } else if (child.nodeType === 1) {
        const el = child as HTMLElement;
        if (el.tagName === "BR") {
          if (!el.hasAttribute("data-composer-sentinel")) {
            cursor += 1;
            lastWasNewline = true;
          }
        } else if (el.tagName === "DIV" || el.tagName === "P") {
          if (cursor > 0 && !lastWasNewline) {
            cursor += 1;
            lastWasNewline = true;
          }
          walk(el);
          if (found !== null) return;
        } else {
          walk(el);
          if (found !== null) return;
        }
      }
    }
    if (parent === targetNode && targetOffset >= children.length) {
      found = cursor;
    }
  };
  walk(root);
  return found ?? cursor;
}

function boundaryToDomPoint(root: HTMLElement, boundary: number): { node: Node; offset: number } {
  let cursor = 0;
  let lastWasNewline = false;
  let resolved: { node: Node; offset: number } | null = null;
  const walk = (parent: Node) => {
    const children = Array.from(parent.childNodes);
    for (let i = 0; i < children.length; i += 1) {
      const child = children[i];
      if (!child) continue;
      if (child.nodeType === 3) {
        const text = child.textContent ?? "";
        const len = text.length;
        if (boundary <= cursor + len) {
          resolved = { node: child, offset: Math.max(0, boundary - cursor) };
          return;
        }
        if (len > 0) {
          cursor += len;
          lastWasNewline = text.endsWith("\n");
        }
      } else if (isChipElement(child)) {
        if (boundary <= cursor) {
          resolved = { node: parent, offset: i };
          return;
        }
        if (boundary === cursor + 1) {
          resolved = { node: parent, offset: i + 1 };
          return;
        }
        cursor += 1;
        lastWasNewline = false;
      } else if (child.nodeType === 1) {
        const el = child as HTMLElement;
        if (el.tagName === "BR") {
          if (boundary <= cursor) {
            resolved = { node: parent, offset: i };
            return;
          }
          if (!el.hasAttribute("data-composer-sentinel")) {
            cursor += 1;
            lastWasNewline = true;
          }
        } else if (el.tagName === "DIV" || el.tagName === "P") {
          if (cursor > 0 && !lastWasNewline) {
            if (boundary <= cursor) {
              resolved = { node: parent, offset: i };
              return;
            }
            cursor += 1;
            lastWasNewline = true;
          }
          walk(el);
          if (resolved !== null) return;
        } else {
          walk(el);
          if (resolved !== null) return;
        }
      }
    }
  };
  walk(root);
  return resolved ?? { node: root, offset: root.childNodes.length };
}

function readSelectionFromDom(
  root: HTMLElement,
  segments: readonly ComposerSegment[],
): ComposerSelection {
  if (typeof window === "undefined") {
    const end = docLength(segments);
    return { anchor: end, focus: end };
  }
  const sel = window.getSelection();
  if (!sel || !sel.anchorNode || !sel.focusNode) {
    const end = docLength(segments);
    return { anchor: end, focus: end };
  }
  if (!root.contains(sel.anchorNode) || !root.contains(sel.focusNode)) {
    const end = docLength(segments);
    return { anchor: end, focus: end };
  }
  const anchor = clampBoundary(
    segments,
    domPointToBoundary(root, sel.anchorNode, sel.anchorOffset),
  );
  const focus = clampBoundary(segments, domPointToBoundary(root, sel.focusNode, sel.focusOffset));
  return { anchor, focus };
}

export function setDomSelection(root: HTMLElement, selection: ComposerSelection): void {
  if (typeof window === "undefined") return;
  const sel = window.getSelection();
  if (!sel) return;
  try {
    const anchor = boundaryToDomPoint(root, selection.anchor);
    const focus = boundaryToDomPoint(root, selection.focus);
    if (typeof sel.setBaseAndExtent === "function") {
      sel.setBaseAndExtent(anchor.node, anchor.offset, focus.node, focus.offset);
    } else {
      const range = document.createRange();
      range.setStart(anchor.node, anchor.offset);
      range.setEnd(focus.node, focus.offset);
      sel.removeAllRanges();
      sel.addRange(range);
    }
  } catch {
    return;
  }
}

type CaretApiDocument = {
  caretPositionFromPoint?: (x: number, y: number) => { offsetNode: Node; offset: number } | null;
  caretRangeFromPoint?: (x: number, y: number) => Range | null;
};

function resolveDropCaretFromPoint(
  root: HTMLElement,
  container: HTMLElement,
  clientX: number,
  clientY: number,
  segments: readonly ComposerSegment[],
): DropCaretPosition {
  const containerRect = container.getBoundingClientRect();
  const rootRect = root.getBoundingClientRect();
  const lineHeight = 24;
  const caretHeight = 20;
  const defaultTop = rootRect.top - containerRect.top + Math.max(2, (lineHeight - caretHeight) / 2);
  const defaultLeft = rootRect.left - containerRect.left + 4;

  const total = docLength(segments);
  if (total === 0) {
    return { boundary: 0, left: defaultLeft, top: defaultTop, height: caretHeight };
  }

  let boundary: number | null = null;
  let caretClientRect: DOMRect | null = null;

  const chipElements = Array.from(root.querySelectorAll<HTMLElement>("[data-composer-chip]"));
  for (const chipEl of chipElements) {
    const r = chipEl.getBoundingClientRect();
    if (
      clientY >= r.top - 4 &&
      clientY <= r.bottom + 4 &&
      clientX >= r.left &&
      clientX <= r.right
    ) {
      const rawBoundary = domPointToBoundary(root, chipEl, 0);
      const midX = r.left + r.width / 2;
      boundary = clientX < midX ? rawBoundary : rawBoundary + 1;
      const x = clientX < midX ? r.left - 1 : r.right + 1;
      const top = r.top - containerRect.top + (r.height - caretHeight) / 2;
      return {
        boundary: clampBoundary(segments, boundary),
        left: Math.max(1, x - containerRect.left),
        top,
        height: caretHeight,
      };
    }
  }

  const docApi = document as unknown as CaretApiDocument;
  if (typeof docApi.caretPositionFromPoint === "function") {
    const pos = docApi.caretPositionFromPoint(clientX, clientY);
    if (pos && root.contains(pos.offsetNode)) {
      boundary = clampBoundary(segments, domPointToBoundary(root, pos.offsetNode, pos.offset));
      const range = document.createRange();
      try {
        range.setStart(pos.offsetNode, pos.offset);
        range.collapse(true);
        const rects = range.getClientRects();
        caretClientRect = rects[0] ?? null;
      } catch {
        caretClientRect = null;
      }
    }
  } else if (typeof docApi.caretRangeFromPoint === "function") {
    const range = docApi.caretRangeFromPoint(clientX, clientY);
    if (range && root.contains(range.startContainer)) {
      boundary = clampBoundary(
        segments,
        domPointToBoundary(root, range.startContainer, range.startOffset),
      );
      const rects = range.getClientRects();
      caretClientRect = rects[0] ?? null;
    }
  }

  if (boundary === null) {
    const candidates: { boundary: number; left: number; top: number; height: number }[] = [];
    let cursor = 0;
    for (const child of Array.from(root.childNodes)) {
      if (isChipElement(child)) {
        const r = child.getBoundingClientRect();
        candidates.push({
          boundary: cursor,
          left: r.left,
          top: r.top,
          height: r.height || lineHeight,
        });
        candidates.push({
          boundary: cursor + 1,
          left: r.right,
          top: r.top,
          height: r.height || lineHeight,
        });
        cursor += 1;
      } else if (child.nodeType === 3) {
        const text = child.textContent ?? "";
        for (let i = 0; i <= text.length; i += 1) {
          const range = document.createRange();
          try {
            range.setStart(child, i);
            range.collapse(true);
            const rects = range.getClientRects();
            const r = rects[0];
            if (r && (r.height > 0 || r.width > 0)) {
              candidates.push({
                boundary: cursor + i,
                left: r.left,
                top: r.top,
                height: r.height || lineHeight,
              });
            }
          } catch (err) {
            console.debug("[inline-chip-editor] caret measurement skipped", err);
          }
        }
        cursor += text.length;
      } else if (child.nodeType === 1 && (child as HTMLElement).tagName === "BR") {
        const el = child as HTMLElement;
        if (!el.hasAttribute("data-composer-sentinel")) {
          cursor += 1;
        }
      }
    }

    let best = candidates[0] ?? null;
    let bestScore = Number.POSITIVE_INFINITY;
    for (const cand of candidates) {
      const cy = cand.top + cand.height / 2;
      const dy = Math.abs(clientY - cy);
      const dx = Math.abs(clientX - cand.left);
      const score = dy * 100 + dx;
      if (score < bestScore) {
        bestScore = score;
        best = cand;
      }
    }

    if (best) {
      return {
        boundary: clampBoundary(segments, best.boundary),
        left: Math.max(1, best.left - containerRect.left),
        top: best.top - containerRect.top + Math.max(0, (best.height - caretHeight) / 2),
        height: caretHeight,
      };
    }

    boundary = clientY <= rootRect.top ? 0 : total;
  }

  if (caretClientRect && (caretClientRect.height > 0 || caretClientRect.left > 0)) {
    const h = caretClientRect.height || lineHeight;
    return {
      boundary,
      left: Math.max(1, caretClientRect.left - containerRect.left),
      top: caretClientRect.top - containerRect.top + Math.max(0, (h - caretHeight) / 2),
      height: caretHeight,
    };
  }

  try {
    const point = boundaryToDomPoint(root, boundary);
    const range = document.createRange();
    range.setStart(point.node, point.offset);
    range.collapse(true);
    const rect = range.getClientRects()[0] ?? range.getBoundingClientRect();
    if (rect && rect.height > 0) {
      return {
        boundary,
        left: Math.max(1, rect.left - containerRect.left),
        top: rect.top - containerRect.top + Math.max(0, (rect.height - caretHeight) / 2),
        height: caretHeight,
      };
    }
  } catch {
    return {
      boundary,
      left: defaultLeft,
      top: defaultTop,
      height: caretHeight,
    };
  }

  return {
    boundary,
    left: defaultLeft,
    top: defaultTop,
    height: caretHeight,
  };
}

function hasFileTransfer(dataTransfer: DataTransfer | null): boolean {
  if (!dataTransfer) return false;
  if (dataTransfer.files && dataTransfer.files.length > 0) return true;
  if (dataTransfer.types) {
    return Array.from(dataTransfer.types).includes("Files");
  }
  return false;
}

function segmentsSignature(
  segments: readonly ComposerSegment[],
  attachments: readonly ComposerAttachment[],
): string {
  const ranks = imageRankMap(attachments);
  return segments
    .map((seg) => (seg.kind === "text" ? `T:${seg.text}` : `C:${seg.id}#${ranks.get(seg.id) ?? 0}`))
    .join("|");
}

function lineBreakInput(event: InputEvent): string | null {
  if (event.inputType === "insertParagraph" || event.inputType === "insertLineBreak") return "\n";
  if (event.inputType === "insertText" || event.inputType === "insertReplacementText") {
    const payload = event.data ?? event.dataTransfer?.getData("text/plain") ?? null;
    if (payload && /[\r\n]/.test(payload)) {
      return payload.replace(/\r\n?/g, "\n");
    }
  }
  return null;
}

export function ComposerInlineEditor({
  doc,
  onDocChange,
  onDropFiles,
  onUndo,
  onRedo,
  onKeyDown,
  onSelectionChange,
  onFocus,
  onBlur,
  onPointerDown,
  onClick,
  onCompositionChange,
  onCompositionUpdate,
  onImeDropBlocked,
  onPasteFiles,
  onOpenSuggestions,
  editorRef,
  placeholder,
  ariaLabel,
  testId,
  className,
  disabled = false,
  readOnly = false,
  combobox,
}: InlineChipEditorProps) {
  const { lang } = useI18n();
  const wrapperRef = useRef<HTMLDivElement>(null);
  const internalRef = useRef<HTMLDivElement>(null);
  const composingRef = useRef(false);
  const justEndedCompositionRef = useRef(false);
  const pendingSelectionRef = useRef<ComposerSelection | null>(null);
  const lastDomSigRef = useRef<string | null>(null);
  const latestDocRef = useRef<ComposerDocument>(doc);
  latestDocRef.current = doc;
  const [dropCaret, setDropCaret] = useState<DropCaretPosition | null>(null);

  const bindRef = useCallback(
    (node: HTMLDivElement | null) => {
      internalRef.current = node;
      if (typeof editorRef === "function") {
        editorRef(node);
      } else if (editorRef) {
        (editorRef as { current: HTMLElement | null }).current = node;
      }
      if (node) {
        lastDomSigRef.current = null;
      }
    },
    [editorRef],
  );

  const docSig = segmentsSignature(doc.segments, doc.attachments);
  const serialized = serializeSegments(doc.segments, doc.attachments);
  const isEmpty = docLength(doc.segments) === 0;

  useLayoutEffect(() => {
    const root = internalRef.current;
    if (!root) return;
    if (composingRef.current && !disabled && !readOnly) return;
    const domMatches =
      lastDomSigRef.current === docSig && isDomCanonical(root, doc.segments, doc.attachments, lang);
    if (!domMatches) {
      renderSegmentsIntoRoot(root, doc.segments, doc.attachments, lang);
      lastDomSigRef.current = docSig;
      if (!pendingSelectionRef.current) {
        pendingSelectionRef.current = doc.selection;
      }
    }
    const pendingSel = pendingSelectionRef.current;
    if (pendingSel && document.activeElement === root) {
      pendingSelectionRef.current = null;
      setDomSelection(root, pendingSel);
      const selection = window.getSelection();
      if (selection?.isCollapsed && selection.rangeCount && root.scrollHeight > root.clientHeight) {
        const range = selection.getRangeAt(0);
        const next = root.childNodes[range.startOffset];
        const caret =
          range.startContainer === root && next instanceof HTMLElement
            ? next.getBoundingClientRect()
            : range.getBoundingClientRect();
        if (caret.height > 0) {
          const box = root.getBoundingClientRect();
          if (caret.bottom > box.bottom) root.scrollTop += Math.ceil(caret.bottom - box.bottom);
          else if (caret.top < box.top) root.scrollTop -= Math.ceil(box.top - caret.top);
        }
      }
    }
  }, [disabled, doc.attachments, doc.segments, doc.selection, docSig, lang, readOnly]);

  const emitDoc = useCallback(
    (next: ComposerDocument, recordHistory: boolean) => {
      latestDocRef.current = next;
      pendingSelectionRef.current = next.selection;
      onDocChange(next, recordHistory);
      onSelectionChange?.(next.selection);
    },
    [onDocChange, onSelectionChange],
  );

  useLayoutEffect(() => {
    const root = internalRef.current;
    if (!root || disabled || readOnly) return;
    const insertLines = (event: InputEvent) => {
      const text = lineBreakInput(event);
      if (text === null) return;
      if (!event.cancelable || event.defaultPrevented || event.isComposing || composingRef.current)
        return;
      event.preventDefault();
      const baseDoc = latestDocRef.current;
      const domSegments = readSegmentsFromDom(root);
      const ranks = imageRankMap(baseDoc.attachments);
      const presentChipIds = new Set<string>();
      for (const seg of domSegments) {
        if (seg.kind === "chip") presentChipIds.add(seg.id);
      }
      const prevChipIds = new Set<string>();
      for (const seg of baseDoc.segments) {
        if (seg.kind === "chip") prevChipIds.add(seg.id);
      }
      const liveAttachments = baseDoc.attachments.filter((att) => {
        if (!ranks.has(att.id) || !prevChipIds.has(att.id)) return true;
        return presentChipIds.has(att.id);
      });
      const sel = readSelectionFromDom(root, domSegments);
      const liveDoc: ComposerDocument = {
        segments: domSegments,
        attachments: liveAttachments,
        selection: sel,
      };
      const nextDoc = replaceRangeAtomic(liveDoc, sel.anchor, sel.focus, text);
      renderSegmentsIntoRoot(root, nextDoc.segments, nextDoc.attachments, lang);
      setDomSelection(root, nextDoc.selection);
      lastDomSigRef.current = segmentsSignature(nextDoc.segments, nextDoc.attachments);
      emitDoc(nextDoc, true);
    };
    root.addEventListener("beforeinput", insertLines);
    return () => root.removeEventListener("beforeinput", insertLines);
  }, [disabled, emitDoc, lang, readOnly]);

  const syncFromDom = useCallback(
    (recordHistory: boolean) => {
      const root = internalRef.current;
      if (!root) return;
      const baseDoc = latestDocRef.current;
      const ranks = imageRankMap(baseDoc.attachments);
      const domSegments = readSegmentsFromDom(root);
      const presentChipIds = new Set<string>();
      for (const seg of domSegments) {
        if (seg.kind === "chip") presentChipIds.add(seg.id);
      }
      const prevChipIds = new Set<string>();
      for (const seg of baseDoc.segments) {
        if (seg.kind === "chip") prevChipIds.add(seg.id);
      }
      const nextAttachments = baseDoc.attachments.filter((att) => {
        if (!ranks.has(att.id) || !prevChipIds.has(att.id)) return true;
        return presentChipIds.has(att.id);
      });
      const sel = readSelectionFromDom(root, domSegments);
      const nextDoc: ComposerDocument = {
        segments: domSegments,
        attachments: nextAttachments,
        selection: sel,
      };
      const canonical = isDomCanonical(root, nextDoc.segments, nextDoc.attachments, lang);
      lastDomSigRef.current = canonical
        ? segmentsSignature(nextDoc.segments, nextDoc.attachments)
        : null;
      pendingSelectionRef.current = null;
      latestDocRef.current = nextDoc;
      onOpenSuggestions?.();
      onDocChange(nextDoc, recordHistory);
      onSelectionChange?.(sel);
    },
    [lang, onDocChange, onOpenSuggestions, onSelectionChange],
  );

  const handleInput = (event: FormEvent<HTMLDivElement>) => {
    if (disabled || readOnly || composingRef.current) return;
    const native = event.nativeEvent as InputEvent;
    if (native.isComposing) return;
    const editor = event.currentTarget;
    if (
      native.inputType?.startsWith("delete") &&
      editor.childNodes.length === 1 &&
      editor.firstElementChild?.tagName === "BR"
    ) {
      editor.firstElementChild.setAttribute("data-composer-sentinel", "");
    }
    if (justEndedCompositionRef.current) {
      justEndedCompositionRef.current = false;
      const root = internalRef.current;
      if (root) {
        const nextSig = segmentsSignature(readSegmentsFromDom(root), doc.attachments);
        if (nextSig === lastDomSigRef.current) return;
      }
      syncFromDom(false);
      return;
    }
    syncFromDom(true);
  };

  const handleBeforeInput = (event: FormEvent<HTMLDivElement>) => {
    if (disabled || readOnly || composingRef.current) return;
    const native = event.nativeEvent as InputEvent;
    if (native.isComposing) return;
    const root = internalRef.current;
    if (!root) return;
    const inputType = native.inputType ?? "";
    if (
      inputType.startsWith("format") ||
      inputType === "insertFromDrop" ||
      inputType === "insertHTML" ||
      inputType === "insertFromPasteAsQuotation" ||
      inputType === "insertFromYank"
    ) {
      event.preventDefault();
      return;
    }
    if (inputType === "deleteContentBackward") {
      const sel = readSelectionFromDom(root, doc.segments);
      const next = deleteBackwardAtomic({ ...doc, selection: sel });
      if (next.attachments.length !== doc.attachments.length) {
        event.preventDefault();
        emitDoc(next, true);
      }
    } else if (inputType === "deleteContentForward") {
      const sel = readSelectionFromDom(root, doc.segments);
      const next = deleteForwardAtomic({ ...doc, selection: sel });
      if (next.attachments.length !== doc.attachments.length) {
        event.preventDefault();
        emitDoc(next, true);
      }
    } else if (inputType === "historyUndo" && onUndo) {
      event.preventDefault();
      onUndo();
    } else if (inputType === "historyRedo" && onRedo) {
      event.preventDefault();
      onRedo();
    }
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (disabled || readOnly) return;
    const isUndo =
      (event.metaKey || event.ctrlKey) &&
      !event.altKey &&
      !event.shiftKey &&
      event.key.toLowerCase() === "z";
    const isRedo =
      (event.metaKey || event.ctrlKey) &&
      !event.altKey &&
      ((event.shiftKey && event.key.toLowerCase() === "z") ||
        (!event.shiftKey && event.key.toLowerCase() === "y"));
    if (isUndo && !event.nativeEvent.isComposing && onUndo?.()) {
      event.preventDefault();
      return;
    }
    if (isRedo && !event.nativeEvent.isComposing && onRedo?.()) {
      event.preventDefault();
      return;
    }
    const root = internalRef.current;
    if (
      root &&
      !event.nativeEvent.isComposing &&
      event.keyCode !== 229 &&
      (event.key === "Backspace" || event.key === "Delete")
    ) {
      const sel = readSelectionFromDom(root, doc.segments);
      const currentDoc: ComposerDocument = { ...doc, selection: sel };
      const next =
        event.key === "Backspace"
          ? deleteBackwardAtomic(currentDoc)
          : deleteForwardAtomic(currentDoc);
      if (next.attachments.length !== doc.attachments.length) {
        event.preventDefault();
        emitDoc(next, true);
        return;
      }
    }
    onKeyDown?.(event);
  };

  const handlePaste = (event: ClipboardEvent<HTMLDivElement>) => {
    if (disabled || readOnly) {
      event.preventDefault();
      return;
    }
    const root = internalRef.current;
    const sel = root ? readSelectionFromDom(root, doc.segments) : doc.selection;
    const files = Array.from(event.clipboardData.files);
    if (files.length > 0) {
      event.preventDefault();
      if (composingRef.current) {
        onImeDropBlocked?.();
        return;
      }
      if (onPasteFiles) {
        onPasteFiles(files, sel.focus);
      } else {
        onDropFiles(files, sel.focus);
      }
      return;
    }
    const text = event.clipboardData.getData("text/plain");
    event.preventDefault();
    if (composingRef.current || text.length === 0) return;
    const next = replaceRangeAtomic({ ...doc, selection: sel }, sel.anchor, sel.focus, text);
    emitDoc(next, true);
  };

  const handleCopyOrCut = (event: ClipboardEvent<HTMLDivElement>, cut: boolean) => {
    const root = internalRef.current;
    if (!root) return;
    const sel = readSelectionFromDom(root, doc.segments);
    const l = Math.min(sel.anchor, sel.focus);
    const r = Math.max(sel.anchor, sel.focus);
    if (l === r) return;
    let cursor = 0;
    const sliced: ComposerSegment[] = [];
    for (const seg of doc.segments) {
      const len = segmentLength(seg);
      const end = cursor + len;
      if (end > l && cursor < r) {
        if (seg.kind === "chip") {
          sliced.push(seg);
        } else {
          const from = Math.max(0, l - cursor);
          const to = Math.min(len, r - cursor);
          sliced.push({ kind: "text", text: seg.text.slice(from, to) });
        }
      }
      cursor = end;
    }
    const plain = serializeSegments(sliced, doc.attachments);
    event.preventDefault();
    event.clipboardData.setData("text/plain", plain);
    if (cut && !disabled && !readOnly) {
      const next = replaceRangeAtomic({ ...doc, selection: sel }, l, r, "");
      emitDoc(next, true);
    }
  };

  const handleDragOver = (event: DragEvent<HTMLDivElement>) => {
    if (disabled || readOnly) return;
    if (!hasFileTransfer(event.dataTransfer)) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "copy";
    const root = internalRef.current;
    const wrapper = wrapperRef.current;
    if (!root || !wrapper) return;
    const pos = resolveDropCaretFromPoint(
      root,
      wrapper,
      event.clientX,
      event.clientY,
      doc.segments,
    );
    setDropCaret(pos);
  };

  const handleDragLeave = (event: DragEvent<HTMLDivElement>) => {
    const wrapper = wrapperRef.current;
    const next = event.relatedTarget;
    if (wrapper && next instanceof Node && wrapper.contains(next)) return;
    setDropCaret(null);
  };

  const handleDrop = (event: DragEvent<HTMLDivElement>) => {
    const hasFiles = hasFileTransfer(event.dataTransfer);
    setDropCaret(null);
    event.preventDefault();
    if (!hasFiles) return;
    event.stopPropagation();
    if (disabled || readOnly) return;
    if (composingRef.current) {
      onImeDropBlocked?.();
      return;
    }
    const files = Array.from(event.dataTransfer.files);
    if (files.length === 0) return;
    const root = internalRef.current;
    const wrapper = wrapperRef.current;
    const boundary =
      root && wrapper
        ? resolveDropCaretFromPoint(root, wrapper, event.clientX, event.clientY, doc.segments)
            .boundary
        : doc.selection.focus;
    onDropFiles(files, boundary);
  };

  const handleSelect = () => {
    const root = internalRef.current;
    if (!root || composingRef.current) return;
    onSelectionChange?.(readSelectionFromDom(root, doc.segments));
  };

  return (
    <div
      ref={wrapperRef}
      className="composer-inline-editor-wrap relative w-full min-w-0"
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
    >
      {dropCaret ? (
        <ComposerDropCaret left={dropCaret.left} top={dropCaret.top} height={dropCaret.height} />
      ) : null}
      <div
        ref={bindRef}
        contentEditable={!disabled && !readOnly}
        suppressContentEditableWarning
        role={combobox ? "combobox" : "textbox"}
        aria-multiline="true"
        aria-label={ariaLabel}
        aria-disabled={disabled || undefined}
        aria-readonly={readOnly || undefined}
        data-testid={testId}
        data-composer-editor=""
        data-empty={isEmpty ? "true" : "false"}
        data-placeholder={placeholder}
        data-serialized-value={serialized}
        tabIndex={disabled ? -1 : 0}
        spellCheck
        {...(combobox
          ? {
              "aria-autocomplete": "list" as const,
              "aria-expanded": combobox.open,
              "aria-controls": combobox.open ? combobox.listId : undefined,
              "aria-activedescendant": combobox.open ? combobox.activeId : undefined,
            }
          : {})}
        className={cn("message-body keep composer-inline-editor", className)}
        onPointerDown={onPointerDown}
        onClick={onClick}
        onFocus={() => {
          const pendingSel = pendingSelectionRef.current;
          const root = internalRef.current;
          if (pendingSel && root && document.activeElement === root) {
            pendingSelectionRef.current = null;
            setDomSelection(root, pendingSel);
          }
          onFocus?.();
        }}
        onBlur={(event) => {
          setDropCaret(null);
          onBlur?.(event.relatedTarget);
        }}
        onCompositionStart={() => {
          if (disabled || readOnly) return;
          composingRef.current = true;
          justEndedCompositionRef.current = false;
          const root = internalRef.current;
          if (root) {
            const segs = readSegmentsFromDom(root);
            const liveText = serializeSegments(segs, doc.attachments);
            const sel = readSelectionFromDom(root, segs);
            onCompositionChange?.(true, liveText, sel.focus, segs);
          } else {
            onCompositionChange?.(true);
          }
        }}
        onCompositionUpdate={() => {
          if (disabled || readOnly || !composingRef.current) return;
          const root = internalRef.current;
          if (!root || !onCompositionUpdate) return;
          const segs = readSegmentsFromDom(root);
          const liveText = serializeSegments(segs, doc.attachments);
          const sel = readSelectionFromDom(root, segs);
          onCompositionUpdate(liveText, sel.focus, segs);
        }}
        onCompositionEnd={() => {
          if (disabled || readOnly) {
            composingRef.current = false;
            const root = internalRef.current;
            if (root) {
              renderSegmentsIntoRoot(root, doc.segments, doc.attachments, lang);
              lastDomSigRef.current = docSig;
            }
            return;
          }
          composingRef.current = false;
          justEndedCompositionRef.current = true;
          queueMicrotask(() => {
            justEndedCompositionRef.current = false;
          });
          const root = internalRef.current;
          if (root) {
            const segs = readSegmentsFromDom(root);
            const liveText = serializeSegments(segs, doc.attachments);
            const sel = readSelectionFromDom(root, segs);
            onCompositionChange?.(false, liveText, sel.focus, segs);
          } else {
            onCompositionChange?.(false);
          }
          syncFromDom(true);
        }}
        onBeforeInput={handleBeforeInput}
        onInput={handleInput}
        onKeyDown={handleKeyDown}
        onSelect={handleSelect}
        onCopy={(e) => handleCopyOrCut(e, false)}
        onCut={(e) => handleCopyOrCut(e, true)}
        onPaste={handlePaste}
        onDragEnd={() => setDropCaret(null)}
      />
    </div>
  );
}
