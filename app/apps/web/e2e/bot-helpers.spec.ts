import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel } from "./support/claude-discovery";
import { type E2eServer, startE2eServer } from "./support/server";

const HELPER_MODEL = "claude-sonnet-4-6";

let server: E2eServer;
let callLog = "";

function fakeProvider(base: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const binDir = join(base, "af-bin");
  const provider = join(binDir, "helpers-provider");
  const discovery = join(binDir, "claude-discovery");
  callLog = join(base, "helper-calls.log");
  writeFileSync(callLog, "");
  const result = (text: string) =>
    JSON.stringify({ type: "result", subtype: "success", session_id: "s-helpers", result: text });
  const reply = (name: string, text: string) => {
    const file = join(base, `${name}.json`);
    writeFileSync(file, `${result(text)}\n`);
    return file;
  };
  const plan = reply(
    "plan",
    `<subagent_plan>${JSON.stringify({
      tasks: [{ slot: 0, task: "Read the first half" }],
    })}</subagent_plan>`,
  );
  const part = reply("part", "HELPER FINDING");
  const joined = reply("joined", "JOINED ANSWER");
  const alone = reply("alone", "SOLO ANSWER");
  writeFileSync(
    provider,
    [
      "#!/bin/sh",
      'args="$*"',
      'model=""',
      'while [ "$#" -gt 0 ]; do',
      '  case "$1" in --model|-m) model="$2"; shift ;; --model=*) model="$' +
        '{1#--model=}" ;; esac',
      "  shift",
      "done",
      'all="$args $(/bin/cat)"',
      'case "$all" in',
      `  *"하위 에이전트 분석 결과"*) kind=joined; out='${joined}' ;;`,
      `  *"Execution boundary"*) kind=helper; out='${part}' ;;`,
      `  *"subagent_plan"*) kind=plan; out='${plan}' ;;`,
      `  *) kind=alone; out='${alone}' ;;`,
      "esac",
      `printf '%s %s\\n' "$kind" "$model" >> '${callLog}'`,
      '/bin/cat "$out"',
      "",
    ].join("\n"),
    { mode: 0o755 },
  );
  const response = JSON.stringify({
    type: "control_response",
    response: {
      subtype: "success",
      request_id: "req_1",
      response: {
        models: [discoveredModel, HELPER_MODEL].map((value) => ({
          value,
          displayName: value,
          supportedEffortLevels: ["high"],
        })),
      },
    },
  });
  const claude = [
    "#!/bin/sh",
    'if [ "$1" = "--version" ]; then echo "2.1.300 (Claude Code)"; exit 0; fi',
    'if [ "$1" = "auth" ]; then',
    `  echo '{"loggedIn":true,"authMethod":"oauth","subscriptionType":"pro","email":"e2e@example.invalid"}'`,
    "  exit 0",
    "fi",
    'if [ -f "$0.json" ]; then read -r line; /bin/cat "$0.json"; exit 0; fi',
    `exec '${provider}' "$@"`,
    "",
  ].join("\n");
  const events = [
    { type: "thread.started", thread_id: "thread-helpers" },
    { type: "item.completed", item: { type: "agent_message", id: "i-0", text: "HELPER FINDING" } },
    { type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } },
  ];
  writeFileSync(join(base, "codex-events.jsonl"), events.map((e) => JSON.stringify(e)).join("\n"));
  const codex = [
    "#!/bin/sh",
    'if [ "$1" = "--version" ]; then echo "codex-cli 1.0.0"; exit 0; fi',
    'all="$* $(/bin/cat)"',
    'case "$all" in',
    `  *"Execution boundary"*) echo 'codex-helper ' >> '${callLog}';`,
    `    /bin/cat '${join(base, "codex-events.jsonl")}' ;;`,
    "  *) exit 1 ;;",
    "esac",
    "",
  ].join("\n");
  writeFileSync(join(binDir, "codex"), codex, { mode: 0o755 });
  const cursor = [
    "#!/bin/sh",
    `echo 'cursor-helper ' >> '${callLog}'`,
    `/bin/cat '${part}'`,
    "",
  ].join("\n");
  writeFileSync(join(binDir, "cursor"), cursor, { mode: 0o755 });
  writeFileSync(`${discovery}.json`, `${response}\n`);
  for (const bin of [discovery, join(binDir, "claude")])
    writeFileSync(bin, claude, { mode: 0o755 });
  const skipped = ["path", "af_state_root", "af_home", "afdesk_disable_live_model_discovery"];
  return {
    ...Object.fromEntries(
      Object.entries(env).filter(([key]) => !skipped.includes(key.toLowerCase())),
    ),
    PATH: [binDir, "/usr/bin", "/bin"].join(":"),
    AFDESK_ISOLATED_BIN_DIR: binDir,
    AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
    AFDESK_TEST_DISCOVERY_BIN_CLAUDE: discovery,
    AFDESK_TEST_DISCOVERY_BIN_CODEX: join(base, "absent"),
    AFDESK_TEST_DISCOVERY_BIN_AGY: join(base, "absent"),
    AFDESK_AGY_PM_SANDBOX: "0",
    AFDESK_TEST_PROVIDER_BIN: provider,
  };
}

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startE2eServer({ pinPath: true, env: fakeProvider });
});

