import { describe, expect, it } from "vitest";
import { mouseInput } from "@/lib/browser-input";

const noMods = { altKey: false, ctrlKey: false, metaKey: false, shiftKey: false };

describe("panel geometry", () => {
  it("maps clicks exactly at several panel sizes and pixel ratios", () => {
    for (const [width, height, dpr] of [
      [460, 712, 2],
      [1000, 640, 1.25],
      [1280, 800, 1],
      [390, 700, 3],
    ] as const) {
      const rect = { left: 0, top: 0, width, height };
      const box = {
        rect,
        frameWidth: width * dpr,
        frameHeight: height * dpr,
        viewportWidth: width,
        viewportHeight: height,
      };
      // CSS point (123, 45) on the panel is frame pixel (123, 45) x dpr.
      const input = mouseInput("mouse.down", { clientX: 123, clientY: 45, ...noMods }, box);
      expect(input).toMatchObject({
        x: 123 * dpr,
        y: 45 * dpr,
        frameWidth: width * dpr,
        viewportWidth: width,
        viewportHeight: height,
      });
    }
  });
});
