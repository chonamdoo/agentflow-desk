import { expect, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const launchUrl = () => {
  const url = process.env.CODEDEN_E2E_LAUNCH_URL;
  if (!url) throw new Error("global setup did not start a server");
  return url;
};

/** Visible text of the xterm screen. */
const terminalText = (page: Page) =>
  page
    .locator(".xterm-rows")
    .textContent()
    .then((t) => t ?? "");

test("without the launch token the server stays locked", async ({ page }) => {
  const origin = new URL(launchUrl()).origin;
  await page.goto(origin);
  await expect(page.getByRole("heading", { name: "AgentFlow is locked" })).toBeVisible();
  const res = await page.request.get(`${origin}/api/snapshot`);
  expect(res.status()).toBe(401);
});

for (const language of ["ko", "en"]) {
  test(`an expired cookie shows the open-from-terminal screen (${language})`, async ({
    page,
    context,
  }) => {
    const server = await startE2eServer({ legacyFixture: true });
    try {
      const origin = new URL(server.launchUrl).origin;
      const preference = await page.request.patch(`${origin}/api/settings`, {
        headers: { authorization: `Bearer ${server.token}` },
        data: { appearance: { language } },
      });
      expect(preference.ok()).toBe(true);
      await page.goto(server.launchUrl);
      await expect(page).toHaveURL(`${origin}/setup`);
      await expect(page.getByTestId("setup-checklist")).toBeVisible();
      const recheck = page.getByRole("button", {
        name: language === "ko" ? "다시 확인" : "Re-check",
        exact: true,
      });
      await expect(recheck).toBeEnabled();
      expect((await page.request.get(`${origin}/api/snapshot`)).status()).toBe(200);
      const refreshed = page.waitForResponse(
        (res) => res.url() === `${origin}/api/setup/status?refresh=1`,
      );
      await recheck.click();
      const authenticated = await refreshed;
      expect(authenticated.status()).toBe(200);
      expect(Boolean(await authenticated.request().headerValue("cookie"))).toBe(true);
      await expect(recheck).toBeEnabled();
      await recheck.focus();
      await expect(recheck).toBeFocused();
      const rejected = page.waitForResponse(
        async (res) =>
          res.url().startsWith(`${origin}/api/`) &&
          res.status() === 401 &&
          (await res.request().headerValue("cookie")) === null,
      );
      await context.clearCookies();
      await page.keyboard.press("Enter");
      await rejected;
      expect((await page.request.get(`${origin}/api/snapshot`)).status()).toBe(401);
      await expect(page.getByTestId("unauthorized")).toBeVisible();
      await expect(
        page.getByRole("heading", {
          name:
            language === "ko"
              ? "호스트 접속 링크로 다시 연결하세요"
              : "Open AgentFlow from the terminal link",
          exact: true,
        }),
      ).toBeVisible();
      await page
        .getByRole("button", {
          name: language === "ko" ? "호스트 연결 다시 확인" : "Re-check host connection",
          exact: true,
        })
        .click();
      await expect(page.getByTestId("host-reconnect-status")).toContainText(
        language === "ko" ? "인증 쿠키가 만료" : "session cookie has expired",
      );
      await expect(page.getByTestId("unauthorized")).toBeVisible();
      await expect(page.locator("html")).toHaveAttribute("lang", language);
      for (const [width, height] of [
        [360, 740],
        [390, 844],
        [1280, 800],
        [1440, 900],
      ] as const) {
        await page.setViewportSize({ width, height });
        await expect(page.getByTestId("host-reconnect-recheck-btn")).toBeInViewport({ ratio: 1 });
        expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(
          width,
        );
        await page.screenshot({
          path: test.info().outputPath(`expired-${language}-${width}.png`),
          fullPage: true,
        });
      }
    } finally {
      await server.stop();
    }
  });
}

test("M1 flow with the Fake provider", async ({ page }) => {
  await test.step("setup screen renders the detection checks", async () => {
    await page.goto(launchUrl());
    await expect(page).toHaveURL(/\/setup$/);
    const checklist = page.getByTestId("setup-checklist");
    await expect(checklist.locator("[data-check=git]")).toBeVisible();
    await expect(checklist.getByText("Checking…")).toHaveCount(0, { timeout: 60_000 });
    for (const id of ["claude", "codex", "opencode", "gh", "git", "browser"]) {
      await expect(checklist.locator(`[data-check=${id}]`)).toBeVisible();
    }
    await page.getByRole("button", { name: "Skip setup" }).click();
    await expect(page.getByText("How can I help?")).toBeVisible();
  });

  await test.step("create a project from a temp git repo", async () => {
    await page.getByRole("button", { name: "Add project" }).first().click();
    const dialog = page.getByRole("dialog");
    const path = dialog.getByLabel("Folder path");
    await path.fill(process.env.CODEDEN_E2E_REPO ?? "");
    await path.press("Enter");
    await dialog.getByRole("button", { name: "Add project" }).click();
    // A new project opens its New session view, ready for the first task.
    await expect(page).toHaveURL(/\/projects\/[^/]+\/new$/);
    await expect(page.getByTestId("new-session")).toBeVisible();
    await page.goto(page.url().replace(/\/new$/, ""));
    await expect(page.getByRole("heading", { name: "demo-repo" })).toBeVisible();
  });

  await test.step("a new project gets the starter automations, all off", async () => {
    const list = page.getByTestId("automations-list");
    for (const name of ["Security audit", "Dependency updates", "Test coverage gaps"]) {
      await expect(list.getByRole("switch", { name: `Enable ${name}` })).not.toBeChecked();
    }
    // GitHub-only templates (triage, stale PRs) are not offered to a local folder.
    await expect(list.getByText("Issue triage")).toHaveCount(0);
    await expect(page.getByTestId("next-runs")).toContainText("No scheduled runs");
  });

  await test.step("start a Fake session from the draft and stream the transcript", async () => {
    // The project page's button (the sidebar's "+" is a link of the same name).
    await page.getByRole("main").getByRole("link", { name: "New session" }).click();
    await expect(page).toHaveURL(/\/projects\/[^/]+\/new$/);
    const draft = page.getByTestId("new-session");
    await expect(draft.getByRole("button", { name: "Provider and model" })).toContainText(/Fake/);
    await draft.getByLabel("Message", { exact: true }).fill("Say hello [approval]");
    await draft.getByLabel("Message", { exact: true }).press("Enter");
    await expect(page).toHaveURL(/\/sessions\//);
    await expect(page.getByText("Echo: Say hello [approval]")).toBeVisible();
  });

  await test.step("approve the approval card inline", async () => {
    await expect(page.getByText("Approval needed").first()).toBeVisible();
    await page.getByRole("button", { name: "Approve", exact: true }).click();
    await expect(page.getByText("Approved once")).toBeVisible();
  });

  await test.step("follow-up chips appear when the turn completes", async () => {
    await expect(page.getByRole("button", { name: "Add tests" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Open a PR" })).toBeVisible();
  });

  await test.step("the terminal echoes input", async () => {
    await page.getByRole("tab", { name: "Terminal" }).click();
    const terminal = page.getByTestId("terminal");
    await expect(terminal.locator(".xterm-rows")).toBeVisible();
    // Wait for the shell prompt before typing.
    await expect
      .poll(async () => (await terminalText(page)).trim().length, { timeout: 30_000 })
      .toBeGreaterThan(0);
    await terminal.click();
    await page.keyboard.type(
      `node -e "require('fs').writeFileSync('e2e-note.txt', 'hello from e2e\\n'); console.log('e2e-' + 'terminal-ok')"`,
    );
    await page.keyboard.press("Enter");
    await expect.poll(() => terminalText(page), { timeout: 30_000 }).toContain("e2e-terminal-ok");
  });

  await test.step("the diff panel shows the change", async () => {
    await page.getByRole("tab", { name: "Diff" }).click();
    const diff = page.getByTestId("diff-panel");
    await expect(async () => {
      await diff.getByRole("button", { name: "Refresh diff" }).click();
      await expect(diff.locator('[data-file="e2e-note.txt"]')).toBeVisible({ timeout: 2_000 });
    }).toPass({ timeout: 30_000 });
    await expect(diff.getByText(/1 uncommitted/)).toBeVisible();
  });
});
