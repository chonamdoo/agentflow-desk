import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("a Telegram connection's receive switch saves through the server", async ({ page }) => {
  const server = await startE2eServer({ pinPath: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { appearance: { language: "ko" } },
    });
    const made = await page.request.post(`${server.url}/api/connectors`, {
      headers,
      data: { id: "tg-journey", kind: "telegram", label: "팀 알림" },
    });
    expect(made.ok(), await made.text()).toBe(true);
    const stored = async () => {
      const res = await page.request.get(`${server.url}/api/connectors`, { headers });
      const { connectors } = await res.json();
      return connectors.find((item: { id: string }) => item.id === "tg-journey")?.autoReceive;
    };

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.goto(`${server.url}/channels`);
    const row = page.getByTestId("telegram-receive-tg-journey");
    const toggle = page.getByTestId("telegram-receive-switch-tg-journey");
    await expect(row).toBeVisible();
    await expect(toggle).toHaveAttribute("aria-checked", "true");
    await expect.poll(stored).toBe(true);
    await expect(row.getByText("보내기만")).toHaveCount(0);
    await expect(row.getByText("받는 중", { exact: true })).toHaveCount(0);

    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-checked", "false");
    await expect.poll(stored).toBe(false);
    await expect(row.getByText("보내기만")).toBeVisible();

    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-checked", "true");
    await expect.poll(stored).toBe(true);
    await expect(row.getByText("보내기만")).toHaveCount(0);
    await expect(row.getByText("받는 중", { exact: true })).toHaveCount(0);
    const evidenceDir = process.env.AF_EVIDENCE_DIR;
    if (evidenceDir) {
      mkdirSync(evidenceDir, { recursive: true });
      const centerRow = async () => {
        await row.evaluate((el) => el.scrollIntoView({ block: "center" }));
      };
      await page.setViewportSize({ width: 320, height: 844 });
      await expect(row).toBeVisible();
      await centerRow();
      expect(await row.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
      await page.screenshot({ path: join(evidenceDir, "telegram-receive-light-320.png") });
      await page.setViewportSize({ width: 1440, height: 900 });
      await centerRow();
      await page.screenshot({ path: join(evidenceDir, "telegram-receive-light-1440.png") });
      await page.request.patch(`${server.url}/api/settings`, {
        headers,
        data: { appearance: { language: "ko", theme: "dark" } },
      });
      await page.setViewportSize({ width: 320, height: 844 });
      await page.goto(`${server.url}/channels`);
      await expect(row).toBeVisible();
      await expect(page.locator("html")).toHaveClass(/dark/);
      await centerRow();
      expect(await row.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
      await page.screenshot({ path: join(evidenceDir, "telegram-receive-dark-320.png") });
      await page.setViewportSize({ width: 1440, height: 900 });
      await centerRow();
      await page.screenshot({ path: join(evidenceDir, "telegram-receive-dark-1440.png") });
    }
  } finally {
    await server.stop();
  }
});
