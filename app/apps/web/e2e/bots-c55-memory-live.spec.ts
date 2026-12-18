import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("C55 updates an open inspector after remote memory revocation, addition and expiry", async ({
  page,
  request,
}) => {
  const server = await startE2eServer({ useAfStub: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = `${server.url}/api`;
    expect((await request.post(`${api}/setup/complete`, { headers, data: {} })).ok()).toBe(true);
    const created = await request.post(`${api}/bots`, {
      headers,
      data: { slug: "c55-view", displayName: "C55", role: "editor" },
    });
    expect(created.status()).toBe(201);
    const { bot } = await created.json();
    const memory = `${api}/bots/${bot.botId}/memory`;
    const add = async (noteId: string, title: string, expiresAt?: number) => {
      const response = await request.post(memory, {
        headers,
        data: { noteId, title, body: "Synthetic note", expiresAt },
      });
      expect(response.status()).toBe(201);
    };
    await add("keep", "Keep this note");
    await add("forget", "Forget this note");

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots/${bot.botId}`);
    await page.getByTestId("toggle-inspector-btn").click();
    const panel = page.getByTestId("inspector-disclosure-memory");
    await panel.locator("summary").click();
    const kept = panel.getByText("Keep this note");
    const forgotten = panel.getByText("Forget this note");
    await expect(kept).toBeVisible();
    await expect(forgotten).toBeVisible();

    const deletion = await request.delete(`${memory}/forget?expectedRev=1`, { headers });
    expect(deletion.status()).toBe(200);
    await expect(forgotten).toHaveCount(0);
    await expect(kept).toBeVisible();

    const expiresAt = Date.now() + 60_000;
    await add("temporary", "Temporary note", expiresAt);
    const temporary = panel.getByText("Temporary note");
    await expect(temporary).toBeVisible();
    const expiry = await request.post(`${memory}/expire`, { headers, data: { nowMs: expiresAt } });
    expect(expiry.status()).toBe(200);
    await expect(temporary).toHaveCount(0);
    await expect(forgotten).toHaveCount(0);
    await expect(kept).toBeVisible();

    await page.goto("about:blank");
    const memoryPath = new URL(memory).pathname;
    const [refetched] = await Promise.all([
      page.waitForResponse(
        (response) =>
          response.request().method() === "GET" && new URL(response.url()).pathname === memoryPath,
      ),
      page.goto(`${server.url}/bots/${bot.botId}`),
    ]);
    expect(refetched.status()).toBe(200);
    const { notes } = (await refetched.json()) as { notes: { title: string }[] };
    const titles = notes.map((note) => note.title);
    expect(titles).toContain("Keep this note");
    expect(titles).not.toContain("Temporary note");
    expect(titles).not.toContain("Forget this note");

    await page.getByTestId("toggle-inspector-btn").click();
    const reloadedPanel = page.getByTestId("inspector-disclosure-memory");
    await reloadedPanel.locator("summary").click();
    await expect(reloadedPanel.getByText("Keep this note")).toBeVisible();
    await expect(reloadedPanel.getByText("Temporary note")).toHaveCount(0);
    await expect(reloadedPanel.getByText("Forget this note")).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
