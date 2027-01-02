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

test("#5085 multiline insertText, chip line breaks, undo, and insertReplacementText target ranges stay intact", async ({
  page,
}) => {
  test.setTimeout(90_000);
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
      data: { name: "Composer Multiline E2E", path: server.repo, defaultBranch: "main" },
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

    await page.keyboard.type("abc");
    await page.keyboard.insertText("L1\nL2\nL3");
    await expectComposerValue(editor, "abcL1\nL2\nL3");

    await page.keyboard.press("Backspace");
    await page.keyboard.insertText("\nL4\nL5");
    await expectComposerValue(editor, "abcL1\nL2\nL\nL4\nL5");

    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.press("Backspace");
    await page.keyboard.type("x");
    await page.keyboard.press("Backspace");
    await page.keyboard.insertText("첫째줄\n둘째줄\n셋째줄");
    await expectComposerValue(editor, "첫째줄\n둘째줄\n셋째줄");

    await page.keyboard.press("Shift+Enter");
    await page.keyboard.type("넷째줄");
    await expectComposerValue(editor, "첫째줄\n둘째줄\n셋째줄\n넷째줄");

    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.press("Backspace");
    await page.keyboard.type("시작");
    await page.keyboard.insertText("가\r\n나\r\n\r\n다\r라");
    await expectComposerValue(editor, "시작가\n나\n\n다\n라");

    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.press("Backspace");
    await page.keyboard.type("old");
    await expectComposerValue(editor, "old");

    await editor.evaluate((el) => {
      const textNode = Array.from(el.childNodes).find((node) => node.nodeType === 3);
      if (!textNode) throw new Error("expected text node for replacement range");
      const targetRange = new StaticRange({
        startContainer: textNode,
        startOffset: 0,
        endContainer: textNode,
        endOffset: 3,
      });
      const event = new InputEvent("beforeinput", {
        bubbles: true,
        cancelable: true,
        inputType: "insertReplacementText",
        data: "new\nline",
        targetRanges: [targetRange],
      });
      Object.defineProperty(event, "getTargetRanges", {
        value: () => [targetRange],
      });
      el.dispatchEvent(event);
    });
    await expectComposerValue(editor, "new\nline");

    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.press("Backspace");
    await expectComposerValue(editor, "");

    const fileInput = page.locator('fieldset input[type="file"]').first();
    await fileInput.setInputFiles([
      { name: "inline.png", mimeType: "image/png", buffer: TINY_PNG },
    ]);
    await expect(editor.locator("[data-composer-chip]")).toHaveCount(1);
    await expectComposerValue(editor, "[Image #1]");

    await editor.focus();
    await page.keyboard.press("ArrowRight");
    await page.keyboard.insertText("위\n아래");
    await expectComposerValue(editor, "[Image #1]위\n아래");

    await page.keyboard.press("Shift+Enter");
    await expectComposerValue(editor, "[Image #1]위\n아래\n");

    await page.keyboard.press("ControlOrMeta+z");
    await expectComposerValue(editor, "[Image #1]위\n아래");
    await expect(editor.locator("[data-composer-chip]")).toHaveCount(1);
  } finally {
    await server.stop();
  }
});
