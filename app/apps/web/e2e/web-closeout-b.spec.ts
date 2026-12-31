import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

const CORE_COMPONENTS = [
  "AudioPlayer",
  "Button",
  "Card",
  "CheckBox",
  "ChoicePicker",
  "Column",
  "DateTimeInput",
  "Divider",
  "Icon",
  "Image",
  "List",
  "ProgressBar",
  "Row",
  "Slider",
  "Text",
  "TextField",
  "Video",
];

const SIZES = [
  { width: 1280, height: 900 },
  { width: 320, height: 720 },
];

async function sharedServer(page: Page) {
  const url = env("CODEDEN_E2E_URL");
  const headers = { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` };
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await page.request.post(`${url}/api/setup/complete`, { headers, data: {} });
  return { url, headers };
}

async function createBot(page: Page, displayName: string, autonomyLevel: number) {
  const { url, headers } = await sharedServer(page);
  const res = await page.request.post(`${url}/api/bots`, {
    headers,
    data: { displayName, role: "ops", kind: "assistant", autonomyLevel },
  });
  expect(res.ok()).toBe(true);
  const body = await res.json();
  return { url, headers, botId: String(body.bot?.botId ?? body.botId) };
}

async function capture(page: Page, target: string, name: string) {
  for (const size of SIZES) {
    await page.setViewportSize(size);
    for (const colorScheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme });
      const locator = page.locator(target).first();
      await locator.scrollIntoViewIfNeeded();
      const overflow = await page.evaluate((selector) => {
        const clipped = [...document.querySelectorAll(selector)].filter(
          (node) => node.scrollWidth > node.clientWidth + 1,
        ).length;
        const root = document.documentElement;
        return { page: root.scrollWidth - root.clientWidth, clipped };
      }, target);
      expect([name, size.width, colorScheme, overflow]).toEqual([
        name,
        size.width,
        colorScheme,
        { page: 0, clipped: 0 },
      ]);
      await locator.screenshot({
        path: test.info().outputPath(`${name}-${size.width}-${colorScheme}.png`),
      });
    }
  }
}

test("freely composed cards from the shared golden set render and send values", async ({
  page,
}) => {
  const golden = JSON.parse(
    readFileSync("../../../design/fixtures/a2ui_v1_composable_golden.json", "utf8"),
  ) as { composableCards: { id: string; express: string }[] };
  const { url, headers, botId } = await createBot(page, "A2UI 조합 확인", 1);
  for (const card of golden.composableCards) {
    const res = await page.request.post(`${url}/api/bots/${botId}/genui`, {
      headers,
      data: { blockId: card.id, express: card.express },
    });
    expect([card.id, res.status()]).toEqual([card.id, 201]);
  }
  await page.goto(`${url}/bots/${botId}`);
  const frames = page.locator('[data-slot="genui-frame"]');
  await expect(frames).toHaveCount(golden.composableCards.length);
  await expect(page.locator('[data-genui-fallback="true"]')).toHaveCount(0);
  await expect(page.locator('[data-slot="a2ui-refused"]')).toHaveCount(0);

  const seen = new Set<string>();
  const collect = async () => {
    for (const name of await page
      .locator("[data-a2ui]")
      .evaluateAll((nodes) => nodes.map((node) => node.getAttribute("data-a2ui") ?? ""))) {
      seen.add(name);
    }
  };
  const titles = await frames.allTextContents();
  const kitchen = frames.nth(titles.findIndex((title) => title.includes("17종 전체 조합")));
  await collect();
  await expect(kitchen.locator('[data-slot="a2ui-page"]')).toHaveText(/^1\//);
  await capture(page, '[data-slot="genui-frame"]:has([data-slot="a2ui-page"])', "composed-card");
  await page.setViewportSize(SIZES[0] ?? { width: 1280, height: 900 });

  const next = kitchen.getByRole("button", { name: "다음", exact: true });
  const memo = kitchen.getByLabel("메모");
  for (let step = 0; step < 5; step += 1) {
    await collect();
    if (await memo.isVisible()) await memo.fill("현장 확인 메모");
    if (await next.isDisabled()) break;
    await next.click();
  }
  expect([...seen].sort()).toEqual(CORE_COMPONENTS);

  const submit = page.waitForResponse((res) => res.url().endsWith("/submit"));
  await kitchen.getByRole("button", { name: "제출하기" }).click();
  const response = await submit;
  expect(response.status()).toBe(201);
  expect(response.request().postDataJSON()).toEqual({
    values: {
      note: "현장 확인 메모",
      ok: "true",
      rate: "80",
      target: "web",
      at: "2026-12-30",
    },
  });
});

test("owner registers a knowledge folder and opens the coding hand-off on an L3 bot", async ({
  page,
}) => {
  const folder = realpathSync(mkdtempSync(join(tmpdir(), "closeout-knowledge-")));
  const { url, botId } = await createBot(page, "지식 폴더 확인", 3);
  await page.goto(`${url}/bots/${botId}`);
  await page.getByTestId("ambient-actions").click();
  await page.getByTestId("toggle-inspector-btn").click();
  const inspector = page.getByTestId("bot-inspector");
  await inspector.getByRole("tab", { name: "설정" }).click();
  await inspector.getByTestId("inspector-disclosure-knowledge").locator("summary").click();
  const panel = inspector.getByTestId("bot-knowledge-folders");
  await panel.getByLabel("폴더 이름").fill("현장 자료");
  await panel.getByLabel("폴더의 절대 경로").fill(folder);
  await panel.getByRole("button", { name: "폴더 등록" }).click();
  await expect(page.getByTestId("bot-knowledge-folder")).toHaveCount(0);
  await page.getByTestId("bot-knowledge-confirm-ok").click();
  const row = panel.getByTestId("bot-knowledge-folder").filter({ hasText: "현장 자료" });
  await expect(row).toBeVisible();
  await row.getByRole("combobox").selectOption("read_only");
  await page.getByTestId("bot-knowledge-confirm-ok").click();
  await expect(row.getByRole("combobox")).toHaveValue("read_only");
  await capture(page, '[data-testid="bot-knowledge-folders"]', "knowledge-folders");
  await page.setViewportSize({ width: 1280, height: 900 });
  await row.getByRole("button", { name: "등록 해제" }).click();
  await page.getByTestId("bot-knowledge-confirm-ok").click();
  await expect(row).toHaveCount(0);

  await page.getByTestId("bot-delegate-af-open").click();
  await expect(page.getByTestId("bot-delegate-af-task")).toBeVisible();
  await expect(page.getByTestId("bot-delegate-af-submit")).toBeDisabled();
});

function cardProvider(base: string): string {
  const composed = `<a2ui>
$/note = ""
root = Card(Column([Text("전달할 내용", "h2"), Divider("horizontal"), TextField("메모", $/note), Button(Text("보내기"), action=Event("card.reply", { note: $/note }))]))
</a2ui>`;
  const refused = `<a2ui>
root = Card(Column([Text("배포"), Button(Text("승인"), action=Event("card.reply"))]))
</a2ui>`;
  const script = join(base, "card-provider.mjs");
  writeFileSync(
    script,
    `import { readFileSync } from "node:fs";
const args = process.argv.slice(2);
let stdin = "";
try { stdin = readFileSync(0, "utf8"); } catch {}
const text = (args.join(" ") + stdin).includes("메모: 급함")
  ? "ACK_CARD"
  : ${JSON.stringify(`골라 주세요.\n\n${composed}\n\n${refused}\n`)};
const line = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
if (args.includes("exec")) {
  line({ type: "thread.started", thread_id: "closeout-thread" });
  line({ type: "item.completed", item: { id: "m1", type: "agent_message", text } });
  line({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } });
} else {
  line({ type: "result", subtype: "success", session_id: "closeout-session", result: text });
}
`,
  );
  const wrapper = join(base, "card-provider");
  const command = [process.execPath, script]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(wrapper, `#!/bin/sh\nexec ${command} "$@"\n`, { mode: 0o755 });
  return wrapper;
}