test.afterAll(async () => {
  await server?.stop();
});

async function call(page: Page, method: string, path: string, data?: object) {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data,
  });
  expect(res.ok(), `${method} ${path} ${res.status()}`).toBe(true);
  return res.json();
}

type Grant = { provider: string; model: string; account: string };

const allowed = async (page: Page): Promise<Grant[]> =>
  (await call(page, "GET", "/settings")).providers?.allowlist ?? [];

const setAllowed = (page: Page, allowlist: Grant[]) =>
  call(page, "PATCH", "/settings", { providers: { allowlist } });

async function allow(page: Page, entries: { provider: string; model: string }[]) {
  await setAllowed(page, [
    ...(await allowed(page)),
    ...entries.map((entry) => ({ account: "default", ...entry })),
  ]);
}

const savedHelpers = async (page: Page, botId: string) =>
  (await call(page, "GET", `/bots/${botId}`)).bot.subagentConfig;

const takeCalls = () => {
  const lines = readFileSync(callLog, "utf8").trim().split("\n").filter(Boolean);
  writeFileSync(callLog, "");
  return lines;
};

async function createBot(page: Page, botId: string, displayName: string) {
  await call(page, "POST", "/bots", {
    botId,
    slug: botId,
    displayName,
    role: "assistant",
    agentHarness: "claude",
    model: discoveredModel,
    subagentConfig: { mode: "off" },
  });
  return botId;
}

async function openHelpers(page: Page, botId: string) {
  await page.goto(`${server.url}/bots/${botId}`);
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
  await page.getByTestId("ambient-actions").click();
  await page.getByTestId("toggle-inspector-btn").click();
  const panel = page.getByTestId("bot-helpers-panel");
  await panel.locator("summary").click();
  await expect(panel.getByTestId("bot-helpers-mode")).toBeVisible();
  return panel;
}

async function ask(page: Page, botId: string, text: string) {
  await page.goto(`${server.url}/bots/${botId}`);
  const form = page.getByTestId("bot-run-form");
  await form.getByTestId("bot-run-prompt-input").fill(text);
  await form.locator("button[data-composer-submit]").click();
}

