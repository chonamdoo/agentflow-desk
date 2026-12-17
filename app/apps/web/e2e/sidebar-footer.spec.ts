import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";
import { openSidebarActions } from "./support/sidebar-actions";

test("sidebar groups settings, recent conversations and utilities above subscription controls", async ({
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: object) => {
      const response = await page.request.post(`${server.url}/api/${path}`, { headers, data });
      expect(response.ok(), await response.text()).toBe(true);
      return response;
    };
    await post("setup/complete", {});
    const settings = await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { appearance: { language: "ko", theme: "dark" } },
    });
    expect(settings.ok()).toBe(true);
    for (const providerKind of ["claude", "codex", "agy"]) {
      await post("provider-accounts", {
        providerKind,
        label: `Sidebar ${providerKind}`,
        authMode: "subscription_cli",
        profileIsolation: "isolated_dir",
      });
    }
    await page.goto(server.launchUrl);
    const sidebar = page.getByTestId("app-sidebar");
    const config = sidebar.getByRole("link", { name: "설정", exact: true });
    const recent = sidebar.getByRole("button", { name: "최근 대화" });
    const more = sidebar.getByRole("button", { name: "추가 작업" });
    const quota = sidebar.getByRole("group", { name: "서비스별 남은 한도" });
    await expect(quota.getByRole("button")).toHaveCount(3);
    const row = config.locator("..");
    await expect(row.getByRole("button")).toHaveCount(2);
    await expect(row.getByRole("link")).toHaveCount(1);
    await expect(row).toHaveCSS("height", "45px");
    await expect(recent).toHaveCSS("width", "30px");
    await expect(more).toHaveCSS("width", "30px");
    expect((await row.boundingBox())?.y).toBeLessThan((await quota.boundingBox())?.y ?? 0);
    await recent.press("Enter");
    const history = page.getByRole("dialog", { name: "최근 대화" });
    await expect(history.getByText("최근 대화 없음")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(recent).toBeFocused();
    await expect(more.getByRole("status")).toHaveCount(0);
    const actions = await openSidebarActions(page);
    await expect(actions.getByRole("status")).toContainText("러너 disconnected");
    await expect(more).toHaveAccessibleDescription("러너 disconnected");
    await expect(actions.getByRole("link", { name: "내 사용량" })).toHaveAttribute(
      "href",
      "/reports",
    );
    await actions.getByRole("button", { name: "전체 검색" }).click();
    const search = page.getByRole("dialog", { name: "전체 대화 기록 검색" });
    const field = search.getByRole("searchbox");
    await expect(field).toBeFocused();
    await expect(field).toHaveCSS("height", "40px");
    await expect(field).toHaveCSS("outline-style", "solid");
    await expect(search).toHaveCSS("width", "750px");
    await expect(search.getByRole("combobox", { name: "프로젝트" })).toBeVisible();
    await expect(search.getByRole("combobox", { name: "프로바이더" })).toBeVisible();
    await expect(search.getByTestId("search-location-chips").getByText("승인")).toBeVisible();
    await page.setViewportSize({ width: 1024, height: 480 });
    await expect(field).toHaveCSS("width", "704px");
    await expect
      .poll(() => search.evaluate((el) => el.scrollHeight - el.clientHeight))
      .toBeLessThanOrEqual(46);
    await search.locator("small").scrollIntoViewIfNeeded();
    await expect(search.locator("small")).toBeInViewport({ ratio: 1 });
    await expect(search.getByRole("combobox", { name: "프로젝트" })).toBeInViewport();
    await page.setViewportSize({ width: 1440, height: 900 });
    const request = page.waitForResponse(
      (r) =>
        r.url().includes("/api/search/transcripts?") &&
        new URL(r.url()).searchParams.get("q") === "unmatched-query",
    );
    await field.fill("unmatched-query");
    expect((await request).ok()).toBe(true);
    await expect(search.getByText("일치하는 결과 없음")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(more).toBeFocused();
    const { project } = await (
      await post("projects", { source: { type: "local", path: server.repo } })
    ).json();
    const title = "최근에 열어 본 대화".repeat(10);
    const result = await (
      await post("sessions", {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        purpose: title,
        title,
        workKey: "task:footer",
      })
    ).json();
    const id = result.session?.id ?? result.sessionId;
    expect(id).toBeTruthy();
    await page.setViewportSize({ width: 1024, height: 480 });
    await page.reload();
    await recent.press("Enter");
    const conversation = history.getByRole("link", { name: title });
    await expect(conversation).toBeVisible();
    expect(await history.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
    await conversation.press("Enter");
    await expect(page).toHaveURL(`${server.url}/sessions/${id}`);
    await expect(history).toBeHidden();
    await config.click();
    await expect(page).toHaveURL(`${server.url}/settings/general`);
  } finally {
    await server.stop();
  }
});
