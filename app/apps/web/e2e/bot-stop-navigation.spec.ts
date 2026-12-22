import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

test("stop lock survives navigating A -> B -> held 200 -> A and never escalates to bot-wide stop", async ({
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
const ask = [...input.matchAll(/ASK-(STOP|NEXT)/g)].at(-1)?.[1];
const send = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
if (ask === "STOP") await new Promise((resolve) => setTimeout(resolve, 60000));
send({ type: "result", subtype: "success", session_id: "s", result: "ANSWER-" + ask, usage: { input_tokens: 120, output_tokens: 24 } });
`,
      );
      const bin = join(base, "af-bin", "stop-nav-provider");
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

    const mutations: string[] = [];
    const stopAPaths: string[] = [];
    const stopBPaths: string[] = [];
    const globalStopMutations: string[] = [];
    const onRequest = (req: { method(): string; url(): string }) => {
      const path = new URL(req.url()).pathname;
      const method = req.method();
      if (/^(GET|HEAD)$/.test(method) || !path.startsWith("/api/bots/")) return;
      mutations.push(`${method} ${path}`);
      if (/^\/api\/bots\/bot-a\/conversations\/[^/]+\/stop$/.test(path)) {
        stopAPaths.push(path);
      } else if (/^\/api\/bots\/bot-b\/conversations\/[^/]+\/stop$/.test(path)) {
        stopBPaths.push(path);
      } else if (method === "PATCH" || path.includes("estop")) {
        globalStopMutations.push(`${method} ${path}`);
      }
    };
    page.on("request", onRequest);

    const holdStopAck = Promise.withResolvers<void>();
    const stopARequestSeen = Promise.withResolvers<void>();
    let interceptedStopA = 0;
    await page.route("**/api/bots/bot-a/conversations/*/stop", async (route) => {
      interceptedStopA += 1;
      const url = new URL(route.request().url());
      const parts = url.pathname.split("/");
      const convId = decodeURIComponent(parts[5] ?? "");
      stopARequestSeen.resolve();
      await holdStopAck.promise;
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({ ok: true, botId: "bot-a", conversationId: convId }),
      });
    });

    try {
      await page.goto(`${server.url}/bots/bot-a`);
      const promptInput = page.getByTestId("bot-run-prompt-input");
      const submitBtn = page.getByTestId("bot-run-submit-btn");
      const stopBtn = page.getByTestId("bot-run-stop-btn");
      const progressCard = page.getByTestId("bot-chat-progress");

      const sendA = page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          new URL(res.url()).pathname === "/api/bots/bot-a/messages",
      );
      await promptInput.fill("ASK-STOP");
      await submitBtn.click();
      expect((await sendA).status()).toBe(201);

      await expect
        .poll(
          () => lastRow("bot-a").then((row) => (row?.role === "assistant" ? row.phase : null)),
          {
            timeout: 15_000,
          },
        )
        .toBe("pending");
      const pending = await lastRow("bot-a");
      const pendingId = pending.messageId;
      const convA = pending.conversationId;

      await expect(progressCard).toBeVisible({ timeout: 10_000 });
      await expect(stopBtn).toBeVisible();
      await expect(stopBtn).toBeEnabled();

      await promptInput.fill("후속 질문");
      await expect(submitBtn).toBeVisible();
      await expect(stopBtn).toHaveCount(0);
      await promptInput.fill("");
      await expect(stopBtn).toBeVisible();
      await expect(stopBtn).toBeEnabled();

      const ackDelivered = page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          /^\/api\/bots\/bot-a\/conversations\/[^/]+\/stop$/.test(new URL(res.url()).pathname),
      );
      await stopBtn.click();
      await stopARequestSeen.promise;
      await expect(stopBtn).toBeDisabled();
      expect(stopAPaths).toHaveLength(1);

      await page.locator('a[href="/bots/bot-b"]').click();
      await expect(page).toHaveURL(/\/bots\/bot-b$/);
      await expect(stopBtn).toHaveCount(0);

      holdStopAck.resolve();
      expect((await ackDelivered).status()).toBe(200);

      await page.locator('a[href="/bots/bot-a"]').click();
      await expect(page).toHaveURL(/\/bots\/bot-a$/);
      await expect(progressCard).toBeVisible({ timeout: 10_000 });
      await expect(stopBtn).toBeVisible();
      await expect(stopBtn).toBeDisabled();
      expect(await lastRow("bot-a")).toMatchObject({
        messageId: pendingId,
        phase: "pending",
      });
      expect(interceptedStopA).toBe(1);
      expect(stopAPaths).toHaveLength(1);
      expect(stopBPaths).toHaveLength(0);
      expect(globalStopMutations).toHaveLength(0);

      await call("POST", `/bots/bot-a/conversations/${encodeURIComponent(convA)}/stop`);
      await expect
        .poll(() => lastRow("bot-a").then((row) => row?.phase ?? null), { timeout: 15_000 })
        .toBe("failed");
      await expect(progressCard).toHaveCount(0, { timeout: 10_000 });
      await expect(stopBtn).toHaveCount(0);
      await expect(submitBtn).toBeVisible();
      expect((await call("GET", "/bots/bot-a")).bot?.state).toBe("active");

      const nextSend = page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          new URL(res.url()).pathname === "/api/bots/bot-a/messages",
      );
      await promptInput.fill("ASK-NEXT");
      await submitBtn.click();
      expect((await nextSend).status()).toBe(201);
      await expect
        .poll(
          () =>
            lastRow("bot-a").then((row) =>
              row?.messageId !== pendingId && row?.role === "assistant" ? row.phase : null,
            ),
          { timeout: 20_000 },
        )
        .toBe("done");
      expect((await lastRow("bot-a")).content ?? "").toContain("ANSWER-NEXT");
      expect((await call("GET", "/bots/bot-a")).bot?.state).toBe("active");
      expect(stopAPaths).toHaveLength(1);
      expect(stopBPaths).toHaveLength(0);
      expect(globalStopMutations).toHaveLength(0);
      expect(mutations).toEqual([
        "POST /api/bots/bot-a/messages",
        `POST /api/bots/bot-a/conversations/${encodeURIComponent(convA)}/stop`,
        "POST /api/bots/bot-a/messages",
      ]);
    } finally {
      holdStopAck.resolve();
      page.off("request", onRequest);
      await page.unroute("**/api/bots/bot-a/conversations/*/stop");
    }
  } finally {
    await server.stop();
  }
});

test("stop refusal/failure never escalates to bot-wide stop and allows retry", async ({ page }) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    env: (base, env) => {
      const script = join(base, "answer.mjs");
      writeFileSync(
        script,
        `import { readFileSync } from "node:fs";
const input = process.argv.slice(2).join(" ") + readFileSync(0, "utf8");
const ask = [...input.matchAll(/ASK-(STOP|NEXT)/g)].at(-1)?.[1];
const send = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
if (ask === "STOP") await new Promise((resolve) => setTimeout(resolve, 60000));
send({ type: "result", subtype: "success", session_id: "s", result: "ANSWER-" + ask, usage: { input_tokens: 120, output_tokens: 24 } });
`,
      );
      const bin = join(base, "af-bin", "stop-fail-provider");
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
    const lastRow = async () => (await call("GET", "/bots/bot-a/messages")).messages.at(-1);

    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    await call("POST", "/bots", {
      botId: "bot-a",
      slug: "bot-a",
      displayName: "bot-a",
      role: "assistant",
      agentHarness: "claude",
      model: discoveredModel,
    });

    const globalStopMutations: string[] = [];
    const onRequest = (req: { method(): string; url(): string }) => {
      const path = new URL(req.url()).pathname;
      const method = req.method();
      if (path.startsWith("/api/bots/") && (method === "PATCH" || path.includes("estop"))) {
        globalStopMutations.push(`${method} ${path}`);
      }
    };
    page.on("request", onRequest);

    let stopAttempts = 0;
    await page.route("**/api/bots/bot-a/conversations/*/stop", async (route) => {
      stopAttempts += 1;
      if (stopAttempts === 1) {
        await route.fulfill({
          status: 500,
          contentType: "application/json",
          body: JSON.stringify({ error: "stop_failed", message: "failed" }),
        });
        return;
      }
      await route.continue();
    });

    try {
      await page.goto(`${server.url}/bots/bot-a`);
      const promptInput = page.getByTestId("bot-run-prompt-input");
      const submitBtn = page.getByTestId("bot-run-submit-btn");
      const stopBtn = page.getByTestId("bot-run-stop-btn");
      const progressCard = page.getByTestId("bot-chat-progress");

      await promptInput.fill("ASK-STOP");
      await submitBtn.click();
      await expect
        .poll(() => lastRow().then((row) => (row?.role === "assistant" ? row.phase : null)), {
          timeout: 15_000,
        })
        .toBe("pending");
      await expect(progressCard).toBeVisible({ timeout: 10_000 });
      await expect(stopBtn).toBeEnabled();

      await stopBtn.click();
      await expect.poll(() => stopAttempts).toBe(1);
      await expect(stopBtn).toBeEnabled({ timeout: 10_000 });
      expect(globalStopMutations).toHaveLength(0);
      expect((await call("GET", "/bots/bot-a")).bot?.state).toBe("active");

      await stopBtn.click();
      await expect.poll(() => stopAttempts).toBe(2);
      await expect
        .poll(() => lastRow().then((row) => row?.phase ?? null), { timeout: 15_000 })
        .toBe("failed");
      await expect(progressCard).toHaveCount(0, { timeout: 10_000 });
      expect(globalStopMutations).toHaveLength(0);
      expect((await call("GET", "/bots/bot-a")).bot?.state).toBe("active");
    } finally {
      page.off("request", onRequest);
      await page.unroute("**/api/bots/bot-a/conversations/*/stop");
    }
  } finally {
    await server.stop();
  }
});