test("a helper chosen on the bot page takes part of the work until helpers are turned off", async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.goto(server.launchUrl);
  await call(page, "POST", "/setup/complete", {});
  await call(page, "GET", "/setup/status?refresh=1");
  await call(page, "POST", "/providers/claude/refresh-models", {});
  await call(page, "PATCH", "/settings", {
    appearance: { language: "ko" },
    providers: {
      allowlist: [discoveredModel, HELPER_MODEL].map((model) => ({
        provider: "claude",
        account: "default",
        model,
      })),
    },
  });
  const botId = await createBot(page, "helper-bot", "Helper Bot");

  let panel = await openHelpers(page, botId);
  const mode = panel.getByTestId("bot-helpers-mode");
  await expect(mode.getByRole("button", { name: "끄기" })).toHaveAttribute("aria-pressed", "true");
  await mode.getByRole("button", { name: "직접 고르기" }).click();
  await expect(panel.getByText("도우미를 골라야 일을 나눠 맡겨요.")).toBeVisible();
  await panel.getByTestId("bot-helpers-add").getByRole("button").click();
  await page
    .getByTestId("bot-model-picker-menu")
    .getByRole("menuitem", { name: HELPER_MODEL })
    .click();
  await expect(panel.getByRole("button", { name: "도우미 1 빼기" })).toBeVisible();
  await panel.getByTestId("bot-helpers-max").getByRole("button", { name: "3개" }).click();
  await expect(
    panel.getByTestId("bot-helpers-max").getByRole("button", { name: "3개" }),
  ).toHaveAttribute("aria-pressed", "true");
  await panel.scrollIntoViewIfNeeded();
  await page.screenshot({ path: test.info().outputPath("helpers-wide.png") });
  expect(await savedHelpers(page, botId)).toMatchObject({
    mode: "manual",
    maxConcurrency: 3,
    subAgents: [{ harness: "claude", model: HELPER_MODEL }],
  });

  takeCalls();
  await ask(page, botId, "Compare both halves");
  await expect(page.getByText("JOINED ANSWER").first()).toBeVisible({ timeout: 30_000 });
  expect(takeCalls()).toEqual([
    `plan ${discoveredModel}`,
    `helper ${HELPER_MODEL}`,
    `joined ${discoveredModel}`,
  ]);

  await page.setViewportSize({ width: 390, height: 844 });
  panel = await openHelpers(page, botId);
  await panel.scrollIntoViewIfNeeded();
  await expect(panel.getByRole("button", { name: "도우미 1 빼기" })).toBeInViewport();
  await page.screenshot({ path: test.info().outputPath("helpers-narrow.png") });
  await panel.getByTestId("bot-helpers-mode").getByRole("button", { name: "끄기" }).click();
  await expect(panel.getByText("혼자서 해요.")).toBeVisible();

  await ask(page, botId, "Now do it alone");
  await expect(page.getByText("SOLO ANSWER").first()).toBeVisible({ timeout: 30_000 });
  expect(takeCalls()).toEqual([`alone ${discoveredModel}`]);
  expect((await savedHelpers(page, botId)).subAgents).toHaveLength(1);
});

test("an account with only an API key can be chosen although the server lists no models for it", async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.goto(server.launchUrl);
  await call(page, "POST", "/setup/complete", {});
  await call(page, "PATCH", "/settings", { appearance: { language: "ko" } });
  await call(page, "PUT", "/secrets/helper_key", { value: "not-a-real-key" });
  const account = (id: string, label: string, vaultSecretRef: string) =>
    call(page, "POST", "/provider-accounts", {
      id,
      providerKind: "codex",
      label,
      authMode: "api_key",
      vaultSecretRef,
    });
  await account("helper-key-a", "회사 키", "vault:helper_key");
  await account("helper-key-b", "개인 키", "vault:helper_key");
  await account("helper-key-gone", "지운 키", "vault:never_saved");
  const botId = await createBot(page, "keyed-bot", "Keyed Bot");
  const { models } = await call(page, "GET", `/bots/${botId}/chat-models`);
  expect(models.filter((m: { provider: string }) => m.provider === "codex")).toEqual([]);

  const panel = await openHelpers(page, botId);
  await panel.getByTestId("bot-helpers-mode").getByRole("button", { name: "직접 고르기" }).click();
  await panel.getByTestId("bot-helpers-add").getByRole("button").click();
  const menu = page.getByTestId("bot-model-picker-menu");
  await expect(menu.getByRole("menuitem", { name: "회사 키 · 계정 기본 모델" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: /지운 키/ })).toHaveCount(0);
  await menu.getByRole("menuitem", { name: "개인 키 · 계정 기본 모델" }).click();
  await expect(panel.getByRole("button", { name: "도우미 1 빼기" })).toBeVisible();
  await expect(panel.getByText("개인 키")).toBeVisible();
  await expect(panel.getByText(/일을 맡기지 않아요/)).toHaveCount(0);
  const [helper] = (await savedHelpers(page, botId)).subAgents;
  expect(helper).toMatchObject({ harness: "codex", accountId: "helper-key-b" });
  expect(helper.model ?? null).toBeNull();
});

