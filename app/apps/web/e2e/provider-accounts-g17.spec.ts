import { expect, test } from "@playwright/test";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

test("G-17 & accountFailover parity: real af-desk-server isolated profileDir, probe, and failover settings persistence", async ({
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

  const createdIds: string[] = [];
  try {
    const createReqPromise = page.waitForRequest(
      (req) => req.url().endsWith("/api/provider-accounts") && req.method() === "POST",
    );
    await page.getByTestId("add-provider-account-btn").click();
    const dialog = page.getByTestId("add-account-dialog");
    await expect(dialog).toBeVisible();
    await dialog.getByLabel("프로바이더").selectOption("claude");
    await dialog.getByLabel("계정 이름").fill("Claude E2E Primary");
    await dialog.getByLabel("인증 방식").selectOption("subscription_cli");
    await dialog.getByRole("button", { name: "추가" }).click();

    const createReq = await createReqPromise;
    expect(createReq.postDataJSON()).toMatchObject({
      providerKind: "claude",
      label: "Claude E2E Primary",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
    });
    await expect(dialog).toBeHidden();

    const rowPrimary = accountsSection.locator("li", { hasText: "Claude E2E Primary" });
    await expect(rowPrimary).toBeVisible();
    await expect(rowPrimary).toContainText("격리 프로필");
    const primaryTestId = await rowPrimary.getAttribute("data-testid");
    const primaryId = primaryTestId?.replace("provider-account-row-", "") ?? "";
    expect(primaryId.length).toBeGreaterThan(0);
    createdIds.push(primaryId);

    await rowPrimary.getByRole("button", { name: "로그인" }).click();
    const loginDialog = page.getByTestId("login-command-dialog");
    await expect(loginDialog).toBeVisible();
    const cmdText = await page.getByTestId("login-command-text").textContent();
    expect(cmdText).toContain("CLAUDE_CONFIG_DIR=");
    expect(cmdText).toContain(`profiles/${primaryId}`);
    expect(cmdText).toContain("claude auth login");
    await loginDialog.getByRole("button", { name: "닫기" }).click();
    await expect(loginDialog).toBeHidden();

    await page.getByTestId("add-provider-account-btn").click();
    await expect(dialog).toBeVisible();
    await dialog.getByLabel("프로바이더").selectOption("agy");
    await dialog.getByLabel("계정 이름").fill("AGY E2E Manual");
    await dialog.getByLabel("인증 방식").selectOption("subscription_cli");
    await dialog.getByRole("button", { name: "추가" }).click();
    await expect(dialog).toBeHidden();

    const rowAgy = accountsSection.locator("li", { hasText: "AGY E2E Manual" });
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
    await rowAgy.getByRole("button", { name: "상태 확인: AGY E2E Manual" }).click();
    const probeRes = await probeResponsePromise;
    expect(probeRes.status()).toBe(200);
    expect(probeRes.url()).toContain("refresh=manual");

    const apiKeyReqPromise = page.waitForRequest(
      (req) => req.url().endsWith("/api/provider-accounts") && req.method() === "POST",
    );
    await page.getByTestId("add-provider-account-btn").click();
    await expect(dialog).toBeVisible();
    await dialog.getByLabel("프로바이더").selectOption("claude");
    await dialog.getByLabel("계정 이름").fill("Claude E2E API");
    await dialog.getByLabel("인증 방식").selectOption("api_key");
    await dialog.getByLabel("API 키").fill("sk-ant-synthetic-e2e-only");
    await dialog.getByRole("button", { name: "추가" }).click();
    const apiKeyReq = await apiKeyReqPromise;
    expect(apiKeyReq.postDataJSON()).not.toHaveProperty("profileIsolation");
    await expect(dialog).toBeHidden();

    const rowApi = accountsSection.locator("li", { hasText: "Claude E2E API" });
    await expect(rowApi).toBeVisible();
    await expect(rowApi).not.toContainText("격리 프로필");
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

    const accountFailoverSection = page.getByTestId("account-failover-section");
    await expect(accountFailoverSection).toBeVisible();
    const claudeToggle = page.getByTestId("account-failover-toggle-claude");
    const codexToggle = page.getByTestId("account-failover-toggle-codex");
    const agyToggle = page.getByTestId("account-failover-toggle-agy");
    await expect(claudeToggle).toHaveAttribute("aria-checked", "false");
    await expect(codexToggle).toHaveAttribute("aria-checked", "false");
    await expect(agyToggle).toHaveAttribute("aria-checked", "false");

    await claudeToggle.click();
    await expect(claudeToggle).toHaveAttribute("aria-checked", "true");
    await page.getByTestId(`account-failover-add-claude-${primaryId}`).click();
    await expect(page.getByTestId(`account-failover-backup-claude-${primaryId}`)).toBeVisible();

    await page.reload();
    await expect(page.getByTestId("provider-accounts-section")).toBeVisible();
    await expect(
      page
        .getByTestId("provider-accounts-section")
        .locator("li", { hasText: "Claude E2E Primary" }),
    ).toBeVisible();
    await expect(page.getByTestId("account-failover-toggle-claude")).toHaveAttribute(
      "aria-checked",
      "true",
    );
    await expect(page.getByTestId("account-failover-toggle-codex")).toHaveAttribute(
      "aria-checked",
      "false",
    );
    await expect(page.getByTestId(`account-failover-backup-claude-${primaryId}`)).toBeVisible();

    const settingsRes = await page.request.fetch(`${baseUrl}/api/settings`, {
      headers: authHeaders,
    });
    expect(settingsRes.status()).toBe(200);
    interface ProviderFailoverSettings {
      autoSwitchOnLimit: boolean;
      backupAccountIds: string[];
      autoDowngradeModelOnLimit: boolean;
      fallbackModels: string[];
    }
    const settingsJson = (await settingsRes.json()) as {
      providers: {
        accountFailover: {
          claude: ProviderFailoverSettings;
          codex: ProviderFailoverSettings;
          agy: ProviderFailoverSettings;
        };
      };
    };
    expect(settingsJson.providers.accountFailover.claude).toEqual({
      autoSwitchOnLimit: true,
      backupAccountIds: [primaryId],
      autoDowngradeModelOnLimit: false,
      fallbackModels: [],
    });
    expect(settingsJson.providers.accountFailover.codex).toEqual({
      autoSwitchOnLimit: false,
      backupAccountIds: [],
      autoDowngradeModelOnLimit: false,
      fallbackModels: [],
    });
    expect(settingsJson.providers.accountFailover.agy).toEqual({
      autoSwitchOnLimit: false,
      backupAccountIds: [],
      autoDowngradeModelOnLimit: false,
      fallbackModels: [],
    });

    await page
      .getByTestId(`account-failover-backup-claude-${primaryId}`)
      .getByRole("button", { name: /백업 제거/ })
      .click();
    await page.getByTestId("account-failover-toggle-claude").click();
    await expect(page.getByTestId("account-failover-toggle-claude")).toHaveAttribute(
      "aria-checked",
      "false",
    );

    for (const label of ["Claude E2E Primary", "AGY E2E Manual", "Claude E2E API"]) {
      const delBtn = accountsSection
        .locator("li", { hasText: label })
        .getByRole("button", { name: `계정 삭제: ${label}` });
      await delBtn.click();
      await expect(accountsSection.locator("li", { hasText: label })).toHaveCount(0);
    }
    createdIds.length = 0;

    expect(pageErrors).toEqual([]);
    expect(failedResponses).toEqual([]);
  } finally {
    await page.request
      .fetch(`${baseUrl}/api/settings`, {
        method: "PATCH",
        headers: authHeaders,
        data: {
          providers: {
            accountFailover: {
              claude: { autoSwitchOnLimit: false, backupAccountIds: [] },
              codex: { autoSwitchOnLimit: false, backupAccountIds: [] },
              agy: { autoSwitchOnLimit: false, backupAccountIds: [] },
            },
          },
        },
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
