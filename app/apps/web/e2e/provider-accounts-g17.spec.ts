import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

test("G-17 & #1989 multi-account UI: real af-desk-server isolated profiles, alias rename/reset, 7-item impact, mobile toggle, and CLI updates tab", async ({
  page,
}) => {
  const baseUrl = env("CODEDEN_E2E_URL");
  const token = env("CODEDEN_E2E_TOKEN");
  const authHeaders = { authorization: `Bearer ${token}` };

  const pageErrors: string[] = [];
  const failedResponses: string[] = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));
  page.on("response", (res) => {
    if (res.status() >= 400) {
      failedResponses.push(`${res.status()} ${res.url()}`);
    }
  });

  const setupRes = await page.request.fetch(`${baseUrl}/api/setup/complete`, {
    method: "POST",
    headers: authHeaders,
    data: {},
  });
  expect(setupRes.status()).toBeLessThan(300);

  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await page.goto(`${baseUrl}/settings/providers`);

  const accountsSection = page.getByTestId("provider-accounts-section");
  await expect(accountsSection).toBeVisible();
  await expect(page.getByTestId("account-failover-section")).toHaveCount(0);
  await expect(page.getByText("다음에 묻지 않기")).toHaveCount(0);

  const createdIds: string[] = [];
  try {
    const createReqPromise = page.waitForRequest(
      (req) => req.url().endsWith("/api/provider-accounts") && req.method() === "POST",
    );
    await page.getByTestId("add-provider-account-btn").click();
    const dialog = page.getByTestId("add-account-dialog");
    await expect(dialog).toBeVisible();
    await dialog.getByLabel("서비스").selectOption("claude");
    await dialog.getByLabel("계정 이름 (필수)").fill("클로드일");
    await dialog.getByLabel("인증 방식").selectOption("subscription_cli");
    await dialog.getByRole("button", { name: "추가" }).click();

    const createReq = await createReqPromise;
    expect(createReq.postDataJSON()).toMatchObject({
      providerKind: "claude",
      label: "클로드일",
      displayAlias: "클로드일",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
    });
    await expect(dialog).toBeHidden();

    const rowPrimary = accountsSection.locator("li", { hasText: "클로드일" });
    await expect(rowPrimary).toBeVisible();
    const primaryTestId = await rowPrimary.getAttribute("data-testid");
    const primaryId = primaryTestId?.replace("provider-account-row-", "") ?? "";
    expect(primaryId.length).toBeGreaterThan(0);
    createdIds.push(primaryId);

    await rowPrimary.getByRole("button", { name: "로그인" }).click();
    const loginDialog = page.getByTestId("login-command-dialog");
    await expect(loginDialog).toBeVisible();
    const commandText = loginDialog.getByTestId("login-command-text");
    const copyFallbackBtn = loginDialog.getByTestId("login-session-copy-fallback-btn");
    await expect(commandText.or(copyFallbackBtn)).toBeVisible();
    if (!(await commandText.isVisible())) {
      await expect(loginDialog.getByTestId("login-session-status")).toBeVisible();
      await copyFallbackBtn.click();
    }
    const cmdText = await commandText.textContent();
    expect(cmdText).toContain("CLAUDE_CONFIG_DIR=");
    expect(cmdText).toContain(`profiles/${primaryId}`);
    expect(cmdText).toContain("claude auth login");
    await loginDialog.getByRole("button", { name: "닫기" }).first().click();
    await expect(loginDialog).toBeHidden();

    await page.getByTestId(`provider-account-detail-btn-${primaryId}`).click();
    const detailDialog = page.getByTestId("account-detail-dialog");
    await expect(detailDialog).toBeVisible();
    await detailDialog.getByTestId("detail-rename-alias-btn").click();
    const renameDialog = page.getByTestId("rename-alias-dialog");
    await expect(renameDialog).toBeVisible();
    await renameDialog.getByLabel("별칭 (선택)").fill("새벽");
    await renameDialog.getByRole("button", { name: "저장" }).click();
    await expect(renameDialog).toBeHidden();
    await expect(detailDialog).toContainText("Claude · 새벽");

    await detailDialog.getByTestId("detail-rename-alias-btn").click();
    await expect(renameDialog).toBeVisible();
    await renameDialog.getByLabel("별칭 (선택)").fill("");
    await renameDialog.getByRole("button", { name: "저장" }).click();
    await expect(renameDialog).toBeHidden();
    await expect(detailDialog).toContainText(/Claude · 계정 \d+/);
    await detailDialog.getByRole("button", { name: "닫기" }).first().click();
    await expect(detailDialog).toBeHidden();

    await page.getByTestId("add-provider-account-btn").click();
    await expect(dialog).toBeVisible();
    await dialog.getByLabel("서비스").selectOption("agy");
    await dialog.getByLabel("계정 이름 (필수)").fill("에이지수동");
    await dialog.getByLabel("인증 방식").selectOption("subscription_cli");
    await dialog.getByRole("button", { name: "추가" }).click();
    await expect(dialog).toBeHidden();

    const rowAgy = accountsSection.locator("li", { hasText: "에이지수동" });
    await expect(rowAgy).toBeVisible();
    const agyTestId = await rowAgy.getAttribute("data-testid");
    const agyId = agyTestId?.replace("provider-account-row-", "") ?? "";
    expect(agyId.length).toBeGreaterThan(0);
    createdIds.push(agyId);

    const probeResponsePromise = page.waitForResponse(
      (res) =>
        res.url().includes(`/api/provider-accounts/${encodeURIComponent(agyId)}/probe`) &&
        res.request().method() === "POST",
    );
    await rowAgy.getByRole("button", { name: "상태 확인: 에이지수동" }).click();
    const probeRes = await probeResponsePromise;
    expect(probeRes.status()).toBe(200);
    expect(probeRes.url()).toContain("refresh=manual");

    const apiKeyReqPromise = page.waitForRequest(
      (req) => req.url().endsWith("/api/provider-accounts") && req.method() === "POST",
    );
    await page.getByTestId("add-provider-account-btn").click();
    await expect(dialog).toBeVisible();
    await dialog.getByLabel("서비스").selectOption("claude");
    await dialog.getByLabel("계정 이름 (필수)").fill("클로드키");
    await dialog.getByLabel("인증 방식").selectOption("api_key");
    await dialog.getByLabel("API 키").fill("sk-ant-synthetic-e2e-only");
    await dialog.getByRole("button", { name: "추가" }).click();
    const apiKeyReq = await apiKeyReqPromise;
    expect(apiKeyReq.postDataJSON()).not.toHaveProperty("profileIsolation");
    await expect(dialog).toBeHidden();

    const rowApi = accountsSection.locator("li", { hasText: "클로드키" });
    await expect(rowApi).toBeVisible();
    await expect(rowApi).toContainText("API 키");
    const apiTestId = await rowApi.getAttribute("data-testid");
    const apiId = apiTestId?.replace("provider-account-row-", "") ?? "";
    expect(apiId.length).toBeGreaterThan(0);
    createdIds.push(apiId);

    const accountsRes = await page.request.fetch(`${baseUrl}/api/provider-accounts`, {
      headers: authHeaders,
    });
    expect(accountsRes.status()).toBe(200);
    const listed = (await accountsRes.json()) as {
      accounts: Array<{
        account: { id: string; profileIsolation: string; profileDir: string | null };
      }>;
    };
    const primaryRecord = listed.accounts.find((entry) => entry.account.id === primaryId);
    const apiRecord = listed.accounts.find((entry) => entry.account.id === apiId);
    expect(primaryRecord?.account.profileIsolation).toBe("isolated_dir");
    expect(primaryRecord?.account.profileDir).toBe(`profiles/${primaryId}`);
    expect(apiRecord?.account.profileIsolation).toBe("host_default");
    expect(apiRecord?.account.profileDir).toBeNull();

    const mobileToggle = page.getByTestId("mobile-account-switch-toggle");
    await expect(mobileToggle).toHaveAttribute("aria-checked", "false");
    await mobileToggle.click();
    await expect(mobileToggle).toHaveAttribute("aria-checked", "true");

    await page.reload();
    await expect(page.getByTestId("provider-accounts-section")).toBeVisible();
    await expect(page.getByTestId("mobile-account-switch-toggle")).toHaveAttribute(
      "aria-checked",
      "true",
    );
    await page.getByTestId("mobile-account-switch-toggle").click();
    await expect(page.getByTestId("mobile-account-switch-toggle")).toHaveAttribute(
      "aria-checked",
      "false",
    );

    const shotDir = process.env.AF_CAPTURE_SCREENSHOT_DIR;
    if (shotDir) {
      mkdirSync(shotDir, { recursive: true });
      for (const theme of ["light", "dark"] as const) {
        await page.evaluate((mode) => {
          document.documentElement.classList.toggle("dark", mode === "dark");
          document.documentElement.dataset.theme = mode;
        }, theme);
        await page.setViewportSize({ width: 1440, height: 900 });
        await page.screenshot({
          path: join(shotDir, `web-accounts-${theme}-wide.png`),
          fullPage: true,
        });
        await page.setViewportSize({ width: 390, height: 844 });
        await page.screenshot({
          path: join(shotDir, `web-accounts-${theme}-narrow.png`),
          fullPage: true,
        });
      }
      await page.setViewportSize({ width: 1280, height: 800 });
    }

    await page.getByTestId("provider-tab-cli-updates").click();
    await expect(page.getByTestId("provider-cli-updates-tab")).toBeVisible();
    await page.goto(`${baseUrl}/settings/network`);
    await expect(page.getByTestId("provider-cli-updates-panel")).toBeVisible();
    await page.goto(`${baseUrl}/settings/providers?tab=cli-updates`);
    await expect(page.getByTestId("provider-cli-updates-tab")).toBeVisible();
    await page.getByTestId("provider-tab-accounts").click();

    for (const id of [primaryId, agyId, apiId]) {
      await page.getByTestId(`provider-account-detail-btn-${id}`).click();
      const d = page.getByTestId("account-detail-dialog");
      await expect(d).toBeVisible();
      await d.getByTestId("detail-disconnect-account-btn").click();
      const impact = page.getByTestId("account-impact-dialog");
      await expect(impact).toBeVisible();
      await expect(impact).toContainText("영향받는 프로젝트");
      await expect(impact).toContainText("보존되는 대화");
      await expect(impact).toContainText("보존되는 사용량 기록");
      await impact.getByTestId("confirm-impact-action-btn").click();
      await expect(impact).toBeHidden();
      await expect(page.getByTestId(`provider-account-row-${id}`)).toHaveCount(0);
    }
    createdIds.length = 0;

    expect(pageErrors).toEqual([]);
    expect(failedResponses).toEqual([]);
  } finally {
    await page.request
      .fetch(`${baseUrl}/api/settings`, {
        method: "PATCH",
        headers: authHeaders,
        data: { mobile: { allowConversationAccountSwitch: false } },
      })
      .catch(() => undefined);
    for (const id of createdIds) {
      await page.request
        .fetch(`${baseUrl}/api/provider-accounts/${encodeURIComponent(id)}`, {
          method: "DELETE",
          headers: authHeaders,
        })
        .catch(() => undefined);
    }
  }
});
