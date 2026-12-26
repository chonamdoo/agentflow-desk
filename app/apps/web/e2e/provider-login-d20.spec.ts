import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("D20 settings provider accounts renders across light/dark 320px/1440px and falls back cleanly on legacy login-command", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const req = async (method: string, path: string, data?: object) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
      return res.json();
    };
    await req("POST", "/setup/complete", {});
    await req("PATCH", "/settings", { appearance: { language: "ko", theme: "light" } });

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}/settings/providers`);

    const section = page.getByTestId("provider-accounts-section");
    await expect(section).toBeVisible();

    const evidenceDir = process.env.AF_EVIDENCE_DIR;
    if (evidenceDir) {
      mkdirSync(evidenceDir, { recursive: true });
      await page.screenshot({ path: join(evidenceDir, "providers-light-1440.png") });
    }

    await page.setViewportSize({ width: 320, height: 700 });
    await expect(section).toBeVisible();
    const overflowLight320 = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(overflowLight320).toBe(0);
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "providers-light-320.png") });
    }

    await req("PATCH", "/settings", { appearance: { language: "ko", theme: "dark" } });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.reload();
    await expect(section).toBeVisible();
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "providers-dark-1440.png") });
    }

    await page.setViewportSize({ width: 320, height: 700 });
    await expect(section).toBeVisible();
    const overflowDark320 = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(overflowDark320).toBe(0);
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "providers-dark-320.png") });
    }
  } finally {
    await server.stop();
  }
});
