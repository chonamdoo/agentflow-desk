import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const UNSEEN = "brand-new-cli";

const entry = (provider: string) => ({
  provider,
  scope: "user",
  name: "alpha",
  spec: { type: "stdio", command: "node", args: [`${provider}.js`] },
  file: "agent-config-mcp.json",
  projectId: null,
});

const rowOf = (page: Page, provider: string, name: string) =>
  page.locator(`[data-mcp="${name}"][data-mcp-provider="${provider}"]`);

test("an MCP server of any provider keeps its own provider id on a real server", async ({
  page,
}) => {
  const server = await startE2eServer();
  const store = join(server.home, "agent-config-mcp.json");
  const headers = { authorization: `Bearer ${server.token}` };
  const shot = async (name: string) => {
    if (!process.env.SHOTS) return;
    await page.evaluate(() => Promise.allSettled(document.getAnimations().map((a) => a.finished)));
    await page.screenshot({ path: join(process.env.SHOTS, `${name}.png`) });
  };
  const open = async () => {
    await page.goto(`${server.url}/agents?tab=mcp&project=global`);
    await page.getByTestId("agents-mcp-subtab-manual").click();
  };
  try {
    writeFileSync(
      store,
      JSON.stringify({ servers: {}, entries: [entry("claude"), entry(UNSEEN)] }),
    );
    const before = readFileSync(store, "utf8");
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const snapshot = await (
      await page.request.get(`${server.url}/api/snapshot`, { headers })
    ).json();
    const registry: { id: string }[] = snapshot.providers;
    expect(registry.length).toBeGreaterThan(0);

    await page.goto(server.launchUrl);
    await open();
    await expect(rowOf(page, "claude", "alpha")).toBeVisible();
    const unseen = rowOf(page, UNSEEN, "alpha");
    await expect(unseen).toBeVisible();

    await unseen.getByRole("button", { name: "Test alpha" }).click();
    await expect(unseen).toContainText("No MCP server named `alpha`");

    const refused = page.waitForRequest((r) => r.url().endsWith("/api/agent-config/mcp/diff"));
    await unseen.getByRole("button", { name: "Remove alpha" }).click();
    expect((await refused).postDataJSON()).toEqual({
      provider: UNSEEN,
      scope: "user",
      name: "alpha",
    });
    const review = page.getByTestId("patch-dialog");
    await expect(review).toContainText(`Unsupported MCP provider \`${UNSEEN}\``);
    await expect(review.getByRole("button", { name: "Remove server" })).toBeDisabled();
    await shot("1-refused");
    await review.getByRole("button", { name: "Keep editing" }).click();
    expect(readFileSync(store, "utf8")).toBe(before);

    for (const [index, { id }] of registry.entries()) {
      await page.getByRole("button", { name: "Add server" }).click();
      const dialog = page.getByTestId("mcp-server-dialog");
      const choices = dialog.getByTestId("mcp-provider-choice").getByRole("button");
      await expect(choices).toHaveCount(registry.length);
      await choices.nth(index).click();
      await dialog.getByLabel("Name").fill(`beta-${id}`);
      await dialog.getByLabel("Command").fill("node");
      if (id === registry.at(-1)?.id) await shot("2-add");
      await dialog.getByRole("button", { name: "Review & save" }).click();
      await page.getByRole("button", { name: "Save to file" }).click();
      await expect(rowOf(page, id, `beta-${id}`)).toBeVisible();
    }

    await page.reload();
    await page.getByTestId("agents-mcp-subtab-manual").click();
    for (const { id } of registry) {
      await expect(rowOf(page, id, `beta-${id}`)).toBeVisible();
    }
    await shot("3-list");

    const last = registry.at(-1);
    if (!last) throw new Error("the server lists no provider");
    await rowOf(page, last.id, `beta-${last.id}`)
      .getByRole("button", { name: `Remove beta-${last.id}` })
      .click();
    await page.getByRole("button", { name: "Remove server" }).click();
    await expect(rowOf(page, last.id, `beta-${last.id}`)).toHaveCount(0);

    const saved: { provider: string; name: string; spec: { args?: string[] } }[] = JSON.parse(
      readFileSync(store, "utf8"),
    ).entries;
    const alpha = saved.filter((s) => s.name === "alpha");
    expect(alpha.map((s) => [s.provider, s.spec.args])).toEqual([
      ["claude", ["claude.js"]],
      [UNSEEN, [`${UNSEEN}.js`]],
    ]);
    expect(saved.some((s) => s.name === `beta-${last.id}`)).toBe(false);
  } finally {
    await server.stop();
  }
});
