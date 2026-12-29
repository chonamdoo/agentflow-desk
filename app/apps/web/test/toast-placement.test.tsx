import { act, render } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type ComposerBounds,
  toasterLayout,
  toasterOffsets,
  useComposerBounds,
} from "@/lib/toast-placement";
import { useUiStore } from "@/stores/ui";

/** A composer whose box spans `left`..`right` and starts `height` px above the viewport bottom. */
const composer = (
  viewport: [number, number],
  box: { left: number; right: number; height: number },
): ComposerBounds => ({
  top: viewport[1] - box.height,
  left: box.left,
  right: box.right,
  viewportWidth: viewport[0],
  viewportHeight: viewport[1],
});

describe("toast placement around the composer", () => {
  it("keeps the default offsets without a composer on screen", () => {
    expect(toasterOffsets(null)).toEqual({});
  });

  it("lifts full-width phone toasts above the composer", () => {
    // 390x844: the box (164 px tall, 12 px of padding below) starts 176 px from the bottom.
    const phone = composer([390, 844], { left: 12, right: 378, height: 176 });
    expect(toasterOffsets(phone).mobileOffset).toEqual({ bottom: 184 });
  });

  it("lifts corner toasts that would cover the composer on a tablet", () => {
    // 820 wide: the toast column (440..796) overlaps the composer (66..754).
    const tablet = composer([820, 1180], { left: 66, right: 754, height: 114 });
    expect(toasterOffsets(tablet).offset).toEqual({ bottom: 122 });
  });

  it("leaves corner toasts alone beside the composer on a wide window", () => {
    // 1440 wide: the composer ends at 954, the toast column starts at 1060.
    const desktop = composer([1440, 900], { left: 294, right: 954, height: 114 });
    expect(toasterOffsets(desktop).offset).toBeUndefined();
  });

  it("never brings toasts closer to the edge than the defaults", () => {
    const offscreen = composer([390, 844], { left: 12, right: 378, height: -40 });
    expect(toasterOffsets(offscreen).mobileOffset).toEqual({ bottom: 16 });
  });

  it("moves toasts to compact top bar when a question card leaves too little space above it", () => {
    const c = composer([280, 280], { left: 8, right: 272, height: 96 });
    const q: ComposerBounds = {
      top: 52,
      left: 12,
      right: 268,
      viewportWidth: 280,
      viewportHeight: 280,
    };
    expect(toasterLayout(c, q)).toEqual({
      position: "top-right",
      compactTop: true,
      offset: { top: 0, right: 0 },
      mobileOffset: { top: 0, left: 0, right: 0 },
    });
  });

  it("lifts toasts above the question card when vertical clearance allows", () => {
    const c = composer([390, 844], { left: 8, right: 382, height: 112 });
    const q: ComposerBounds = {
      top: 400,
      left: 8,
      right: 382,
      viewportWidth: 390,
      viewportHeight: 844,
    };
    expect(toasterLayout(c, q)).toEqual({
      position: "bottom-right",
      compactTop: false,
      mobileOffset: { bottom: 452 },
      offset: { bottom: 452 },
    });
  });

  it("keeps corner toasts beside both composer and question card on wide desktop", () => {
    const c = composer([1440, 900], { left: 278, right: 958, height: 120 });
    const q: ComposerBounds = {
      top: 386,
      left: 278,
      right: 958,
      viewportWidth: 1440,
      viewportHeight: 900,
    };
    expect(toasterLayout(c, q)).toEqual({ position: "bottom-right", compactTop: false });
  });

  it("never skips mobileOffset via beside branch at or below 600px width", () => {
    const c = composer([400, 800], { left: 380, right: 396, height: 100 });
    const q: ComposerBounds = {
      top: 400,
      left: 380,
      right: 396,
      viewportWidth: 400,
      viewportHeight: 800,
    };
    expect(toasterLayout(c, q)).toEqual({
      position: "bottom-right",
      compactTop: false,
      mobileOffset: { bottom: 408 },
      offset: { bottom: 408 },
    });
  });
});

/** A composer box that publishes its bounds. */
function Box() {
  const ref = useRef<HTMLDivElement>(null);
  useComposerBounds(ref);
  return <div ref={ref} data-testid="box" />;
}

describe("the composer's published bounds", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("follows the box when the layout around it moves it without resizing it", () => {
    const observers: { targets: Element[]; notify: () => void; disconnected: boolean }[] = [];
    vi.stubGlobal(
      "ResizeObserver",
      class {
        targets: Element[] = [];
        disconnected = false;
        constructor(callback: () => void) {
          observers.push(Object.assign(this, { notify: () => callback() }));
        }
        observe(el: Element) {
          this.targets.push(el);
        }
        disconnect() {
          this.disconnected = true;
        }
      },
    );
    let rect = { top: 785, left: 360, right: 1048 };
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(
      () =>
        ({ ...rect, bottom: rect.top + 94, width: rect.right - rect.left, height: 94 }) as DOMRect,
    );

    const view = render(
      <main data-testid="main">
        <div data-testid="thread">
          <Box />
        </div>
      </main>,
    );
    const observer = observers[0];
    // The box and the elements it sits in, whose size changes are what move it.
    for (const id of ["box", "thread", "main"]) {
      expect(observer?.targets).toContain(view.getByTestId(id));
    }
    expect(useUiStore.getState().composerBounds).toMatchObject({ top: 785, left: 360 });

    // The right panel closes: the main column widens and the capped box re-centres.
    rect = { top: 785, left: 591, right: 1279 };
    act(() => observer?.notify());
    expect(useUiStore.getState().composerBounds).toMatchObject({ left: 591, right: 1279 });
    // The terminal drawer opens: the thread column shortens and the box moves up.
    rect = { top: 524, left: 591, right: 1279 };
    act(() => observer?.notify());
    expect(useUiStore.getState().composerBounds).toMatchObject({ top: 524 });

    view.unmount();
    expect(observer?.disconnected).toBe(true);
    expect(useUiStore.getState().composerBounds).toBeNull();
  });
});
