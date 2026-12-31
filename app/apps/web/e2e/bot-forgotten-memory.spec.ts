import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("a forgotten note comes back from a backup one at a time and only when the owner turned it on", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ useAfStub: true });
  try {
    const call = async (method: string, path: string, data?: object) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(res.ok(), `${method} ${path} ${res.status()}`).toBe(true);
      return res.json();
    };
    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", { appearance: { language: "ko" } });
    const createBot = async (slug: string) =>
      (await call("POST", "/bots", { slug, displayName: slug, role: "editor" })).bot.botId;
    const botId = await createBot("memory-one");
    const otherId = await createBot("memory-two");
    const add = (owner: string, noteId: string, title: string) =>
      call("POST", `/bots/${owner}/memory`, { noteId, title, body: `${title} body` });
    await add(botId, "tone", "Short answers");
    await add(botId, "place", "Meeting place");
    await add(otherId, "other", "Another bot's note");
    await call("POST", "/bots/backups", {});
    await call("DELETE", `/bots/${botId}/memory/tone?expectedRev=1`);
    await call("DELETE", `/bots/${botId}/memory/place?expectedRev=1`);
    await call("DELETE", `/bots/${otherId}/memory/other?expectedRev=1`);

    const openMemory = async () => {
      await page.goto(`${server.url}/bots/${botId}`);
      await page.getByTestId("ambient-actions").click();
      await page.getByTestId("toggle-inspector-btn").click();
      const memory = page.getByTestId("inspector-disclosure-memory");
      await memory.locator("summary").first().click();
      await expect(memory.getByTestId("bot-memory-pack-btn")).toBeVisible();
      return memory;
    };
    let memory = await openMemory();
    await expect(memory.getByTestId("bot-forgotten-memory")).toHaveCount(0);

    await call("PATCH", "/settings", { bots: { memoryRestoreReview: true } });
    memory = await openMemory();
    const section = memory.getByTestId("bot-forgotten-memory");
    await section.locator("summary").click();
    const list = section.getByTestId("bot-forgotten-list");
    await expect(list.getByRole("listitem")).toHaveCount(2);
    await expect(list).not.toContainText("Another bot's note");
    await section.scrollIntoViewIfNeeded();
    await page.screenshot({ path: test.info().outputPath("forgotten-wide.png") });

    await list.getByRole("button", { name: "Short answers 되살리기" }).click();
    await expect(memory.getByTestId("bot-memory-item-tone")).toBeVisible();
    await expect(list.getByRole("listitem")).toHaveCount(1);
    await expect(list).toContainText("Meeting place");
    const notes = (await call("GET", `/bots/${botId}/memory`)).notes as { noteId: string }[];
    expect(notes.map((note) => note.noteId)).toEqual(["tone"]);

    await page.setViewportSize({ width: 390, height: 844 });
    memory = await openMemory();
    await expect(memory.getByTestId("bot-memory-item-tone")).toBeVisible();
    await memory.getByTestId("bot-forgotten-memory").locator("summary").click();
    const last = memory.getByRole("button", { name: "Meeting place 되살리기" });
    await last.scrollIntoViewIfNeeded();
    await expect(last).toBeInViewport({ ratio: 1 });
    await page.screenshot({ path: test.info().outputPath("forgotten-narrow.png") });
    await last.click();
    await expect(memory.getByText("백업에서 되살릴 기억이 없어요.")).toBeVisible();
  } finally {
    await server.stop();
  }
});
