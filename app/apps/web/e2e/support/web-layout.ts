import { writeFileSync } from "node:fs";
import { expect, type Locator, type TestInfo } from "@playwright/test";

export function layoutSizes(width: number) {
  if (width === 1440)
    return [
      [1280, 800],
      [1440, 900],
    ] as const;
  if (width === 390)
    return [
      [360, 740],
      [390, 844],
    ] as const;
  return [[width, 900]] as const;
}

export async function captureLayout(root: Locator, info: TestInfo, name: string) {
  const page = root.page();
  await page.evaluate(() => document.fonts.ready);
  await page.screenshot({ path: info.outputPath(`${name}.png`), animations: "disabled" });
  const bounds = await root.evaluate((node) =>
    [
      node,
      ...node.querySelectorAll(
        "section, header, form, summary, button, input, table, svg, [data-testid]",
      ),
    ].map((element) => {
      const { x, y, width, height } = element.getBoundingClientRect();
      const { fontSize, fontWeight, padding, borderRadius, color, backgroundColor } =
        getComputedStyle(element);
      return {
        id: element.getAttribute("data-testid") ?? element.localName,
        x,
        y,
        width,
        height,
        fontSize,
        fontWeight,
        padding,
        borderRadius,
        color,
        backgroundColor,
      };
    }),
  );
  writeFileSync(info.outputPath(`${name}.json`), JSON.stringify(bounds));
  expect(await root.evaluate((node) => node.scrollWidth - node.clientWidth)).toBe(0);
}
