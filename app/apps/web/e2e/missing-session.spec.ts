import { expect, test } from "@playwright/test";
import { startProxiedServer } from "./support/proxied-server";

test("missing sessions lead to unfiltered transcript search, including archived sessions", async ({
  page,
}, info) => {
  const server = await startProxiedServer({ useAfStub: true });
  const headers = { authorization: `Bearer ${server.token}` };
  try {
    await page.goto(server.launchUrl);
    const api = async (method: string, path: string, data?: unknown) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        data,
        headers,
      });
      expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
      return response.json();
    };
    await api("POST", "/setup/complete", {});
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const { sessionId } = await api("POST", "/sessions", {
      projectId: project.id,
      role: "agent",
      provider: "codex",
      purpose: "archived thread",
    });
    const path = `/sessions/${sessionId}`;
    const marker = "archive2140target";
    await api("POST", `${path}/messages`, { text: marker });
    await expect.poll(async () => (await api("GET", path)).turns.at(-1)?.status).toBe("completed");
    await api("POST", `${path}/archive`, {});
    for (const language of ["ko", "en"] as const) {
      const title = language === "ko" ? "세션을 찾을 수 없습니다." : "Session not found";
      const label = language === "ko" ? "대화 기록 검색" : "Search transcripts";
      const hint =
        language === "ko"
          ? "보관된 세션도 대화 기록에서 검색할 수 있습니다."
          : "You can search your transcripts, including archived sessions.";
      await api("PATCH", "/settings", { appearance: { language } });
      for (const width of [1280, 360]) {
        await page.setViewportSize({ width, height: width === 1280 ? 800 : 740 });
        const lookup = page.waitForResponse((r) => {
          const url = new URL(r.url());
          return (
            url.pathname === "/api/sessions" && url.searchParams.get("ids") === "no-such-session"
          );
        });
        await page.goto(
          `${server.url}/sessions/no-such-session?item=obsolete&project=stale&archived=false`,
        );
        const response = await lookup;
        expect(response.ok()).toBe(true);
        expect(await response.json()).toEqual([]);
        await expect(page.getByText(title, { exact: true })).toBeVisible();
        await expect(page.getByText(hint, { exact: true })).toBeVisible();
        const link = page.getByRole("link", { name: label, exact: true });
        await expect(link).toHaveAttribute("href", "/search");
        await expect(link).toBeInViewport({ ratio: 1 });
        const rect = await link.boundingBox();
        expect(rect?.height).toBeGreaterThanOrEqual(44);
        await page.screenshot({
          path: info.outputPath(`missing-${language}-${width}.png`),
          animations: "disabled",
        });
        await link.click();
        await expect(page).toHaveURL(`${server.url}/search`);
        const input = page.getByRole("searchbox", { name: label });
        await expect(input).toHaveValue("");
        const archived = page.locator("#search-archived");
        await expect(archived).toBeChecked();
        await input.fill(marker);
        const rows = page.getByTestId("search-results-list").getByRole("link");
        await expect(rows).toHaveCount(1);
        await expect(rows).toContainText(/보관됨|Archived/);
        await archived.click();
        await expect(page.getByText(/^(일치하는 결과 없음|No matches)$/)).toBeVisible();
        await expect(rows).toHaveCount(0);
        await archived.click();
        await expect(rows).toHaveCount(1);
        await expect(rows).toContainText(marker);
        await page.screenshot({
          path: info.outputPath(`found-${language}-${width}.png`),
          animations: "disabled",
        });
        await rows.click();
        await expect.poll(() => new URL(page.url()).pathname).toBe(path);
        await expect(
          page.locator('[data-focused="true"]').filter({ hasText: marker }),
        ).toBeVisible();
        await page.screenshot({
          path: info.outputPath(`opened-${language}-${width}.png`),
          animations: "disabled",
        });
      }
    }
    server.onPageRequest("/api/sessions", ({ searchParams }) =>
      searchParams.get("ids") === "lookup-failed"
        ? { status: 503, json: { error: "temporarily unavailable" } }
        : undefined,
    );
    await page.goto(`${server.url}/sessions/lookup-failed`);
    await expect(page.getByText("Could not load this session.", { exact: true })).toBeVisible();
    await expect(page.getByText("Session not found", { exact: true })).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
