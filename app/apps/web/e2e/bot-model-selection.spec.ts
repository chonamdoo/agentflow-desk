import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

const ALT_MODEL = "claude-sonnet-4-6";

test.use({ locale: "ko-KR" });

test("1:1 bot model picker discovers models, sends one-shot modelSelection without patching or leaking, and keeps one right-aligned row", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const modelLog = test.info().outputPath("provider-models.log");
  writeFileSync(modelLog, "");
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      const binDir = join(base, "af-bin");
      const claudeBin = join(binDir, "claude");
      const discoveryBin = join(binDir, "claude-discovery");
      const provider = join(binDir, "model-selection-provider");
      const models = [
        {
          value: discoveredModel,
          displayName: "Discovered Claude Default",
          supportedEffortLevels: ["high", "max"],
        },
        {
          value: ALT_MODEL,
          displayName: "Discovered Claude Alt",
          supportedEffortLevels: ["high", "max"],
        },
      ];
      const discovery = JSON.stringify({
        type: "control_response",
        response: { subtype: "success", request_id: "req_1", response: { models } },
      });
      const escapedProvider = provider.replaceAll("'", "'\\''");
      const claudeScript = [
        "#!/bin/sh",
        'if [ "$1" = "--version" ]; then',
        "  echo '2.1.300 (Claude Code)'",
        "  exit 0",
        "fi",
        'if [ "$1" = "auth" ]; then',
        `  echo '{"loggedIn":true,"authMethod":"oauth","subscriptionType":"pro","email":"e2e@example.invalid"}'`,
        "  exit 0",
        "fi",
        'if [ "${0##*/}" = "claude-discovery" ]; then',
        "  read -r line",
        `  echo '${discovery}'`,
        "  exit 0",
        "fi",
        `exec '${escapedProvider}' "$@"`,
        "",
      ].join("\n");
      for (const bin of [claudeBin, discoveryBin]) {
        writeFileSync(bin, claudeScript, { mode: 0o755 });
      }
      const log = modelLog.replaceAll("'", "'\\''");
      writeFileSync(
        provider,
        `#!/bin/sh\nmodel=""\nwhile [ "$#" -gt 0 ]; do\n  case "$1" in\n    --model|-m) model="$2"; shift ;;\n    --model=*) model="\${1#--model=}" ;;\n  esac\n  shift\ndone\ncat >/dev/null\nprintf '%s\\n' "\${model:-default}" >> '${log}'\nprintf '{"type":"result","subtype":"success","session_id":"s-model","result":"ANSWER:%s","usage":{"input_tokens":120,"output_tokens":24}}\\n' "\${model:-default}"\n`,
        { mode: 0o755 },
      );
      const out: NodeJS.ProcessEnv = {};
      for (const [key, value] of Object.entries(env)) {
        const lower = key.toLowerCase();
        if (
          lower === "path" ||
          key === "AF_STATE_ROOT" ||
          key === "AF_HOME" ||
          key === "AFDESK_DISABLE_LIVE_MODEL_DISCOVERY"
        ) {
          continue;
        }
        out[key] = value;
      }
      return {
        ...out,
        PATH: [binDir, "/usr/bin", "/bin"].join(":"),
        AFDESK_ISOLATED_BIN_DIR: binDir,
        AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
        AFDESK_TEST_DISCOVERY_BIN_CLAUDE: discoveryBin,
        AFDESK_TEST_DISCOVERY_BIN_CODEX: join(base, "absent"),
        AFDESK_TEST_DISCOVERY_BIN_AGY: join(base, "absent"),
        AFDESK_TEST_PROVIDER_BIN: provider,
      };
    },
  });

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
    const usedModels = () => readFileSync(modelLog, "utf8").trim().split(/\r?\n/).filter(Boolean);
    type BotMessageRow = {
      messageId: string;
      role: string;
      phase?: string;
      content?: string;
      reason?: unknown;
      failureReason?: unknown;
      error?: unknown;
      errorCode?: unknown;
    };
    const waitReply = async (botId: string, prevId: string | null) => {
      let matched: BotMessageRow | undefined;
      await expect
        .poll(
          async () => {
            const res = await call("GET", `/bots/${encodeURIComponent(botId)}/messages`);
            const rows = (res.messages ?? res.items ?? []) as BotMessageRow[];
            const last = rows
              .filter((r) => r.role === "assistant" && r.messageId !== prevId)
              .at(-1);
            if (
              !last ||
              (last.phase !== "done" &&
                last.phase !== "failed" &&
                last.phase !== "error" &&
                last.phase !== "cancelled" &&
                last.phase !== "canceled")
            ) {
              return null;
            }
            matched = last;
            return last.phase;
          },
          { timeout: 20_000 },
        )
        .not.toBeNull();
      if (!matched) throw new Error(`Missing assistant reply for ${botId}`);
      if (matched.phase !== "done") {
        const rawReason =
          matched.reason ??
          matched.failureReason ??
          matched.error ??
          matched.errorCode ??
          matched.content;
        const reason =
          typeof rawReason === "string"
            ? rawReason
            : rawReason
              ? JSON.stringify(rawReason)
              : "unknown";
        throw new Error(`Bot ${botId} reply failed with phase=${matched.phase}: ${reason}`);
      }
      return matched;
    };

    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    const status = (await call("GET", "/setup/status?refresh=1")) as {
      checks: Array<{ id: string; installed: boolean; loggedIn: boolean | null; state: string }>;
    };
    expect(status.checks.find((check) => check.id === "claude")).toMatchObject({
      id: "claude",
      installed: true,
      loggedIn: true,
      state: "ok",
    });
    const refreshed = (await call("POST", "/providers/claude/refresh-models", {})) as {
      id: string;
      models: Array<{ id: string }>;
    };
    expect(refreshed.id).toBe("claude");
    expect(refreshed.models.map((m) => m.id)).toEqual(
      expect.arrayContaining([discoveredModel, ALT_MODEL]),
    );
    await call("PATCH", "/settings", {
      providers: {
        allowlist: [discoveredModel, ALT_MODEL].map((model) => ({
          provider: "claude",
          account: "default",
          model,
        })),
      },
    });
    for (const [botId, displayName] of [
      ["model-bot", "Model Bot"],
      ["other-bot", "Other Bot"],
    ] as const) {
      await call("POST", "/bots", {
        botId,
        slug: botId,
        displayName,
        role: "assistant",
        agentHarness: "claude",
        model: discoveredModel,
      });
    }
    const initialBot = await call("GET", "/bots/model-bot");
    const catalog = (await call("GET", "/bots/model-bot/chat-models")) as {
      models: Array<{ provider: string; accountId: string; model: string; label: string }>;
    };
    const returnedModelIds = (catalog.models ?? [])
      .map((m) => (typeof m.model === "string" ? m.model.replace(/[^\w.:/-]+/g, "_") : ""))
      .filter(Boolean);
    const altOption = catalog.models.find((m) => m.provider === "claude" && m.model === ALT_MODEL);
    expect(
      altOption,
      `Expected ${ALT_MODEL} in /bots/model-bot/chat-models; returned model IDs: [${returnedModelIds.join(", ")}]`,
    ).toBeDefined();
    expect(altOption?.accountId && altOption?.label).toBeTruthy();
    if (!altOption)
      throw new Error(`Missing ${ALT_MODEL}; returned model IDs: [${returnedModelIds.join(", ")}]`);

    const forbidden: string[] = [];
    let browserChatModelsOk = false;
    page.on("request", (req) => {
      const p = new URL(req.url()).pathname;
      if (
        (req.method() === "PATCH" && p.startsWith("/api/bots/")) ||
        (req.method() === "POST" && /^\/api\/bots\/[^/]+\/runs$/.test(p))
      ) {
        forbidden.push(`${req.method()} ${p}`);
      }
    });
    page.on("response", (res) => {
      if (
        res.request().method() === "GET" &&
        new URL(res.url()).pathname === "/api/bots/model-bot/chat-models" &&
        res.status() === 200
      )
        browserChatModelsOk = true;
    });

    await page.setViewportSize({ width: 320, height: 740 });
    await page.goto(`${server.url}/bots/model-bot`);
    const form = page.getByTestId("bot-run-form");
    await expect(form).toBeVisible({ timeout: 15_000 });
    await expect(form.getByTestId("bot-run-prompt-input")).toBeFocused({ timeout: 15_000 });
    const initialTools = form.locator(".message-tools").first();
    for (const loc of [
      form,
      initialTools.locator('button[data-composer-picker="model"]'),
      initialTools.locator(".message-voice button"),
      initialTools.locator("button[data-composer-submit], button[data-composer-stop]"),
    ]) {
      await expect(loc).toBeInViewport({ ratio: 1 });
    }

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/bots/model-bot`);
    await expect(form).toBeVisible({ timeout: 15_000 });

    const checkWidth = async (width: number) => {
      await page.setViewportSize({ width, height: 800 });
      const tools = form.locator(".message-tools").first();
      const plus = tools.locator("button.message-attach");
      const model = tools.locator('button[data-composer-picker="model"]');
      const mic = tools.locator(".message-voice button");
      const send = tools.locator("button[data-composer-submit], button[data-composer-stop]");
      for (const loc of [plus, model, mic, send]) {
        await expect(loc).toHaveCount(1);
        await expect(loc).toBeVisible();
      }
      await expect(model).toBeEnabled();
      await expect(tools.locator(":scope > span[title]")).toHaveCount(0);
      const [bar, p, m, v, s] = await Promise.all([
        tools.boundingBox(),
        plus.boundingBox(),
        model.boundingBox(),
        mic.boundingBox(),
        send.boundingBox(),
      ]);
      if (!bar || !p || !m || !v || !s) throw new Error(`Missing toolbar box at ${width}`);
      expect(p.x).toBeGreaterThanOrEqual(bar.x - 1);
      expect(s.x + s.width).toBeLessThanOrEqual(bar.x + bar.width + 1);
      for (const [a, b] of [
        [p, m],
        [m, v],
        [v, s],
      ] as const)
        expect(a.x + a.width).toBeLessThanOrEqual(b.x + 1);
      expect(v.x - (m.x + m.width)).toBeLessThanOrEqual(24);
      expect(s.x - (v.x + v.width)).toBeLessThanOrEqual(24);
      for (const box of [m, v, s])
        expect(Math.abs(box.y + box.height / 2 - (p.y + p.height / 2))).toBeLessThanOrEqual(4);
      if (width >= 1280) {
        expect(m.x - (p.x + p.width)).toBeGreaterThan(100);
        expect(bar.x + bar.width - (s.x + s.width)).toBeLessThanOrEqual(24);
      }
      await page.screenshot({ path: test.info().outputPath(`composer-${width}.png`) });
    };
    const pickModel = async (label: string) => {
      const trigger = form.locator('button[data-composer-picker="model"]');
      await expect(trigger).toBeEnabled();
      await trigger.click();
      const menu = page.getByRole("menu");
      await expect(menu).toBeVisible({ timeout: 10_000 });
      const item = menu.getByRole("menuitem").filter({ hasText: label });
      await expect(item).toHaveCount(1, { timeout: 10_000 });
      await expect(item).toBeVisible({ timeout: 10_000 });
      await item.click();
    };
    const sendMessage = async (botId: string, text: string) => {
      const msgPath = `/api/bots/${encodeURIComponent(botId)}/messages`;
      const [res] = await Promise.all([
        page.waitForResponse(
          (r) => r.request().method() === "POST" && new URL(r.url()).pathname === msgPath,
          { timeout: 15_000 },
        ),
        form
          .getByTestId("bot-run-prompt-input")
          .fill(text)
          .then(() => form.getByTestId("bot-run-submit-btn").click()),
      ]);
      expect(res.status()).toBe(201);
      return res.request().postDataJSON() as Record<string, unknown>;
    };
    const assertDefaultTurn = (
      payload: Record<string, unknown>,
      reply: { content?: string },
      callIndex: number,
    ) => {
      expect(payload.modelSelection ?? null).toBeNull();
      expect(reply.content ?? "").toContain("ANSWER:");
      expect(reply.content ?? "").not.toContain(ALT_MODEL);
      expect(usedModels()[callIndex]).not.toBe(ALT_MODEL);
    };

    await checkWidth(1280);
    await checkWidth(360);
    await page.setViewportSize({ width: 1280, height: 800 });
    await pickModel(altOption.label);
    await expect.poll(() => browserChatModelsOk, { timeout: 10_000 }).toBe(true);

    const selected = await sendMessage("model-bot", "ASK-SELECTED");
    expect(selected.modelSelection).toMatchObject({
      provider: altOption.provider,
      accountId: altOption.accountId,
      model: altOption.model,
    });
    const firstReply = await waitReply("model-bot", null);
    expect(firstReply.content ?? "").toContain(`ANSWER:${ALT_MODEL}`);
    expect(usedModels()).toEqual([ALT_MODEL]);

    const nextPayload = await sendMessage("model-bot", "ASK-NEXT");
    assertDefaultTurn(nextPayload, await waitReply("model-bot", firstReply.messageId), 1);

    await page.reload();
    await expect(form).toBeVisible({ timeout: 15_000 });
    await expect(page.getByText(`ANSWER:${ALT_MODEL}`)).toBeVisible({ timeout: 15_000 });
    const botAfter = await call("GET", "/bots/model-bot");
    expect([
      botAfter.bot?.model,
      botAfter.providerBinding?.model,
      botAfter.providerPreference?.model,
    ]).toEqual([
      initialBot.bot?.model,
      initialBot.providerBinding?.model,
      initialBot.providerPreference?.model,
    ]);
    await pickModel(altOption.label);
    const otherLink = page.locator('a[href="/bots/other-bot"]').first();
    await expect(otherLink).toBeVisible({ timeout: 15_000 });
    await otherLink.click();
    await expect(page).toHaveURL(/\/bots\/other-bot(?:$|\?)/);
    await expect(form).toBeVisible({ timeout: 15_000 });
    const otherPayload = await sendMessage("other-bot", "ASK-OTHER");
    assertDefaultTurn(otherPayload, await waitReply("other-bot", null), 2);
    expect(forbidden).toEqual([]);
  } finally {
    await server.stop();
  }
});

test("1:1 bot target project picker sends selected projectId on first and follow-up turns", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      const binDir = join(base, "af-bin");
      const claudeBin = join(binDir, "claude");
      const provider = join(binDir, "project-picker-provider");
      const escapedProvider = provider.replaceAll("'", "'\\''");
      writeFileSync(
        claudeBin,
        [
          "#!/bin/sh",
          'if [ "$1" = "--version" ]; then echo "2.1.300 (Claude Code)"; exit 0; fi',
          `if [ "$1" = "auth" ]; then echo '{"loggedIn":true,"authMethod":"oauth","subscriptionType":"pro","email":"e2e@example.invalid"}'; exit 0; fi`,
          `exec '${escapedProvider}' "$@"`,
          "",
        ].join("\n"),
        { mode: 0o755 },
      );
      writeFileSync(
        provider,
        `#!/bin/sh\ncat >/dev/null\nprintf '{"type":"result","subtype":"success","session_id":"s-proj","result":"OK","usage":{"input_tokens":10,"output_tokens":5}}\\n'\n`,
        { mode: 0o755 },
      );
      const out: NodeJS.ProcessEnv = {};
      for (const [key, value] of Object.entries(env)) {
        const lower = key.toLowerCase();
        if (lower === "path" || key === "AF_STATE_ROOT" || key === "AF_HOME") continue;
        out[key] = value;
      }
      return {
        ...out,
        PATH: [binDir, "/usr/bin", "/bin"].join(":"),
        AFDESK_ISOLATED_BIN_DIR: binDir,
        AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
        AFDESK_TEST_PROVIDER_BIN: provider,
      };
    },
  });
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
    const createdProj = (await call("POST", "/projects", {
      name: "Picker Target",
      path: server.repo,
      projectMode: "coding",
    })) as { project: { id: string; name: string } };
    const projectId = createdProj.project.id;
    await call("POST", "/bots", {
      botId: "project-picker-bot",
      slug: "project-picker-bot",
      displayName: "Project Picker Bot",
      role: "assistant",
      agentHarness: "claude",
      model: discoveredModel,
    });

    await page.goto(`${server.url}/bots/project-picker-bot`);
    const form = page.getByTestId("bot-run-form");
    await expect(form).toBeVisible({ timeout: 15_000 });
    const trigger = form.getByTestId("bot-project-select");
    await expect(trigger).toBeVisible({ timeout: 15_000 });
    await trigger.click();
    await page.getByRole("option", { name: "Picker Target" }).click();

    const sendAndCapture = async (text: string) => {
      const [res] = await Promise.all([
        page.waitForResponse(
          (r) =>
            r.request().method() === "POST" &&
            new URL(r.url()).pathname === "/api/bots/project-picker-bot/messages",
          { timeout: 15_000 },
        ),
        form
          .getByTestId("bot-run-prompt-input")
          .fill(text)
          .then(() => form.getByTestId("bot-run-submit-btn").click()),
      ]);
      expect(res.status()).toBe(201);
      return res.request().postDataJSON() as Record<string, unknown>;
    };

    const first = await sendAndCapture("TURN-1");
    expect(first.projectId).toBe(projectId);
    const second = await sendAndCapture("TURN-2");
    expect(second.projectId).toBe(projectId);
  } finally {
    await server.stop();
  }
});
