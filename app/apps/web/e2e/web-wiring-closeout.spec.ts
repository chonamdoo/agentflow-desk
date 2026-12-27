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

    const templates = await api("GET", "/bots/templates");
    expect(templates.status).toBe(200);
    expect(templates.json?.rolePacks?.length).toBeGreaterThan(0);

    const rolePacks = await api("GET", "/bots/role-packs");
    expect(rolePacks.status).toBe(200);
    expect(rolePacks.json?.rolePacks?.length).toBeGreaterThan(0);

    const createdBot = await api("POST", "/bots", {
      displayName: "Closeout Verify Bot",
      role: "qa verification",
      autonomyLevel: 0,
    });
    expect(createdBot.status).toBe(201);
    const botId = (createdBot.json?.bot?.botId ?? createdBot.json?.botId) as string;
    expect(botId).toBeTruthy();

    const mismatch = await api("POST", `/bots/${botId}/skills/install-release`, {
      id: "qa-summary",
      version: "1.0.0",
      expectedTreeSha256: "0".repeat(64),
    });
    expect(mismatch.status).toBe(409);

    const installed = await api("POST", `/bots/${botId}/skills/install-release`, {
      id: "qa-summary",
      version: "1.0.0",
      expectedTreeSha256: QA_SUMMARY_SHA,
    });
    expect(installed.status).toBe(201);
    expect(installed.json?.skillId).toBe("qa-summary");

    await page.goto(`${server.url}/bots`);
    const galleryBtn = page.getByTestId("open-templates-gallery-btn");
    await expect(galleryBtn).toBeVisible({ timeout: 15_000 });
    await galleryBtn.click();
    await expect(page.getByTestId("bot-templates-modal")).toBeVisible({ timeout: 15_000 });
    await page.getByTestId("bot-templates-modal").getByRole("button", { name: "닫기" }).click();
    await expect(page.getByTestId("bot-role-packs-section")).toBeVisible();
    await expect(page.getByTestId("bot-role-pack-qa_engineer")).toBeVisible();
  } finally {
    await server.stop();
  }
});
