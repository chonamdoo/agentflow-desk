import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

interface Registered {
  id: string;
  displayName: string;
  setupLabel: string;
  loginCommand: string;
}

const shot = async (page: Page, name: string) => {
  if (!process.env.SHOTS) return;
  await page.evaluate(() => Promise.allSettled(document.getAnimations().map((a) => a.finished)));
  await page.screenshot({ path: join(process.env.SHOTS, `${name}.png`) });
};

test("setup and the connector catalog follow the provider list of a real server", async ({
  page,
}) => {
  const server = await startE2eServer();
  const headers = { authorization: `Bearer ${server.token}` };
  try {
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { appearance: { language: "ko" } },
    });
    const snapshot = await (
      await page.request.get(`${server.url}/api/snapshot`, { headers })
    ).json();
    const registry: Registered[] = snapshot.providers;
    const ids = registry.map(({ id }) => id);
    expect(ids.length).toBeGreaterThan(0);

    await page.goto(server.launchUrl);
    await page.getByTestId("sidebar-tools-btn").click();
    await expect(page.getByRole("link", { name: "연결·채널" })).toBeVisible();
    await page.goto(`${server.url}/setup`);
    const list = page.getByTestId("setup-checklist");
    await expect(list.locator('[data-status="checking"]')).toHaveCount(0, { timeout: 60_000 });
    for (const id of ids) {
      await expect(list.locator(`[data-check="${id}"]`)).toBeVisible();
    }
    const rows = await list
      .locator("[data-check]")
      .evaluateAll((els) => els.map((el) => [el.dataset.check ?? "", el.dataset.status ?? ""]));
    const providerRows = rows.filter(([id]) => id && ids.includes(id));
    const statusOrder = [
      "ready",
      "deferred",
      "login",
      "check",
      "failed",
      "broken",
      "missing",
      "unknown",
    ];
    const order = statusOrder.flatMap((status) =>
      ids.filter((id) => providerRows.some(([key, state]) => id === key && state === status)),
    );
    expect(providerRows.map(([id]) => id)).toEqual(order);
    await shot(page, "1-setup");

    const openCatalog = async () => {
      await page.goto(`${server.url}/channels`);
      await page.getByTestId("channels-advanced-toggle").click();
      await page.getByTestId("channels-tab-catalog").click();
    };
    await openCatalog();
    for (const id of ids) {
      await page.getByTestId("catalog-mcp-preset-btn-remote-https").click();
      const select = page.getByTestId("catalog-mcp-provider-select");
      await expect(select.locator("option")).toHaveText(ids);
      await select.selectOption(id);
      await page.getByTestId("catalog-mcp-name-input").fill(`slot-${id}`);
      await page.getByTestId("catalog-mcp-url-input").fill("https://mcp.example.com/mcp");
      await shot(page, `2-catalog-${id}`);
      await page.getByTestId("catalog-mcp-save-btn").click();
      await expect(page.getByTestId(`catalog-mcp-row-slot-${id}`)).toBeVisible();
    }
    await openCatalog();
    for (const id of ids) {
      await expect(page.getByTestId(`catalog-mcp-row-slot-${id}`)).toBeVisible();
    }
    const saved = await (
      await page.request.get(`${server.url}/api/agent-config/mcp`, { headers })
    ).json();
    const entries: { provider: string; name: string }[] = saved.servers ?? saved;
    for (const id of ids) {
      expect(entries.find((entry) => entry.name === `slot-${id}`)?.provider).toBe(id);
    }
    await page.getByTestId(`catalog-mcp-row-slot-${ids.at(-1)}`).scrollIntoViewIfNeeded();
    await shot(page, "3-catalog-saved");
  } finally {
    await server.stop();
  }
});

