import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const EVIDENCE = process.env.AF_EVIDENCE_DIR ?? "";

let server: E2eServer;

async function capture(page: Page, name: string) {
  if (!EVIDENCE) return;
  mkdirSync(EVIDENCE, { recursive: true });
  await page.screenshot({ path: join(EVIDENCE, `${name}.png`) });
}

async function savedOnServer(): Promise<boolean> {
  const res = await fetch(`${server.url}/api/setup/status`, {
    headers: { authorization: `Bearer ${server.token}` },
  });
  expect(res.status).toBe(200);
  return ((await res.json()) as { setupCompleted: boolean }).setupCompleted;
}

test.describe("setup save failure", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      env: (_base, env) => ({ ...env, AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1" }),
    });
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("keeps the wizard open while disconnected and finishes after a retry", async ({ page }) => {
    const acceptedSaves: number[] = [];
    const setupPatches: string[] = [];
    page.on("response", (res) => {
      const req = res.request();
      if (req.method() === "POST" && new URL(req.url()).pathname === "/api/setup/complete") {
        acceptedSaves.push(res.status());
      }
    });
    page.on("request", (req) => {
      if (req.method() !== "PATCH" || new URL(req.url()).pathname !== "/api/settings") return;
      const body = req.postData() ?? "";
      if (body.includes('"setup"')) setupPatches.push(body);
    });

    const language = await fetch(`${server.url}/api/settings`, {
      method: "PATCH",
      headers: { authorization: `Bearer ${server.token}`, "content-type": "application/json" },
      body: JSON.stringify({ appearance: { language: "en" } }),
    });
    expect(language.status).toBe(200);
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/setup`);
    await expect(page.getByTestId("setup-wizard")).toBeVisible();
    await expect(page.getByTestId("setup-checklist").getByText("Checking…")).toHaveCount(0, {
      timeout: 60_000,
    });
    expect(await savedOnServer()).toBe(false);

    await capture(page, "setup-before");
    const failure = page.getByTestId("setup-save-error");
    await page.context().setOffline(true);
    try {
      await capture(page, "setup-disconnected");
      await page.getByRole("button", { name: "Skip setup" }).click();
      await expect(failure).toContainText("Setup wasn't saved");
      await expect(page).toHaveURL(/\/setup$/);
      expect(await savedOnServer()).toBe(false);
      expect(acceptedSaves).toEqual([]);
      await failure.scrollIntoViewIfNeeded();
      await capture(page, "setup-save-failure-offline");
    } finally {
      await page.context().setOffline(false);
    }

    await page.getByTestId("setup-save-retry").click();
    await expect(page).toHaveURL(`${server.url}/`);
    await expect(failure).toHaveCount(0);
    expect(await savedOnServer()).toBe(true);
    expect(acceptedSaves).toEqual([200]);
    expect(setupPatches).toEqual([]);
    await capture(page, "setup-save-failure-retried");
    await page.reload();
    await expect(page.getByTestId("home-starter-writing")).toBeVisible({ timeout: 30_000 });
    await expect(page).toHaveURL(`${server.url}/`);
    await expect(page.getByTestId("setup-wizard")).toHaveCount(0);
    await capture(page, "setup-save-failure-reloaded");
    expect(acceptedSaves).toEqual([200]);
    expect(setupPatches).toEqual([]);
  });
});