test("a session shows one refusal line and sends a composed card as the next message", async ({
  page,
}) => {
  const server = await startE2eServer({
    env: (base, e2eEnv) => ({
      ...e2eEnv,
      AFDESK_TEST: "1",
      AFDESK_TEST_PROVIDER_BIN: cardProvider(base),
    }),
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.goto(server.launchUrl);
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const project = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { source: { type: "local", path: server.repo } },
    });
    const { project: created } = await project.json();
    const started = await page.request.post(`${server.url}/api/sessions`, {
      headers,
      data: {
        projectId: created.id,
        provider: "codex",
        purpose: "Composable card",
        input: { text: "카드 요청" },
      },
    });
    const { sessionId } = await started.json();
    await page.goto(`${server.url}/sessions/${sessionId}`);
    const cards = page.getByTestId("session-inline-decision");
    await expect(cards.locator('[data-slot="a2ui-refused"]')).toHaveText(
      "보여 줄 수 없는 카드예요",
      { timeout: 30_000 },
    );
    await expect(cards.getByRole("button", { name: "승인" })).toHaveCount(0);
    await expect(page.getByText("<a2ui>")).toHaveCount(0);
    await capture(page, '[data-testid="session-inline-decision"]', "session-cards");
    await page.setViewportSize({ width: 1280, height: 900 });
    await cards.getByLabel("메모").fill("급함");
    await cards.getByRole("button", { name: "보내기", exact: true }).click();
    await expect(page.getByText("ACK_CARD")).toBeVisible({ timeout: 30_000 });
    await expect(cards.getByRole("button", { name: "보내기", exact: true })).toBeDisabled();
  } finally {
    await server.stop();
  }
});

