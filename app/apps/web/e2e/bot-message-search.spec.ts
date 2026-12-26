import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

test("find loaded messages only in this bot, without posting or changing the draft", async ({
  page,
}, info) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      const provider = join(base, "chat-search-answer");
      const result = {
        type: "result",
        subtype: "success",
        session_id: "native",
        result: "먼저 변경 파일을 확인하고 점검하겠습니다.",
        modelUsage: {
          [discoveredModel]: { inputTokens: 1, outputTokens: 1, contextWindow: 200000 },
        },
      };
      writeFileSync(
        provider,
        `#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' '${JSON.stringify(result)}'\n`,
        { mode: 0o755 },
      );
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: provider };
    },
  });
  try {
    const request = async (method: string, path: string, data: object) => {
      const res = await page.request.fetch(`${server.url}/api/${path}`, {
        method,
        data,
        headers: { authorization: `Bearer ${server.token}` },
      });
      expect(res.ok(), `${path} ${res.status()}`).toBe(true);
    };
    await request("POST", "setup/complete", {});
    await request("PATCH", "settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
      appearance: { language: "ko", theme: "light" },
    });
    for (const botId of ["audit", "other"]) {
      await request("POST", "bots", {
        botId,
        slug: botId,
        displayName: botId === "audit" ? "딥 드릴" : "다른 봇",
        role: "assistant",
        agentHarness: "claude",
        model: discoveredModel,
      });
    }
    await request("POST", "bots/audit/messages", {
      content: "이번 주 점검할 항목을 정리해 줘.",
      clientMessageId: "search-qa",
    });
    await page.goto(server.launchUrl);
    const trigger = page.getByRole("button", { name: "대화에서 찾기", exact: true });
    const input = page.getByRole("searchbox", { name: "대화에서 찾기" });
    const results = page.getByTestId("bot-message-matches");
    const writes: string[] = [];
    page.on("request", (req) => {
      if (req.method() === "POST" && new URL(req.url()).pathname.endsWith("/messages"))
        writes.push(req.method());
    });
    for (const theme of ["light", "dark"]) {
      await request("PATCH", "settings", { appearance: { language: "ko", theme } });
      for (const [width, height] of [
        [1280, 800],
        [360, 740],
        [390, 844],
        [1440, 900],
      ] as const) {
        await page.setViewportSize({ width, height });
        await page.goto(`${server.url}/bots/audit`);
        await expect(
          page.getByText("먼저 변경 파일을 확인하고 점검하겠습니다.", { exact: true }),
        ).toBeVisible();
        const composer = page.getByTestId("bot-run-prompt-input");
        await composer.fill("유지할 초안");
        await page.screenshot({
          path: info.outputPath(`entry-${theme}-${width}.png`),
          animations: "disabled",
        });
        const compact = width < 768;
        const menuBtn = page.getByTestId("ambient-actions");
        const openSearch = async () => {
          if (compact) {
            await menuBtn.click();
            await page.getByRole("menuitem", { name: "대화에서 찾기", exact: true }).click();
          } else {
            await trigger.click();
          }
        };
        const returnBtn = compact ? menuBtn : trigger;
        await expect(returnBtn).toBeVisible({ timeout: 2500 });
        const placement = () =>
          returnBtn.evaluate((el) => {
            const group = el.parentElement;
            if (!group) throw new Error("Missing actions");
            const outer = group.getBoundingClientRect();
            return [...group.children].map((child) => {
              const bounds = child.getBoundingClientRect();
              return [bounds.x - outer.x, bounds.y - outer.y, bounds.width, bounds.height];
            });
          });
        const before = await placement();
        await openSearch();
        await expect(input).toBeFocused();
        expect(await placement()).toEqual(before);
        await input.fill("점검");
        await expect(results).toHaveText("2건");
        await expect(page.locator("html")).toHaveClass(
          theme === "dark" ? /\bdark\b/ : /^(?!.*\bdark\b)/,
        );
        await page.screenshot({
          path: info.outputPath(`results-${theme}-${width}.png`),
          animations: "disabled",
        });
        expect(
          await input.evaluate(
            (el) => (el.parentElement?.scrollWidth ?? 0) - (el.parentElement?.clientWidth ?? 0),
          ),
        ).toBe(0);
        await input.press("Enter");
        await expect(page.locator('li[data-message-role="user"]')).toBeFocused();
        await page.keyboard.press("Enter");
        await expect(page.locator('li[data-message-role="assistant"]')).toBeFocused();
        await page.keyboard.press("Shift+Enter");
        await expect(page.locator('li[data-message-role="user"]')).toBeFocused();
        await page.keyboard.press("Escape");
        await expect(returnBtn).toBeFocused();
        await expect(input).toHaveCount(0);
        await expect(page.locator("li[data-message-role][tabindex]")).toHaveCount(0);
        await openSearch();
        await expect(input).toBeFocused();
        await input.fill("점검");
        await input.press("Enter");
        await page.getByRole("button", { name: "다음 결과", exact: true }).click();
        await expect(page.locator('li[data-message-role="assistant"]')).toBeFocused();
        await page.getByRole("button", { name: "이전 결과", exact: true }).click();
        await expect(page.locator('li[data-message-role="user"]')).toBeFocused();
        await input.fill("변경 파일");
        await expect(results).toHaveText("1건");
        await input.fill(".*");
        await expect(results).toHaveText("0건");
        await input.press("Escape");
        await expect(input).toHaveCount(0);
        await expect(composer).toHaveValue("유지할 초안");
      }
    }
    await trigger.click();
    await input.fill("점검");
    await input.press("Enter");
    const original = await page.locator('li[data-message-role="user"]').elementHandle();
    expect(await original?.getAttribute("tabindex")).toBe("-1");
    await page.locator('a[href="/bots/other"]').first().click();
    await expect(page).toHaveURL(`${server.url}/bots/other`);
    expect(await original?.getAttribute("tabindex")).toBeNull();
    await expect(input).toHaveCount(0);
    await trigger.click();
    await input.fill("점검");
    await expect(results).toHaveText("0건");
    await page.getByRole("button", { name: "대화 검색 닫기" }).click();
    await expect(input).toHaveCount(0);
    expect(writes).toEqual([]);
  } finally {
    await server.stop();
  }
});
