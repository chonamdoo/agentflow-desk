import { existsSync, readFileSync, unlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { expectComposerValue } from "./support/composer";
import { startLoopbackProxy } from "./support/loopback-proxy";
import { startE2eServer } from "./support/server";

test("C10 1:1 bot instructions save/clear, live progress across SPA leave-return, UI readonly 403, and failure-resume owner separation", async ({
  page,
  browser,
}) => {
  test.setTimeout(90_000);
  let promptLogPath = "";
  let firstTurnGatePath = "";
  const server = await startE2eServer({
    env: (base, env) => {
      const withDiscovery = withClaudeDiscovery(base, env);
      promptLogPath = join(base, "c10-provider-prompts.jsonl");
      firstTurnGatePath = join(base, "c10-turn1.gate");
      writeFileSync(firstTurnGatePath, "hold", "utf8");
      const providerScript = join(base, "c10-fake-provider.mjs");
      const providerBin = join(base, "af-bin", "c10-fake-provider");
      const script = [
        'import { appendFileSync, existsSync, readFileSync } from "node:fs";',
        "const args = process.argv.slice(2);",
        "const stdin = readFileSync(0, 'utf8');",
        `const logPath = ${JSON.stringify(promptLogPath)};`,
        `const gatePath = ${JSON.stringify(firstTurnGatePath)};`,
        "const payload = JSON.stringify({ args, stdin });",
        'appendFileSync(logPath, payload + "\\n");',
        'const combined = args.join(" ") + "\\n" + stdin;',
        'if (combined.includes("TRIGGER_FAIL_C10") && !combined.includes("RESUME_TURN_C10")) {',
        '  process.stderr.write("synthetic provider failure\\n");',
        "  process.exit(1);",
        "}",
        'if (combined.includes("TURN_ONE_C10")) {',
        "  const deadline = Date.now() + 15000;",
        "  while (existsSync(gatePath) && Date.now() < deadline) {",
        "    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 100);",
        "  }",
        "}",
        'const hasTone = combined.includes("TONE_MARKER_C10");',
        'const hasInstr = combined.includes("BOT_INSTR_C10");',
        'const tag = hasTone && hasInstr ? "[TONE+INSTR]" : hasTone ? "[TONE_ONLY]" : "[NONE]";',
        'const text = "응답 확인 " + tag;',
        'process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "c10-fake-sess", result: text }) + "\\n");',
      ].join("\n");
      writeFileSync(providerScript, `${script}\n`, "utf8");
      const escaped = [process.execPath, providerScript]
        .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
        .join(" ");
      writeFileSync(providerBin, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });
      return {
        ...withDiscovery,
        AFDESK_TEST_PROVIDER_BIN: providerBin,
      };
    },
  });

  try {
    const authHeaders = { authorization: `Bearer ${server.token}` };
    const api = async (path: string, data: object | undefined, method = "POST") => {
      const res = await page.request.fetch(`${server.url}/api/${path}`, {
        method,
        ...(data !== undefined ? { data } : {}),
        headers: authHeaders,
      });
      expect(res.ok(), `${method} ${path}: ${res.status()}`).toBe(true);
      return res.json();
    };

    await api("setup/complete", {});
    await api(
      "settings",
      {
        providers: {
          allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
        },
      },
      "PATCH",
    );

    const botId = "c10-bot";
    await api("bots", {
      botId,
      slug: botId,
      displayName: "C10 Assistant",
      role: "초기 역할",
      agentHarness: "claude",
      model: discoveredModel,
      instructionsMd: "초기 지침",
    });

    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots/${botId}`);
    await expect(page.getByTestId("bot-thread-view")).toBeVisible();

    await page.getByTestId("ambient-actions").click();
    await page.getByTestId("toggle-inspector-btn").click();
    const personaPanel = page.getByTestId("bot-c10-persona-panel");
    await expect(personaPanel).toBeVisible();
    await expect(page.getByTestId("bot-c10-user-instructions-scope")).toContainText(
      "INSTRUCTIONS.md",
    );

    const panelMetrics = await personaPanel.evaluate((el) => ({
      width: el.getBoundingClientRect().width,
      height: el.getBoundingClientRect().height,
      scrollWidth: el.scrollWidth,
      clientWidth: el.clientWidth,
    }));
    expect(panelMetrics.width).toBeGreaterThan(150);
    expect(panelMetrics.height).toBeGreaterThan(200);
    expect(panelMetrics.scrollWidth).toBeLessThanOrEqual(panelMetrics.clientWidth + 1);

    await page.getByTestId("bot-c10-role-input").fill("C10 릴리스 검증관");
    await page.getByTestId("bot-c10-instructions-input").fill("BOT_INSTR_C10 전용 지침");
    await page.getByTestId("bot-c10-persona-save-btn").click();
    await expect(page.getByTestId("bot-c10-persona-saved")).toBeVisible();

    await page.getByTestId("bot-c10-tone-filename").fill("c10-tone.md");
    await page.getByTestId("bot-c10-tone-content").fill("항상 TONE_MARKER_C10 표식을 포함하세요.");
    await page.getByTestId("bot-c10-tone-save-btn").click();
    await expect(page.getByTestId("bot-c10-tone-saved")).toContainText("c10-tone.md");

    const input = page.getByTestId("bot-run-prompt-input");
    await input.fill("TURN_ONE_C10 첫 질문");
    await page.getByTestId("bot-run-submit-btn").click();

    const firstProgress = page.getByTestId("bot-chat-progress");
    await expect(firstProgress).toBeVisible({ timeout: 10_000 });
    await expect(firstProgress).toBeInViewport({ ratio: 0.5 });
    await page.getByTestId("bot-c10-global-settings-link").click();
    await expect(page).toHaveURL(/\/settings/);
    await expect(page.getByTestId("settings-shell")).toBeVisible();

    await page.goBack();
    await expect(page).toHaveURL(new RegExp(`/bots/${botId}`));
    const returnedProgress = page.getByTestId("bot-chat-progress");
    await expect(returnedProgress).toBeVisible({ timeout: 10_000 });
    await expect(returnedProgress).toBeInViewport({ ratio: 0.5 });
    await expect(page.getByTestId("bot-chat-working")).toHaveCount(0);
    await expect(returnedProgress).toHaveAttribute("data-progress-phase", /.+/);
    await expect(returnedProgress).toContainText(/응답 생성|진행 중|작업 폴더/);
    await expect(returnedProgress).toContainText(/\d+(초|s)|\d+:\d+/);

    if (existsSync(firstTurnGatePath)) {
      unlinkSync(firstTurnGatePath);
    }

    await expect(page.getByTestId("bot-runs-list")).toContainText("응답 확인 [TONE+INSTR]", {
      timeout: 20_000,
    });
    await expect(page.getByTestId("bot-chat-progress")).toBeHidden();
    await expect(page.getByTestId("bot-chat-working")).toBeHidden();

    const firstAssistant = page
      .locator('[data-testid^="bot-chat-msg-"][data-message-role="assistant"]')
      .last();
    await expect(firstAssistant).toHaveAttribute("data-message-owner", botId);
    await expect(firstAssistant).toHaveAttribute("data-message-phase", "done");
    await expect(firstAssistant).toHaveAttribute("data-coding-run-complete", "false");
    await expect(firstAssistant.locator('[data-testid^="bot-chat-msg-time-"]')).not.toBeEmpty();
    await expect(firstAssistant).toBeInViewport({ ratio: 0.5 });

    const firstPromptLines = readFileSync(promptLogPath, "utf8").trim().split("\n");
    expect(firstPromptLines.at(-1)).toContain("C10 릴리스 검증관");
    expect(firstPromptLines.at(-1)).toContain("BOT_INSTR_C10");
    expect(firstPromptLines.at(-1)).toContain("TONE_MARKER_C10");

    const menu = page.getByTestId("ambient-actions");
    await expect(menu).toHaveAttribute("aria-expanded", /^(true|false)$/);
    const inspector = page.getByTestId("bot-inspector");
    if (!(await inspector.isVisible())) {
      await menu.click();
      await page.getByTestId("toggle-inspector-btn").click();
    }
    await expect(inspector).toBeVisible();
    await expect(page.getByTestId("bot-c10-persona-panel")).toBeVisible();
    await page.getByTestId("bot-c10-instructions-input").fill("");
    await page.getByTestId("bot-c10-persona-save-btn").click();
    await expect(page.getByTestId("bot-c10-persona-saved")).toContainText("비우기를 완료");

    const botAfterClear = await api(`bots/${botId}`, undefined, "GET");
    expect((botAfterClear.bot?.instructionsMd ?? "").trim()).toBe("");

    await input.fill("AFTER_CLEAR_C10 두번째 질문");
    await page.getByTestId("bot-run-submit-btn").click();
    await expect(page.getByTestId("bot-runs-list")).toContainText("응답 확인 [TONE_ONLY]", {
      timeout: 20_000,
    });
    const afterClearLines = readFileSync(promptLogPath, "utf8").trim().split("\n");
    expect(afterClearLines.length).toBeGreaterThan(firstPromptLines.length);
    const clearedTurnPrompt = afterClearLines.at(-1) ?? "";
    expect(clearedTurnPrompt).not.toContain("BOT_INSTR_C10");
    expect(clearedTurnPrompt).toContain("TONE_MARKER_C10");

    const { code } = await api("network/mobile-pair", {
      scope: "mobile:readonly",
      allowLoopback: true,
    });
    const { boundHost, sessionToken } = await api("auth/pair/exchange", {
      code,
      deviceName: "C10Reader",
      scope: "mobile:readonly",
    });
    const roContext = await browser.newContext({
      extraHTTPHeaders: { authorization: `Bearer ${sessionToken}` },
    });
    try {
      const roPage = await roContext.newPage();
      await roPage.goto(`http://${boundHost}/bots/${botId}`);
      await expect(roPage.getByTestId("bot-thread-view")).toBeVisible({ timeout: 15_000 });
      await roPage.getByTestId("ambient-actions").click();
      await roPage.getByTestId("toggle-inspector-btn").click();
      await expect(roPage.getByTestId("bot-c10-persona-panel")).toBeVisible();

      await roPage.getByTestId("bot-c10-tone-content").fill("읽기 전용 권한으로 덮어쓰기 시도");
      const roToneResp = roPage.waitForResponse(
        (res) => res.request().method() === "PUT" && res.url().includes(`/api/bots/${botId}/tone`),
      );
      await roPage.getByTestId("bot-c10-tone-save-btn").click();
      expect((await roToneResp).status()).toBe(403);
      await expect(roPage.getByTestId("bot-c10-tone-error")).toBeVisible();
      await expect(roPage.getByTestId("bot-c10-tone-saved")).toBeHidden();
      await expect(roPage.getByTestId("bot-c10-tone-save-btn")).toBeDisabled();
      await expect(roPage.getByTestId("bot-c10-role-input")).toBeDisabled();
      await expect(roPage.getByTestId("bot-c10-persona-save-btn")).toBeDisabled();

      await roPage.reload();
      await expect(roPage.getByTestId("bot-thread-view")).toBeVisible({ timeout: 15_000 });
      await roPage.getByTestId("ambient-actions").click();
      await roPage.getByTestId("toggle-inspector-btn").click();
      await roPage.getByTestId("bot-c10-role-input").fill("무권한 역할 변경 시도");
      const roPatchResp = roPage.waitForResponse(
        (res) => res.request().method() === "PATCH" && res.url().endsWith(`/api/bots/${botId}`),
      );
      await roPage.getByTestId("bot-c10-persona-save-btn").click();
      expect((await roPatchResp).status()).toBe(403);
      await expect(roPage.getByTestId("bot-c10-persona-error")).toBeVisible();
      await expect(roPage.getByTestId("bot-c10-persona-saved")).toBeHidden();
    } finally {
      await roContext.close();
    }
    const toneAfterRo = await api(`bots/${botId}/tone`, undefined, "GET");
    expect(toneAfterRo.tone.fileName).toBe("c10-tone.md");

    await input.fill("TRIGGER_FAIL_C10 실패 유도");
    await page.getByTestId("bot-run-submit-btn").click();
    await expect(
      page.locator('[data-testid^="bot-chat-msg-"][data-message-phase="failed"]'),
    ).toHaveCount(1, { timeout: 20_000 });

    await input.fill("RESUME_TURN_C10 재개 질문");
    await page.getByTestId("bot-run-submit-btn").click();
    await expect(
      page.locator(
        '[data-testid^="bot-chat-msg-"][data-message-phase="done"][data-message-role="assistant"]',
      ),
    ).toHaveCount(3, { timeout: 20_000 });

    const doneMessages = page.locator(
      '[data-testid^="bot-chat-msg-"][data-message-role="assistant"][data-message-phase="done"]',
    );
    await expect(doneMessages.last()).toHaveAttribute("data-message-owner", botId);
    await expect(doneMessages.last()).toContainText("응답 확인 [TONE_ONLY]");
    await expect(doneMessages.last()).toBeInViewport({ ratio: 0.5 });
    expect(pageErrors).toEqual([]);
  } finally {
    await server.stop();
  }
});