test("every helper the menu offers is saved and gets work", async ({ page }) => {
  test.setTimeout(150_000);
  await page.goto(server.launchUrl);
  await call(page, "POST", "/setup/complete", {});
  await call(page, "GET", "/setup/status?refresh=1");
  await call(page, "POST", "/providers/claude/refresh-models", {});
  await call(page, "PATCH", "/settings", { appearance: { language: "ko" } });
  await allow(
    page,
    [discoveredModel, HELPER_MODEL].map((model) => ({ provider: "claude", model })),
  );
  await call(page, "PUT", "/secrets/offered_key", { value: "not-a-real-key" });
  for (const [id, providerKind, label] of [
    ["offered-codex", "codex", "코덱스 키"],
    ["offered-gemini", "gemini", "제미나이 키"],
  ]) {
    await call(page, "POST", "/provider-accounts", {
      id,
      providerKind,
      label,
      authMode: "api_key",
      vaultSecretRef: "vault:offered_key",
    });
  }
  const botId = await createBot(page, "offered-bot", "Offered Bot");

  const openMenu = async () => {
    const panel = await openHelpers(page, botId);
    await panel
      .getByTestId("bot-helpers-mode")
      .getByRole("button", { name: "직접 고르기" })
      .click();
    const remove = panel.getByRole("button", { name: "도우미 1 빼기" });
    if (await remove.count()) await remove.click();
    await expect(remove).toHaveCount(0);
    await panel.getByTestId("bot-helpers-add").getByRole("button").click();
    const menu = page.getByTestId("bot-model-picker-menu");
    await expect(menu.getByRole("menuitem").first()).toBeVisible();
    return { panel, menu };
  };
  const granted = await allowed(page);
  expect(granted.some((grant) => grant.account === "offered-codex")).toBe(true);
  await setAllowed(
    page,
    granted.filter((grant) => grant.account !== "offered-codex" && grant.model !== HELPER_MODEL),
  );
  const withheld = await (await openMenu()).menu.getByRole("menuitem").allInnerTexts();
  expect(withheld.join("\n")).not.toContain("코덱스 키");
  expect(withheld.join("\n")).not.toContain(HELPER_MODEL);
  await setAllowed(page, granted);
  const offered = await (await openMenu()).menu.getByRole("menuitem").allInnerTexts();
  console.log(`offered: ${JSON.stringify(offered)}`);
  expect(offered.join("\n")).toContain("코덱스 키");
  expect(offered.join("\n")).toContain(HELPER_MODEL);
  expect(offered.join("\n")).not.toContain("제미나이 키");

  for (const [index, name] of offered.entries()) {
    const { panel, menu } = await openMenu();
    await menu.getByRole("menuitem").nth(index).click();
    await expect(panel.getByRole("button", { name: "도우미 1 빼기" })).toBeVisible();
    await expect.poll(async () => (await savedHelpers(page, botId)).subAgents.length).toBe(1);
    const [helper] = (await savedHelpers(page, botId)).subAgents;
    console.log(`saved ${JSON.stringify(name)}: ${JSON.stringify(helper)}`);
    takeCalls();
    await ask(page, botId, `Split this ${index}`);
    await expect
      .poll(() => readFileSync(callLog, "utf8"), { timeout: 30_000 })
      .toContain(helper.harness === "codex" ? "codex-helper " : `helper ${helper.model}`);
    await expect
      .poll(() => readFileSync(callLog, "utf8"), { timeout: 30_000 })
      .toContain("joined ");
  }
});

test("a saved helper the menu cannot list still gets work and is not called gone", async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.goto(server.launchUrl);
  await call(page, "POST", "/setup/complete", {});
  await call(page, "PATCH", "/settings", { appearance: { language: "ko" } });
  await allow(page, [{ provider: "cursor", model: "composer-e2e" }]);
  const botId = await createBot(page, "saved-bot", "Saved Bot");
  const saved = { harness: "cursor", accountId: null, model: "composer-e2e", effort: null };
  await call(page, "PATCH", `/bots/${botId}`, {
    subagentConfig: { mode: "manual", maxConcurrency: 2, subAgents: [saved] },
  });

  const panel = await openHelpers(page, botId);
  await expect(panel.getByText(/이 화면에서 확인할 수 없는 프로바이더예요/)).toBeVisible();
  await expect(panel.getByText(/일을 맡기지 않아요/)).toHaveCount(0);
  await panel.scrollIntoViewIfNeeded();
  await page.screenshot({ path: test.info().outputPath("helpers-saved.png") });
  await panel.getByTestId("bot-helpers-max").getByRole("button", { name: "3개" }).click();
  await expect.poll(async () => (await savedHelpers(page, botId)).maxConcurrency).toBe(3);
  expect((await savedHelpers(page, botId)).subAgents).toMatchObject([
    { harness: "cursor", model: "composer-e2e" },
  ]);

  takeCalls();
  await ask(page, botId, "Split with the saved helper");
  await expect
    .poll(() => readFileSync(callLog, "utf8"), { timeout: 30_000 })
    .toContain("cursor-helper ");
  await expect.poll(() => readFileSync(callLog, "utf8"), { timeout: 30_000 }).toContain("joined ");
});

