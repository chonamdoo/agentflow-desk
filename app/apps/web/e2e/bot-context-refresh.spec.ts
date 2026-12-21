import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { assertNoStandaloneBotComposerContext } from "./support/composer-context-check";
import { startE2eServer } from "./support/server";

const usagePaths = ["/api/usage/sessions/bot:context", "/api/usage/sessions/bot%3Acontext"];
const isUsageUrl = (url: string) => usagePaths.includes(new URL(url).pathname);

test("every finished bot run refreshes the context once without a reload", async ({ page }) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    env: (base, env) => {
      const script = join(base, "answer.mjs");
      writeFileSync(
        script,
        `import { readFileSync } from "node:fs";
const input = process.argv.slice(2).join(" ") + readFileSync(0, "utf8");
const ask = [...input.matchAll(/ASK-(FIRST|SECOND|FAIL|STOP|COMPACT)/g)].at(-1)?.[1];
const send = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
const usage = { input_tokens: { FIRST: 1234, SECOND: 5600, FAIL: 3300, COMPACT: 2200 }[ask], output_tokens: 56 };
if (ask === "STOP") await new Promise((resolve) => setTimeout(resolve, 60000));
if (ask === "COMPACT") send({ type: "system", subtype: "compact_boundary", compact_metadata: { trigger: "auto", pre_tokens: 118000 } });
if (ask === "FAIL") {
  send({ type: "result", subtype: "error_during_execution", is_error: true, session_id: "s", result: "boom", usage });
  process.exitCode = 1;
} else {
  send({ type: "result", subtype: "success", session_id: "s", result: "ANSWER-" + ask, usage });
}
`,
      );
      const bin = join(base, "af-bin", "context-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  try {
    const call = async (method: string, path: string, data?: object) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
      return response.json();
    };
    const lastRow = async () => (await call("GET", "/bots/context/messages")).messages.at(-1);
    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    await call("POST", "/bots", {
      botId: "context",
      slug: "context",
      displayName: "context",
      role: "assistant",
      agentHarness: "claude",
      model: discoveredModel,
    });
    const firstUsage = page.waitForResponse((response) => isUsageUrl(response.url()));
    await page.goto(`${server.url}/bots/context`);
    await firstUsage;
    const form = page.getByTestId("bot-run-form");
    const plusBtn = page.getByTestId("bot-attach-btn");
    await expect(plusBtn).toHaveAttribute("aria-haspopup", "menu");
    await expect(plusBtn).toHaveAttribute("aria-label", /^(입력 도구|Input tools)$/);
    await assertNoStandaloneBotComposerContext(form, "bot-context-refresh-initial");

    type UsagePhase = "auto" | "menu_open" | "context_select";
    const requestPhases = new WeakMap<object, UsagePhase>();
    let usagePhase: UsagePhase = "auto";
    let autoRequests = 0;
    let autoResponses = 0;
    let menuOpenRequests = 0;
    let contextSelectRequests = 0;

    page.on("request", (request) => {
      if (!isUsageUrl(request.url())) return;
      requestPhases.set(request, usagePhase);
      if (usagePhase === "auto") autoRequests += 1;
      else if (usagePhase === "menu_open") menuOpenRequests += 1;
      else contextSelectRequests += 1;
    });
    page.on("response", (response) => {
      if (!isUsageUrl(response.url())) return;
      if (requestPhases.get(response.request()) === "auto") autoResponses += 1;
    });

    const contextShows = async (label: RegExp, viaKeyboard = false) => {
      await expect(form.locator('.message-tools [data-composer-picker="context"]')).toHaveCount(0);
      const beforeOpen = menuOpenRequests;
      usagePhase = "menu_open";
      try {
        if (viaKeyboard) {
          await plusBtn.focus();
          await page.keyboard.press("Enter");
        } else {
          await plusBtn.click();
        }
        const menu = page.getByRole("menu");
        await expect(menu).toBeVisible();
        await expect(menu.getByRole("menuitem")).toHaveCount(2);
        await expect(
          menu.getByRole("menuitem", { name: /^(파일 첨부|Attach files)$/ }),
        ).toBeVisible();
        const contextItem = menu.locator('[data-composer-picker="context"]');
        await expect(contextItem).toBeVisible();
        await expect(contextItem).toHaveAttribute("aria-label", label);
        await page.keyboard.press("Escape");
        await expect(menu).toBeHidden();
        await expect(plusBtn).toBeFocused();
        expect(menuOpenRequests - beforeOpen).toBe(0);
      } finally {
        usagePhase = "auto";
      }
    };

    await contextShows(/^컨텍스트 —$/, true);
    await page.evaluate(() => document.body.setAttribute("data-same-document", "yes"));
    const refreshed = async (count: number) => {
      await expect.poll(() => autoRequests, { timeout: 20_000 }).toBe(count);
      await expect.poll(() => autoResponses, { timeout: 20_000 }).toBe(count);
    };
    const ask = async (prompt: string) => {
      await page.getByTestId("bot-run-prompt-input").fill(prompt);
      await page.getByTestId("bot-run-submit-btn").click();
    };

    await ask("ASK-FIRST");
    await refreshed(1);
    await contextShows(/^컨텍스트 1\.2K \//);
    await ask("ASK-SECOND");
    await refreshed(2);
    await contextShows(/^컨텍스트 5\.6K \//);

    await ask("ASK-FAIL");
    await refreshed(3);
    expect(await lastRow()).toMatchObject({ role: "assistant", phase: "failed" });
    await contextShows(/^컨텍스트 3\.3K \//);

    await ask("ASK-STOP");
    await expect.poll(async () => (await lastRow()).phase).toBe("pending");
    expect(autoRequests).toBe(3);
    const conversation = encodeURIComponent((await lastRow()).conversationId);
    await call("POST", `/bots/context/conversations/${conversation}/stop`);
    await refreshed(4);
    expect(await lastRow()).toMatchObject({ role: "assistant", phase: "failed" });
    await contextShows(/^컨텍스트 3\.3K \//);

    await ask("ASK-COMPACT");
    await refreshed(5);
    await page.waitForTimeout(2_000);
    expect(autoRequests).toBe(5);
    await expect(page.locator("body")).toHaveAttribute("data-same-document", "yes");
    await contextShows(/^컨텍스트 2\.2K \//);

    const usageAfterCompact = await call(
      "GET",
      `/usage/sessions/bot:context?conversationId=${conversation}`,
    );
    expect(usageAfterCompact.contextUsage?.compaction).toMatchObject({
      owner: "desk",
      source: "desk_bot_window",
      inheritedFrom: null,
      thresholdPercent: null,
      thresholdTokens: null,
      wouldTrigger: null,
      recentMessagesWindow: 20,
      scope: "conversation",
      deskCompactCount: 0,
      providerCompactCount: 1,
      autoCompactCount: 1,
      totalCompactCount: 1,
      countStatus: "exact",
    });

    const beforeMenuOpen = menuOpenRequests;
    const beforeSelect = contextSelectRequests;
    usagePhase = "menu_open";
    try {
      await plusBtn.click();
      const menu = page.getByRole("menu");
      await expect(menu).toBeVisible();
      const contextItem = menu.locator('[data-composer-picker="context"]');
      await expect(contextItem).toHaveAttribute("aria-label", /^컨텍스트 2\.2K \//);
      expect(menuOpenRequests - beforeMenuOpen).toBe(0);

      usagePhase = "context_select";
      await contextItem.click();
      await expect(menu).toBeHidden();
      const dialog = page.getByRole("dialog", { name: /컨텍스트|Context/ });
      await expect(dialog).toBeVisible();
      await expect(dialog.getByTestId("context-window-reading")).toContainText("2.2K");
      await expect(dialog.getByTestId("context-compaction-source")).toHaveText(
        "Desk 직접 요약 (최근 20개 유지)",
      );
      await expect(dialog.getByTestId("context-compaction-policy")).toHaveText(
        "최근 20개 메시지 유지 · 전역 사용자 임계값 미적용",
      );
      await expect(dialog.getByTestId("context-compaction-counts")).toHaveText(
        "압축 횟수 · Desk 0 · 프로바이더 1 · 합계 1",
      );
      await page.keyboard.press("Escape");
      await expect(dialog).toBeHidden();
      await expect(plusBtn).toBeFocused();
      expect(contextSelectRequests - beforeSelect).toBeLessThanOrEqual(1);
    } finally {
      usagePhase = "auto";
    }
    expect(menuOpenRequests).toBe(0);
    expect(autoRequests).toBe(5);
    expect(autoResponses).toBe(5);
  } finally {
    await server.stop();
  }
});
