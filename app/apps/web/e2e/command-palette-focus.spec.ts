import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

async function fetchJson<T>(
  baseUrl: string,
  method: string,
  path: string,
  token: string,
  body?: unknown,
): Promise<{ status: number; json: T }> {
  const headers: Record<string, string> = { authorization: `Bearer ${token}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${baseUrl}/api${path}`, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const json = (await res.json().catch(() => null)) as T;
  return { status: res.status, json };
}

test("CommandPalette restores focus to composer and topbar trigger on Escape without blocking navigation", async ({
  browser,
}) => {
  test.setTimeout(90_000);
  const server: E2eServer = await startE2eServer({ legacyFixture: true });
  const ctx = await browser.newContext({
    viewport: { width: 1280, height: 800 },
    locale: "ko-KR",
  });
  const page = await ctx.newPage();
  const pageErrors: string[] = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));

  try {
    await fetchJson(server.url, "POST", "/setup/complete", server.token, {});
    await fetchJson(server.url, "PATCH", "/settings", server.token, {
      appearance: { language: "ko" },
    });
    const projRes = await fetchJson<{ project: { id: string } }>(
      server.url,
      "POST",
      "/projects",
      server.token,
      { source: { type: "local", path: server.repo } },
    );
    expect(projRes.status).toBeLessThan(300);

    const created = await fetchJson<{ sessionId: string }>(
      server.url,
      "POST",
      "/sessions",
      server.token,
      {
        projectId: projRes.json.project.id,
        provider: "claude",
        role: "agent",
        purpose: "CommandPalette focus return E2E",
        input: { text: "Initial session message for U02-2B" },
      },
    );
    expect(created.status).toBeLessThan(300);
    const sessionId = created.json.sessionId;

    await page.goto(`${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`, {
      waitUntil: "domcontentloaded",
    });
    await page.goto(`${server.url}/sessions/${sessionId}`, { waitUntil: "networkidle" });

    const composer = page.locator("textarea:visible").last();
    await expect(composer).toBeVisible();
    const draft = "U02-2B draft preserved across Escape";
    await composer.fill(draft);
    await composer.focus();
    await expect(composer).toBeFocused();
    const sessionUrl = page.url();

    const isMacPlatform = await page.evaluate(() => {
      const nav = navigator as Navigator & { userAgentData?: { platform?: string } };
      const p = nav.userAgentData?.platform || navigator.platform || navigator.userAgent || "";
      return /mac/i.test(p);
    });
    await page.keyboard.press(isMacPlatform ? "Meta+k" : "Control+k");

    const dialog = page.getByRole("dialog");
    await expect(dialog).toBeVisible();
    await expect(dialog.locator("input").first()).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(composer).toBeFocused();
    expect(page.url()).toBe(sessionUrl);
    await expect(composer).toHaveValue(draft);

    const trigger = page.getByTestId("ambient-palette-trigger");
    await expect(trigger).toBeVisible();
    await trigger.click();
    await expect(dialog).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(trigger).toBeFocused();
    expect(page.url()).toBe(sessionUrl);
    await expect(composer).toHaveValue(draft);

    await trigger.click();
    await expect(dialog).toBeVisible();
    const paletteInput = dialog.locator("input").first();
    await paletteInput.fill("search transcripts");
    const searchTranscriptsRow = dialog.locator("[cmdk-item]").first();
    await expect(searchTranscriptsRow).toBeVisible();
    await searchTranscriptsRow.click();
    await expect(dialog).toBeHidden();
    await page.waitForURL(/\/search/, { timeout: 15_000 });
    expect(pageErrors).toEqual([]);
  } finally {
    await ctx.close();
    await server.stop();
  }
});
