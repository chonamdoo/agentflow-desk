import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startProxiedServer } from "./support/proxied-server";

const QUESTION = "이번 주 점검할 항목을 정리해 줘.";
const LONG = "앞에서 나눈 긴 이야기\n\n".repeat(60);
const ANSWER = "먼저 변경 파일을 확인하고 점검하겠습니다.";

for (const harness of ["claude", "brand-new-cli"]) {
  test(`message menu runs existing chat actions on a ${harness} bot`, async ({ page, context }) => {
    const server = await startProxiedServer({
      pinPath: true,
      env: (base, env) => {
        const provider = join(base, "menu-answer");
        const result = {
          type: "result",
          subtype: "success",
          session_id: "native",
          result: ANSWER,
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
      await request("POST", "bots", {
        botId: "audit",
        slug: "audit",
        displayName: "딥 드릴",
        role: "assistant",
        agentHarness: "claude",
        model: discoveredModel,
      });
      for (const [clientMessageId, content] of [
        ["menu-long", LONG],
        ["menu-qa", QUESTION],
      ])
        await expect(() =>
          request("POST", "bots/audit/messages", { content, clientMessageId }),
        ).toPass();
      if (harness !== "claude")
        server.onPageRequest(/^\/api\/bots(\/audit)?$/, async (ctx) => {
          const { status, headers, text } = await ctx.forward();
          const body = text().replaceAll('"harness":"claude"', `"harness":"${harness}"`);
          expect(body).toContain(harness);
          return { status, headers, body };
        });
      await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: server.url });
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/bots/audit`);
      const writes: string[] = [];
      page.on("request", (req) => {
        if (req.method() !== "GET" && /\/api\/bots\//.test(req.url())) writes.push(req.url());
      });
      const composer = page.getByTestId("bot-run-prompt-input");
      const answers = page.locator('li[data-message-role="assistant"]');
      const answer = answers.last();
      const menu = page.getByRole("menu");
      const choose = async (name: string) => {
        const text = answer.getByText(ANSWER, { exact: true });
        await text.scrollIntoViewIfNeeded();
        await expect(text).toBeInViewport({ ratio: 1 });
        await text.click({ button: "right" });
        await menu.getByRole("menuitem", { name, exact: true }).click();
        await expect(menu).toHaveCount(0);
      };
      const copied = () => page.evaluate(() => navigator.clipboard.readText());
      const search = page.getByRole("searchbox", { name: "대화에서 찾기" });
      const settings = page.getByTestId("bot-inspector");

      await expect(answers.getByText(ANSWER, { exact: true })).toHaveCount(2);
      for (const [visit, width] of [
        ["first", 1440],
        ["reloaded", 390],
      ] as const) {
        await page.setViewportSize({ width, height: 844 });
        await composer.fill("유지할 초안");
        await choose("메시지 복사");
        expect(await copied(), visit).toBe(ANSWER);

        await page.getByText(QUESTION, { exact: true }).selectText();
        await page
          .locator('li[data-message-role="user"]')
          .getByText(QUESTION)
          .click({ button: "right" });
        await expect(menu.getByRole("menuitem").first()).toHaveText("선택 영역 복사");
        if (process.env.SHOTS)
          await page.screenshot({ path: `${process.env.SHOTS}/menu-${harness}-${visit}.png` });
        await menu.getByRole("menuitem", { name: "선택 영역 복사" }).click();
        expect(await copied(), visit).toBe(QUESTION);

        await choose("대화에서 찾기");
        await expect(search).toBeFocused();
        await search.fill("점검");
        await expect(page.getByTestId("bot-message-matches")).toHaveText("3건");
        await search.press("Escape");
        await expect(search).toHaveCount(0);

        await choose("봇 설정 열기");
        await expect(settings.getByRole("tab", { selected: true })).toBeInViewport({ ratio: 1 });
        await expect(settings.getByRole("tab", { selected: true })).toBeFocused();
        if (process.env.SHOTS)
          await page.screenshot({ path: `${process.env.SHOTS}/settings-${harness}-${width}.png` });
        if (width < 1024) {
          await settings.getByTestId("inspector-close-btn").click();
        } else {
          await choose("봇 설정 닫기");
        }
        await expect(settings).toHaveCount(0);

        await expectComposerValue(composer, "유지할 초안");
        await page.reload();
        await expect(answers.getByText(ANSWER, { exact: true })).toHaveCount(2);
      }
      expect(writes).toEqual([]);
    } finally {
      await server.stop();
    }
  });
}
