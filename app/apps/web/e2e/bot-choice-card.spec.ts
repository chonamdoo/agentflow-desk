import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startProxiedServer } from "./support/proxied-server";

test("a choice card in a bot chat sends the confirmed option once and reaches the bot after approval", async ({
  page,
}) => {
  test.setTimeout(90_000);
  let inputs = "";
  const server = await startProxiedServer({
    env: (base, env) => {
      inputs = join(base, "inputs");
      writeFileSync(inputs, "");
      const script = join(base, "provider.mjs");
      writeFileSync(
        script,
        `import { appendFileSync, readFileSync } from "node:fs";
appendFileSync(${JSON.stringify(inputs)}, JSON.stringify(process.argv.slice(2).join(" ") + readFileSync(0, "utf8")) + "\\n");
process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "s", result: "REPLY", usage: { input_tokens: 10, output_tokens: 2 } }) + "\\n");
`,
      );
      const bin = join(base, "af-bin", "choice-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  try {
    const api = async (method: string, path: string, data?: object) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      const text = await response.text();
      expect(response.ok(), `${method} ${path}: ${text}`).toBe(true);
      return text ? JSON.parse(text) : null;
    };
    const runs = () => readFileSync(inputs, "utf8").split("\n").filter(Boolean);
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    await api("POST", "/bots", {
      botId: "chooser",
      slug: "chooser",
      displayName: "chooser",
      role: "assistant",
      agentHarness: "claude",
      model: discoveredModel,
    });
    const content = {
      kind: "choice_list",
      title: "Pick",
      options: [
        { id: "opt-x", title: "OptX" },
        { id: "opt-y", title: "OptY" },
      ],
    };
    await api("POST", "/bots/chooser/genui", { blockId: "pick", ...content, content });
    const bodies: unknown[] = [];
    page.on("request", (request) => {
      if (request.url().endsWith("/genui/pick/submit")) bodies.push(request.postDataJSON());
    });
    await page.goto(`${server.url}/bots/chooser`);
    const card = page.getByTestId("bot-genui-mount");
    const confirm = card.locator('[data-slot="genui-choice-confirm"]');
    await expect(confirm).toBeDisabled();
    await card.getByRole("button", { name: "OptX" }).click();
    await card.getByRole("button", { name: "OptY" }).click();
    await expect(card.getByRole("button", { name: "OptY" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(bodies).toEqual([]);

    await api("PATCH", "/bots/chooser", { state: "paused" });
    await confirm.click();
    await expect(page.getByText("Bot chooser is not active (state=paused)")).toBeVisible();
    await expect(confirm).toBeEnabled();
    expect((await api("GET", "/bots/chooser/genui/pick")).status).toBe("open");
    await api("PATCH", "/bots/chooser", { state: "active" });
    bodies.length = 0;

    server.onPageRequest(/\/genui\/pick\/submit$/, async () => {
      await new Promise((resolve) => setTimeout(resolve, 1_000));
      return undefined;
    });
    await confirm.evaluate((button: HTMLButtonElement) => {
      button.click();
      button.click();
    });
    await expect(confirm).toHaveCount(0);
    await page.waitForTimeout(1_000);
    expect(bodies).toEqual([{ values: { choice: "opt-y" } }]);
    expect((await api("GET", "/bots/chooser/genui/pick")).status).toBe("submitted");
    expect(runs()).toHaveLength(0);

    await page
      .getByTestId("bot-inline-approvals")
      .getByRole("button", { name: "Approve", exact: true })
      .click();
    await expect.poll(() => runs().length, { timeout: 15_000 }).toBe(1);
    expect(runs()[0]).toContain("- choice: opt-y");
    expect(runs()[0]).not.toContain("opt-x");
    await expect(page.getByTestId("bot-runs-list")).toContainText("REPLY", { timeout: 15_000 });

    await page.reload();
    await expect(page.getByTestId("bot-runs-list")).toContainText("REPLY");
    await expect(confirm).toHaveCount(0);
    expect(runs()).toHaveLength(1);
  } finally {
    await server.stop();
  }
});
