import { readFileSync, writeFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import { COMPOSER_EDITOR_SELECTOR, expectComposerValue } from "./support/composer";
import { providerBin } from "./support/account-probe";
import { startProxiedServer } from "./support/proxied-server";

const policies = ["claude", "codex", "agy"].flatMap((provider) =>
  [false, true].map((autoSwitchOnLimit) => ({ provider, autoSwitchOnLimit })),
);

for (const { provider, autoSwitchOnLimit } of policies) {
  test(`${provider} explicit profile change is persisted before sending, automatic failover stays off despite legacy autoSwitchOnLimit=${autoSwitchOnLimit}`, async ({
    page,
  }, testInfo) => {
    const log = testInfo.outputPath("profiles.txt");
    writeFileSync(log, "");
    const calls = () => readFileSync(log, "utf8").trim().split("\n");
    const server = await startProxiedServer({
      env: (base, env) => ({
        ...env,
        AFDESK_TEST_PROVIDER_BIN: providerBin(base, provider, log),
      }),
    });
    try {
      const api = async (method: string, path: string, data?: unknown) => {
        const response = await page.request.fetch(`${server.url}/api${path}`, {
          method,
          headers: { authorization: `Bearer ${server.token}` },
          data,
        });
        expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
        return response.json();
      };
      await page.goto(server.launchUrl);
      await api("POST", "/setup/complete", {});
      const { project } = await api("POST", "/projects", {
        source: { type: "local", path: server.repo },
      });
      const first = `qa-${provider}-1`,
        second = `qa-${provider}-2`,
        third = `qa-${provider}-3`;
      for (const id of [first, second, third]) {
        await api("POST", "/provider-accounts", {
          id,
          label: id,
          providerKind: provider,
          authMode: "subscription_cli",
          profileIsolation: "isolated_dir",
          profileDir: `profiles/${id}`,
          enabled: true,
        });
      }
      const policy = { autoSwitchOnLimit, backupAccountIds: [second, third] };
      await api("PATCH", "/settings", { providers: { accountFailover: { [provider]: policy } } });
      const before = (await api("GET", "/settings")).providers.accountFailover;
      expect(before[provider]).toMatchObject({ autoSwitchOnLimit: false, backupAccountIds: [] });
      const other = await api("POST", "/sessions", {
        projectId: project.id,
        provider,
        accountId: second,
        role: "agent",
        purpose: "Control session",
      });
      const { sessionId } = await api("POST", "/sessions", {
        projectId: project.id,
        provider,
        accountId: first,
        role: "agent",
        purpose: "Explicit profile",
      });
      const path = `/sessions/${sessionId}`;
      const detail = () => api("GET", path);
      await api("POST", `${path}/messages`, { text: "limit check" });
      await expect.poll(async () => (await detail()).turns.at(-1)?.status).toBe("failed");
      expect((await detail()).session.accountId).toBe(first);
      expect(calls()).toEqual([first]);
      for (const legacy of [{ autoSwitchOnLimit: true }, { backupAccountIds: [third] }]) {
        const response = await page.request.post(`${server.url}/api${path}/switch-account`, {
          headers: { authorization: `Bearer ${server.token}` },
          data: { accountId: second, ...legacy },
        });
        expect(response.status()).toBe(409);
        expect((await response.json()).error.code).toBe("account_auto_switch_forbidden");
        expect((await detail()).session.accountId).toBe(first);
        expect(calls()).toEqual([first]);
      }
      const manual = await api("POST", `${path}/switch-account`, {
        accountId: second,
        autoSwitchOnLimit: false,
      });
      expect(manual).toMatchObject({ accountId: second, autoSwitchOnLimit: false, turn: null });
      expect(calls()).toEqual([first]);
      const { code } = await api("POST", "/network/mobile-pair", {
        scope: "mobile:readonly",
        allowLoopback: true,
      });
      const { sessionToken, scope, boundHost } = await api("POST", "/auth/pair/exchange", {
        code,
        deviceName: "Read only",
        scope: "mobile:readonly",
      });
      expect(scope).toBe("mobile:readonly");
      expect(typeof sessionToken).toBe("string");
      expect(boundHost).toBe(`127.0.0.1:${new URL(server.directUrl).port}`);
      const restricted = () =>
        fetch(`http://${boundHost}/api${path}/switch-account`, {
          method: "POST",
          headers: { authorization: `Bearer ${sessionToken}`, "content-type": "application/json" },
          body: JSON.stringify({ accountId: third }),
        });
      expect((await restricted()).status).toBe(403);
      expect((await detail()).session.accountId).toBe(second);
      await api("DELETE", "/network/devices");
      expect((await restricted()).status).toBe(401);
      expect((await detail()).session.accountId).toBe(second);
      await page.goto(`${server.url}${path}`);
      const trigger = page.getByRole("button", { name: /^(제공자와 모델|Provider and model):/ });
      const select = page.getByLabel("프로바이더 계정 선택");
      await trigger.click();
      await expect(select).toHaveValue(second);
      const switchPath = `/api${path}/switch-account`;
      const url = `${server.url}${switchPath}`;
      server.onPageRequest(
        switchPath,
        async () => {
          await api("PATCH", `/provider-accounts/${first}`, { enabled: false });
          return undefined;
        },
        { times: 1 },
      );
      const denied = page.waitForResponse(url);
      await select.selectOption(first);
      const rejection = await denied;
      expect(rejection.request().postDataJSON()).toEqual({ accountId: first });
      expect(rejection.status()).toBe(400);
      expect((await rejection.json()).error.code).toBe("invalid_account_id");
      await expect(select).toBeEnabled();
      await expect(select).toHaveValue(second);
      expect((await detail()).session.accountId).toBe(second);
      await page.context().setOffline(true);
      try {
        const disconnected = page.waitForEvent("requestfailed", (req) => req.url() === url);
        await select.selectOption(third);
        await disconnected;
        await expect(select).toBeDisabled();
        await expect(select).toHaveValue(second);
        await page.keyboard.press("Escape");
      } finally {
        await page.context().setOffline(false);
      }
      const confirm = page.getByRole("button", { name: "계정 다시 확인" });
      await confirm.click();
      await expect(confirm).toHaveCount(0);
      await trigger.click();
      await expect(select).toBeEnabled();
      await expect(select).toHaveValue(second);
      const input = page.locator(`${COMPOSER_EDITOR_SELECTOR}:visible`).last();
      const send = page.getByRole("button", { name: /^(전송|Send)$/ });
      let sent = 0;
      page.on("request", (req) => {
        if (req.method() === "POST" && req.url() === `${server.url}/api${path}/messages`) sent++;
      });
      const cdp = await page.context().newCDPSession(page);
      await cdp.send("Network.enable");
      await cdp.send("Network.setBlockedURLs", { urls: [`${server.url}/api/sessions?ids=*`] });
      try {
        const committed = page.waitForResponse(url);
        await select.selectOption(third);
        expect((await committed).status()).toBe(200);
        await expect(select).toHaveValue(third);
        await expect(select).toBeDisabled();
        await page.keyboard.press("Escape");
        await input.fill("verify first");
        await input.press("Enter");
        await expectComposerValue(input, "verify first");
        await confirm.click();
        await expect(confirm).toBeEnabled();
        await expect(send).toBeDisabled();
        expect(sent).toBe(0);
      } finally {
        await cdp.send("Network.setBlockedURLs", { urls: [] });
      }
      await api("POST", `${path}/switch-account`, { accountId: second });
      await confirm.click();
      await expect(confirm).toHaveCount(0);
      await trigger.click();
      await expect(select).toHaveValue(second);
      const switchApplied = Promise.withResolvers<number>();
      const releaseSwitch = Promise.withResolvers<void>();
      server.onPageRequest(
        switchPath,
        async (ctx) => {
          switchApplied.resolve((await ctx.forward()).status);
          await releaseSwitch.promise;
          return undefined;
        },
        { times: 1 },
      );
      try {
        await select.selectOption(third);
        expect(await switchApplied.promise).toBe(200);
        await expect.poll(async () => (await detail()).session.accountId).toBe(third);
        await expect(select).toBeDisabled();
        await page.keyboard.press("Escape");
        await input.fill("keep draft");
        await input.press("Enter");
        await expectComposerValue(input, "keep draft");
        await expect(send).toBeDisabled();
        await api("POST", `${path}/switch-account`, { accountId: second });
      } finally {
        releaseSwitch.resolve();
      }
      await expect(send).toBeEnabled();
      expect(sent).toBe(0);
      await trigger.click();
      await expect(select).toHaveValue(second);
      const switched = page.waitForResponse(url);
      await select.selectOption(third);
      expect((await switched).request().postDataJSON()).toEqual({ accountId: third });
      await expect(select).toHaveValue(third);
      await expect.poll(async () => (await detail()).session.accountId).toBe(third);
      await page.reload();
      await trigger.click();
      await expect(select).toHaveValue(third);
      await page.screenshot({ path: testInfo.outputPath("confirmed.png"), animations: "disabled" });
      await page.keyboard.press("Escape");
      expect(calls()).toEqual([first]);
      const releaseSend = Promise.withResolvers<void>();
      server.onPageRequest(
        `/api${path}/messages`,
        async () => {
          await releaseSend.promise;
          return undefined;
        },
        { times: 1 },
      );
      try {
        await input.fill("follow up");
        await input.press("Enter");
        await expect.poll(() => sent).toBe(1);
        await trigger.click();
        await expect(select).toBeDisabled();
        await page.keyboard.press("Escape");
      } finally {
        releaseSend.resolve();
        await cdp.detach();
      }
      await expect(page.getByText(`confirmed-${third}`, { exact: true }).first()).toBeVisible();
      expect((await detail()).session.accountId).toBe(third);
      expect(calls()).toEqual([first, third]);
      expect((await api("GET", `/sessions/${other.sessionId}`)).session.accountId).toBe(second);
      expect((await api("GET", "/settings")).providers.accountFailover).toEqual(before);
    } finally {
      await server.stop();
    }
  });
}
