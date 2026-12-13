import { existsSync, readFileSync, unlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

test("C10 1:1 bot role/instructions/tone injection, leave-before-first-reply return, failure-resume owner separation, and readonly rejection", async ({
  page,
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
        "  const deadline = Date.now() + 8000;",
        "  while (existsSync(gatePath) && Date.now() < deadline) {",
        "    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 100);",
        "  }",
        "}",
        'const hasTone = combined.includes("TONE_MARKER_C10");',
        'const hasInstr = combined.includes("BOT_INSTR_C10");',
        'const text = hasTone && hasInstr ? "응답 확인 [TONE_MARKER_C10]" : "지침 누락";',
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
    const api = async (path: string, data: object, method = "POST") => {
      const res = await page.request.fetch(`${server.url}/api/${path}`, {
        method,
        data,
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

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots/${botId}`);
    await expect(page.getByTestId("bot-thread-view")).toBeVisible();

    await page.getByTestId("toggle-inspector-btn").click();
    await expect(page.getByTestId("bot-c10-persona-panel")).toBeVisible();
    await expect(page.getByTestId("bot-c10-user-instructions-scope")).toContainText(
      "INSTRUCTIONS.md",
    );

    await page.getByTestId("bot-c10-role-input").fill("C10 릴리스 검증관");
    await page.getByTestId("bot-c10-instructions-input").fill("BOT_INSTR_C10 전용 지침");
    await page.getByTestId("bot-c10-persona-save-btn").click();
    await expect(page.getByTestId("bot-c10-persona-saved")).toBeVisible();

    await page.getByTestId("bot-c10-tone-filename").fill("c10-tone.md");
    await page.getByTestId("bot-c10-tone-content").fill("항상 TONE_MARKER_C10 표식을 포함하세요.");
    await page.getByTestId("bot-c10-tone-save-btn").click();
    await expect(page.getByTestId("bot-c10-tone-saved")).toContainText("c10-tone.md");

    const { code } = await api("network/mobile-pair", {
      scope: "mobile:readonly",
      allowLoopback: true,
    });
    const { boundHost, sessionToken } = await api("auth/pair/exchange", {
      code,
      deviceName: "C10Reader",
      scope: "mobile:readonly",
    });
    const roHeaders = {
      authorization: `Bearer ${sessionToken}`,
      "content-type": "application/json",
    };
    const roToneRes = await fetch(`http://${boundHost}/api/bots/${botId}/tone`, {
      method: "PUT",
      headers: roHeaders,
      body: JSON.stringify({ fileName: "ro.md", content: "unauthorized" }),
    });
    expect(roToneRes.status).toBe(403);
    const toneAfterRo = await api(`bots/${botId}/tone`, {}, "GET");
    expect(toneAfterRo.tone.fileName).toBe("c10-tone.md");

    const input = page.getByTestId("bot-run-prompt-input");
    await input.fill("TURN_ONE_C10 첫 질문");
    await page.getByTestId("bot-run-submit-btn").click();

    await page.goto(`${server.url}/settings`);
    await expect(page).toHaveURL(/\/settings/);

    if (existsSync(firstTurnGatePath)) {
      unlinkSync(firstTurnGatePath);
    }

    await page.goto(`${server.url}/bots/${botId}`);
    await expect(page.getByTestId("bot-runs-list")).toContainText("응답 확인 [TONE_MARKER_C10]", {
      timeout: 20_000,
    });

    const assistantMsg = page
      .locator('[data-testid^="bot-chat-msg-"][data-message-role="assistant"]')
      .last();
    await expect(assistantMsg).toHaveAttribute("data-message-owner", botId);
    await expect(assistantMsg).toHaveAttribute("data-message-phase", "done");
    await expect(assistantMsg).toHaveAttribute("data-coding-run-complete", "false");
    await expect(assistantMsg.locator('[data-testid^="bot-chat-msg-time-"]')).not.toBeEmpty();

    const promptLog = readFileSync(promptLogPath, "utf8");
    expect(promptLog).toContain("C10 릴리스 검증관");
    expect(promptLog).toContain("BOT_INSTR_C10");
    expect(promptLog).toContain("TONE_MARKER_C10");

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
    ).toHaveCount(2, { timeout: 20_000 });

    const doneMessages = page.locator(
      '[data-testid^="bot-chat-msg-"][data-message-role="assistant"][data-message-phase="done"]',
    );
    await expect(doneMessages.last()).toHaveAttribute("data-message-owner", botId);
    await expect(doneMessages.last()).toContainText("응답 확인 [TONE_MARKER_C10]");
    expect(pageErrors).toEqual([]);
  } finally {
    await server.stop();
  }
});
