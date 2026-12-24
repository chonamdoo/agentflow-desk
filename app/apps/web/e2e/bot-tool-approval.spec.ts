import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const udid = "8010C576-41B5-4C64-BA6C-8D3CE304109B";

test("approving a bot tool on the web lets the bot run it exactly once", async ({ page }) => {
  let bootLog = "";
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      bootLog = join(base, "xcrun.log");
      writeFileSync(
        join(base, "af-bin", "xcrun"),
        `#!/bin/sh\nprintf '%s\\n' "$*" >> '${bootLog}'\n`,
        { mode: 0o755 },
      );
      return { ...env, PATH: `${join(base, "af-bin")}:${env.PATH ?? ""}` };
    },
  });
  try {
    const api = async (path: string, data: object) => {
      const response = await page.request.fetch(`${server.url}${path}`, {
        method: "POST",
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      const text = await response.text();
      expect(response.ok(), `${path}: ${text}`).toBe(true);
      return text ? JSON.parse(text) : null;
    };
    const boots = () =>
      existsSync(bootLog)
        ? readFileSync(bootLog, "utf8")
            .split("\n")
            .filter((line) => line === `simctl boot ${udid}`).length
        : 0;

    await page.goto(server.launchUrl);
    await api("/api/setup/complete", {});
    const { bot } = await api("/api/bots", {
      displayName: "Device bot",
      slug: "device-bot",
      role: "engineer",
      agentHarness: "claude",
      model: "offline-model",
    });
    const boot = async (approvalId?: string) => {
      const reply = await api("/mcp", {
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: {
          name: "qa_mobile_boot",
          arguments: {
            platform: "ios",
            id: udid,
            botId: bot.botId,
            ...(approvalId ? { approvalId } : {}),
          },
        },
      });
      return reply.result.structuredContent as { status: string; approvalId?: string };
    };

    const asked = await boot();
    expect(asked.status).toBe("approval_required");
    const approvalId = asked.approvalId as string;
    expect((await boot(approvalId)).status).toBe("denied");

    await page.goto(`${server.url}/bots/${bot.botId}`);
    const card = page.getByTestId(`bot-card-apr:${approvalId}`);
    const executed = page.waitForResponse(
      (res) =>
        res.url().endsWith(`/approvals/${approvalId}/execute`) && res.request().method() === "POST",
    );
    await card.getByRole("button", { name: "Approve" }).click();
    expect((await executed).status()).toBe(200);
    await expect(card).toHaveCount(0);
    await expect(page.getByTestId("bots-dispatch-error")).toHaveCount(0);
    expect(boots()).toBe(0);

    expect((await boot(approvalId)).status).toBe("executed");
    expect((await boot(approvalId)).status).toBe("denied");
    expect(boots()).toBe(1);
    await page.reload();
    await expect(page.getByTestId("bot-run-prompt-input")).toBeVisible();
    await expect(card).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