function planningProvider(base: string, providerEnv: NodeJS.ProcessEnv) {
  const directory = join(base, "providers");
  mkdirSync(directory);
  const path = join(directory, "claude");
  const repo = JSON.stringify(join(base, "demo-repo"));
  writeFileSync(
    path,
    [
      `#!${process.execPath}`,
      "(async () => {",
      'const {readFileSync} = await import("node:fs");',
      'const {execFileSync} = await import("node:child_process");',
      "const args = process.argv.slice(2);",
      "for (const [index, arg] of args.entries()) {",
      '  if (arg !== "--mcp-config") continue;',
      "  const server = JSON.parse(readFileSync(args[index+1])).mcpServers.afdesk_pm;",
      "  if (!server) continue;",
      `  const baseOid = execFileSync("git", ["-C",${repo},"rev-parse","HEAD"],{encoding:"utf8"}).trim();`,
      '  const slices = ["alpha","beta"].map(ref => ({ref,task:"Update "+ref+" reporting",ownedPaths:[ref+".ts"],acceptanceCommand:"pnpm test",provider:"claude",model:"claude-sonnet-4-5"}));',
      '  const response = await fetch(server.url,{method:"POST",headers:{...server.headers,"Content-Type":"application/json"},body:JSON.stringify({jsonrpc:"2.0",id:1,method:"tools/call",params:{name:"plan_slices",arguments:{baseOid,slices}}})});',
      '  if (!(await response.json()).result.structuredContent.ok) throw Error("plan_slices failed");',
      "}",
      'console.log(JSON.stringify({type:"result",subtype:"success",session_id:"closeout-plan",result:"Plan ready"}));',
      "})().catch(e => {console.error(e); process.exitCode = 1});",
    ].join("\n"),
    { mode: 0o755 },
  );
  return {
    ...withClaudeDiscovery(base, providerEnv),
    PATH: `${directory}:${providerEnv.PATH}`,
    AFDESK_TEST_PROVIDER_BIN: path,
  };
}

test("owner edits a proposed parallel plan and approves the edited version", async ({ page }) => {
  const server = await startE2eServer({ useAfStub: true, env: planningProvider });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const project = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { name: "Plan revise", path: server.repo },
    });
    const {
      project: { id },
    } = await project.json();
    writeFileSync(
      join(server.afStateDir, "board.json"),
      JSON.stringify({
        schema: "af-board/1",
        projects: [
          {
            id,
            path: server.repo,
            kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
            board: { cards: [], runs: [], requests: [] },
          },
        ],
      }),
    );
    execFileSync("git", ["-C", server.repo, "rev-parse", "HEAD"]);
    await page.request.post(`${server.url}/api/orchestration/projects/${id}/pm`, {
      headers,
      data: { provider: "claude" },
    });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${id}/pm`);
    const composer = page.getByRole("combobox", { name: /^(Message|메시지)$/ });
    await composer.fill("Plan two independent changes");
    await composer.press("Enter");
    await page.getByTestId("swarm-batch-revise").click();
    await page.getByTestId("swarm-revise-task-alpha").fill("알파 보고서만 고치기");
    await capture(page, '[data-testid="swarm-batch-revise-form"]', "plan-revise");
    await page.setViewportSize({ width: 1280, height: 900 });
    const saved = page.waitForResponse((res) => res.request().method() === "PATCH");
    await page.getByTestId("swarm-batch-revise-save").click();
    const response = await saved;
    expect(response.status(), await response.text()).toBe(200);
    const revised = await response.json();
    await expect(page.getByText("알파 보고서만 고치기", { exact: true })).toBeVisible();
    const approval = page.waitForResponse((res) => res.url().endsWith("/approve"));
    await page.getByRole("button", { name: /^(Approve and start|승인하고 시작)$/ }).click();
    const decided = await approval;
    expect(decided.status(), await decided.text()).toBe(200);
    expect(decided.request().postDataJSON()).toEqual({
      planSha: (revised.batch ?? revised).planSha,
    });
  } finally {
    await server.stop();
  }
});
