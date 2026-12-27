import { expect, type Page, test } from "@playwright/test";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function authenticate(page: Page) {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  const res = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/setup/complete`, {
    method: "POST",
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: {},
  });
  expect(res.status()).toBeLessThan(300);
}

test("bundled v1.0 bot form keeps server values after reload without sending a submission", async ({
  page,
}) => {
  await authenticate(page);
  const headers = { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` };
  const url = env("CODEDEN_E2E_URL");
  const created = await page.request.post(`${url}/api/bots`, {
    headers,
    data: { displayName: "A2UI 카드 확인", role: "ops", kind: "assistant", autonomyLevel: 1 },
  });
  expect(created.ok()).toBe(true);
  const bot = await created.json();
  const id = bot.bot?.botId ?? bot.botId;
  expect(id).toBeTruthy();
  const path = `/bots/${encodeURIComponent(id)}`;
  const surfaceId = "bundled-bot-form";
  const result = await page.request.post(`${url}/api${path}/genui`, {
    headers,
    data: {
      blockId: surfaceId,
      content: {
        messages: [
          {
            version: "1.0",
            createSurface: {
              surfaceId,
              root: "root",
              catalogId: "agentflow.a2ui.v1",
              components: [
                { id: "root", component: "Card", child: "col" },
                { id: "col", component: "Column", children: ["title", "topic", "send"] },
                { id: "title", component: "Text", text: "회의 준비" },
                {
                  id: "topic",
                  component: "TextField",
                  label: "안건",
                  value: { "@path": "/topic" },
                },
                {
                  id: "send",
                  component: "Button",
                  label: "보내기",
                  action: { event: { name: "form.submit" } },
                },
              ],
              dataModel: { topic: "전시 일정" },
            },
          },
        ],
      },
    },
  });
  expect(result.status()).toBe(201);
  const submissions: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname.endsWith("/submit"))
      submissions.push("submit");
  });
  await page.goto(url + path);
  const input = page.locator('[data-slot="genui-form"] input[name="topic"]');
  await expect(input).toHaveValue("전시 일정");
  await page.reload();
  await expect(input).toHaveValue("전시 일정");
  await expect(input).toBeEditable();
  await expect(page.locator('[data-slot="genui-form"] button[type="submit"]')).toBeEnabled();
  await expect(page.getByTestId("bot-inline-approvals")).toHaveCount(0);
  expect(submissions).toEqual([]);
  await page.screenshot({ path: test.info().outputPath("bundled-form-replay.png") });
});