test("settings that cannot be read are reset from the same place the warning points to", async ({
  page,
}) => {
  await page.goto(server.launchUrl);
  await call(page, "POST", "/setup/complete", {});
  await call(page, "PATCH", "/settings", { appearance: { language: "ko" } });
  const botId = await createBot(page, "unreadable-bot", "Unreadable Bot");
  const db = new DatabaseSync(join(server.home, "agentflow.db"));
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    db.prepare("UPDATE desk_flags SET value = '{not json' WHERE key = ?").run(
      `bot_subagent_config:${botId}`,
    );
  } finally {
    db.close();
  }

  await page.goto(`${server.url}/bots/${botId}`);
  await page.getByTestId("ambient-actions").click();
  await page.getByTestId("toggle-inspector-btn").click();
  const banner = page.getByTestId("bot-subagent-config-corrupt-banner");
  await expect(banner).toBeVisible();
  const panel = page.getByTestId("bot-helpers-panel");
  await panel.locator("summary").click();
  await panel.getByRole("button", { name: "처음 값으로 되돌리기" }).click();
  await expect(panel.getByText("혼자서 해요.")).toBeVisible();
  await expect(banner).toBeHidden();
  expect(await savedHelpers(page, botId)).toBeNull();
});

test("a provider that cannot run read-only is shown but not pickable, and a saved one is kept", async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.goto(server.launchUrl);
  await call(page, "POST", "/setup/complete", {});
  await call(page, "PATCH", "/settings", { appearance: { language: "ko" } });
  await call(page, "PUT", "/secrets/helper_key", { value: "not-a-real-key" });
  await call(page, "POST", "/provider-accounts", {
    id: "blocked-key",
    providerKind: "agy",
    label: "막힌 키",
    authMode: "api_key",
    vaultSecretRef: "vault:helper_key",
  });
  const botId = await createBot(page, "blocked-bot", "Blocked Bot");
  const saved = { harness: "agy", accountId: "blocked-key", model: null, effort: null };
  await call(page, "PATCH", `/bots/${botId}`, {
    subagentConfig: { mode: "manual", maxConcurrency: 2, subAgents: [saved] },
  });

  const panel = await openHelpers(page, botId);
  await expect(
    panel.getByText(
      "막힌 키 · 이 제공자는 읽기 전용을 보장할 수 없어요. 다른 모델을 다시 골라 주세요.",
    ),
  ).toBeVisible();
  await panel.getByTestId("bot-helpers-max").getByRole("button", { name: "3개" }).click();
  await expect.poll(async () => (await savedHelpers(page, botId)).maxConcurrency).toBe(3);
  expect((await savedHelpers(page, botId)).subAgents).toMatchObject([
    { harness: "agy", accountId: "blocked-key" },
  ]);

  await panel.getByTestId("bot-helpers-add").getByRole("button").click();
  const item = page.getByTestId("bot-model-picker-menu").getByRole("menuitem", { name: /막힌 키/ });
  await expect(item).toBeDisabled();
  await expect(item).toContainText("이 제공자는 읽기 전용을 보장할 수 없어요.");
  await item.scrollIntoViewIfNeeded();
  await page.screenshot({ path: test.info().outputPath("helpers-read-only.png") });
  await page.keyboard.press("Escape");
  await page.setViewportSize({ width: 320, height: 844 });
  await expect(panel).toBeVisible();
  expect(await panel.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
});
