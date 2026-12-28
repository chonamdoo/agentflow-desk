import { expect, type Locator } from "@playwright/test";

export const COMPOSER_EDITOR_SELECTOR = "[data-composer-editor]";

export async function readComposerValue(locator: Locator): Promise<string> {
  return locator.evaluate((el) => {
    if (el instanceof HTMLTextAreaElement || el instanceof HTMLInputElement) {
      return el.value;
    }
    let out = "";
    const walk = (parent: Node) => {
      for (const child of Array.from(parent.childNodes)) {
        if (child.nodeType === 3) {
          out += child.textContent ?? "";
        } else if (child.nodeType === 1) {
          const node = child as HTMLElement;
          if (node.hasAttribute("data-composer-chip")) {
            out += node.textContent ?? "";
          } else if (node.tagName === "BR") {
            if (!node.hasAttribute("data-composer-sentinel")) out += "\n";
          } else if (node.tagName === "DIV" || node.tagName === "P") {
            if (out.length > 0 && !out.endsWith("\n")) out += "\n";
            walk(node);
          } else {
            walk(node);
          }
        }
      }
    };
    walk(el);
    return out;
  });
}

export async function readComposerSelection(
  locator: Locator,
): Promise<{ value: string; start: number; end: number; len: number } | null> {
  return locator.evaluate((el) => {
    if (el instanceof HTMLTextAreaElement || el instanceof HTMLInputElement) {
      return {
        value: el.value,
        start: el.selectionStart ?? el.value.length,
        end: el.selectionEnd ?? el.value.length,
        len: el.value.length,
      };
    }
    const readText = (root: Node): string => {
      let out = "";
      for (const child of Array.from(root.childNodes)) {
        if (child.nodeType === 3) {
          out += child.textContent ?? "";
        } else if (child.nodeType === 1) {
          const node = child as HTMLElement;
          if (node.hasAttribute("data-composer-chip")) out += node.textContent ?? "";
          else if (node.tagName === "BR") {
            if (!node.hasAttribute("data-composer-sentinel")) out += "\n";
          } else if (node.tagName === "DIV" || node.tagName === "P") {
            if (out.length > 0 && !out.endsWith("\n")) out += "\n";
            out += readText(node);
          } else {
            out += readText(node);
          }
        }
      }
      return out;
    };
    const pointToOffset = (root: HTMLElement, targetNode: Node, targetOffset: number): number => {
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
            const node = child as HTMLElement;
            if (node.hasAttribute("data-composer-chip")) {
              if (node.contains(targetNode)) {
                found = targetOffset <= 0 ? cursor : cursor + 1;
                return;
              }
              cursor += 1;
            } else if (node.tagName === "BR") {
              if (!node.hasAttribute("data-composer-sentinel")) cursor += 1;
            } else {
              walk(node);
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
    };
    const value = readText(el);
    const sel = window.getSelection();
    if (sel?.anchorNode && sel.focusNode && el.contains(sel.anchorNode) && el.contains(sel.focusNode)) {
      const a = pointToOffset(el as HTMLElement, sel.anchorNode, sel.anchorOffset);
      const b = pointToOffset(el as HTMLElement, sel.focusNode, sel.focusOffset);
      return { value, start: Math.min(a, b), end: Math.max(a, b), len: value.length };
    }
    return null;
  });
}

export async function expectComposerValue(
  locator: Locator,
  expected: string | RegExp,
  options?: { timeout?: number },
): Promise<void> {
  await expect(locator).toBeVisible(options);
  if (typeof expected === "string") {
    await expect.poll(() => readComposerValue(locator), options).toBe(expected);
  } else {
    await expect.poll(() => readComposerValue(locator), options).toMatch(expected);
  }
}