async function createW7cBot(page: Page) {
  await authenticate(page);

  const botRes = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/bots`, {
    method: "POST",
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: {
      displayName: "W7C A2UI Web Bot",
      role: "ops",
      kind: "assistant",
      autonomyLevel: 1,
    },
  });
  expect(botRes.status()).toBeLessThan(300);
  const botJson = (await botRes.json()) as {
    bot?: { botId?: string };
    botId?: string;
  };
  const botId = botJson.bot?.botId ?? botJson.botId ?? "";
  expect(botId).toBeTruthy();
  return botId;
}

test("legacy bot form wire rejects regex without persisting and accepts a required check", async ({
  page,
}) => {
  const botId = await createW7cBot(page);
  const url = `${env("CODEDEN_E2E_URL")}/api/bots/${encodeURIComponent(botId)}/genui`;
  const post = (condition: Record<string, unknown>) =>
    page.request.fetch(url, {
      method: "POST",
      headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
      data: {
        blockId: "blk-w7c-web-form",
        content: {
          a2ui: {
            surfaceId: "blk-w7c-web-form",
            catalogId: "agentflow.a2ui.v1",
            root: "root",
            components: [
              { id: "root", component: "Card", child: "form_col" },
              { id: "heading", component: "Text", text: "배포 대상 설정" },
              {
                id: "targetEnv",
                component: "TextField",
                label: "대상 환경",
                value: { "@path": "/targetEnv" },
                "@checks": [
                  {
                    condition,
                    message: "대상 환경을 확인해 주세요.",
                  },
                ],
              },
              {
                id: "submit_btn",
                component: "Button",
                label: "검토 요청 보내기",
                action: { event: { name: "form.submit" } },
              },
              {
                id: "form_col",
                component: "Column",
                children: ["heading", "targetEnv", "submit_btn"],
              },
            ],
            dataModel: { targetEnv: "" },
          },
        },
      },
    });
  const rejected = await post({
    "@call": "regex",
    args: { value: { "@path": "/targetEnv" }, pattern: "^[a-z0-9-]{3,}$" },
  });
  expect(rejected.status()).toBe(400);
  expect(await rejected.json()).toMatchObject({ error: { code: "invalid_genui_block" } });
  const list = await page.request.get(url, {
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
  });
  expect(list.status()).toBe(200);
  expect(await list.json()).toMatchObject({ blocks: [] });

  const accepted = await post({ "@call": "required", args: { value: { "@path": "/targetEnv" } } });
  expect(accepted.status()).toBe(201);
  expect(await accepted.json()).toMatchObject({ blockId: "blk-w7c-web-form", status: "open" });
});

test("w7c-1d a2ui form validation, toggle switch, approval execution, and reload persistence", async ({
  page,
}) => {
  const pageErrors: string[] = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));

  const botId = await createW7cBot(page);
  const genuiPath = `/api/bots/${encodeURIComponent(botId)}/genui`;
  const submissions: string[] = [];
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (
      request.method() === "POST" &&
      path.startsWith(`${genuiPath}/`) &&
      path.endsWith("/submit")
    ) {
      submissions.push(path);
    }
  });

  const togglePostRes = await page.request.fetch(
    `${env("CODEDEN_E2E_URL")}/api/bots/${encodeURIComponent(botId)}/genui`,
    {
      method: "POST",
      headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
      data: {
        blockId: "blk-w7c-web-toggle",
        content: {
          blockId: "blk-w7c-web-toggle",
          kind: "toggle_group",
          title: "실행 안전 옵션",
          toggles: [
            {
              id: "dryRun",
              label: "사전 검증 모드",
              detail: "배포 전 검증 수행",
              enabled: false,
            },
          ],
        },
      },
    },
  );
  expect(togglePostRes.status()).toBe(201);

  const formPostRes = await page.request.post(`${env("CODEDEN_E2E_URL")}${genuiPath}`, {
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: {
      blockId: "blk-w7c-web-form",
      express: `<a2ui>
$/targetEnv = ""
targetEnv = TextField("대상 환경", $/targetEnv, required=true)
root = Card(Column([
  Text("배포 대상 설정"),
  targetEnv,
  Button(Text("검토 요청 보내기"), action=Event("form.submit"))
]))
</a2ui>`,
    },
  });
  expect(formPostRes.status()).toBe(201);
  expect(await formPostRes.json()).toMatchObject({
    blockId: "blk-w7c-web-form",
    content: {
      a2ui: { version: "1.0", surfaceId: "blk-w7c-web-form", catalogId: "agentflow.a2ui.v1" },
    },
  });

  await page.goto(`${env("CODEDEN_E2E_URL")}/bots/${encodeURIComponent(botId)}`);
  await expect(page.getByTestId("bot-genui-mount")).toBeVisible();

  const toggleGroup = page.locator('[data-slot="genui-toggle-group"]');
  await expect(toggleGroup).toBeVisible();
  const toggleSwitch = toggleGroup.getByRole("switch", { name: "사전 검증 모드" });
  await expect(toggleSwitch).toHaveAttribute("aria-checked", "false");
  await toggleSwitch.click();
  await expect(toggleSwitch).toHaveAttribute("aria-checked", "true");

  const genUiForm = page.locator('[data-slot="genui-form"]');
  await expect(genUiForm).toBeVisible();
  const envInput = genUiForm.locator('input[name="targetEnv"]');
  await expect(envInput).toHaveAttribute("required", "");
  await genUiForm.locator('button[type="submit"]').click();
  await expect(genUiForm.locator('input[name="targetEnv"]:invalid')).toBeVisible();
  expect(submissions).toEqual([]);
  await envInput.fill("   ");
  await genUiForm.locator('button[type="submit"]').click();
  await expect(genUiForm.locator('[data-slot="genui-field-error"]')).toBeVisible();
  await expect(page.getByTestId("bot-inline-approvals")).toHaveCount(0);

  expect(submissions).toEqual([]);
  await envInput.fill("staging-eu");
  await expect(genUiForm.locator('[data-slot="genui-field-error"]')).toHaveCount(0);
  await genUiForm.locator('button[type="submit"]').click();

  const inlineApprovals = page.getByTestId("bot-inline-approvals");
  await expect(inlineApprovals).toBeVisible({ timeout: 15_000 });
  expect(submissions).toEqual([`${genuiPath}/blk-w7c-web-form/submit`]);
  const approveButton = inlineApprovals
    .locator("article button")
    .filter({ hasText: /승인|Approve/ })
    .first();
  await expect(approveButton).toBeVisible();
  await approveButton.click();

  await expect(page.getByTestId("bot-inline-approvals")).toHaveCount(0, { timeout: 15_000 });
  await expect(page.getByText(/staging-eu/)).toBeVisible({ timeout: 15_000 });
  await expect(
    page.locator('[data-testid^="bot-chat-msg-"]').filter({ hasText: "ok" }).first(),
  ).toBeVisible({ timeout: 15_000 });

  await page.reload();
  await expect(page.locator('[data-slot="genui-form"]')).toHaveCount(0);
  await expect(page.getByText(/staging-eu/)).toBeVisible({ timeout: 15_000 });
  await expect(
    page.locator('[data-testid^="bot-chat-msg-"]').filter({ hasText: "ok" }).first(),
  ).toBeVisible({ timeout: 15_000 });

  expect(submissions).toEqual([`${genuiPath}/blk-w7c-web-form/submit`]);
  expect(pageErrors).toEqual([]);
});
