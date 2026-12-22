import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import {
  assertDirectPlusAttachPreserved,
  assertModelMenuHasNoContext,
  assertNoStandaloneBotComposerContext,
  assertNoStandaloneComposerContextBetweenModelAndMic,
  assertStablePlusInputToolsMenu,
  openModelMenuContext,
  openPlusContextDialog,
} from "./support/composer-context-check";
import { startE2eServer } from "./support/server";

const botUsagePaths = [
  "/api/usage/sessions/bot:context-2245",
  "/api/usage/sessions/bot%3Acontext-2245",
];
const isBotUsageUrl = (url: string) => botUsagePaths.includes(new URL(url).pathname);

test("ordinary session opens context via stable + Input tools menu on wide and narrow while role PM/orchestrator keep model menu footer and empty home stays direct attach", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    env: (base, env) => {
      const script = join(base, "session-stub.mjs");
      writeFileSync(
        script,
        `import { readFileSync } from "node:fs";
readFileSync(0, "utf8");
process.stdout.write(JSON.stringify({
  type: "result",
  subtype: "success",
  session_id: "s-2245",
  result: "READY-2245",
  usage: { input_tokens: 1200, output_tokens: 80 },
}) + "\\n");
`,
      );
      const bin = join(base, "af-bin", "context-2245-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  try {
    const call = async <T>(method: string, path: string, data?: object): Promise<T> => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
      return (await response.json()) as T;
    };

    const role = { provider: "claude", model: discoveredModel };
    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", {
      providers: {
        allowlist: [{ ...role, account: "default" }],
        pm: role,
        orchestrator: role,
      },
    });
    const { project } = await call<{ project: { id: string } }>("POST", "/projects", {
      name: "Context Placement 2245",
      path: server.repo,
      defaultBranch: "main",
    });
    const { session } = await call<{ session: { id: string } }>("POST", "/sessions", {
      projectId: project.id,
      provider: "claude",
      model: discoveredModel,
      purpose: "Verify composer context placement",
      role: "agent",
      workKey: "issue:2245",
      autonomy: "supervised",
      cwd: server.repo,
    });

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}/`, { waitUntil: "networkidle" });
    const emptyHomeComposer = page.locator(".message-box").first();
    await assertNoStandaloneComposerContextBetweenModelAndMic(
      emptyHomeComposer,
      "empty-home-wide-1440",
    );
    await assertDirectPlusAttachPreserved(emptyHomeComposer, "empty-home-wide-1440");
    await assertModelMenuHasNoContext(page, emptyHomeComposer, {
      label: "empty-home-wide-1440",
    });

    await call("POST", "/orchestration/orchestrator/messages", { content: "상태 확인" });
    await call("POST", `/orchestration/projects/${project.id}/pm/messages`, {
      content: "프로젝트 상태 확인",
    });

    for (const vp of [
      { label: "wide-1440", width: 1440, height: 900 },
      { label: "narrow-390", width: 390, height: 844 },
    ]) {
      await page.setViewportSize({ width: vp.width, height: vp.height });
      await page.goto(`${server.url}/`, { waitUntil: "networkidle" });
      const homeComposer = page.locator(".message-box").first();
      await assertNoStandaloneComposerContextBetweenModelAndMic(homeComposer, `home-${vp.label}`);
      await assertDirectPlusAttachPreserved(homeComposer, `home-${vp.label}`);
      const homeContext = await openModelMenuContext(page, homeComposer, {
        label: `home-${vp.label}`,
      });
      expect(homeContext.source).toBe("model_menu");
      await expect(homeContext.surface.getByTestId("context-window-reading")).toBeVisible();
      await homeContext.close();

      await page.goto(`${server.url}/projects/${encodeURIComponent(project.id)}`, {
        waitUntil: "networkidle",
      });
      const pmComposer = page.locator(".message-box").first();
      await assertNoStandaloneComposerContextBetweenModelAndMic(pmComposer, `pm-${vp.label}`);
      await assertDirectPlusAttachPreserved(pmComposer, `pm-${vp.label}`);
      const pmContext = await openModelMenuContext(page, pmComposer, {
        label: `pm-${vp.label}`,
      });
      expect(pmContext.source).toBe("model_menu");
      await expect(pmContext.surface.getByTestId("context-window-reading")).toBeVisible();
      await pmContext.close();

      await page.goto(`${server.url}/sessions/${encodeURIComponent(session.id)}`, {
        waitUntil: "networkidle",
      });
      const sessionComposer = page.locator(".message-box").first();
      await assertNoStandaloneComposerContextBetweenModelAndMic(
        sessionComposer,
        `session-${vp.label}`,
      );
      await assertStablePlusInputToolsMenu(sessionComposer, `session-${vp.label}`);
      const sessionContext = await openPlusContextDialog(page, sessionComposer, {
        label: `session-${vp.label}`,
      });
      expect(sessionContext.source).toBe("plus_extras");
      await expect(sessionContext.surface.getByTestId("context-window-reading")).toBeVisible();
      await expect(sessionContext.surface.getByTestId("session-compaction-controls")).toBeHidden();
      await sessionContext.surface.getByTestId("session-compaction-override").click();
      await expect(sessionContext.surface.getByTestId("context-compaction-source")).toBeVisible();
      await expect(sessionContext.surface.getByTestId("session-compaction-controls")).toBeVisible();
      await sessionContext.close();
      await assertModelMenuHasNoContext(page, sessionComposer, {
        label: `session-${vp.label}`,
      });

      const linkContext = await openPlusContextDialog(page, sessionComposer, {
        label: `session-settings-link-${vp.label}`,
      });
      await linkContext.surface.getByTestId("open-compaction-settings").click();
      await expect(page).toHaveURL(/\/settings\/general#compaction$/);
      await expect(page.getByTestId("global-compaction-setting")).toBeInViewport();
      await page.goBack();
      await expect(sessionComposer).toBeVisible();
    }

    await page.setViewportSize({ width: 1440, height: 900 });
    const sessionInput = page.locator(".message-box .message-body").first();
    await sessionInput.click();
    await page.keyboard.type("/", { delay: 10 });
    await expect(sessionInput).toHaveAttribute("aria-expanded", "true");
    await expect(page.getByRole("listbox")).toBeVisible();
    await sessionInput.press("Escape");
    await expect(page.getByRole("listbox")).toBeHidden();
    await page.keyboard.type(" 초안 @", { delay: 10 });
    await expect(sessionInput).toHaveValue("/ 초안 @");
    await expect(sessionInput).toHaveAttribute("aria-expanded", "true");
    await expect(page.getByRole("listbox")).toBeVisible();
    await sessionInput.press("Escape");
    await expect(page.getByRole("listbox")).toBeHidden();
    await expect(sessionInput).toHaveValue("/ 초안 @");
  } finally {
    await server.stop();
  }
});

test("bot composer moves standalone context into + extras and preserves live usage and compaction details", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    env: (base, env) => {
      const script = join(base, "bot-answer.mjs");
      writeFileSync(
        script,
        `import { readFileSync } from "node:fs";
