import { existsSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { providerBin } from "./support/account-probe";
import { COMPOSER_EDITOR_SELECTOR, expectComposerValue } from "./support/composer";
import { startE2eServer } from "./support/server";

const HELP = /계정을 골라 다시 보내 주세요|Pick an account and send again/;
const NONE_ON = /지금 켜진 계정이 없어요|no account is turned on/;
const PICK = /^(계정 고르기|Pick account)$/;
const SEND = /^(전송|Send)$/;

async function chat(page: Page, provider: string) {
  let dir = "";
  const server = await startE2eServer({
    env(base, env) {
      dir = base;
      const probe = providerBin(base, provider, join(base, "profiles.txt"));
      const gated = join(base, "gated-probe");
      writeFileSync(
        gated,
        `#!/bin/sh\nwhile [ -e '${join(base, "hold")}' ]; do sleep 0.1; done\nexec '${probe}' "$@"\n`,
        { mode: 0o755 },
      );
      return { ...env, AFDESK_TEST_PROVIDER_BIN: gated };
    },
  });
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
  const used = `qa-${provider}-2`;
  const other = `qa-${provider}-3`;
  for (const id of [used, other]) {
    await api("POST", "/provider-accounts", {
      id,
      label: id,
      providerKind: provider,
      authMode: "subscription_cli",
      ...(provider === "agy" && id === other
        ? { profileIsolation: "host_default" }
        : { profileIsolation: "isolated_dir", profileDir: `profiles/${id}` }),
      enabled: true,
    });
  }
  const { sessionId } = await api("POST", "/sessions", {
    projectId: project.id,
    provider,
    accountId: used,
    role: "agent",
    purpose: "Account turned off",
  });
  const path = `/sessions/${sessionId}`;
  const detail = () => api("GET", path);
  const hold = join(dir, "hold");
  return {
    server,
    api,
    path,
    detail,
    used,
    other,
    turnOff: (id: string) => api("PATCH", `/provider-accounts/${id}`, { enabled: false }),
    hold: () => writeFileSync(hold, ""),
    release: () => existsSync(hold) && rmSync(hold),
  };
}

for (const { provider, botBindingHarness } of [
  { provider: "claude", botBindingHarness: "claude-code" },
  { provider: "codex", botBindingHarness: "codex" },
  { provider: "agy", botBindingHarness: null },
]) {
  test(`${provider}: a waiting message whose account was turned off asks for another account`, async ({
    page,
  }) => {
    const run = await chat(page, provider);
    try {
      run.hold();
      await run.api("POST", `${run.path}/messages`, { text: "first" });
      await run.api("POST", `${run.path}/messages`, { text: "second", whenBusy: "queue" });
      await run.turnOff(run.used);
      run.release();
      await expect
        .poll(async () => (await run.detail()).turns.at(-1)?.error?.code)
        .toBe("account_unavailable");

      await page.goto(`${run.server.url}${run.path}`);
      await expect(page.getByRole("alert")).toContainText(HELP);
      await page.getByRole("button", { name: PICK }).click();
      await page.getByLabel("프로바이더 계정 선택").selectOption(run.other);
      await expect.poll(async () => (await run.detail()).session.accountId).toBe(run.other);
      await expect(page.getByRole("alert")).toHaveCount(0);
      await expect(page.getByRole("button", { name: PICK })).toHaveCount(0);
      await page.keyboard.press("Escape");

      if (botBindingHarness) {
        const { bot } = await run.api("POST", "/bots", {
          displayName: "Off Bot",
          slug: "offbot",
          role: "engineer",
          writeMode: "workspace_write",
        });
        await run.api("PUT", "/bots/provider-bindings/bot-off", {
          harness: botBindingHarness,
          model: "default",
          authMode: "host_cli_login",
          accountId: run.used,
        });
        await run.api("PUT", `/bots/${bot.botId}/binding`, {
          bindingId: "bot-off",
          expectedBindingGeneration: 1,
        });
        await run.api("POST", `${run.path}/messages`, { text: "@offbot 확인해 줘" });
        await expect.poll(async () => (await run.detail()).turns).toHaveLength(3);
        await expect
          .poll(async () => (await run.detail()).turns.at(-1)?.error?.code)
          .toBe("account_unavailable");
        await expect(
          page.getByText("Account is unavailable.", { exact: true }).first(),
        ).toBeVisible();
        await expect(page.getByRole("alert")).toHaveCount(0);
        await expect(page.getByRole("button", { name: PICK })).toHaveCount(0);
      }
    } finally {
      run.release();
      await run.server.stop();
    }
  });

  test(`${provider}: a refused send keeps the message until another account is picked`, async ({
    page,
  }, testInfo) => {
    const run = await chat(page, provider);
    try {
      await run.api("POST", `${run.path}/messages`, { text: "first" });
      await expect.poll(async () => (await run.detail()).turns.at(-1)?.status).toBe("completed");
      await run.turnOff(run.used);
      await page.goto(`${run.server.url}${run.path}`);
      const input = page.locator(`${COMPOSER_EDITOR_SELECTOR}:visible`).last();
      const send = page.getByRole("button", { name: SEND });
      const messages = `${run.server.url}/api${run.path}/messages`;

      await input.fill("keep draft");
      const refused = page.waitForResponse(messages);
      await send.click();
      const answer = await refused;
      expect(answer.status()).toBe(409);
      expect((await answer.json()).error.code).toBe("account_unavailable");
      await expect(page.getByRole("alert")).toContainText(HELP);
      await expectComposerValue(input, "keep draft");
      expect((await run.detail()).turns).toHaveLength(1);
      await page.screenshot({ path: testInfo.outputPath("pick.png"), animations: "disabled" });

      await page.getByRole("button", { name: PICK }).click();
      await page.getByLabel("프로바이더 계정 선택").selectOption(run.other);
      await expect.poll(async () => (await run.detail()).session.accountId).toBe(run.other);
      await expect(page.getByRole("alert")).toHaveCount(0);
      await page.keyboard.press("Escape");
      await send.click();
      await expect(
        page
          .getByText(`confirmed-${provider === "agy" ? "antigravity-cli" : run.other}`, {
            exact: true,
          })
          .first(),
      ).toBeVisible();

      await run.turnOff(run.other);
      await input.fill("keep again");
      await send.click();
      await expect(page.getByRole("alert")).toContainText(NONE_ON);
      await expectComposerValue(input, "keep again");
      for (const name of [
        /^(계정 추가|Add account)$/,
        /^(꺼 둔 계정 보기|See turned-off accounts)$/,
      ])
        await expect(page.getByRole("link", { name })).toHaveAttribute(
          "href",
          "/settings/providers",
        );
      await expect(page.getByRole("button", { name: PICK })).toHaveCount(0);
      await page.screenshot({ path: testInfo.outputPath("none-on.png"), animations: "disabled" });
    } finally {
      await run.server.stop();
    }
  });
}
