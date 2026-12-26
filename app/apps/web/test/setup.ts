import { cleanup, configure } from "@testing-library/react";
import { afterEach } from "vitest";
import { applyLocale, useLocaleStore } from "@/stores/locale";

afterEach(() => {
  if (typeof document !== "undefined") {
    cleanup();
  }
  useLocaleStore.setState({ language: "en" });
  applyLocale("en");
  if (typeof window !== "undefined") {
    window.localStorage.removeItem("agentflow.locale");
  }
});

// `findBy*` and `waitFor` wait up to 5 s (not 1 s): a busy machine renders slowly.
configure({ asyncUtilTimeout: 5_000 });

// jsdom lacks these browser APIs used by layout code.
if (typeof window !== "undefined" && !("ResizeObserver" in globalThis)) {
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
}
if (typeof Element !== "undefined" && !Element.prototype.scrollIntoView) {
  Element.prototype.scrollIntoView = () => {};
}
// CodeMirror measures text ranges (the prompt editor on full pages).
if (typeof Range !== "undefined" && !Range.prototype.getClientRects) {
  Range.prototype.getClientRects = () =>
    Object.assign([], { item: () => null }) as unknown as DOMRectList;
  Range.prototype.getBoundingClientRect = () =>
    ({ x: 0, y: 0, top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0 }) as DOMRect;
}
if (typeof window !== "undefined" && !window.matchMedia) {
  window.matchMedia = (query: string) =>
    ({
      matches: false,
      media: query,
      onchange: null,
      addListener: () => {},
      removeListener: () => {},
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    }) as MediaQueryList;
}
