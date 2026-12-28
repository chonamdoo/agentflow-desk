import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { assertNoStandaloneBotComposerContext } from "./support/composer-context-check";
import { type LoopbackProxy, startLoopbackProxy } from "./support/loopback-proxy";
import { startE2eServer } from "./support/server";

for (const theme of ["light", "dark"] as const) {
  test(`direct bot upload · ${theme} · retain on failure and retry exactly once`, async ({
    page,
  }, info) => {
    const server = await startE2eServer({ pinPath: true, env: withClaudeDiscovery });
    const bot = "upload-demo";
    const name = "release-check.txt";
    const bytes = Buffer.from("isolated-bot-upload-fixture");
    const endpoint = `/api/bots/${bot}/messages`;
    const firstResponse = Promise.withResolvers<void>();
    const upstreamAccepted: boolean[] = [];
    let armed = false;
    let proxiedSends = 0;
    let proxy: LoopbackProxy | undefined;
    try {
      proxy = await startLoopbackProxy({
        target: server.url,
        keepAlive: false,
        onRequest: async (ctx) => {
          if (!armed || ctx.method !== "POST" || ctx.pathname !== endpoint) return undefined;
          proxiedSends += 1;
          if (proxiedSends === 1) {
            await firstResponse.promise;
            return { status: 405, json: { error: { message: "unavailable" } } };
          }
          if (proxiedSends === 2) {
            const accepted = await ctx.forward();
            upstreamAccepted.push(accepted.status >= 200 && accepted.status < 300);
            return { destroy: true };
          }
          return undefined;
        },
      });
      const origin = proxy.url;
      const headers = { authorization: `Bearer ${server.token}` };
      const setup = async (path: string, data: object, method = "POST") => {
        const response = await page.request.fetch(`${server.url}/api/${path}`, {
          method,
          headers,
          data,
        });
        expect(response.ok(), path).toBe(true);
      };
      await page.addInitScript((preference) => {
        localStorage.setItem(
          "codeden.theme",
          JSON.stringify({ state: { preference }, version: 0 }),
        );
      }, theme);
      await page.goto(proxy.rewriteUrl(server.launchUrl));
      await setup("setup/complete", {});
      await setup(
        "settings",
        {
          appearance: { theme, language: "ko" },
          providers: {
            allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
          },
        },
        "PATCH",
      );
      await setup("bots", {
        botId: bot,
        slug: bot,
        displayName: "릴리즈 리더",
        role: "coordinator",
        agentHarness: "claude",
        model: discoveredModel,
      });
      const other = "upload-peer";
      await setup("bots", {
        botId: other,
        slug: other,
        displayName: "품질 점검",
        role: "coding",
        agentHarness: "claude",
        model: discoveredModel,
      });
      await page.goto(`${origin}/bots/${bot}`);
      const add = page.getByTestId("bot-attach-btn");
      const attachInput = page.getByTestId("bot-attach-input");
      const form = page.getByTestId("bot-run-form");
      const input = page.getByTestId("bot-run-prompt-input");
      const submit = page.getByTestId("bot-run-submit-btn");
      await expect(add).toBeEnabled();
      await expect(add).toHaveAttribute("aria-haspopup", "menu");
      await expect(add).toHaveAttribute("aria-label", /^(입력 도구|Input tools)$/);
      await expect
        .poll(() => page.locator("html").evaluate((el) => el.classList.contains("dark")))
        .toBe(theme === "dark");
      for (const width of [1280, 360]) {
        await page.setViewportSize({ width, height: 800 });
        await expect(page.locator('[data-e810-shell="true"]')).toHaveAttribute(
          "data-shell-chrome",
          width === 1280 ? "desktop-footer" : "route-footer",
        );
        await expect(add).toBeVisible();
        await expect(submit).toBeVisible();
        await expect(add).toHaveCSS("width", "44px");
        await expect(add).toHaveCSS("height", "44px");
        const label = form.locator('.message-tools button[data-composer-picker="model"]');
        await assertNoStandaloneBotComposerContext(form, `bot-attachment-${theme}-${width}`);
        await expect(label).toBeVisible();
        const boxes = await form.evaluate(async (node) => {
          const transitions = node
            .getAnimations({ subtree: true })
            .filter((animation) => animation instanceof CSSTransition);
          await Promise.allSettled(transitions.map((animation) => animation.finished));
          return [
            '[data-testid="bot-attach-btn"]',
            '.message-tools button[data-composer-picker="model"]',
            '[data-testid="bot-run-submit-btn"]',
          ].map((selector) => {
            const controls = node.querySelectorAll(selector);
            if (controls.length !== 1) throw new Error(`Expected one control: ${selector}`);
            const rect = controls[0]?.getBoundingClientRect();
            if (!rect || rect.width <= 0 || rect.height <= 0)
              throw new Error(`Hidden control: ${selector}`);
            return { x: rect.x, width: rect.width };
          });
        });
        let right = 0;
        for (const box of boxes) {
          expect(box.x).toBeGreaterThanOrEqual(right - 0.5);
          right = box.x + box.width;
          expect(right).toBeLessThanOrEqual(width);
        }
        await page.screenshot({
          path: info.outputPath(`${theme}-private-bot-${width}.png`),
          animations: "disabled",
        });
        await add.focus();
        await page.keyboard.press("Enter");
        const menu = page.getByRole("menu");
        await expect(menu).toBeVisible();
        await expect(menu.getByRole("menuitem")).toHaveCount(2);
        await expect(
          menu.getByRole("menuitem", { name: /^(파일 첨부|Attach files)$/ }),
        ).toBeVisible();
        const contextItem = menu.locator('[data-composer-picker="context"]');
        await expect(contextItem).toBeVisible();
        await page.keyboard.press("Escape");
        await expect(menu).toBeHidden();
        await expect(add).toBeFocused();
        await add.click();
        await expect(menu).toBeVisible();
        await contextItem.click();
        await expect(menu).toBeHidden();
        const contextDialog = page.getByRole("dialog", { name: /컨텍스트|Context/ });
        await expect(contextDialog).toBeVisible();
        await expect(contextDialog.getByTestId("context-window-reading")).toBeVisible();
        await page.keyboard.press("Escape");
        await expect(contextDialog).toBeHidden();
        await expect(add).toBeFocused();
      }
      await add.click();
      const menu = page.getByRole("menu");
      await expect(menu).toBeVisible();
      const chooser = page.waitForEvent("filechooser");
      await menu.getByRole("menuitem", { name: /^(파일 첨부|Attach files)$/ }).click();
      await (await chooser).setFiles({ name, mimeType: "text/plain", buffer: bytes });
      await expect(menu).toBeHidden();
      await expect(form).toContainText(name);
      await expect(submit).toBeEnabled();
      const text = theme === "dark" ? "이 파일을 검토해 주세요." : "";
      await input.fill("임시 초안");
      await page.getByTestId("bot-run-clear-btn").click();
      await expect(form).toContainText(name);
      await expectComposerValue(input, "");
      if (text) await input.fill(text);
      await page.setViewportSize({ width: 1280, height: 800 });
      await page.locator(`a[href="/bots/${other}"]`).first().click();
      await expect(page).toHaveURL(`${origin}/bots/${other}`);
      await expect(form).not.toContainText(name);
      await expectComposerValue(input, "");
      await expect(submit).toBeDisabled();
      await page.locator(`a[href="/bots/${bot}"]`).first().click();
      await expect(form).toContainText(name);
      await expectComposerValue(input, text);
      const ids: string[] = [];
      let runs = 0;
      page.on("request", (request) => {
        if (request.method() !== "POST") return;
        const path = new URL(request.url()).pathname;
        if (path.endsWith(`/bots/${bot}/runs`)) runs++;
        if (path === endpoint) ids.push(request.postDataJSON().clientMessageId);
      });
      armed = true;
      for (const attempt of [1, 2]) {
        await submit.click();
        await expect.poll(() => ids.length).toBe(attempt);
        if (attempt === 1) {
          let fileChooserOpened = false;
          const onFileChooser = () => {
            fileChooserOpened = true;
          };
          page.on("filechooser", onFileChooser);
          try {
            await expect(attachInput).toBeDisabled();
            await expect(add).toBeEnabled();
            await expect(add).toHaveAttribute("aria-haspopup", "menu");
            await expect(page.getByTestId("bot-run-stop-btn")).toBeVisible();
            await add.click();
            await expect(menu).toBeVisible();
            const attachItem = menu.getByRole("menuitem", { name: /^(파일 첨부|Attach files)$/ });
            await expect(attachItem).toBeVisible();
            await expect(attachItem).toBeDisabled();
            await expect(attachItem).toHaveAttribute("aria-disabled", "true");
            const box = await attachItem.boundingBox();
            expect(box).not.toBeNull();
            if (!box) throw new Error("Missing attachment menuitem bounds");
            expect(box.width).toBeGreaterThan(0);
            expect(box.height).toBeGreaterThan(0);
            await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
            await expect(menu).toBeVisible();
            await expect(attachItem).not.toBeFocused();
            await page.keyboard.press("Enter");
            await expect(menu).toBeVisible();
            await page.keyboard.press("Space");
            await expect(menu).toBeVisible();
            const contextItem = menu.locator('[data-composer-picker="context"]');
            await expect(contextItem).toBeVisible();
            await expect(contextItem).toBeEnabled();
            await page.keyboard.press("ArrowDown");
            await expect(attachItem).not.toBeFocused();
            await expect(contextItem).toBeFocused();
            await page.keyboard.press("Enter");
            await expect(menu).toBeHidden();
            const contextDialog = page.getByRole("dialog", { name: /컨텍스트|Context/ });
            await expect(contextDialog).toBeVisible();
            await expect(contextDialog.getByTestId("context-window-reading")).toBeVisible();
            await page.keyboard.press("Escape");
            await expect(contextDialog).toBeHidden();
            await expect(add).toBeFocused();
            expect(fileChooserOpened).toBe(false);
            await form.evaluate((el) => (el as HTMLFormElement).requestSubmit());
          } finally {
            page.off("filechooser", onFileChooser);
            firstResponse.resolve();
          }
        }
        await expect(form).toContainText(name);
        await expectComposerValue(input, text);
        await expect(submit).toBeEnabled();
      }
      expect(proxiedSends).toBe(2);
      expect(upstreamAccepted).toEqual([true]);
      const retry = page.waitForResponse(
        (r) => r.request().method() === "POST" && new URL(r.url()).pathname === endpoint,
      );
      await submit.click();
      expect((await retry).ok()).toBe(true);
      await expect(add).toBeEnabled();
      await expect(attachInput).toBeEnabled();
      await expect(form).not.toContainText(name);
      await expectComposerValue(input, "");
      await add.click();
      await expect(menu).toBeVisible();
      const reopenedAttachItem = menu.getByRole("menuitem", {
        name: /^(파일 첨부|Attach files)$/,
      });
      await expect(reopenedAttachItem).toBeVisible();
      await expect(reopenedAttachItem).toBeEnabled();
      await expect(reopenedAttachItem).not.toHaveAttribute("aria-disabled", "true");
      await page.keyboard.press("Escape");
      await expect(menu).toBeHidden();
      await expect(add).toBeFocused();
      await expect.poll(() => ids.length).toBe(3);
      expect(ids[0]).toBeTruthy();
      expect(new Set(ids).size).toBe(1);
      expect(runs).toBe(0);
      const history = await page.request.get(server.url + endpoint, { headers });
      const messages = (await history.json()).messages as { content: string }[];
      expect(messages.filter((m) => m.content.includes(name))).toHaveLength(1);
      const dir = join(server.home, "chat-attachments", "bots", bot);
      const stored = readdirSync(dir, { recursive: true, withFileTypes: true }).filter((f) =>
        f.isFile(),
      );
      expect(stored).toHaveLength(1);
      const [saved] = stored;
      if (!saved) throw new Error("No attachment saved");
      expect(readFileSync(join(saved.parentPath, saved.name)).equals(bytes)).toBe(true);
    } finally {
      firstResponse.resolve();
      await proxy?.close();
      await server.stop();
    }
  });
}