test("uses D25-P2 provider descriptors from a real server for SSE MCP and setup SDK checks", async ({
  page,
}) => {
  const server = await startE2eServer();
  const headers = { authorization: `Bearer ${server.token}` };
  try {
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { appearance: { language: "ko" } },
    });

    const snapshot = await (
      await page.request.get(`${server.url}/api/snapshot`, { headers })
    ).json();
    const providers: Array<{
      id: string;
      botBindingHarness?: string;
      capabilities?: { mcpSse?: boolean };
    }> = snapshot.providers;
    expect(providers.length).toBeGreaterThan(0);
    for (const provider of providers) {
      expect(typeof provider.botBindingHarness).toBe("string");
      expect(typeof provider.capabilities?.mcpSse).toBe("boolean");
    }
    const sseIds = providers
      .filter((provider) => provider.capabilities?.mcpSse === true)
      .map((provider) => provider.id);

    const setupStatus = await (
      await page.request.get(`${server.url}/api/setup/status`, { headers })
    ).json();
    const checks: Array<{ id: string; sdkRequired?: boolean }> = setupStatus.checks;
    for (const provider of providers) {
      const check = checks.find((entry) => entry.id === provider.id);
      expect(typeof check?.sdkRequired).toBe("boolean");
    }

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/setup`);
    await expect(page.getByTestId("setup-checklist")).toBeVisible();
    for (const provider of providers) {
      await expect(
        page.getByTestId("setup-checklist").locator(`[data-check="${provider.id}"]`),
      ).toBeVisible();
    }

    await page.goto(`${server.url}/channels`);
    await page.getByTestId("channels-advanced-toggle").click();
    await page.getByTestId("channels-tab-catalog").click();
    await page.getByTestId("catalog-mcp-preset-btn-remote-sse").click();
    const sseSelect = page.getByTestId("catalog-mcp-provider-select");
    await expect(sseSelect.locator("option")).toHaveText(sseIds);
  } finally {
    await server.stop();
  }
});

const GROK_E2E_PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

test("grok plan mode toggle, image attachment, send, and reply work end-to-end on real server", async ({
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      const binDir = join(base, "grok-bin");
      mkdirSync(binDir, { recursive: true });
      const fakeGrok = join(binDir, "grok");
      const script = [
        "#!/usr/bin/env python3",
        "import json, sys",
        "args = sys.argv[1:]",
        'sys.stderr.write(f"FAKE_GROK args={args}\\n"); sys.stderr.flush()',
        'if args == ["models"]:',
        '    print("Available models:")',
        '    print("* grok-4.7 (default)")',
        "    sys.exit(0)",
        'if args[:1] == ["whoami"]:',
        '    print(json.dumps({"isAuthenticated": True, "status": "authenticated", "accountId": "demo-grok"}))',
        "    sys.exit(0)",
        'if args == ["--version"]:',
        '    print("grok 2.0.31")',
        "    sys.exit(0)",
        'has_deny_edit = "Edit" in args and "--deny" in args',
        "for line in sys.stdin:",
        "    line = line.strip()",
        "    if not line:",
        "        continue",
        "    msg = json.loads(line)",
        '    method = msg.get("method")',
        '    mid = msg.get("id")',
        '    if method == "initialize":',
        '        sys.stdout.write(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"protocolVersion":1,"agentCapabilities":{"promptCapabilities":{"image":True},"mcpCapabilities":{"http":True,"sse":True}}}}) + "\\n")',
        "        sys.stdout.flush()",
        '    elif method == "session/new":',
        '        sys.stdout.write(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"sessionId":"grok-web-e2e","modes":{"currentModeId":"default","availableModes":[{"id":"default","name":"Agent"},{"id":"plan","name":"Plan"}]}}}) + "\\n")',
        "        sys.stdout.flush()",
        '    elif method == "_x.ai/hooks/list":',
        '        hooks = [{"name":"plugin/desk-ask-first/hooks:pre_tool_use[0].hooks[0]","matcher":"^Bash$","disabled":False},{"name":"plugin/desk-ask-first/hooks:pre_tool_use[1].hooks[0]","matcher":"^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$","disabled":False}]',
        '        sys.stdout.write(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"result":{"hooks":hooks}}}) + "\\n")',
        "        sys.stdout.flush()",
        '    elif method in ("session/set_config_option", "session/set_mode"):',
        '        sys.stdout.write(json.dumps({"jsonrpc":"2.0","id":mid,"result":{}}) + "\\n")',
        "        sys.stdout.flush()",
        '    elif method == "session/prompt":',
        '        blocks = msg.get("params", {}).get("prompt", [])',
        '        has_img = any(b.get("type") == "image" and b.get("mimeType") == "image/png" for b in blocks)',
        '        reply_text = f"GROK_E2E_OK img={has_img} deny_edit={has_deny_edit}"',
        '        sys.stdout.write(json.dumps({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"grok-web-e2e","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":reply_text}}}}) + "\\n")',
        '        sys.stdout.write(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"stopReason":"end_turn"}}) + "\\n")',
        "        sys.stdout.flush()",
        "        break",
      ].join("\n");
      writeFileSync(fakeGrok, `${script}\n`, "utf8");
      chmodSync(fakeGrok, 0o755);
      return {
        ...env,
        PATH: `${binDir}:${env.PATH ?? ""}`,
        AFDESK_TEST_DISCOVERY_BIN_GROK: fakeGrok,
        AFDESK_TEST_PROVIDER_BIN: fakeGrok,
      };
    },
  });
  const headers = { authorization: `Bearer ${server.token}` };
  try {
    await page.goto(server.launchUrl);
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: {
        appearance: { language: "ko" },
        providers: {
          allowlist: [{ provider: "grok", account: "default", model: "grok-4.7" }],
          orchestrator: { provider: "grok", model: "grok-4.7" },
          pm: { provider: "grok", model: "grok-4.7" },
        },
      },
    });
    await page.request.post(`${server.url}/api/models/refresh`, {
      headers,
      data: { provider: "grok" },
    });
    await expect
      .poll(
        async () => {
          const snap = await (
            await page.request.get(`${server.url}/api/snapshot`, { headers })
          ).json();
          const grok = (snap.runner?.providers ?? []).find((p: { id: string }) => p.id === "grok");
          return grok?.models?.length ?? 0;
        },
        { timeout: 15_000 },
      )
      .toBeGreaterThan(0);

    const proj = await (
      await page.request.post(`${server.url}/api/projects`, {
        headers,
        data: { source: { type: "local", path: server.repo } },
      })
    ).json();
    const projectId: string = proj.project.id;

    await page.goto(`${server.url}/projects/${projectId}/new`);
    const picker = page.getByRole("button", { name: /제공자와 모델:/i }).first();
    await picker.click();
    await page.locator('[role=dialog] [aria-label*="Grok" i]').first().click();
    await page
      .locator("[role=dialog] button, [role=dialog] [role=option]")
      .filter({ hasText: /grok-4\.7/i })
      .first()
      .click();
    await page.keyboard.press("Escape");

    const planBtn = page.getByRole("button", { name: "계획 모드" });
    await expect(planBtn).toBeVisible();
    await expect(planBtn).toBeEnabled();
    await planBtn.click();
    await expect(planBtn).toHaveAttribute("aria-pressed", "true");

    const fileInput = page.locator("input[type=file]").first();
    await fileInput.setInputFiles({
      name: "probe.png",
      mimeType: "image/png",
      buffer: Buffer.from(GROK_E2E_PNG_B64, "base64"),
    });
    await expect(page.getByText("[Image #1]")).toBeVisible();

    const composer = page.getByRole("combobox", { name: "메시지" });
    await composer.click();
    await page.keyboard.type("Inspect this image in plan mode");
    await expect(page.getByText("[Image #1]")).toBeVisible();
    await page.getByRole("button", { name: "전송" }).click();

    await expect(page).toHaveURL(/\/sessions\//, { timeout: 15_000 });
    await expect(page.getByText("GROK_E2E_OK img=True deny_edit=True")).toBeVisible({
      timeout: 30_000,
    });
  } finally {
    await server.stop();
  }
});
