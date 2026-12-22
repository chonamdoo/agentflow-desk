import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

test("locks pending send across bot switch, keeps other bot usable, restores text+error on refusal, and clears on success", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    env: (base, env) => {
      const script = join(base, "answer.mjs");
      writeFileSync(
        script,
        `import { readFileSync } from "node:fs";
const input = process.argv.slice(2).join(" ") + readFileSync(0, "utf8");
const ask = [...input.matchAll(/MSG-([A-Z0-9-]+)/g)].at(-1)?.[1] ?? "OK";
process.stdout.write(JSON.stringify({
  type: "result",
  subtype: "success",
  session_id: "s",
  result: "REPLY-" + ask,
  usage: { input_tokens: 100, output_tokens: 20 },
}) + "\\n");
`,
      );
      const bin = join(base, "af-bin", "send-recovery-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  try {
    const call = async (method: string, path: string, data?: object) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
      return response.json();
    };
    const lastRow = async (botId: string) =>
      (await call("GET", `/bots/${botId}/messages`)).messages.at(-1);

    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    for (const botId of ["bot-a", "bot-b"]) {
      await call("POST", "/bots", {
        botId,
        slug: botId,
        displayName: botId,
        role: "assistant",
        agentHarness: "claude",
        model: discoveredModel,
      });
    }

    const holdRefusal = Promise.withResolvers<void>();
    const refusalSeen = Promise.withResolvers<void>();
    const holdSuccess = Promise.withResolvers<void>();
    const successSeen = Promise.withResolvers<void>();
    let botASendCount = 0;

    await page.route("**/api/bots/bot-a/messages", async (route) => {
      if (route.request().method() !== "POST") {
        await route.continue();
        return;
      }
      botASendCount += 1;
      if (botASendCount === 1) {
        refusalSeen.resolve();
        await holdRefusal.promise;
        await route.fulfill({
          status: 500,
          contentType: "application/json",
          body: JSON.stringify({ error: { code: "send_refused", message: "refused by host" } }),
        });
        return;
      }
      successSeen.resolve();
      await holdSuccess.promise;
      await route.continue();
    });

    try {
      await page.goto(`${server.url}/bots/bot-a`);
      const promptInput = page.getByTestId("bot-run-prompt-input");
      const submitBtn = page.getByTestId("bot-run-submit-btn");
      const errorBanner = page.getByTestId("bots-dispatch-error");

      await promptInput.fill("MSG-FAIL-DRAFT");
      await submitBtn.click();
      await refusalSeen.promise;
      await expect(promptInput).toBeDisabled();

      await page.locator('a[href="/bots/bot-b"]').click();
      await expect(page).toHaveURL(/\/bots\/bot-b$/);
      await expect(promptInput).toBeEnabled();
      await expect(errorBanner).toHaveCount(0);

      const sendB = page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          new URL(res.url()).pathname === "/api/bots/bot-b/messages",
      );
      await promptInput.fill("MSG-BOT-B-OK");
      await submitBtn.click();
      expect((await sendB).status()).toBe(201);
      await expect
        .poll(() => lastRow("bot-b").then((row) => row?.content ?? ""), { timeout: 15_000 })
        .toContain("REPLY-BOT-B-OK");

      await page.locator('a[href="/bots/bot-a"]').click();
      await expect(page).toHaveURL(/\/bots\/bot-a$/);
      await expect(promptInput).toBeDisabled();

      await page.locator('a[href="/bots/bot-b"]').click();
      await expect(page).toHaveURL(/\/bots\/bot-b$/);
      await expect(promptInput).toBeEnabled();

      const refusalResponse = page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          new URL(res.url()).pathname === "/api/bots/bot-a/messages" &&
          res.status() === 500,
      );
      holdRefusal.resolve();
      expect((await refusalResponse).status()).toBe(500);
      await expect(errorBanner).toHaveCount(0);

      await page.locator('a[href="/bots/bot-a"]').click();
      await expect(page).toHaveURL(/\/bots\/bot-a$/);
      await expect(promptInput).toBeEnabled();
      await expect(promptInput).toHaveValue("MSG-FAIL-DRAFT");
      await expect(errorBanner).toContainText("refused by host");

      const successResponse = page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          new URL(res.url()).pathname === "/api/bots/bot-a/messages",
      );
      await promptInput.fill("MSG-OK-DRAFT");
      await submitBtn.click();
      await successSeen.promise;
      await expect(promptInput).toBeDisabled();

      await page.locator('a[href="/bots/bot-b"]').click();
      await expect(page).toHaveURL(/\/bots\/bot-b$/);
      await expect(promptInput).toBeEnabled();

      holdSuccess.resolve();
      expect((await successResponse).status()).toBe(201);

      await page.locator('a[href="/bots/bot-a"]').click();
      await expect(page).toHaveURL(/\/bots\/bot-a$/);
      await expect(promptInput).toBeEnabled();
      await expect(promptInput).toHaveValue("");
      await expect(errorBanner).toHaveCount(0);
      await expect
        .poll(() => lastRow("bot-a").then((row) => row?.content ?? ""), { timeout: 15_000 })
        .toContain("REPLY-OK-DRAFT");
    } finally {
      holdRefusal.resolve();
      holdSuccess.resolve();
      await page.unroute("**/api/bots/bot-a/messages");
    }
  } finally {
    await server.stop();
  }
});

