import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

test("a finished bot answer refreshes the context once without a reload", async ({ page }) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    env: (base, env) => {
      const script = join(base, "answer.mjs");
      writeFileSync(
        script,
        `import { readFileSync } from "node:fs";
const input = process.argv.slice(2).join(" ") + readFileSync(0, "utf8");
await new Promise((resolve) => setTimeout(resolve, 1500));
const second = input.includes("SECOND-ASK");
process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "s", result: second ? "ANSWER-TWO" : "ANSWER-ONE", usage: { input_tokens: second ? 5600 : 1234, output_tokens: 56 } }) + "\\n");
`,
      );
      const bin = join(base, "af-bin", "context-provider");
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
    };
    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    await call("POST", "/bots", {
      botId: "context",
      slug: "context",
      displayName: "context",
      role: "assistant",
      agentHarness: "claude",
      model: discoveredModel,
    });
    await page.goto(`${server.url}/bots/context`);
    const form = page.getByTestId("bot-run-form");
    await expect(form.getByLabel("컨텍스트 —", { exact: true })).toBeVisible();

    let requests = 0;
    page.on("request", (request) => {
      if (decodeURIComponent(request.url()).endsWith("/api/usage/sessions/bot:context")) {
        requests += 1;
      }
    });
    const ask = async (prompt: string, answer: string, context: RegExp) => {
      requests = 0;
      await page.getByTestId("bot-run-prompt-input").fill(prompt);
      await page.getByTestId("bot-run-submit-btn").click();
      await expect(page.getByTestId("bot-runs-list")).toContainText(answer, { timeout: 20_000 });
      await expect(form.getByLabel(context)).toBeVisible({ timeout: 5_000 });
      await page.waitForTimeout(4_000);
      expect(requests).toBe(1);
    };
    await ask("FIRST-ASK", "ANSWER-ONE", /^컨텍스트 1\.2K \//);
    await ask("SECOND-ASK", "ANSWER-TWO", /^컨텍스트 5\.6K \//);
  } finally {
    await server.stop();
  }
});
