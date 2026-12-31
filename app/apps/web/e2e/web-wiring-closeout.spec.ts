import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const QA_SUMMARY_SHA = "b02b2b1eecf20b04b84805a13babf4016cca35fd2f1ff21751061c04112dc520";

test("web wiring closeout persists settings, loads rolePacks, and installs verified skill releases", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await startE2eServer();
  try {
    const api = async (method: string, path: string, data?: object) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        ...(data !== undefined ? { data } : {}),
      });
      return { status: res.status(), ok: res.ok(), json: await res.json().catch(() => null) };
    };

    await page.goto(server.launchUrl);
    expect((await api("POST", "/setup/complete", {})).ok).toBe(true);
    expect((await api("PATCH", "/settings", { appearance: { language: "en" } })).ok).toBe(true);

    await page.goto(`${server.url}/settings/autonomy`);
    const unattended = page.getByTestId("unattended-cap-cards");
    await expect(unattended).toBeVisible({ timeout: 15_000 });
    await expect(unattended.getByRole("button", { name: /^Supervised/ })).toBeEnabled();
    await unattended.getByRole("button", { name: /^Supervised/ }).click();
    await expect
      .poll(async () => (await api("GET", "/snapshot")).json?.settings?.autonomy?.unattendedCap)
      .toBe("supervised");

    await page.goto(`${server.url}/settings/network`);
    const mcpSection = page.getByTestId("mcp-remote-registry-hosts-section");
    await expect(mcpSection).toBeVisible({ timeout: 15_000 });
    await expect(mcpSection).toContainText("No host restriction set.");
    await mcpSection.getByTestId("mcp-remote-registry-host-input").fill("*.bad.example.com");
    await mcpSection.getByTestId("mcp-remote-registry-host-add").click();
    await expect(mcpSection.getByTestId("mcp-remote-registry-host-error")).toBeVisible();

    await mcpSection.getByTestId("mcp-remote-registry-host-input").fill("registry.example.com");
    await mcpSection.getByTestId("mcp-remote-registry-host-add").click();
    await expect(
      mcpSection.getByTestId("mcp-remote-registry-host-registry.example.com"),
    ).toBeVisible();
    await expect
      .poll(async () => (await api("GET", "/snapshot")).json?.settings?.mcp?.remoteRegistryHosts)
      .toEqual(["registry.example.com"]);
    await mcpSection
      .getByTestId("mcp-remote-registry-host-registry.example.com")
      .getByRole("button")
      .click();
    await expect
      .poll(async () => (await api("GET", "/snapshot")).json?.settings?.mcp?.remoteRegistryHosts)
      .toEqual([]);

    await page.goto(`${server.url}/bots`);
    await expect(page.getByTestId("bot-role-packs-section")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("bot-role-pack-qa_engineer")).toBeVisible();

    const createdBot = await api("POST", "/bots", {
      displayName: "Closeout Verify Bot",
      role: "qa verification",
      autonomyLevel: 0,
    });
    expect(createdBot.status).toBe(201);
    const botId = (createdBot.json?.bot?.botId ?? createdBot.json?.botId) as string;
    expect(botId).toBeTruthy();

    await page.goto(`${server.url}/bots/${botId}`);
    await page.getByTestId("ambient-actions").click();
    await expect(page.getByTestId("toggle-inspector-btn")).toBeVisible({ timeout: 15_000 });
    await page.getByTestId("toggle-inspector-btn").click();
    const skillsDisclosure = page.getByTestId("inspector-disclosure-skills");
    await expect(skillsDisclosure).toBeVisible({ timeout: 15_000 });
    await skillsDisclosure.locator("summary").click();
    await expect(page.getByTestId("bot-skill-release-form")).toBeVisible();

    await page.getByTestId("bot-skill-release-id-input").fill("qa-summary");
    await page.getByTestId("bot-skill-release-version-input").fill("1.0.0");
    await page.getByTestId("bot-skill-release-sha-input").fill("0".repeat(64));
    await page.getByTestId("bot-skill-release-install-btn").click();
    const feedback = page.getByTestId("bot-skills-feedback");
    await expect(feedback).toBeVisible({ timeout: 15_000 });
    await expect(feedback).toHaveAttribute("role", "alert");
    await expect(feedback).toContainText("409");
    await expect(feedback).toContainText("tree_sha256_mismatch");

    await page.getByTestId("bot-skill-release-sha-input").fill(QA_SUMMARY_SHA);
    await page.getByTestId("bot-skill-release-install-btn").click();
    await expect(
      page.getByTestId("bot-pinned-skills-list").getByTestId("bot-pinned-skill-qa-summary"),
    ).toBeVisible({ timeout: 15_000 });
  } finally {
    await server.stop();
  }
});