test("C10 1:1 offline keeps the draft and sends once on explicit retry; revoked token 401 has zero side effects", async ({
  page,
  browser,
}) => {
  test.setTimeout(90_000);
  let promptLogPath = "";
  const server = await startE2eServer({
    env: (base, env) => {
      const withDiscovery = withClaudeDiscovery(base, env);
      promptLogPath = join(base, "c10-net-prompts.jsonl");
      const providerScript = join(base, "c10-net-provider.mjs");
      const providerBin = join(base, "af-bin", "c10-net-provider");
      const script = [
        'import { appendFileSync, readFileSync } from "node:fs";',
        "const args = process.argv.slice(2);",
        "const stdin = readFileSync(0, 'utf8');",
        `appendFileSync(${JSON.stringify(promptLogPath)}, JSON.stringify({ args, stdin }) + "\\n");`,
        'process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "c10-net-sess", result: "네트워크 응답 완료" }) + "\\n");',
      ].join("\n");
      writeFileSync(providerScript, `${script}\n`, "utf8");
      const escaped = [process.execPath, providerScript]
        .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
        .join(" ");
      writeFileSync(providerBin, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });
      return { ...withDiscovery, AFDESK_TEST_PROVIDER_BIN: providerBin };
    },
  });

  try {
    const authHeaders = { authorization: `Bearer ${server.token}` };
    const api = async (path: string, data: object | undefined, method = "POST") => {
      const res = await page.request.fetch(`${server.url}/api/${path}`, {
        method,
        ...(data !== undefined ? { data } : {}),
        headers: authHeaders,
      });
      expect(res.ok(), `${method} ${path}: ${res.status()}`).toBe(true);
      return res.json();
    };
    const promptLines = () =>
      existsSync(promptLogPath)
        ? readFileSync(promptLogPath, "utf8").trim().split("\n").filter(Boolean)
        : [];
    const botId = "c10-net-bot";
    const storedWith = async (marker: string) => {
      const body = await api(`bots/${botId}/messages?limit=50`, undefined, "GET");
      return (body.messages as unknown[]).filter((m) => JSON.stringify(m).includes(marker)).length;
    };
    const storedIds = async () => {
      const body = await api(`bots/${botId}/messages?limit=50`, undefined, "GET");
      return (body.messages as { messageId: string }[]).map((m) => m.messageId).sort();
    };

    await api("setup/complete", {});
    await api(
      "settings",
      {
        providers: {
          allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
        },
      },
      "PATCH",
    );
    await api("bots", {
      botId,
      slug: botId,
      displayName: "C10 Network",
      role: "네트워크 검증",
      agentHarness: "claude",
      model: discoveredModel,
      instructionsMd: "짧게 답하세요.",
    });

    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    const sendPosts: string[] = [];
    page.on("request", (req) => {
      const path = new URL(req.url()).pathname;
      if (
        req.method() === "POST" &&
        (path === `/api/bots/${botId}/messages` || path === `/api/bots/${botId}/runs`)
      ) {
        sendPosts.push(req.postData() ?? "");
      }
    });

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots/${botId}`);
    await expect(page.getByTestId("bot-thread-view")).toBeVisible();

    const input = page.getByTestId("bot-run-prompt-input");
    const submit = page.getByTestId("bot-run-submit-btn");
    const offlineDraft = "OFFLINE_C10 오프라인 초안";
    await input.fill(offlineDraft);
    await expect(submit).toBeEnabled();

    await page.context().setOffline(true);
    await expect(submit).toBeDisabled();
    await input.press("Enter");
    await expectComposerValue(input, offlineDraft);
    expect(sendPosts).toEqual([]);
    expect(promptLines()).toEqual([]);
    expect(await storedWith("OFFLINE_C10")).toBe(0);

    await page.context().setOffline(false);
    await expect(submit).toBeEnabled();
    await expectComposerValue(input, offlineDraft);
    expect(sendPosts).toEqual([]);

    const retried = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        new URL(res.url()).pathname === `/api/bots/${botId}/messages`,
    );
    await submit.click();
    expect((await retried).status()).toBe(201);
    await expect(page.getByTestId("bot-runs-list")).toContainText("네트워크 응답 완료", {
      timeout: 20_000,
    });
    await expectComposerValue(input, "");
    expect(sendPosts).toHaveLength(1);
    expect(JSON.parse(sendPosts[0] ?? "{}").content).toBe(offlineDraft);
    expect(await storedWith("OFFLINE_C10")).toBe(1);
    expect(promptLines().filter((line) => line.includes("OFFLINE_C10"))).toHaveLength(1);

    const { code } = await api("network/mobile-pair", {
      scope: "mobile:standard",
      allowLoopback: true,
    });
    const { boundHost, sessionToken, sessionId } = await api("auth/pair/exchange", {
      code,
      deviceName: "C10Revoked",
      scope: "mobile:standard",
    });
    expect(sessionId).toBeTruthy();
    const deviceContext = await browser.newContext({
      extraHTTPHeaders: { authorization: `Bearer ${sessionToken}` },
    });
    const proxy = await startLoopbackProxy({
      target: `http://${boundHost}`,
      onRequest: async ({ method, pathname }) => {
        if (method === "POST" && pathname === `/api/bots/${botId}/messages`) {
          await api(`network/devices/${encodeURIComponent(sessionId)}`, undefined, "DELETE");
        }
        return undefined;
      },
    });
    try {
      const devicePage = await deviceContext.newPage();
      const devicePageErrors: string[] = [];
      devicePage.on("pageerror", (err) => devicePageErrors.push(err.message));
      const devicePosts: string[] = [];
      devicePage.on("request", (req) => {
        const path = new URL(req.url()).pathname;
        if (
          req.method() === "POST" &&
          (path === `/api/bots/${botId}/messages` || path === `/api/bots/${botId}/runs`)
        ) {
          devicePosts.push(req.postData() ?? "");
        }
      });
      await devicePage.goto(`${proxy.origin}/bots/${botId}`);
      await expect(devicePage.getByTestId("bot-thread-view")).toBeVisible({ timeout: 15_000 });
      const deviceInput = devicePage.getByTestId("bot-run-prompt-input");
      const deviceSubmit = devicePage.getByTestId("bot-run-submit-btn");
      const revokedDraft = "REVOKED_C10 철회 뒤 전송 시도";
      await deviceInput.fill(revokedDraft);
      await expect(deviceSubmit).toBeEnabled();

      const promptCountBeforeRevoke = promptLines().length;
      const idsBeforeRevoke = await storedIds();
      expect(idsBeforeRevoke.length).toBeGreaterThan(0);

      const denied = devicePage.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          new URL(res.url()).pathname === `/api/bots/${botId}/messages`,
      );
      await deviceSubmit.click();
      const deniedResponse = await denied;
      expect(deniedResponse.status()).toBe(401);
      expect(JSON.parse(deniedResponse.request().postData() ?? "{}").content).toBe(revokedDraft);
      await expect(devicePage.getByTestId("unauthorized")).toBeVisible({ timeout: 10_000 });
      await expect(devicePage.getByTestId("bot-run-prompt-input")).toHaveCount(0);
      await expect(devicePage.getByText(/^(오프라인|Offline)$/)).toHaveCount(0);
      expect(devicePosts).toHaveLength(1);
      expect(JSON.parse(devicePosts[0] ?? "{}").content).toBe(revokedDraft);
      expect(devicePageErrors).toEqual([]);
      expect(await storedIds()).toEqual(idsBeforeRevoke);
      expect(await storedWith("REVOKED_C10")).toBe(0);
      expect(promptLines()).toHaveLength(promptCountBeforeRevoke);
      expect(promptLines().filter((line) => line.includes("REVOKED_C10"))).toEqual([]);
    } finally {
      await deviceContext.close();
      await proxy.close();
    }

    expect(await storedWith("OFFLINE_C10")).toBe(1);
    expect(sendPosts).toHaveLength(1);
    expect(pageErrors).toEqual([]);
  } finally {
    await server.stop();
  }
});
