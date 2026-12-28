import { expect, type Page } from "@playwright/test";
import { COMPOSER_EDITOR_SELECTOR } from "./composer";

export async function openOrchestratorChat(
  page: Page,
  server: { url: string; token: string },
): Promise<string> {
  const res = await page.request.post(`${server.url}/api/orchestration/orchestrator`, {
    headers: { authorization: `Bearer ${server.token}` },
    data: {},
  });
  expect(res.ok(), await res.text()).toBe(true);
  const { session } = (await res.json()) as { session: { id: string } };
  await page.goto(`${server.url}/sessions/${session.id}`, { waitUntil: "domcontentloaded" });
  await expect(page.locator(COMPOSER_EDITOR_SELECTOR).first()).toBeVisible();
  return session.id;
}
