import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const spec = (name: string) => ({ type: "stdio", command: "node", args: [`${name}.js`] });
const row = (page: Page, name: string, provider?: string) =>
  page.locator(
    `[data-mcp="${name}"][data-mcp-scope="user"]${provider ? `[data-mcp-provider="${provider}"]` : ""}`,
  );

test("changing or removing one shared MCP server keeps every other one (#2842)", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const store = join(server.home, "agent-config-mcp.json");
    const shared = { alpha: spec("alpha"), beta: spec("beta"), gamma: spec("gamma") };
    writeFileSync(store, JSON.stringify({ servers: shared }));
    const stored = () => JSON.parse(readFileSync(store, "utf8"));

    await page.goto(server.launchUrl);
    const setup = await page.request.post(`${server.url}/api/setup/complete`, { data: {} });
    expect(setup.ok()).toBe(true);
    await page.goto(`${server.url}/agents?tab=mcp&project=global`);
    await page.getByTestId("agents-mcp-subtab-manual").click();
    for (const name of ["alpha", "beta", "gamma"]) {
      await expect(row(page, name)).toHaveCount(1);
    }
    await expect(page.getByTestId("mcp-saved-only")).toContainText("참고용");

    await row(page, "alpha").getByRole("button", { name: "Edit alpha" }).click();
    const dialog = page.getByTestId("mcp-server-dialog");
    await expect(dialog.getByTestId("mcp-provider-only")).toBeVisible();
    await dialog.getByLabel("Arguments (one per line)").fill("alpha-new.js");
    await dialog.getByRole("button", { name: "Review & save" }).click();
    await expect(page.getByTestId("patch-view")).toContainText("alpha-new.js");
    await page.getByRole("button", { name: "Save to file" }).click();

    await expect(row(page, "alpha", "claude")).toContainText("node alpha-new.js");
    for (const provider of ["codex", "agy"]) {
      await expect(row(page, "alpha", provider)).toContainText("node alpha.js");
    }
    await expect(row(page, "beta")).toHaveCount(1);
    await expect(row(page, "gamma")).toHaveCount(1);
    expect(stored().servers).toEqual({ beta: spec("beta"), gamma: spec("gamma") });

    await row(page, "beta").getByRole("button", { name: "Remove beta" }).click();
    await expect(page.getByTestId("patch-view")).toContainText("beta.js");
    await page.getByRole("button", { name: "Remove server" }).click();

    await expect(row(page, "beta", "claude")).toHaveCount(0);
    for (const provider of ["codex", "agy"]) {
      await expect(row(page, "beta", provider)).toContainText("node beta.js");
    }
    await expect(row(page, "alpha")).toHaveCount(3);
    await expect(row(page, "gamma")).toHaveCount(1);
    expect(stored().servers).toEqual({ gamma: spec("gamma") });
  } finally {
    await server.stop();
  }
});