test("times out an unanswered send via browser clock, restores text+error, and deduplicates retry against the real server", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    env: (base, env) => {
      const script = join(base, "answer.mjs");
      writeFileSync(
        script,
        `import { readFileSync } from "node:fs";
const input = process.argv.slice(2).join(" ") + readFileSync(0, "utf8");
const ask = [...input.matchAll(/MSG-([A-Z0-9-]+)/g)].at(-1)?.[1] ?? "OK";
process.stdout.write(JSON.stringify({
  type: "result",
  subtype: "success",
  session_id: "s",
  result: "REPLY-" + ask,
  usage: { input_tokens: 100, output_tokens: 20 },
}) + "\\n");
`,
      );
      const bin = join(base, "af-bin", "send-timeout-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  try {
    const call = async (method: string, path: string, data?: object) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
      return response.json();
    };
    const userMessages = async (botId: string) =>
      (
        (await call("GET", `/bots/${botId}/messages`)).messages as {
          role: string;
          content: string;
        }[]
      ).filter((row) => row.role === "user");

    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    for (const botId of ["bot-a", "bot-b"]) {
      await call("POST", "/bots", {
        botId,
        slug: botId,
        displayName: botId,
        role: "assistant",
        agentHarness: "claude",
        model: discoveredModel,
      });
    }

    await page.clock.install();

    const firstAccepted = Promise.withResolvers<void>();
    const holdForever = Promise.withResolvers<void>();
    const clientMessageIds: string[] = [];
    let attempt = 0;

    await page.route("**/api/bots/bot-a/messages", async (route) => {
      if (route.request().method() !== "POST") {
        await route.continue();
        return;
      }
      const body = JSON.parse(route.request().postData() ?? "{}") as { clientMessageId?: string };
      if (body.clientMessageId) {
        clientMessageIds.push(body.clientMessageId);
      }
      attempt += 1;
      if (attempt === 1) {
        const res = await route.fetch();
        expect(res.status()).toBe(201);
        firstAccepted.resolve();
        await holdForever.promise;
        await route.abort().catch(() => undefined);
        return;
      }
      await route.continue();
    });

    try {
      await page.goto(`${server.url}/bots/bot-a`);
      const promptInput = page.getByTestId("bot-run-prompt-input");
      const submitBtn = page.getByTestId("bot-run-submit-btn");
      const errorBanner = page.getByTestId("bots-dispatch-error");

      await promptInput.fill("MSG-TIMEOUT-DRAFT");
      await submitBtn.click();
      await firstAccepted.promise;
      await expect(promptInput).toBeDisabled();

      await page.locator('a[href="/bots/bot-b"]').click();
      await expect(page).toHaveURL(/\/bots\/bot-b$/);
      await expect(promptInput).toBeEnabled();

      await page.clock.fastForward(31_000);
      await expect(errorBanner).toHaveCount(0);

      await page.locator('a[href="/bots/bot-a"]').click();
      await expect(page).toHaveURL(/\/bots\/bot-a$/);
      await expect(promptInput).toBeEnabled();
      await expect(promptInput).toHaveValue("MSG-TIMEOUT-DRAFT");
      await expect(errorBanner).toContainText("Send bot message timed out");

      const retryResponse = page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          new URL(res.url()).pathname === "/api/bots/bot-a/messages",
      );
      await submitBtn.click();
      const res = await retryResponse;
      expect(res.status()).toBe(200);
      const body = (await res.json()) as { duplicate?: boolean };
      expect(body.duplicate).toBe(true);
      expect(clientMessageIds).toHaveLength(2);
      expect(clientMessageIds[1]).toBe(clientMessageIds[0]);

      await expect(promptInput).toBeEnabled();
      await expect(promptInput).toHaveValue("");
      await expect(errorBanner).toHaveCount(0);

      const rows = await userMessages("bot-a");
      expect(rows.filter((row) => row.content === "MSG-TIMEOUT-DRAFT")).toHaveLength(1);
    } finally {
      holdForever.resolve();
      await page.unroute("**/api/bots/bot-a/messages");
    }
  } finally {
    await server.stop();
  }
});
