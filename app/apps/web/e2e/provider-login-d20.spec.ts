import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("D20 settings provider accounts renders rows, manual default switch, legacy login dialog across light/dark 320px/1440px", async ({
  page,
}) => {
  const server = await startE2eServer({
    env: (_base, env) => ({ ...env, AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE: "1" }),
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const req = async (method: string, path: string, data?: object) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
      return res.json();
    };
    await req("POST", "/setup/complete", {});
    await req("PATCH", "/settings", { appearance: { language: "ko", theme: "light" } });
    const projRes = (await req("POST", "/projects", {
      name: "D20 Demo",
      path: server.repo,
    })) as { project?: { id: string }; id?: string };
    const projectId = projRes.project?.id ?? projRes.id;
    expect(projectId).toBeTruthy();

    const firstKey = (await req("POST", "/provider-accounts", {
      providerKind: "claude",
      label: "키계정1",
      displayAlias: "키계정1",
      authMode: "api_key",
      apiKey: "sk-ant-demo-0001",
    })) as { account: { id: string } };
    const cliAcc = (await req("POST", "/provider-accounts", {
      providerKind: "claude",
      label: "구독1",
      displayAlias: "구독1",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
    })) as { account: { id: string } };

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}/settings/providers`);

    const section = page.getByTestId("provider-accounts-section");
    await expect(section).toBeVisible();
    await expect(page.getByTestId(`provider-account-row-${firstKey.account.id}`)).toBeVisible();
    await expect(page.getByTestId(`provider-account-row-${cliAcc.account.id}`)).toBeVisible();

    const setDefaultBtn = page.getByTestId(
      `provider-account-set-default-btn-${firstKey.account.id}`,
    );
    await expect(setDefaultBtn).toBeVisible();
    await expect(setDefaultBtn).toContainText("D20 Demo");

    const evidenceDir = process.env.AF_EVIDENCE_DIR;
    if (evidenceDir) {
      mkdirSync(evidenceDir, { recursive: true });
      await page
        .getByTestId(`provider-account-row-${firstKey.account.id}`)
        .scrollIntoViewIfNeeded();
      await page.screenshot({ path: join(evidenceDir, "providers-rows-light-1440.png") });
    }

    await setDefaultBtn.click();
    await expect(setDefaultBtn).toHaveCount(0);
    const updatedSnap = (await req("GET", "/snapshot")) as {
      projects: Array<{ id: string; defaultAccounts?: Record<string, string | null> }>;
    };
    const updatedProj = updatedSnap.projects.find((p) => p.id === projectId);
    expect(updatedProj?.defaultAccounts?.claude).toBe(firstKey.account.id);

    await page.getByTestId(`provider-account-login-btn-${cliAcc.account.id}`).click();
    const loginDialog = page.getByTestId("login-command-dialog");
    await expect(loginDialog).toBeVisible();
    const copyFallbackBtn = page.getByTestId("login-session-copy-fallback-btn");
    const loginSessionStatus = page.getByTestId("login-session-status");
    await expect(loginSessionStatus).toBeVisible();
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "login-session-light-1440.png") });
    }
    await expect(copyFallbackBtn).toBeVisible();
    await copyFallbackBtn.click();
    await expect(page.getByTestId("login-command-text")).toContainText("CLAUDE_CONFIG_DIR=");
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "login-dialog-light-1440.png") });
    }

    await page.setViewportSize({ width: 320, height: 700 });
    const overflowLight320 = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(overflowLight320).toBe(0);
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "login-dialog-light-320.png") });
    }
    await loginDialog.getByRole("button", { name: "닫기" }).first().click();

    await req("PATCH", "/settings", { appearance: { language: "ko", theme: "dark" } });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.reload();
    await expect(page.getByTestId(`provider-account-row-${firstKey.account.id}`)).toBeVisible();
    await page.getByTestId(`provider-account-row-${firstKey.account.id}`).scrollIntoViewIfNeeded();
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "providers-rows-dark-1440.png") });
    }

    await page.getByTestId(`provider-account-login-btn-${cliAcc.account.id}`).click();
    await expect(page.getByTestId("login-session-status")).toBeVisible();
    await page.getByTestId("login-session-copy-fallback-btn").click();
    await expect(page.getByTestId("login-command-text")).toContainText("CLAUDE_CONFIG_DIR=");
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "login-dialog-dark-1440.png") });
    }

    await page.setViewportSize({ width: 320, height: 700 });
    const overflowDark320 = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(overflowDark320).toBe(0);
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "login-dialog-dark-320.png") });
    }
  } finally {
    await server.stop();
  }
});