readFileSync(0, "utf8");
const send = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
send({
  type: "system",
  subtype: "compact_boundary",
  compact_metadata: { trigger: "auto", pre_tokens: 118000 },
});
send({
  type: "result",
  subtype: "success",
  session_id: "s-bot-2245",
  result: "BOT-ANSWER-2245",
  usage: { input_tokens: 1234, output_tokens: 56 },
});
`,
      );
      const bin = join(base, "af-bin", "bot-context-2245");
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
    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    await call("POST", "/bots", {
      botId: "context-2245",
      slug: "context-2245",
      displayName: "context-2245",
      role: "assistant",
      agentHarness: "claude",
      model: discoveredModel,
    });

    const firstUsage = page.waitForResponse((response) => isBotUsageUrl(response.url()));
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}/bots/context-2245`);
    await firstUsage;

    const form = page.getByTestId("bot-run-form");
    let botUsageRequestCount = 0;
    page.on("request", (req) => {
      if (isBotUsageUrl(req.url())) botUsageRequestCount += 1;
    });

    for (const vp of [
      { label: "bot-wide-1440", width: 1440, height: 900 },
      { label: "bot-narrow-390", width: 390, height: 844 },
    ]) {
      await page.setViewportSize({ width: vp.width, height: vp.height });
      await assertNoStandaloneBotComposerContext(form, vp.label);
      await assertStablePlusInputToolsMenu(form, vp.label);
      const plusTrigger = form.locator(".message-tools button.message-attach").first();
      const countBeforePlus = botUsageRequestCount;
      await plusTrigger.click();
      const menu = page.getByRole("menu").last();
      await expect(menu).toBeVisible();
      await expect(menu.locator('[data-composer-picker="context"]')).toBeVisible();
      expect(botUsageRequestCount).toBe(countBeforePlus);
      await page.keyboard.press("Escape");
      await expect(menu).toBeHidden();
      await expect(plusTrigger).toBeFocused();

      const countBeforeOpenContext = botUsageRequestCount;
      const initialContext = await openPlusContextDialog(page, form, { label: vp.label });
      expect(initialContext.source).toBe("plus_extras");
      await expect(initialContext.surface.getByTestId("context-window-reading")).toHaveAttribute(
        "data-usage-status",
        "unknown",
      );
      expect(botUsageRequestCount - countBeforeOpenContext).toBeLessThanOrEqual(1);
      await initialContext.close();
    }

    await page.setViewportSize({ width: 1440, height: 900 });
    const usageRefresh = page.waitForResponse((response) => isBotUsageUrl(response.url()));
    await page.getByTestId("bot-run-prompt-input").fill("ASK-BOT-2245");
    await page.getByTestId("bot-run-submit-btn").click();
    await usageRefresh;

    await assertNoStandaloneBotComposerContext(form, "bot-after-run-1440");
    await assertStablePlusInputToolsMenu(form, "bot-after-run-1440");
    const observedContext = await openPlusContextDialog(page, form, {
      label: "bot-after-run-1440",
    });
    expect(observedContext.source).toBe("plus_extras");
    const reading = observedContext.surface.getByTestId("context-window-reading");
    await expect(reading).toHaveAttribute("data-usage-status", "observed");
    await expect(reading).toContainText("1.2K");
    await expect(observedContext.surface.getByTestId("context-compaction-source")).toHaveText(
      "Desk 직접 요약 (최근 20개 유지)",
    );
    await expect(observedContext.surface.getByTestId("context-compaction-policy")).toHaveText(
      "최근 20개 메시지 유지 · 전역 사용자 임계값 미적용",
    );
    await expect(observedContext.surface.getByTestId("context-compaction-counts")).toHaveText(
      "압축 횟수 · Desk 0 · 프로바이더 1 · 합계 1",
    );
    await observedContext.close();
  } finally {
    await server.stop();
  }
});
