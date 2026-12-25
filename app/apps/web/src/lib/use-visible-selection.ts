import { useLayoutEffect, useRef, useState } from "react";

export function useVisibleSelection<T extends HTMLElement>(revealKey?: string | number) {
  const viewportRef = useRef<HTMLDivElement>(null);
  const innerRef = useRef<HTMLDivElement>(null);
  const lastSelectionRef = useRef<{ node: T | null; key: string | number | undefined }>({
    node: null,
    key: undefined,
  });
  const [selected, selectedRef] = useState<T | null>(null);

  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    const inner = innerRef.current;
    if (!selected || !viewport?.contains(selected)) return;
    const changed =
      lastSelectionRef.current.node !== selected || lastSelectionRef.current.key !== revealKey;
    lastSelectionRef.current = { node: selected, key: revealKey };

    const controller = new AbortController();
    let current: HTMLElement | undefined;
    let position = 0;
    let height = 0;
    let contentHeight = 0;
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(reveal);

    function stop() {
      controller.abort();
      observer?.disconnect();
    }

    function remember(container: HTMLElement) {
      current = container;
      position = container.scrollTop;
      height = container.clientHeight;
      contentHeight = container.scrollHeight;
    }

    function reveal() {
      if (controller.signal.aborted || !viewport?.clientHeight || !selected) return;
      const container = inner && getComputedStyle(inner).overflowY === "auto" ? inner : viewport;
      const box = container.getBoundingClientRect();
      const row = selected.getBoundingClientRect();
      const style = getComputedStyle(selected);
      const margin = Math.max(
        0,
        Math.min(
          Number.parseFloat(style.marginBlockStart) || 0,
          Number.parseFloat(style.marginBlockEnd) || 0,
          (container.clientHeight - row.height) / 2,
        ),
      );
      const top = box.top + container.clientTop + margin;
      const bottom = box.top + container.clientTop + container.clientHeight - margin;
      if (row.top < top || row.height > container.clientHeight) {
        container.scrollTop += Math.floor(row.top - top);
      } else if (row.bottom > bottom) {
        container.scrollTop += Math.ceil(row.bottom - bottom);
      }
      remember(container);
    }

    for (const event of ["wheel", "touchstart", "pointerdown", "keydown", "input"]) {
      viewport.addEventListener(event, stop, {
        signal: controller.signal,
        passive: true,
        capture: true,
      });
    }
    viewport.addEventListener(
      "scroll",
      (event) => {
        if (!current || event.target !== current) return;
        const resized = current.clientHeight !== height || current.scrollHeight !== contentHeight;
        const maxScroll = Math.max(0, current.scrollHeight - current.clientHeight);
        const clamped =
          resized && position > maxScroll && Math.abs(current.scrollTop - maxScroll) <= 1;
        if (current.scrollTop !== position && !clamped) stop();
        else if (resized) remember(current);
      },
      { signal: controller.signal, passive: true, capture: true },
    );

    if (changed) reveal();
    observer?.observe(viewport);
    observer?.observe(selected);
    if (inner) observer?.observe(inner);
    return () => {
      lastSelectionRef.current = { node: null, key: undefined };
      stop();
    };
  }, [selected, revealKey]);

  return { viewportRef, innerRef, selectedRef };
}
