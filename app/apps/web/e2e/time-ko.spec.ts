import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("ages follow the language without a reload", async ({ page }, info) => {
  const server = await startE2eServer({ legacyFixture: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const { sessionId } = await api("POST", "/sessions", {
      projectId: project.id,
      role: "agent",
      provider: "claude",
      purpose: "소개 글 쓰기",
      workKey: "task:time-ko",
    });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}?tab=work`);
    const row = page.locator(`.lrow[data-session-id="${sessionId}"]`);
    await expect(row.getByText("방금", { exact: true })).toBeVisible();
    await page.screenshot({ path: info.outputPath("wide.png"), animations: "disabled" });
    await page.setViewportSize({ width: 390, height: 844 });
    await row.scrollIntoViewIfNeeded();
    await expect(row.getByText("방금", { exact: true })).toBeVisible();
    await page.screenshot({ path: info.outputPath("narrow.png"), animations: "disabled" });
    await page.setViewportSize({ width: 1280, height: 800 });
    await api("PATCH", "/settings", { appearance: { language: "en" } });
    await expect(row.getByText("now", { exact: true })).toBeVisible();
  } finally {
    await server.stop();
  }
});
