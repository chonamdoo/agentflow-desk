import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const WIDTHS = [320, 360, 390, 768, 1024, 1440];

let server: E2eServer;

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startE2eServer({ pinPath: true });
});

test.afterAll(async () => {
  await server?.stop();
});

async function layoutProblems(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const problems: string[] = [];
    const overflow = document.documentElement.scrollWidth - window.innerWidth;
    if (overflow > 0) problems.push(`page overflows by ${overflow}px`);
    for (const button of document.querySelectorAll<HTMLElement>("button")) {
      const box = button.getBoundingClientRect();
      const label = button.textContent.replace(/\s+/g, " ").trim();
      if (!label || box.width < 3 || box.height < 3) continue;
      const style = getComputedStyle(button);
      if (style.visibility === "hidden") continue;
      if (/hidden|clip/.test(style.overflowX) || button.querySelector(".truncate")) continue;
      const range = document.createRange();
      range.selectNodeContents(button);
      const text = range.getBoundingClientRect();
      const side = Math.min(text.left - box.left, box.right - text.right);
      const skew = Math.abs(text.top - box.top - (box.bottom - text.bottom));
      if (side < 0) problems.push(`"${label}" text leaves its button by ${-side}px`);
      if (box.height <= 60 && skew > 3) problems.push(`"${label}" sits ${skew}px off centre`);
    }
    return problems;
  });
}

test("bot templates, the channel wizard and network settings fit from 320 to 1440", async ({
  page,
}) => {
  await page.goto(server.launchUrl);
  const setup = await page.request.post(`${server.url}/api/setup/complete`, {
    headers: { authorization: `Bearer ${server.token}` },
    data: {},
  });
  expect(setup.ok()).toBe(true);

  const screens: [string, () => Promise<void>][] = [
    [
      "/bots",
      async () => {
        await page.getByTestId("open-templates-gallery-btn").click();
        await expect(page.getByTestId("bot-templates-modal")).toBeVisible();
      },
    ],
    [
      "/channels",
      async () => {
        await page.getByTestId("channels-open-wizard-btn").click();
        await expect(page.getByTestId("connect-wizard-modal")).toBeVisible();
      },
    ],
    [
      "/settings/network",
      async () => {
        await expect(page.getByTestId("network-address").first()).toBeVisible();
      },
    ],
  ];

  for (const [path, open] of screens) {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}${path}`, { waitUntil: "networkidle" });
    await open();
    for (const width of WIDTHS) {
      await page.setViewportSize({ width, height: 900 });
      await expect
        .poll(() => layoutProblems(page), { message: `${path} at ${width}px` })
        .toEqual([]);
    }
  }
});
