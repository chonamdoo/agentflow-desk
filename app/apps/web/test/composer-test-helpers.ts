import { fireEvent } from "@testing-library/react";
import { setDomSelection } from "@/components/composer/inline-chip-editor";

export function isComposerEditor(el: Element | null | undefined): el is HTMLElement {
  return el instanceof HTMLElement && el.hasAttribute("data-composer-editor");
}

function readDomText(root: HTMLElement): string {
  let out = "";
  const walk = (parent: Node) => {
    for (const child of Array.from(parent.childNodes)) {
      if (child.nodeType === 3) {
        out += child.textContent ?? "";
      } else if (child.nodeType === 1) {
        const el = child as HTMLElement;
        if (el.hasAttribute("data-composer-chip")) {
          out += el.textContent ?? "";
        } else if (el.tagName === "BR") {
          if (!el.hasAttribute("data-composer-sentinel")) {
            out += "\n";
          }
        } else if (el.tagName === "DIV" || el.tagName === "P") {
          if (out.length > 0 && !out.endsWith("\n")) {
            out += "\n";
          }
          walk(el);
        } else {
          walk(el);
        }
      }
    }
  };
  walk(root);
  return out;
}

export function writeComposerDomText(el: HTMLElement, value: string): void {
  const frag = document.createDocumentFragment();
  if (value.length === 0) {
    const br = document.createElement("br");
    br.setAttribute("data-composer-sentinel", "");
    frag.appendChild(br);
  } else {
    const lines = value.split("\n");
    for (let i = 0; i < lines.length; i += 1) {
      if (i > 0) frag.appendChild(document.createElement("br"));
      const part = lines[i];
      if (part && part.length > 0) frag.appendChild(document.createTextNode(part));
    }
    if (value.endsWith("\n")) {
      const sentinel = document.createElement("br");
      sentinel.setAttribute("data-composer-sentinel", "");
      frag.appendChild(sentinel);
    }
  }
  el.replaceChildren(frag);
}

export function readComposerText(el: Element): string {
  if (el instanceof HTMLTextAreaElement || el instanceof HTMLInputElement) {
    return el.value;
  }
  if (el instanceof HTMLElement && el.hasAttribute("data-composer-editor")) {
    return readDomText(el);
  }
  return el.textContent ?? "";
}

export function readComposerLiveText(el: Element): string {
  if (el instanceof HTMLTextAreaElement || el instanceof HTMLInputElement) {
    return el.value;
  }
  if (el instanceof HTMLElement) {
    return readDomText(el);
  }
  return el.textContent ?? "";
}

export function readComposerPlaceholder(el: Element): string {
  if (el instanceof HTMLTextAreaElement || el instanceof HTMLInputElement) {
    return el.placeholder;
  }
  return el.getAttribute("data-placeholder") ?? el.getAttribute("placeholder") ?? "";
}

export function isComposerDisabled(el: Element): boolean {
  if (
    el instanceof HTMLTextAreaElement ||
    el instanceof HTMLInputElement ||
    el instanceof HTMLButtonElement ||
    el instanceof HTMLSelectElement ||
    el instanceof HTMLFieldSetElement
  ) {
    return el.disabled;
  }
  return el.getAttribute("aria-disabled") === "true";
}

export function isComposerReadOnly(el: Element): boolean {
  if (el instanceof HTMLTextAreaElement || el instanceof HTMLInputElement) {
    return el.readOnly;
  }
  return el.getAttribute("aria-readonly") === "true";
}

function domPointToOffset(root: HTMLElement, targetNode: Node, targetOffset: number): number {
  let cursor = 0;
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
          found = cursor + Math.max(0, Math.min((child.textContent ?? "").length, targetOffset));
          return;
        }
        if (child.nodeType === 1 && (child as HTMLElement).hasAttribute("data-composer-chip")) {
          found = targetOffset <= 0 ? cursor : cursor + 1;
          return;
        }
      }
      if (child.nodeType === 3) {
        cursor += (child.textContent ?? "").length;
      } else if (child.nodeType === 1) {
        const el = child as HTMLElement;
        if (el.hasAttribute("data-composer-chip")) {
          if (el.contains(targetNode)) {
            found = targetOffset <= 0 ? cursor : cursor + 1;
            return;
          }
          cursor += 1;
        } else if (el.tagName === "BR") {
          if (!el.hasAttribute("data-composer-sentinel")) cursor += 1;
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

export function readComposerSelection(el: Element): { start: number; end: number } {
  if (el instanceof HTMLTextAreaElement || el instanceof HTMLInputElement) {
    return {
      start: el.selectionStart ?? el.value.length,
      end: el.selectionEnd ?? el.value.length,
    };
  }
  if (el instanceof HTMLElement) {
    const sel = window.getSelection();
    if (sel?.anchorNode && sel.focusNode && el.contains(sel.anchorNode) && el.contains(sel.focusNode)) {
      const a = domPointToOffset(el, sel.anchorNode, sel.anchorOffset);
      const b = domPointToOffset(el, sel.focusNode, sel.focusOffset);
      return { start: Math.min(a, b), end: Math.max(a, b) };
    }
    const len = readDomText(el).length;
    return { start: len, end: len };
  }
  return { start: 0, end: 0 };
}

export function setComposerSelection(el: Element, start: number, end: number = start): void {
  if (el instanceof HTMLTextAreaElement || el instanceof HTMLInputElement) {
    el.setSelectionRange(start, end);
    return;
  }
  if (el instanceof HTMLElement) {
    setDomSelection(el, { anchor: start, focus: end });
    fireEvent.select(el);
  }
}

export function setComposerText(
  el: Element,
  value: string,
  selection?: { start: number; end?: number },
): void {
  if (el instanceof HTMLTextAreaElement || el instanceof HTMLInputElement) {
    fireEvent.change(el, { target: { value } });
    if (selection) {
      el.setSelectionRange(selection.start, selection.end ?? selection.start);
    }
    return;
  }
  if (el instanceof HTMLElement) {
    if (isComposerDisabled(el) || isComposerReadOnly(el)) {
      fireEvent.input(el);
      return;
    }
    if (readComposerText(el) === value) {
      if (selection) {
        setDomSelection(el, { anchor: selection.start, focus: selection.end ?? selection.start });
        fireEvent.select(el);
      }
      return;
    }
    writeComposerDomText(el, value);
    const start = selection?.start ?? value.length;
    const end = selection?.end ?? start;
    setDomSelection(el, { anchor: start, focus: end });
    fireEvent.input(el);
  }
}
