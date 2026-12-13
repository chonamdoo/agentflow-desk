import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("search returns to the exact second-page message and refreshes archived visibility", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const api = async (method: string, path: string, data?: unknown) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        data,
        headers: { authorization: `Bearer ${server.token}` },
      });
      expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
      return response.json();
    };
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const { sessionId } = await api("POST", "/sessions", {
      projectId: project.id,
      provider: "codex",
      role: "agent",
      purpose: "before rename",
    });
    const path = `/sessions/${sessionId}`;
    const term = "needle986";
    const first = "<b>Needle986</b> oldest";
    for (let i = 0; i < 51; i++) {
      await api("POST", `${path}/messages`, { text: i ? `${term} result ${i}` : first });
      await expect
        .poll(async () => (await api("GET", path)).turns.at(-1)?.status, {
          intervals: [20, 50, 100],
        })
        .toBe("completed");
    }
    await api("PATCH", path, { title: "after rename" });
    await api("PATCH", `/projects/${project.id}`, { pinned: true });
    const url = `${server.url}/search?q=${term}&archived=false`;
    await page.goto(url);
    const results = page.getByTestId("search-results-list");
    const rows = results.getByRole("link");
    await expect(rows).toHaveCount(50);
    await expect(rows.first()).toContainText("after rename");
    const second = page.waitForResponse(
      (r) =>
        r.url().includes("/api/search/transcripts?") && new URL(r.url()).searchParams.has("cursor"),
    );
    await page.getByRole("button", { name: /더 불러오기|Load more/i }).click();
    const { hits } = await (await second).json();
    expect(hits).toMatchObject([{ sessionId, snippet: first }]);
    await expect(rows).toHaveCount(51);
    expect(
      new Set(await rows.evaluateAll((es) => es.map((e) => e.getAttribute("href")))).size,
    ).toBe(51);
    await expect(rows.last().locator("mark")).toHaveText("Needle986");
    await expect(rows.last().locator("b")).toHaveCount(0);
    await expect(rows.last()).toContainText(first);
    await rows.last().click();
    await expect(page).toHaveURL(
      (u) => u.pathname === path && u.searchParams.get("item") === hits[0].itemId,
    );
    await expect(results).not.toBeAttached();
    await expect(page.getByText(first, { exact: true }).first()).toBeVisible();
    await api("POST", `${path}/archive`, {});
    await page.goBack();
    await expect(page.getByText(/^(일치하는 결과 없음|No matches)$/)).toBeVisible();
    await expect(rows).toHaveCount(0);
    await page.locator("#search-archived").click();
    await expect(rows).toHaveCount(50);
    await page.locator("#search-archived").click();
    await expect(page.getByText(/^(일치하는 결과 없음|No matches)$/)).toBeVisible();
    await api("POST", `${path}/unarchive`, {});
    await expect(rows).toHaveCount(50);
    await page.context().setOffline(true);
    await expect(rows).toHaveCount(0);
    await page.context().setOffline(false);
    await expect(rows).toHaveCount(50);
    await page.reload();
    await expect(rows).toHaveCount(50);
    await page.getByRole("searchbox").fill("absent986");
    await expect(rows).toHaveCount(0);
    await expect(page.getByText(/^(일치하는 결과 없음|No matches)$/)).toBeVisible();
    await page.getByRole("searchbox").fill(term);
    await expect(rows).toHaveCount(50);
    await page.context().clearCookies();
    const denied = page.waitForResponse(
      (r) => r.url().includes("/api/search/transcripts?") && r.status() === 401,
    );
    await page.locator("#search-archived").click();
    await denied;
    await expect(page.getByTestId("unauthorized")).toBeVisible();
    await expect(rows).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
