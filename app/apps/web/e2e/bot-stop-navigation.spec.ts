import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startProxiedServer } from "./support/proxied-server";

const STOP_A = /^\/api\/bots\/bot-a\/conversations\/[^/]+\/stop$/;

const acceptedStop = (pathname: string) => ({
  status: 200,
  json: {
    ok: true,
    botId: "bot-a",
    conversationId: decodeURIComponent(pathname.split("/")[5] ?? ""),
  },
});

test("socket drop and reconnect with same scope keeps stop lock and sends 1 POST", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startProxiedServer({
    env: (base, env) => {
      const script = join(base, "answer.mjs");
      writeFileSync(
        script,
        `import { readFileSync } from "node:fs";
const input = process.argv.slice(2).join(" ") + readFileSync(0, "utf8");
const ask = [...input.matchAll(/ASK-(STOP)/g)].at(-1)?.[1];
const send = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
if (ask === "STOP") await new Promise((resolve) => setTimeout(resolve, 60000));
send({ type: "result", subtype: "success", session_id: "s", result: "ANSWER-STOP", usage: { input_tokens: 120, output_tokens: 24 } });
`,
      );
      const bin = join(base, "af-bin", "stop-ws-provider");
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

    let wsCount = 0;
    page.on("websocket", (socket) => {
      if (new URL(socket.url()).pathname === "/ws") wsCount += 1;
    });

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

    let stopPosts = 0;
    const restoreStops = server.onPageRequest(STOP_A, ({ pathname }) => {
      stopPosts += 1;
      return acceptedStop(pathname);
    });

    try {
      await page.goto(`${server.url}/bots/bot-a`);
      await expect.poll(() => wsCount, { timeout: 10_000 }).toBeGreaterThanOrEqual(1);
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
      const pending = await lastRow();
      const convA = pending.conversationId;

      await expect(progressCard).toBeVisible({ timeout: 10_000 });
      await expect(stopBtn).toBeEnabled();
      await stopBtn.click();
      await expect.poll(() => stopPosts).toBe(1);
      await expect(stopBtn).toBeDisabled();

      const beforeCloseCount = wsCount;
      const recheckAuth = page.waitForResponse(
        (res) => new URL(res.url()).pathname === "/api/auth/status",
      );
      const recheckMessages = page.waitForResponse(
        (res) => new URL(res.url()).pathname === "/api/bots/bot-a/messages",
      );
      expect(server.proxy.closeWebSockets()).toBeGreaterThan(0);
      await expect.poll(() => wsCount, { timeout: 15_000 }).toBeGreaterThan(beforeCloseCount);
      await Promise.all([recheckAuth, recheckMessages]);

      await expect(progressCard).toBeVisible({ timeout: 10_000 });
      await expect(stopBtn).toBeDisabled();
      expect(stopPosts).toBe(1);

      await call("POST", `/bots/bot-a/conversations/${encodeURIComponent(convA)}/stop`);
      await expect
        .poll(() => lastRow().then((row) => row?.phase ?? null), { timeout: 15_000 })
        .toBe("failed");
      await expect(progressCard).toHaveCount(0, { timeout: 10_000 });
      expect(stopPosts).toBe(1);
    } finally {
      restoreStops();
    }
  } finally {
    await server.stop();
  }
});
