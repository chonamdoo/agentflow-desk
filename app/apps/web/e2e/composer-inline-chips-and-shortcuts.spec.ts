import { expect, test } from "@playwright/test";
import { withClaudeDiscovery } from "./support/claude-discovery";
import { COMPOSER_EDITOR_SELECTOR, expectComposerValue } from "./support/composer";
import { startE2eServer } from "./support/server";

const TINY_PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
  "base64",
);

test("composer renders inline [Image #N] chips, renumbers on remove, and cycles effort on empty Shift+ArrowUp", async ({
  page,
}) => {
  const server = await startE2eServer({
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  try {
    const authHeaders = { authorization: `Bearer ${server.token}` };
    const setupRes = await page.request.post(`${server.url}/api/setup/complete`, {
      headers: authHeaders,
      data: {},
    });
    expect(setupRes.ok()).toBe(true);

    const projectRes = await page.request.post(`${server.url}/api/projects`, {
      headers: authHeaders,
      data: { name: "Composer Inline Chips E2E", path: server.repo, defaultBranch: "main" },
    });
    expect(projectRes.ok(), await projectRes.text()).toBe(true);
    const { project } = (await projectRes.json()) as { project: { id: string } };

    await page.goto(server.launchUrl, { waitUntil: "networkidle" });
    await page.goto(`${server.url}/projects/${encodeURIComponent(project.id)}/new`, {
      waitUntil: "networkidle",
    });

    const editor = page.locator(COMPOSER_EDITOR_SELECTOR).first();
    await expect(editor).toBeVisible({ timeout: 15_000 });
    await editor.click();

    const preflightModel = page.locator('[data-preflight="model"]');
    const initialModelText = (await preflightModel.textContent()) ?? "";
    const keycap = page.getByTestId("composer-effort-keycap");
    await expect(keycap).toBeVisible({ timeout: 5_000 });
    await page.keyboard.press("Shift+ArrowUp");
    await expect
      .poll(async () => (await preflightModel.textContent()) ?? "", { timeout: 5_000 })
      .not.toBe(initialModelText);

    const fileInput = page.locator('fieldset input[type="file"]').first();
    await fileInput.setInputFiles([
      { name: "first.png", mimeType: "image/png", buffer: TINY_PNG },
      { name: "second.png", mimeType: "image/png", buffer: TINY_PNG },
    ]);

    const chips = editor.locator("[data-composer-chip]");
    await expect(chips).toHaveCount(2);
    await expect(chips.nth(0)).toHaveText("[Image #1]");
    await expect(chips.nth(1)).toHaveText("[Image #2]");
    await expectComposerValue(editor, "[Image #1][Image #2]");

    const removeFirst = page
      .locator('[data-testid="composer-attachments"] button.composer-file-remove')
      .first();
    await removeFirst.click();

    await expect(chips).toHaveCount(1);
    await expect(chips.nth(0)).toHaveText("[Image #1]");
    await expect(chips.nth(0)).toHaveAttribute("data-image-rank", "1");
    await expectComposerValue(editor, "[Image #1]");

    await editor.focus();
    await page.keyboard.press("ArrowRight");
    await page.keyboard.insertText("첫 줄");
    await page.keyboard.press("Shift+Enter");
    await expectComposerValue(editor, "[Image #1]첫 줄\n");
    await page.keyboard.press("Shift+Enter");
    await page.keyboard.insertText("다음 줄");
    await expectComposerValue(editor, "[Image #1]첫 줄\n\n다음 줄");
    for (let i = 0; i < 8; i++) await page.keyboard.press("Shift+Enter");
    await expect
      .poll(() =>
        editor.evaluate((el) => {
          const box = el.getBoundingClientRect();
          const line = el.querySelector("[data-composer-sentinel]")?.getBoundingClientRect();
          return line?.height ? Math.max(box.top - line.top, line.bottom - box.bottom) : Infinity;
        }),
      )
      .toBeLessThanOrEqual(1);
  } finally {
    await server.stop();
  }
});
