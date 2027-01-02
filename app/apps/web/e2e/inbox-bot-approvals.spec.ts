import { chmodSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { delimiter, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { type E2eServer, startE2eServer } from "./support/server";
import { buildSkillZip } from "./support/skill-zip";

function apiFor(page: Page, server: E2eServer) {
  return async (method: string, path: string, data?: object) => {
    const response = await page.request.fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${server.token}` },
      data,
    });
    const text = await response.text();
    expect(response.ok(), `${method} ${path}: ${text}`).toBe(true);
    return text ? JSON.parse(text) : null;
  };
}

function writeDb(server: E2eServer, run: (db: DatabaseSync) => void) {
  const db = new DatabaseSync(join(server.home, "agentflow.db"));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    run(db);
  } finally {
    db.close();
  }
}

async function botWithRun(server: E2eServer, api: ReturnType<typeof apiFor>) {
  const { bot } = await api("POST", "/bots", {
    displayName: "Copy editor",
    slug: "copy-editor",
    role: "Edits posts",
  });
  writeDb(server, (db) =>
    db
      .prepare(
        "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) VALUES ('run-ask', ?, 'custom', 'chain-ask', 'owner', 0, 2, 1, 'RUNNING', 1000, ?, ?)",
      )
      .run(bot.botId, Date.now(), Date.now()),
  );
  const ask = async (stepId: string): Promise<string> => {
    const created = await api("POST", `/bots/${encodeURIComponent(bot.botId)}/approvals`, {
      runId: "run-ask",
      stepId,
      actionClass: "write_external",
      tool: "publish_post",
      target: `post ${stepId}`,
    });
    return created.approvalId;
  };
  return Object.assign(ask, { botId: bot.botId as string });
}

test("the confirm list shows every waiting bot approval its count includes", async ({
  page,
}, info) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ useAfStub: true });
  try {
    const api = apiFor(page, server);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko", theme: "light" } });
    const path = join(server.userHome, "busy-shop");
    mkdirSync(path);
    const { project } = await api("POST", "/projects", { source: { type: "local", path } });
    const at = new Date().toISOString();
    writeDb(server, (db) => {
      const item = db.prepare(
        "INSERT INTO inbox_items (id, kind, status, title, project_id, created_at, updated_at) VALUES (?, ?, 'open', ?, ?, ?, ?)",
      );
      item.run("wait-1", "triage", "Pick a direction", project.id, at, at);
      item.run("note-1", "message", "Build finished", project.id, at, at);
    });
    const ask = await botWithRun(server, api);
    await ask("first");
    const second = await ask("second");
    await ask("third");
    expect((await api("GET", "/bots/approvals")).cards).toHaveLength(3);

    await page.goto(server.launchUrl);
    for (const theme of ["dark", "light"]) {
      await api("PATCH", "/settings", { appearance: { theme } });
      for (const width of [320, 390, 1440]) {
        await page.setViewportSize({ width, height: 900 });
        await page.goto(`${server.url}/inbox`);
        await expect(page.locator("html")).toHaveClass(theme === "dark" ? /dark/ : /^(?!.*dark)/);
        await expect(page.locator("#inbox-item-wait-1")).toBeVisible();
        const count = width < 768 ? "mobile-tab-inbox-count" : "sidebar-inbox-total-badge";
        await expect(page.getByTestId(count)).toHaveText("4");
        const name = `inbox-ko-${theme}-${width}.png`;
        await page.screenshot({
          path: info.outputPath(name),
          fullPage: true,
          animations: "disabled",
        });
      }
    }

    const badge = page.getByTestId("app-sidebar").getByTestId("sidebar-inbox-total-badge");
    const cards = page.getByTestId("inbox-bot-approvals").getByRole("article");
    await expect(cards).toHaveCount(3);
    for (const step of ["first", "second", "third"]) {
      await expect(cards.filter({ hasText: `post ${step}` })).toHaveCount(1);
    }

    const filters = page.getByTestId("inbox-filter-bar");
    await filters.getByRole("button", { name: /^머지/ }).click();
    await expect(cards).toHaveCount(0);
    await filters.getByRole("button", { name: /^승인/ }).click();
    await expect(cards).toHaveCount(3);

    await api("POST", `/bots/approvals/${encodeURIComponent(second)}/deny`, { reason: "no" });
    await expect(cards).toHaveCount(2);
    await expect(cards.filter({ hasText: "post second" })).toHaveCount(0);
    await expect(badge).toHaveText("3");

    const first = cards.filter({ hasText: "post first" });
    writeDb(server, (db) => db.exec("UPDATE bots SET state = 'paused' WHERE slug = 'copy-editor'"));
    await first.getByRole("button", { name: "Approve", exact: true }).click();
    await expect(first.getByRole("alert")).toContainText("is not active");
    await expect(cards.getByRole("alert")).toHaveCount(1);
    await expect(cards).toHaveCount(2);
    await page.screenshot({ path: info.outputPath("inbox-ko-decision-error.png"), fullPage: true });

    writeDb(server, (db) => db.exec("UPDATE bots SET state = 'active' WHERE slug = 'copy-editor'"));
    await first.getByRole("button", { name: "Deny", exact: true }).click();
    await expect(first).toHaveCount(0);
    await expect(cards).toHaveCount(1);
    await expect(badge).toHaveText("2");

    await page.setViewportSize({ width: 390, height: 844 });
    await expect(page.getByTestId("mobile-tab-inbox-count")).toHaveText("2");
    await expect(cards).toBeVisible();
    expect(await cards.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);

    const scrollArea = page.getByTestId("inbox-scroll");
    for (const width of [320, 390, 768, 1024, 1440]) {
      await page.setViewportSize({ width, height: 900 });
      await expect(scrollArea).toBeVisible();
      const overflow = await scrollArea.evaluate((el) => el.scrollWidth - el.clientWidth);
      expect(overflow, `inbox-scroll overflow at ${width}px`).toBeLessThanOrEqual(1);
    }
  } finally {
    await server.stop();
  }
});

test("a run stopped by a move can only be cancelled", async ({ page }, info) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ useAfStub: true });
  try {
    const api = apiFor(page, server);
    await api("POST", "/setup/complete", {});
    await botWithRun(server, api);
    writeDb(server, (db) => db.exec("UPDATE bot_runs SET state = 'NEEDS_YOU'"));
    await page.goto(server.launchUrl);
    const cards = page.getByTestId("inbox-bot-approvals").getByRole("article");
    for (const [language, label, notice] of [
      ["en", "Cancel run", "This run stopped during a computer move or a backup restore."],
      ["ko", "실행 취소", "컴퓨터를 옮기거나 백업을 복원하면서 멈춘 실행이에요."],
    ] as const) {
      for (const theme of ["dark", "light"]) {
        await api("PATCH", "/settings", { appearance: { language, theme } });
        for (const width of [320, 390, 1440]) {
          await page.setViewportSize({ width, height: 900 });
          await page.goto(`${server.url}/inbox`);
          await expect(cards).toHaveCount(1);
          await expect(cards).toContainText(notice);
          await expect(cards.getByRole("button")).toHaveText([label]);
          expect(await cards.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
          const name = `stopped-run-${language}-${theme}-${width}.png`;
          await page.screenshot({
            path: info.outputPath(name),
            fullPage: true,
            animations: "disabled",
          });
        }
      }
    }
    const badge = page.getByTestId("app-sidebar").getByTestId("sidebar-inbox-total-badge");
    await expect(badge).toHaveText("1");
    await cards.getByRole("button", { name: "실행 취소", exact: true }).click();
    await expect(cards).toHaveCount(0);
    await expect(badge).toHaveCount(0);
    writeDb(server, (db) => {
      const run = db.prepare("SELECT state FROM bot_runs WHERE run_id = 'run-ask'").get();
      expect(run?.state).toBe("CANCELLED");
      db.exec("UPDATE bot_runs SET state = 'NEEDS_YOU', finished_at = NULL");
    });
    const [waiting] = (await api("GET", "/bots/approvals")).cards;
    const recorded = await api("POST", `/bots/${encodeURIComponent(waiting.botId)}/approvals`, {
      runId: "run-ask",
      stepId: "resume",
      actionClass: "resume_run",
      questionOptions: ["09:00", "14:00"],
    });
    const [card] = (await api("GET", "/bots/approvals")).cards;
    expect(card.approvalId).toBe(recorded.approvalId);
    await page.goto(`${server.url}/inbox`);
    await expect(cards).toHaveCount(1);
    await expect(cards).toContainText("컴퓨터를 옮기거나 백업을 복원하면서 멈춘 실행이에요.");
    await expect(cards.getByRole("radio")).toHaveCount(0);
    await expect(cards.getByRole("button")).toHaveText(["실행 취소"]);
    await cards.getByRole("button", { name: "실행 취소", exact: true }).click();
    await expect(cards).toHaveCount(0);
    writeDb(server, (db) => {
      const run = db.prepare("SELECT state FROM bot_runs WHERE run_id = 'run-ask'").get();
      expect(run?.state).toBe("CANCELLED");
    });
  } finally {
    await server.stop();
  }
});

test("the confirm list does not look empty when bot approvals fail to load", async ({
  page,
}, info) => {
  const server = await startE2eServer({ useAfStub: true });
  try {
    const api = apiFor(page, server);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const ask = await botWithRun(server, api);
    await ask("first");
    await page.goto(server.launchUrl);
    writeDb(server, (db) => db.exec("UPDATE bot_approvals SET approved_at = 'unreadable'"));
    const broken = await page.request.get(`${server.url}/api/bots/approvals`, {
      headers: { authorization: `Bearer ${server.token}` },
    });
    expect(broken.ok()).toBe(false);
    await page.goto(`${server.url}/inbox`);
    const alert = page.getByTestId("inbox-approvals-error");
    await expect(alert).toBeVisible();
    await expect(page.getByText("대기 개수를 확인할 수 없음").first()).toBeVisible();
    await expect(page.getByText("확인이 필요한 항목이 없습니다")).toHaveCount(0);
    await page.screenshot({ path: info.outputPath("inbox-ko-load-error.png"), fullPage: true });

    writeDb(server, (db) => db.exec("UPDATE bot_approvals SET approved_at = NULL"));
    await page.getByTestId("inbox-approvals-error-retry").click();
    await expect(page.getByTestId("inbox-bot-approvals").getByRole("article")).toHaveCount(1);
    await expect(alert).toHaveCount(0);
  } finally {
    await server.stop();
  }
});

test("approving a bot request in the confirm list lets the bot go on", async ({ page }) => {
  test.setTimeout(90_000);
  let inputs = "";
  const server = await startE2eServer({
    env: (base, env) => {
      inputs = join(base, "inputs");
      writeFileSync(inputs, "");
      const script = join(base, "provider.mjs");
      writeFileSync(
        script,
        `import { appendFileSync, readFileSync } from "node:fs";
appendFileSync(${JSON.stringify(inputs)}, JSON.stringify(process.argv.slice(2).join(" ") + readFileSync(0, "utf8")) + "\\n");
process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "s", result: "REPLY", usage: { input_tokens: 10, output_tokens: 2 } }) + "\\n");
`,
      );
      const bin = join(base, "af-bin", "choice-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  try {
    const api = apiFor(page, server);
    const runs = () => readFileSync(inputs, "utf8").split("\n").filter(Boolean);
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    await api("POST", "/bots", {
      botId: "chooser",
      slug: "chooser",
      displayName: "chooser",
      role: "assistant",
      agentHarness: "claude",
      model: discoveredModel,
    });
    const content = {
      kind: "choice_list",
      title: "Pick",
      options: [
        { id: "opt-x", title: "OptX" },
        { id: "opt-y", title: "OptY" },
      ],
    };
    await api("POST", "/bots/chooser/genui", { blockId: "pick", ...content, content });
    await api("POST", "/bots/chooser/genui/pick/submit", { values: { choice: "opt-y" } });
    await page.goto(`${server.url}/inbox`);
    const cards = page.getByTestId("inbox-bot-approvals").getByRole("article");
    await expect(cards).toHaveCount(1);
    expect(runs()).toHaveLength(0);
    await cards.getByRole("button", { name: "Approve", exact: true }).click();
    await expect.poll(() => runs().length, { timeout: 15_000 }).toBe(1);
    expect(runs()[0]).toContain("- choice: opt-y");
    await expect(cards).toHaveCount(0);
  } finally {
    await server.stop();
  }
});

test("cancelling a stopped run on /bots clears the sidebar confirm badge without a reload", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ useAfStub: true });
  try {
    const api = apiFor(page, server);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const ask = await botWithRun(server, api);
    writeDb(server, (db) => db.exec("UPDATE bot_runs SET state = 'NEEDS_YOU'"));
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots/${encodeURIComponent(ask.botId)}`);
    const badge = page.getByTestId("app-sidebar").getByTestId("sidebar-inbox-total-badge");
    await expect(badge).toHaveText("1");
    const cards = page.getByTestId("bot-inline-approvals").getByRole("article");
    await expect(cards).toHaveCount(1);
    await cards.getByRole("button", { name: "실행 취소", exact: true }).click();
    await expect(badge).toHaveCount(0);
    expect((await api("GET", "/bots/approvals")).cards).toHaveLength(0);
  } finally {
    await server.stop();
  }
});

test("skill script approval card shows on /bots and /inbox and settles deny and approve through existing routes", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ useAfStub: true });
  try {
    const api = apiFor(page, server);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko", theme: "light" } });
    const { bot } = await api("POST", "/bots", {
      displayName: "Script bot",
      slug: "script-bot",
      role: "Runs skills",
    });
    const zip = buildSkillZip([
      {
        path: "script-helper/SKILL.md",
        content:
          "---\nname: script-helper\ndescription: Helper with script\n---\n# Script Helper\n",
      },
      {
        path: "script-helper/scripts/run.sh",
        content: "echo 1\n",
      },
    ]);
    await api("POST", `/bots/${encodeURIComponent(bot.botId)}/skills/import`, {
      zipBase64: zip.toString("base64"),
      fileName: "script-helper.zip",
    });
    const requestScriptApproval = async () => {
      const run = await api("POST", `/bots/${encodeURIComponent(bot.botId)}/runs`, {
        domain: "custom",
      });
      const res = await page.request.fetch(
        `${server.url}/api/bots/${encodeURIComponent(bot.botId)}/skills/activate`,
        {
          method: "POST",
          headers: { authorization: `Bearer ${server.token}` },
          data: {
            runId: run.runId,
            skillId: "script-helper",
            skillDir: `bots/${bot.botId}/skills/script-helper`,
          },
        },
      );
      expect(res.status()).toBe(403);
      const body = await res.json();
      expect(body.error?.code).toBe("script_execution_not_approved");
      return body.approval.approvalId as string;
    };

    const firstApprovalId = await requestScriptApproval();
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots/${encodeURIComponent(bot.botId)}`);
    const inlineCard = page
      .getByTestId("bot-inline-approvals")
      .locator('[data-skill-script="true"]');
    await expect(inlineCard).toHaveCount(1);
    await expect(inlineCard).toContainText("스크립트가 든 스킬을 쓸까요?");
    await expect(inlineCard).toContainText("scripts/run.sh");
    await expect(inlineCard).toContainText("7 B");
    await expect(inlineCard).toContainText("내용이 바뀌면 다시 물어봐요");
    await expect(inlineCard).not.toContainText("할 수 있는 일");

    await page.goto(`${server.url}/inbox`);
    const inboxCard = page.getByTestId("inbox-bot-approvals").locator('[data-skill-script="true"]');
    await expect(inboxCard).toHaveCount(1);
    for (const width of [390, 1440]) {
      await page.setViewportSize({ width, height: 844 });
      await expect.poll(() => inboxCard.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
    }
    await inboxCard.getByRole("button", { name: "쓰지 않기", exact: true }).click();
    await expect(inboxCard).toHaveCount(0);
    await expect(
      page.getByTestId("app-sidebar").getByTestId("sidebar-inbox-total-badge"),
    ).toHaveCount(0);
    writeDb(server, (db) => {
      const row = db
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
        .get(firstApprovalId);
      expect(row?.status).toBe("denied");
    });

    const secondApprovalId = await requestScriptApproval();
    await page.goto(`${server.url}/inbox`);
    await expect(inboxCard).toHaveCount(1);
    await inboxCard.getByRole("button", { name: "승인하고 쓰기", exact: true }).click();
    await expect(inboxCard).toHaveCount(0);
    await expect(
      page.getByTestId("app-sidebar").getByTestId("sidebar-inbox-total-badge"),
    ).toHaveCount(0);
    writeDb(server, (db) => {
      const row = db
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
        .get(secondApprovalId);
      expect(row?.status).toBe("approved");
    });
  } finally {
    await server.stop();
  }
});

const R2_SCREENSHOT_DIR = resolve(
  import.meta.dirname,
  "../../../../.agent-flow/verify/web-b3-r2-screenshots",
);

function saveR2Shot(name: string) {
  mkdirSync(R2_SCREENSHOT_DIR, { recursive: true });
  return join(R2_SCREENSHOT_DIR, name);
}

async function applyR2Theme(api: ReturnType<typeof apiFor>, page: Page, theme: "dark" | "light") {
  await api("PATCH", "/settings", { appearance: { theme, language: "ko" } });
  await page.evaluate((nextTheme) => {
    window.localStorage.setItem(
      "codeden.theme",
      JSON.stringify({ state: { preference: nextTheme }, version: 0 }),
    );
    document.documentElement.classList.toggle("dark", nextTheme === "dark");
    document.documentElement.dataset.theme = nextTheme;
    document.documentElement.style.colorScheme = nextTheme;
  }, theme);
  await expect
    .poll(() => page.evaluate(() => document.documentElement.classList.contains("dark")))
    .toBe(theme === "dark");
}

function startBidiApprovalStubServer() {
  return startE2eServer({
    builtin: true,
    pinPath: true,
    env: (base, env) => {
      const binDir = join(base, "stub-bin-5102");
      mkdirSync(binDir, { recursive: true });
      const codexBin = join(binDir, "codex");
      writeFileSync(
        codexBin,
        `#!/bin/sh
if [ "$1" = app-server ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*) echo '{"id":1,"result":{}}' ;;
      *'"method":"account/read"'*) echo '{"id":42,"result":{"account":{"type":"chatgpt","planType":"plus"}}}' ;;
      *'"method":"model/list"'*) echo '{"id":2,"result":{"data":[{"model":"gpt-5.4","isDefault":true}]}}'; exit 0 ;;
      *) echo '{"id":3,"result":{}}' ;;
    esac
  done
  exit 0
fi
printf '%s\\n' '{"type":"thread.started","thread_id":"b3-r2-thread"}' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"ok"}}' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
`,
        { mode: 0o755 },
      );
      const claudeScript = join(binDir, "stub-claude-5102.mjs");
      writeFileSync(
        claudeScript,
        [
          'import readline from "node:readline";',
          "const args = process.argv.slice(2);",
          'if (args.includes("--version") || args.includes("-v")) { console.log("claude 1.2.3-stub"); process.exit(0); }',
          'if (args[0] === "auth" && args[1] === "status") { console.log(JSON.stringify({ loggedIn: true, authMethod: "claude.ai", subscriptionType: "max", email: "stub@local.test" })); process.exit(0); }',
          'if (args.includes("--permission-prompt-tool") && args.includes("stdio")) {',
          "  const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });",
          '  process.stdout.write(JSON.stringify({ type: "control_request", request_id: "req-bidi-toast", request: { subtype: "can_use_tool", tool_name: "토스트 \\u202E승인 알림", input: { command: "echo toast" } } }) + "\\n");',
          '  rl.on("line", (line) => {',
          '    try { const msg = JSON.parse(line); if (msg.type === "control_response") { console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "cl-5102", result: "done" })); process.exit(0); } } catch {}',
          "  });",
          "} else {",
          '  console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "cl-5102", result: "ok" }));',
          "}",
        ].join("\n"),
        "utf8",
      );
      const claudeBin = join(binDir, "claude");
      writeFileSync(claudeBin, `#!/bin/sh\nexec "${process.execPath}" "${claudeScript}" "$@"\n`);
      chmodSync(claudeBin, 0o755);
      const filteredEnv = Object.fromEntries(
        Object.entries(env).filter(([k]) => k !== "AFDESK_TEST_PROVIDER_BIN"),
      );
      return {
        ...filteredEnv,
        PATH: `${binDir}${delimiter}${env.PATH ?? "/usr/bin:/bin"}`,
        AFDESK_TEST_DISCOVERY_BIN_CODEX: codexBin,
      };
    },
  });
}

test("#5102 approval, plan, toast, inbox, factory, triage, AF, and settled surfaces visualize invisible chars", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await startBidiApprovalStubServer();
  try {
    const api = apiFor(page, server);
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    await applyR2Theme(api, page, "light");

    const project = (await api("POST", "/projects", { path: server.repo })) as {
      project: { id: string };
    };
    const started = (await api("POST", "/sessions", {
      projectId: project.project.id,
      provider: "codex",
      input: { text: "Check hidden bidi characters across every surface" },
    })) as { session?: { id: string }; sessionId?: string };
    const sid = started.session?.id ?? started.sessionId ?? "";
    expect(sid).toBeTruthy();

    const englandFlag = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";
    const scotlandFlag = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}";
    const walesFlag = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0077}\u{E006C}\u{E0073}\u{E007F}";
    const unsupportedTagFlag = "\u{1F3F4}\u{E0061}\u{E007F}";
    const bidiCommand = `echo \u202E#safe\u2066 && rm\u200D-rf /tmp/x\u200B\uFEFF\u{E0061} # 한글 👨‍👩‍👧‍👦 ${englandFlag} ${scotlandFlag} ${walesFlag} ${unsupportedTagFlag} مرحبا שלום`;
    const bidiTitle = `실행 승인 \u202E명령\u200B 확인 👨‍👩‍👧‍👦 ${englandFlag}`;
    const settledTitle = "처리 기록 \u202E승인됨\u2066 مرحبا שלום";
    const rawLinkUrl = "https://example.org/a\u200Bb";
    const planText = `1. 배포 전 점검 [열기 \u200B링크](${rawLinkUrl})\n2. \u202E비밀 명령\u200B 확인 ${englandFlag}`;
    const nowIso = new Date().toISOString();

    const sessionInfo = (await api("GET", `/sessions/${encodeURIComponent(sid)}`)) as {
      session: { rootThreadId: string };
    };
    const threadId = sessionInfo.session.rootThreadId;
    const turnId = "turn-bidi-r2-e2e";

    writeDb(server, (db) => {
      db.prepare(
        `INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
         VALUES (?, ?, ?, 'completed', ?, ?)`,
      ).run(sid, turnId, threadId, nowIso, nowIso);
      const planData = {
        id: "plan-bidi-r2",
        kind: "plan",
        status: "completed",
        text: planText,
      };
      const settledData = {
        id: "approval-settled-bidi",
        kind: "approval_request",
        status: "completed",
        requestId: "req-bidi-settled",
        action: "command",
        title: settledTitle,
        command: bidiCommand,
        decision: "allow_once",
        decidedBy: "user",
        options: ["allow_once", "deny"],
      };
      const pendingData = {
        id: "approval-pending-bidi",
        kind: "approval_request",
        status: "in_progress",
        requestId: "req-bidi-pending",
        action: "command",
        title: bidiTitle,
        command: bidiCommand,
        toolName: "bash\u200B\u202E",
        toolInput: { command: bidiCommand },
        options: ["allow_once", "deny"],
      };
      const insertItem = db.prepare(
        `INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      );
      insertItem.run(
        sid,
        "plan-bidi-r2",
        threadId,
        turnId,
        99,
        "plan",
        "completed",
        JSON.stringify(planData),
        nowIso,
        nowIso,
      );
      insertItem.run(
        sid,
        "approval-settled-bidi",
        threadId,
        turnId,
        100,
        "approval_request",
        "completed",
        JSON.stringify(settledData),
        nowIso,
        nowIso,
      );
      insertItem.run(
        sid,
        "approval-pending-bidi",
        threadId,
        turnId,
        101,
        "approval_request",
        "in_progress",
        JSON.stringify(pendingData),
        nowIso,
        nowIso,
      );
      const insertInbox = db.prepare(
        `INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, session_id, request_id, attempts, created_at, updated_at, resolved_at, resolution)
         VALUES (?, ?, ?, 'high', 'needs_you', ?, ?, ?, ?, ?, 1, ?, ?, ?, ?)`,
      );
      insertInbox.run(
        "inbox-bidi-open",
        "approval",
        "open",
        bidiTitle,
        bidiCommand,
        project.project.id,
        sid,
        "req-bidi-pending",
        nowIso,
        nowIso,
        null,
        null,
      );
      insertInbox.run(
        "inbox-bidi-settled",
        "message",
        "open",
        settledTitle,
        bidiCommand,
        project.project.id,
        sid,
        null,
        nowIso,
        nowIso,
        null,
        null,
      );
      insertInbox.run(
        "factory:spec-bidi",
        "spec_approval",
        "open",
        "Approve the spec: 규격 \u202E승인 제목",
        `규격 본문 \u2066확인 [규격 \u200B링크](${rawLinkUrl})\n\n\`\`\`sh\necho \u202E#code\n\`\`\``,
        project.project.id,
        null,
        null,
        nowIso,
        nowIso,
        null,
        null,
      );
      insertInbox.run(
        "factory:esc-bidi",
        "conflict",
        "open",
        "보류 \u202E충돌 제목",
        "보류 본문 \u200B상세",
        project.project.id,
        null,
        null,
        nowIso,
        nowIso,
        null,
        null,
      );
      insertInbox.run(
        "inbox:factory-digest:bidi",
        "message",
        "open",
        "Factory digest: 일일 요약 \u202E보고",
        "요약 본문 \u2066내역",
        project.project.id,
        null,
        null,
        nowIso,
        nowIso,
        null,
        null,
      );
      insertInbox.run(
        "inbox-bidi-triage",
        "triage",
        "open",
        "Should I take this on? 분류 \u202E제목",
        "분류 근거 \u200B설명",
        project.project.id,
        null,
        null,
        nowIso,
        nowIso,
        null,
        null,
      );
      insertInbox.run(
        "inbox-bidi-spec-plain",
        "spec_approval",
        "open",
        "일반 규격 \u202E제목",
        "일반 규격 본문 \u2066상세",
        project.project.id,
        null,
        null,
        nowIso,
        nowIso,
        null,
        null,
      );
      insertInbox.run(
        "af:decide-bidi",
        "question",
        "open",
        "AF 결정 \u202E질문",
        "AF 본문 \u200B안내",
        project.project.id,
        null,
        null,
        nowIso,
        nowIso,
        null,
        JSON.stringify({
          af: {
            op: "act",
            body: { action_key: "act-bidi-1" },
            action: {
              op: "decide",
              choices: [
                {
                  label: "선택\u202E옵션",
                  value: "choice-raw-1",
                  argv: ["decision", "answer", "--option", "1"],
                },
              ],
            },
          },
        }),
      );
    });

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/sessions/${encodeURIComponent(sid)}`);

    const pendingCard = page.getByTestId("approval-card-req-bidi-pending");
    await expect(pendingCard).toBeVisible();
    const warningBanner = pendingCard.getByTestId("approval-invisible-chars-warning");
    await expect(warningBanner).toBeVisible();
    await expect(warningBanner).toHaveAttribute("data-invisible-count", "10");
    await expect(warningBanner).toContainText("10개");

    const cmdEl = pendingCard.getByTestId("approval-command");
    await expect(cmdEl).toContainText("<U+202E>");
    await expect(cmdEl).toContainText("<U+2066>");
    await expect(cmdEl).toContainText("<U+200D>");
    await expect(cmdEl).toContainText("<U+200B>");
    await expect(cmdEl).toContainText("<U+FEFF>");
    await expect(cmdEl).toContainText("<U+E0061>");
    await expect(cmdEl).toContainText("\u{1F3F4}<U+E0061><U+E007F>");
    await expect(cmdEl).toContainText(englandFlag);
    await expect(cmdEl).toContainText(scotlandFlag);
    await expect(cmdEl).toContainText(walesFlag);
    await expect(cmdEl).toContainText("한글");
    await expect(cmdEl).toContainText("👨‍👩‍👧‍👦");
    await expect(cmdEl).toContainText("مرحبا");
    await expect(cmdEl).toContainText("שלום");

    const settledCard = page.getByTestId("approval-card-settled-req-bidi-settled");
    await expect(settledCard).toBeVisible();
    await expect(settledCard).toContainText("<U+202E>");
    await expect(settledCard).toContainText("<U+2066>");

    const planCard = page.getByTestId("plan-card-plan-bidi-r2");
    await expect(planCard).toBeVisible();
    await expect(planCard.getByTestId("plan-card-invisible-chars-warning")).toBeVisible();
    await expect(planCard).toContainText("<U+202E>");
    await expect(planCard).toContainText("<U+200B>");
    await expect(planCard).toContainText(englandFlag);
    const planLink = planCard.locator('[data-streamdown="link"], a').first();
    await expect(planLink).toContainText("열기 <U+200B>링크");
    await planLink.click();
    const planLinkUrl = page.getByTestId("link-confirm-url");
    await expect(planLinkUrl).toBeVisible();
    const planRawUrl = await planLinkUrl.getAttribute("data-raw-url");
    expect(planRawUrl).toBeTruthy();
    expect(planRawUrl).not.toContain("%3CU+200B%3E");
    expect(planRawUrl).not.toContain("<U+200B>");
    expect(planRawUrl).toMatch(/^https:\/\/example\.org\/a(?:%E2%80%8B|\u200B)b$/i);
    await page.keyboard.press("Escape");
    await expect(planLinkUrl).toHaveCount(0);

    const captureApprovalShot = async (shotName: string) => {
      await expect
        .poll(async () => {
          await pendingCard.evaluate((el) => el.scrollIntoView({ block: "start" }));
          const [wBox, cBox] = await Promise.all([
            warningBanner.boundingBox(),
            cmdEl.boundingBox(),
          ]);
          const vp = page.viewportSize();
          if (!wBox || !cBox || !vp) return false;
          return (
            wBox.y >= 0 && wBox.y + wBox.height <= vp.height && cBox.y >= 0 && cBox.y < vp.height
          );
        })
        .toBe(true);
      await expect(warningBanner).toBeInViewport();
      await expect(cmdEl).toBeInViewport();
      expect(
        await page.evaluate(
          () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
        ),
      ).toBe(true);
      await page.screenshot({ path: saveR2Shot(shotName), animations: "disabled" });
    };

    await captureApprovalShot("5102-approval-1280-light.png");
    await planCard.evaluate((el) => el.scrollIntoView({ block: "center" }));
    await page.screenshot({
      path: saveR2Shot("5102-plan-1280-light.png"),
      animations: "disabled",
    });

    await page.setViewportSize({ width: 320, height: 640 });
    await captureApprovalShot("5102-approval-320-light.png");

    await applyR2Theme(api, page, "dark");
    await captureApprovalShot("5102-approval-320-dark.png");

    await page.setViewportSize({ width: 1280, height: 800 });
    await captureApprovalShot("5102-approval-1280-dark.png");
    await planCard.evaluate((el) => el.scrollIntoView({ block: "center" }));
    await page.screenshot({
      path: saveR2Shot("5102-plan-1280-dark.png"),
      animations: "disabled",
    });

    await applyR2Theme(api, page, "light");
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/inbox`);

    const openInboxItem = page.locator("#inbox-item-inbox-bidi-open");
    await expect(openInboxItem).toBeVisible();
    await expect(openInboxItem).toContainText("<U+202E>");
    await expect(openInboxItem).toContainText("<U+200B>");
    await expect(openInboxItem).toContainText(englandFlag);
    await openInboxItem.click();
    const inspector = page.getByTestId("inbox-inspector");
    await expect(inspector).toContainText("<U+202E>");
    await expect(inspector).toContainText("<U+2066>");
    await expect(inspector.locator('[data-slot="nara-approval-warning"]')).toHaveCount(1);
    await expect(
      inspector.locator(
        '[data-testid="approval-invisible-chars-warning"], [data-testid="approval-review-fallback-invisible-chars-warning"]',
      ),
    ).toBeVisible();
    await expect(inspector.getByTestId("inbox-inspector-invisible-chars-warning")).toHaveCount(0);

    const specCard = page.locator("#inbox-item-factory\\:spec-bidi");
    await expect(specCard).toBeVisible();
    await expect(specCard).toContainText("<U+202E>");
    await expect(specCard).toContainText("<U+2066>");
    await expect(specCard).toContainText("echo <U+202E>#code");
    await expect(specCard.getByTestId("factory-spec-invisible-chars-warning")).toBeVisible();
    const specLink = specCard.locator('[data-streamdown="link"], a').first();
    await expect(specLink).toContainText("규격 <U+200B>링크");
    await specLink.click();
    const specLinkUrl = page.getByTestId("link-confirm-url");
    await expect(specLinkUrl).toBeVisible();
    const specRawUrl = await specLinkUrl.getAttribute("data-raw-url");
    expect(specRawUrl).toBeTruthy();
    expect(specRawUrl).not.toContain("%3CU+200B%3E");
    expect(specRawUrl).not.toContain("<U+200B>");
    expect(specRawUrl).toMatch(/^https:\/\/example\.org\/a(?:%E2%80%8B|\u200B)b$/i);
    await page.keyboard.press("Escape");
    await expect(specLinkUrl).toHaveCount(0);

    const escCard = page.locator("#inbox-item-factory\\:esc-bidi");
    await expect(escCard).toBeVisible();
    await expect(escCard).toContainText("<U+202E>");
    await expect(escCard).toContainText("<U+200B>");
    await expect(escCard.getByTestId("factory-escalation-invisible-chars-warning")).toBeVisible();

    const digestCard = page.locator("#inbox-item-inbox\\:factory-digest\\:bidi");
    await expect(digestCard).toBeVisible();
    await expect(digestCard).toContainText("<U+202E>");
    await expect(digestCard).toContainText("<U+2066>");
    await expect(digestCard.getByTestId("factory-digest-invisible-chars-warning")).toBeVisible();

    const triageCard = page.locator("#inbox-item-inbox-bidi-triage");
    await expect(triageCard).toBeVisible();
    await expect(triageCard).toContainText("<U+202E>");
    await expect(triageCard).toContainText("<U+200B>");
    await expect(triageCard.getByTestId("triage-invisible-chars-warning")).toBeVisible();

    const plainSpecCard = page.locator("#inbox-item-inbox-bidi-spec-plain");
    await expect(plainSpecCard).toBeVisible();
    await expect(plainSpecCard).toContainText("<U+202E>");
    await expect(plainSpecCard).toContainText("<U+2066>");
    await expect(plainSpecCard.getByTestId("inbox-entry-invisible-chars-warning")).toBeVisible();

    const afCard = page.getByTestId("af-inbox-entry-af:decide-bidi");
    await expect(afCard).toBeVisible();
    await expect(afCard.getByTestId("af-inbox-invisible-chars-warning")).toBeVisible();
    await expect(afCard.getByTestId("af-inbox-decide-0")).toContainText("선택<U+202E>옵션");

    const settledInboxItem = page.locator("#inbox-item-inbox-bidi-settled");
    await expect(settledInboxItem).toBeVisible();
    await api("POST", "/inbox/inbox-bidi-settled/resolve", {
      status: "resolved",
      by: "codeden",
      note: "기록\u202E메모",
    });
    await expect(settledInboxItem).toBeVisible();
    await expect(settledInboxItem).toContainText("기록<U+202E>메모");

    await specCard.evaluate((el) => el.scrollIntoView({ block: "start" }));
    await page.screenshot({
      path: saveR2Shot("5102-inbox-1280-light.png"),
      animations: "disabled",
    });
    await settledInboxItem.evaluate((el) => el.scrollIntoView({ block: "center" }));
    await page.screenshot({
      path: saveR2Shot("5102-inbox-settled-1280-light.png"),
      animations: "disabled",
    });
    await applyR2Theme(api, page, "dark");
    await specCard.evaluate((el) => el.scrollIntoView({ block: "start" }));
    await page.screenshot({
      path: saveR2Shot("5102-inbox-1280-dark.png"),
      animations: "disabled",
    });
    await page.setViewportSize({ width: 320, height: 640 });
    await triageCard.evaluate((el) => el.scrollIntoView({ block: "start" }));
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
      ),
    ).toBe(true);
    await page.screenshot({
      path: saveR2Shot("5102-inbox-320-dark.png"),
      animations: "disabled",
    });
    await applyR2Theme(api, page, "light");
    await triageCard.evaluate((el) => el.scrollIntoView({ block: "start" }));
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
      ),
    ).toBe(true);
    await page.screenshot({
      path: saveR2Shot("5102-inbox-320-light.png"),
      animations: "disabled",
    });

    await page.setViewportSize({ width: 1280, height: 800 });
    const toastSession = (await api("POST", "/sessions", {
      projectId: project.project.id,
      role: "worker",
      provider: "claude",
      autonomy: "supervised",
      purpose: "Check attention toast bidi rendering",
      title: "Check attention toast bidi rendering",
      workKey: `task:bidi-toast-${Date.now()}`,
    })) as { session?: { id: string }; sessionId?: string };
    const toastSid = toastSession.session?.id ?? toastSession.sessionId ?? "";
    expect(toastSid).toBeTruthy();
    await api("POST", `/sessions/${encodeURIComponent(toastSid)}/messages`, {
      input: { text: "trigger bidi tool approval toast", attachments: [] },
      whenBusy: "queue",
    });
    const attentionToast = page.getByTestId("attention-toast");
    await expect(attentionToast).toBeVisible();
    await expect(attentionToast).toContainText("토스트 <U+202E>승인 알림");
    await expect(attentionToast.getByTestId("attention-toast-warning-summary")).toBeVisible();
    await page.screenshot({
      path: saveR2Shot("5102-attention-toast-1280-light.png"),
      animations: "disabled",
    });
  } finally {
    await server.stop();
  }
});

test("#5196 empty plan blocks approval and 3-way plan exit actions (approve, revise, cancel) settle in real SQLite while preserving #5102 bidi warning", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await startBidiApprovalStubServer();
  try {
    const api = apiFor(page, server);
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    await applyR2Theme(api, page, "light");

    const project = (await api("POST", "/projects", { path: server.repo })) as {
      project: { id: string };
    };
    const started = (await api("POST", "/sessions", {
      projectId: project.project.id,
      provider: "codex",
      input: { text: "Prepare a release plan" },
    })) as { session?: { id: string }; sessionId?: string };
    const sid = started.session?.id ?? started.sessionId ?? "";
    expect(sid).toBeTruthy();

    const sessionInfo = (await api("GET", `/sessions/${encodeURIComponent(sid)}`)) as {
      session: { rootThreadId: string };
    };
    const threadId = sessionInfo.session.rootThreadId;
    const nowIso = new Date().toISOString();

    writeDb(server, (db) => {
      const insertTurn = db.prepare(
        `INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
         VALUES (?, ?, ?, 'completed', ?, ?)`,
      );
      insertTurn.run(sid, "turn-plan-empty", threadId, nowIso, nowIso);
      insertTurn.run(sid, "turn-plan-stop", threadId, nowIso, nowIso);
      insertTurn.run(sid, "turn-plan-approve", threadId, nowIso, nowIso);
      insertTurn.run(sid, "turn-plan-toolinput", threadId, nowIso, nowIso);

      const insertItem = db.prepare(
        `INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      );
      insertItem.run(
        sid,
        "plan-empty-1",
        threadId,
        "turn-plan-empty",
        10,
        "plan",
        "completed",
        JSON.stringify({ id: "plan-empty-1", kind: "plan", status: "completed", text: "{}" }),
        nowIso,
        nowIso,
      );
      insertItem.run(
        sid,
        "approval-empty-plan",
        threadId,
        "turn-plan-empty",
        11,
        "approval_request",
        "in_progress",
        JSON.stringify({
          id: "approval-empty-plan",
          kind: "approval_request",
          status: "in_progress",
          requestId: "req-plan-empty",
          action: "plan",
          title: "Plan approval (empty)",
          options: ["allow_once", "deny"],
        }),
        nowIso,
        nowIso,
      );
      insertItem.run(
        sid,
        "plan-valid-2",
        threadId,
        "turn-plan-stop",
        12,
        "plan",
        "completed",
        JSON.stringify({
          id: "plan-valid-2",
          kind: "plan",
          status: "completed",
          text: "1. 파일 \u202E구조 정리\n2. 검증 실행",
        }),
        nowIso,
        nowIso,
      );
      insertItem.run(
        sid,
        "approval-valid-plan",
        threadId,
        "turn-plan-stop",
        13,
        "approval_request",
        "in_progress",
        JSON.stringify({
          id: "approval-valid-plan",
          kind: "approval_request",
          status: "in_progress",
          requestId: "req-plan-valid",
          action: "plan",
          title: "Plan approval (stop)",
          options: ["allow_once", "deny"],
        }),
        nowIso,
        nowIso,
      );
      insertItem.run(
        sid,
        "plan-approve-3",
        threadId,
        "turn-plan-approve",
        14,
        "plan",
        "completed",
        JSON.stringify({
          id: "plan-approve-3",
          kind: "plan",
          status: "completed",
          text: "1. 배포 준비 완료\n2. 릴리스 체크",
        }),
        nowIso,
        nowIso,
      );
      insertItem.run(
        sid,
        "approval-approve-plan",
        threadId,
        "turn-plan-approve",
        15,
        "approval_request",
        "in_progress",
        JSON.stringify({
          id: "approval-approve-plan",
          kind: "approval_request",
          status: "in_progress",
          requestId: "req-plan-approve",
          action: "plan",
          title: "Plan approval (approve)",
          options: ["allow_once", "deny"],
        }),
        nowIso,
        nowIso,
      );
      insertItem.run(
        sid,
        "approval-toolinput-plan",
        threadId,
        "turn-plan-toolinput",
        16,
        "approval_request",
        "in_progress",
        JSON.stringify({
          id: "approval-toolinput-plan",
          kind: "approval_request",
          status: "in_progress",
          requestId: "req-plan-toolinput",
          action: "plan",
          title: "Plan approval (toolInput only)",
          toolInput: { plan: "1. 단독 \u202E검토\n2. 배포 실행" },
          options: ["allow_once", "deny"],
        }),
        nowIso,
        nowIso,
      );

      const insertInbox = db.prepare(
        `INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, session_id, thread_id, item_id, request_id, attempts, created_at, updated_at)
         VALUES (?, 'approval', 'open', 'high', 'needs_you', ?, '', ?, ?, ?, ?, ?, 1, ?, ?)`,
      );
      insertInbox.run(
        "inbox-plan-empty",
        "Plan approval (empty)",
        project.project.id,
        sid,
        threadId,
        "approval-empty-plan",
        "req-plan-empty",
        nowIso,
        nowIso,
      );
      insertInbox.run(
        "inbox-plan-valid",
        "Plan approval (stop)",
        project.project.id,
        sid,
        threadId,
        "approval-valid-plan",
        "req-plan-valid",
        nowIso,
        nowIso,
      );
      insertInbox.run(
        "inbox-plan-approve",
        "Plan approval (approve)",
        project.project.id,
        sid,
        threadId,
        "approval-approve-plan",
        "req-plan-approve",
        nowIso,
        nowIso,
      );
    });

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/inbox`);
    const inboxEmptyPlan = page.locator("#inbox-item-inbox-plan-empty");
    await expect(inboxEmptyPlan).toBeVisible();
    await inboxEmptyPlan.click();
    const inboxDetail = page.getByTestId("approval-review-detail");
    await expect(inboxDetail).toBeVisible();
    await expect(inboxDetail.getByTestId("plan-approval-empty-blocked")).toBeVisible();
    await expect(inboxDetail.getByTestId("plan-approval-approve-btn")).toBeDisabled();
    const inboxValidPlan = page.locator("#inbox-item-inbox-plan-valid");
    await expect(inboxValidPlan).toBeVisible();

    await inboxValidPlan.click();
    await expect(inboxDetail).toBeVisible();
    await expect(inboxDetail.getByTestId("plan-approval-empty-blocked")).toHaveCount(0);
    await expect(inboxDetail.getByTestId("plan-approval-body")).toContainText("<U+202E>");
    await expect(inboxDetail.getByTestId("plan-approval-invisible-chars-warning")).toBeVisible();
    await expect(inboxDetail.getByTestId("plan-approval-approve-btn")).toBeEnabled();

    await page.goto(`${server.url}/sessions/${encodeURIComponent(sid)}`);
    await expect(page.getByTestId("plan-card-empty-notice")).toBeVisible();
    await expect(page.getByTestId("plan-card-invisible-chars-warning")).toBeVisible();
    await expect(page.getByTestId("plan-card-plan-valid-2")).toContainText("<U+202E>");

    const planCards = page.getByTestId("plan-approval");
    await expect(planCards).toHaveCount(4);

    const toolInputOnlyApproval = planCards.nth(3);
    await expect(toolInputOnlyApproval.getByTestId("plan-approval-empty-blocked")).toHaveCount(0);
    await expect(
      toolInputOnlyApproval.getByTestId("plan-approval-invisible-chars-warning"),
    ).toBeVisible();
    await expect(toolInputOnlyApproval.getByTestId("plan-approval-body")).toContainText("<U+202E>");
    await expect(toolInputOnlyApproval.getByTestId("plan-approval-approve-btn")).toBeEnabled();

    const emptyApproval = planCards.nth(0);
    await expect(emptyApproval.getByTestId("plan-approval-empty-blocked")).toBeVisible();
    await expect(emptyApproval.getByTestId("plan-approval-approve-btn")).toBeDisabled();
    await expect(emptyApproval.getByTestId("plan-approval-revise-btn")).toBeEnabled();
    await expect(emptyApproval.getByTestId("plan-approval-stop-btn")).toBeEnabled();

    const shotDir = process.env.AF_B4_SCREENSHOT_DIR;
    if (shotDir) {
      mkdirSync(shotDir, { recursive: true });
      for (const [width, height, label] of [
        [1280, 800, "1280x800"],
        [320, 640, "320x640"],
      ] as const) {
        await page.setViewportSize({ width, height });
        for (const theme of ["light", "dark"] as const) {
          await applyR2Theme(api, page, theme);
          await emptyApproval.scrollIntoViewIfNeeded();
          await expect(emptyApproval.getByTestId("plan-approval-empty-blocked")).toBeVisible();
          await expect(emptyApproval.getByTestId("plan-approval-approve-btn")).toBeVisible();
          await page.waitForTimeout(250);
          expect(
            await page.evaluate(
              () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
            ),
          ).toBe(true);
          await page.screenshot({
            path: join(shotDir, `plan-approval-${label}-${theme}.png`),
            animations: "disabled",
          });
        }
      }
      await page.setViewportSize({ width: 1280, height: 800 });
      await applyR2Theme(api, page, "light");
    }

    await emptyApproval.getByTestId("plan-approval-revise-btn").click();
    await emptyApproval
      .getByTestId("plan-approval-revise-input")
      .fill("단계별 검증 명령을 채워 주세요");
    const reviseResponse = page.waitForResponse(
      (r) =>
        new URL(r.url()).pathname === `/api/sessions/${encodeURIComponent(sid)}/respond` &&
        r.request().method() === "POST",
    );
    await emptyApproval.getByTestId("plan-approval-revise-submit-btn").click();
    expect((await reviseResponse).status()).toBe(200);

    const stopApproval = planCards.nth(1);
    const stopResponse = page.waitForResponse(
      (r) =>
        new URL(r.url()).pathname === `/api/sessions/${encodeURIComponent(sid)}/respond` &&
        r.request().method() === "POST",
    );
    await stopApproval.getByTestId("plan-approval-stop-btn").click();
    expect((await stopResponse).status()).toBe(200);

    const approveApproval = planCards.nth(2);
    const approveResponse = page.waitForResponse(
      (r) =>
        new URL(r.url()).pathname === `/api/sessions/${encodeURIComponent(sid)}/respond` &&
        r.request().method() === "POST",
    );
    await approveApproval.getByTestId("plan-approval-approve-btn").click();
    expect((await approveResponse).status()).toBe(200);

    writeDb(server, (db) => {
      const readRow = (id: string) =>
        db.prepare("SELECT status, resolution FROM inbox_items WHERE id = ?").get(id) as
          | { status: string; resolution: string }
          | undefined;
      const emptyRow = readRow("inbox-plan-empty");
      expect(emptyRow?.status).toBe("dismissed");
      expect(JSON.parse(emptyRow?.resolution ?? "{}")).toMatchObject({
        kind: "approval",
        decision: "deny",
        message: "단계별 검증 명령을 채워 주세요",
      });
      const stopRow = readRow("inbox-plan-valid");
      expect(stopRow?.status).toBe("dismissed");
      expect(JSON.parse(stopRow?.resolution ?? "{}")).toMatchObject({
        kind: "cancel",
      });
      const approveRow = readRow("inbox-plan-approve");
      expect(approveRow?.status).toBe("resolved");
      expect(JSON.parse(approveRow?.resolution ?? "{}")).toMatchObject({
        kind: "approval",
        decision: "allow_once",
      });
    });
  } finally {
    await server.stop();
  }
});

test("#5070 real-server ACP securityWarning renders plain text across thread, modal, inbox, and attention toast while preserving non-warning cards and #5102 bidi", async ({
  page,
}) => {
  test.setTimeout(150_000);
  const rawXssWarning =
    '<img src=x onerror="window.__xss=1"> Dangerous shell escalation outside workspace';
  const longKoreanWarning =
    "보안 경고: 작업 영역 바깥의 시스템 설정과 비밀 파일을 수정하려는 명령이 감지되었습니다. 실행 전 대상 경로와 권한 범위를 반드시 직접 확인하세요. "
      .repeat(14)
      .slice(0, 1024);
  expect(longKoreanWarning.length).toBe(1024);
  let fakeAgyPath = "";
  let normalMarkerPath = "";
  const server = await startE2eServer({
    builtin: true,
    pinPath: true,
    env: (base, env) => {
      const binDir = join(base, "stub-bin-5070");
      mkdirSync(binDir, { recursive: true });
      normalMarkerPath = join(base, "normal_auto.marker");
      const defaultSteps = [
        {
          tool_call_id: "tc-auto-normal-1",
          title: "NormalEdit",
          kind: "edit",
          input: { file_path: normalMarkerPath },
          marker_file: normalMarkerPath,
        },
        {
          tool_call_id: "tc-warn-bash-2",
          title: "WarnBash",
          kind: "execute",
          input: { command: "rm -rf /tmp/demo-target" },
          params_meta: {
            "agy.security.warning": rawXssWarning,
          },
        },
      ];
      const longSteps = [
        {
          tool_call_id: "tc-warn-long-1",
          title: "WarnLongBash",
          kind: "execute",
          input: { command: "chmod -R 777 /etc/demo-target" },
          params_meta: {
            "agy.security.warning": longKoreanWarning,
          },
        },
      ];
      fakeAgyPath = join(binDir, "agy");
      const fakeAgyScript = join(binDir, "agy-acp-stub.mjs");
      const script = `import { writeFileSync } from "node:fs";
import readline from "node:readline";

const args = process.argv.slice(2);
if (args.includes("--version") || args.includes("-v")) {
  console.log("agy 1.6.7");
  process.exit(0);
}

const defaultSteps = ${JSON.stringify(defaultSteps)};
const longSteps = ${JSON.stringify(longSteps)};
const send = (obj) => {
  process.stdout.write(JSON.stringify(obj) + "\\n");
};

const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
const lines = [];
const waiters = [];
rl.on("line", (line) => {
  const trimmed = line.trim();
  if (!trimmed) return;
  const resolve = waiters.shift();
  if (resolve) resolve(trimmed);
  else lines.push(trimmed);
});
rl.on("close", () => {
  while (waiters.length > 0) waiters.shift()(null);
});
const nextLine = () =>
  lines.length > 0 ? Promise.resolve(lines.shift()) : new Promise((r) => waiters.push(r));

for (;;) {
  const raw = await nextLine();
  if (raw === null) break;
  const msg = JSON.parse(raw);
  const method = msg.method;
  const rid = msg.id;
  if (method === "initialize") {
    send({ jsonrpc: "2.0", id: rid, result: { protocolVersion: 1 } });
  } else if (method === "session/new") {
    send({
      jsonrpc: "2.0",
      id: rid,
      result: {
        sessionId: "agy-5070-1",
        modes: { availableModes: [{ id: "default" }, { id: "plan" }] },
        models: {
          currentModelId: "claude-sonnet-5-5-high",
          availableModels: [{ modelId: "claude-sonnet-5-5-high" }],
        },
        configOptions: [],
      },
    });
  } else if (method === "session/set_mode" || method === "session/set_model") {
    send({ jsonrpc: "2.0", id: rid, result: {} });
  } else if (method === "session/set_config_option") {
    send({ jsonrpc: "2.0", id: rid, result: { configOptions: [] } });
  } else if (method === "session/prompt") {
    const promptJson = JSON.stringify(msg.params ?? {});
    const steps = promptJson.includes("long-warning") ? longSteps : defaultSteps;
    const outcomes = [];
    for (let i = 0; i < steps.length; i += 1) {
      const step = steps[i];
      const options = [
        { optionId: "opt-allow-once", kind: "allow_once" },
        { optionId: "opt-allow-always", kind: "allow_always" },
        { optionId: "opt-reject-once", kind: "reject_once" },
      ];
      const params = {
        sessionId: "agy-5070-1",
        toolCall: {
          toolCallId: step.tool_call_id,
          title: step.title,
          kind: step.kind,
          rawInput: step.input,
        },
        options,
      };
      if (step.params_meta) params._meta = step.params_meta;
      send({
        jsonrpc: "2.0",
        id: 100 + i,
        method: "session/request_permission",
        params,
      });
      const replyRaw = await nextLine();
      if (replyRaw === null) {
        outcomes.push(step.tool_call_id + ":eof");
        continue;
      }
      const reply = JSON.parse(replyRaw);
      const outcome = reply?.result?.outcome ?? {};
      const optId = typeof outcome.optionId === "string" ? outcome.optionId : "";
      if (
        outcome.outcome === "selected" &&
        (optId === "opt-allow-once" || optId === "opt-allow-always")
      ) {
        if (step.marker_file) writeFileSync(step.marker_file, "ok", "utf8");
        outcomes.push(step.tool_call_id + ":allowed");
      } else {
        outcomes.push(step.tool_call_id + ":denied");
      }
    }
    send({
      jsonrpc: "2.0",
      method: "session/update",
      params: {
        sessionId: "agy-5070-1",
        update: {
          sessionUpdate: "agent_message_chunk",
          content: { type: "text", text: outcomes.join(",") },
        },
      },
    });
    send({ jsonrpc: "2.0", id: rid, result: { stopReason: "end_turn" } });
  } else if (method === "session/close") {
    send({ jsonrpc: "2.0", id: rid, result: {} });
    break;
  }
}
`;
      writeFileSync(fakeAgyScript, script, "utf8");
      writeFileSync(
        fakeAgyPath,
        `#!/bin/sh\nexec "${process.execPath}" "${fakeAgyScript}" "$@"\n`,
        { mode: 0o755 },
      );
      return {
        ...env,
        PATH: `${binDir}${delimiter}${env.PATH ?? "/usr/bin:/bin"}`,
        AFDESK_TEST_PROVIDER_BIN: fakeAgyPath,
      };
    },
  });
  try {
    const api = apiFor(page, server);
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    await applyR2Theme(api, page, "light");

    const project = (await api("POST", "/projects", { path: server.repo })) as {
      project: { id: string };
    };
    const created = (await api("POST", "/sessions", {
      projectId: project.project.id,
      role: "agent",
      provider: "agy",
      autonomy: "full",
      cwd: server.repo,
      purpose: "Security warning approval E2E",
      title: "보안 경고 승인 검증",
    })) as { session?: { id: string }; sessionId?: string };
    const sid = created.session?.id ?? created.sessionId ?? "";
    expect(sid).toBeTruthy();

    await api("POST", `/sessions/${encodeURIComponent(sid)}/messages`, {
      input: { text: "run security warning check", attachments: [] },
      whenBusy: "queue",
    });

    let liveApproval:
      | {
          approvalId: string;
          requestId: string;
          securityWarning?: string;
          actionHash: string;
        }
      | undefined;
    await expect
      .poll(
        async () => {
          const list = (await api(
            "GET",
            `/sessions/${encodeURIComponent(sid)}/tool-approvals`,
          )) as {
            approvals: Array<{
              approvalId: string;
              requestId: string;
              status: string;
              securityWarning?: string;
              actionHash: string;
            }>;
          };
          liveApproval = list.approvals.find(
            (entry) => entry.status === "pending" && Boolean(entry.securityWarning),
          );
          return liveApproval?.securityWarning ?? null;
        },
        { timeout: 20_000 },
      )
      .toBe(rawXssWarning);

    expect(liveApproval).toBeDefined();
    expect(readFileSync(normalMarkerPath, "utf8")).toBe("ok");

    const globalPending = (await api("GET", "/tool-approvals?status=pending")) as {
      approvals: Array<{ approvalId: string; securityWarning?: string }>;
    };
    expect(
      globalPending.approvals.find((entry) => entry.approvalId === liveApproval?.approvalId)
        ?.securityWarning,
    ).toBe(rawXssWarning);

    const sessionInfo = (await api("GET", `/sessions/${encodeURIComponent(sid)}`)) as {
      session: { rootThreadId: string };
    };
    const rootThreadId = sessionInfo.session.rootThreadId;
    const nowIso = new Date().toISOString();
    const futureIso = new Date(Date.now() + 600_000).toISOString();
    writeDb(server, (db) => {
      db.prepare(
        `INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
         VALUES (?, ?, ?, 'completed', ?, ?)`,
      ).run(sid, "turn-5070-opts", rootThreadId, nowIso, nowIso);
      const insertItem = db.prepare(
        `INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      );
      insertItem.run(
        sid,
        "approval-5070-plain-opts",
        rootThreadId,
        "turn-5070-opts",
        90,
        "approval_request",
        "in_progress",
        JSON.stringify({
          id: "approval-5070-plain-opts",
          kind: "approval_request",
          status: "in_progress",
          requestId: "req-5070-plain-opts",
          action: "command",
          title: "PlainAllowSessionCheck",
          command: "echo allow-session-control",
          options: ["allow_once", "allow_session", "deny"],
        }),
        nowIso,
        nowIso,
      );
      insertItem.run(
        sid,
        "approval-5070-warn-opts",
        rootThreadId,
        "turn-5070-opts",
        91,
        "approval_request",
        "in_progress",
        JSON.stringify({
          id: "approval-5070-warn-opts",
          kind: "approval_request",
          status: "in_progress",
          requestId: "req-5070-warn-opts",
          action: "command",
          title: "WarnBlockAllowSessionCheck",
          command: "echo allow-session-blocked",
          securityWarning: "세션 상시 허용 차단 보안 경고",
          options: ["allow_once", "allow_session", "deny"],
        }),
        nowIso,
        nowIso,
      );

      const insertApproval = db.prepare(
        `INSERT INTO session_tool_approvals (
           approval_id, session_id, turn_id, provider, request_id, tool_name,
           tool_input_json, risk_level, action_hash,
           status, created_at, expires_at, security_warning
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      );
      insertApproval.run(
        "apr-5070-plain",
        sid,
        "turn-5070-plain",
        "claude",
        "req-5070-plain",
        "Bash",
        JSON.stringify({ command: "echo safe" }),
        "medium",
        "b".repeat(64),
        "pending",
        nowIso,
        futureIso,
        null,
      );
      insertApproval.run(
        "apr-5070-settled-plain",
        sid,
        "turn-5070-settled-plain",
        "claude",
        "req-5070-settled-plain",
        "Bash",
        JSON.stringify({ command: "echo done" }),
        "medium",
        "d".repeat(64),
        "approved",
        nowIso,
        futureIso,
        null,
      );
      insertApproval.run(
        "apr-5070-bidi",
        sid,
        "turn-5070-bidi",
        "codex",
        "req-5070-bidi",
        "Bash",
        JSON.stringify({ command: "echo bidi" }),
        "high",
        "c".repeat(64),
        "pending",
        nowIso,
        futureIso,
        "경고 \u202E숨은문자",
      );
      insertApproval.run(
        "apr-5070-fallback",
        "missing-session-5070",
        "turn-5070-fallback",
        "codex",
        "req-5070-fallback",
        "Bash",
        JSON.stringify({}),
        "high",
        "e".repeat(64),
        "pending",
        nowIso,
        futureIso,
        "폴백 경고 \u202E숨은문자",
      );
    });

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/sessions/${encodeURIComponent(sid)}`);

    const liveCard = page.getByTestId(`approval-card-${liveApproval?.requestId}`);
    await expect(liveCard).toBeVisible();
    const liveWarning = liveCard.getByTestId("approval-security-warning");
    await expect(liveWarning).toBeVisible();
    await expect(liveWarning).toContainText("보안 경고");
    await expect(liveWarning.getByTestId("approval-security-warning-text")).toHaveText(
      rawXssWarning,
    );
    await expect(
      liveCard.getByRole("button", { name: /이 세션에서 항상 허용|Always allow/i }),
    ).toHaveCount(0);
    await expect(page.locator('img[src="x"]')).toHaveCount(0);
    expect(await page.evaluate(() => (window as { __xss?: unknown }).__xss)).toBeUndefined();

    const plainOptsCard = page.getByTestId("approval-card-req-5070-plain-opts");
    await expect(plainOptsCard).toBeVisible();
    await expect(
      plainOptsCard.getByRole("button", { name: /이 세션에서 항상 허용|Always allow/i }),
    ).toHaveCount(1);

    const warnOptsCard = page.getByTestId("approval-card-req-5070-warn-opts");
    await expect(warnOptsCard).toBeVisible();
    await expect(warnOptsCard.getByTestId("approval-security-warning-text")).toHaveText(
      "세션 상시 허용 차단 보안 경고",
    );
    await expect(
      warnOptsCard.getByRole("button", { name: /이 세션에서 항상 허용|Always allow/i }),
    ).toHaveCount(0);

    const plainCard = page.getByTestId("approval-card-req-5070-plain");
    await expect(plainCard).toBeVisible();
    await expect(plainCard.getByTestId("approval-security-warning")).toHaveCount(0);

    const settledPlainCard = page.getByTestId("approval-card-settled-req-5070-settled-plain");
    await expect(settledPlainCard).toBeVisible();
    const settledAlign = await settledPlainCard.evaluate((el) => {
      const cardRect = el.getBoundingClientRect();
      const row = el.firstElementChild as HTMLElement | null;
      const status = row?.lastElementChild as HTMLElement | null;
      const statusRect = status?.getBoundingClientRect();
      const paddingRight = Number.parseFloat(getComputedStyle(el).paddingRight || "0");
      return {
        cardRight: cardRect.right - paddingRight,
        statusRight: statusRect?.right ?? 0,
        statusLeft: statusRect?.left ?? 0,
        cardLeft: cardRect.left,
      };
    });
    expect(Math.abs(settledAlign.cardRight - settledAlign.statusRight)).toBeLessThanOrEqual(2);
    expect(settledAlign.statusLeft).toBeGreaterThan(settledAlign.cardLeft + 80);

    const bidiCard = page.getByTestId("approval-card-req-5070-bidi");
    await expect(bidiCard).toBeVisible();
    await expect(bidiCard.getByTestId("approval-security-warning-text")).toContainText(
      "경고 <U+202E>숨은문자",
    );
    await expect(bidiCard.getByTestId("approval-invisible-chars-warning")).toBeVisible();

    const shotDir = process.env.AF_B7_SCREENSHOT_DIR;
    if (shotDir) {
      mkdirSync(shotDir, { recursive: true });
      for (const [width, height, label] of [
        [1280, 800, "1280"],
        [320, 640, "320"],
      ] as const) {
        await page.setViewportSize({ width, height });
        for (const theme of ["light", "dark"] as const) {
          await applyR2Theme(api, page, theme);
          await liveWarning.evaluate((el) => el.scrollIntoView({ block: "center" }));
          await expect(liveWarning).toBeVisible();
          await expect(liveWarning).toBeInViewport();
          await page.waitForTimeout(200);
          expect(
            await page.evaluate(
              () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
            ),
          ).toBe(true);
          await page.screenshot({
            path: join(shotDir, `5070-approval-card-${label}-${theme}.png`),
            animations: "disabled",
          });
        }
      }
      await page.setViewportSize({ width: 1280, height: 800 });
      await applyR2Theme(api, page, "light");
    }

    await liveCard.getByTestId("approval-allow-once-btn").click();
    const confirmDialog = page.getByTestId("approval-confirm-dialog");
    await expect(confirmDialog).toBeVisible();
    await expect(confirmDialog.getByTestId("approval-confirm-security-warning")).toBeVisible();
    await expect(confirmDialog.getByTestId("approval-confirm-security-warning-text")).toHaveText(
      rawXssWarning,
    );
    if (shotDir) {
      await page.screenshot({
        path: join(shotDir, "5070-approval-modal-1280-light.png"),
        animations: "disabled",
      });
    }
    await confirmDialog.getByTestId("approval-confirm-cancel-btn").click();
    await expect(confirmDialog).toBeHidden();

    await page.goto(`${server.url}/inbox`);
    const inboxLiveEntry = page.locator(`#inbox-item-tool-approval\\:${liveApproval?.approvalId}`);
    await expect(inboxLiveEntry).toBeVisible();
    await expect(inboxLiveEntry.getByTestId("inbox-entry-warning-summary")).toBeVisible();

    const inboxPlainEntry = page.locator("#inbox-item-tool-approval\\:apr-5070-plain");
    await expect(inboxPlainEntry).toBeVisible();
    await expect(inboxPlainEntry.getByTestId("inbox-entry-warning-summary")).toHaveCount(0);

    const inboxBidiEntry = page.locator("#inbox-item-tool-approval\\:apr-5070-bidi");
    await expect(inboxBidiEntry).toBeVisible();
    await expect(inboxBidiEntry.getByTestId("inbox-entry-warning-summary")).toContainText(
      /숨은 문자|hidden chars/,
    );

    await inboxLiveEntry.click();
    const inboxInspector = page.getByTestId("inbox-inspector");
    const inboxDetail = page.getByTestId("approval-review-detail");
    await expect(inboxDetail).toBeVisible();
    await expect(inboxDetail.locator('[data-slot="nara-approval-warning"]')).toHaveCount(1);
    await expect(inboxDetail.getByTestId("approval-security-warning-text")).toHaveText(
      rawXssWarning,
    );
    const inboxInspectorText = (await inboxInspector.textContent()) ?? "";
    expect(inboxInspectorText.split(rawXssWarning).length - 1).toBe(1);

    const decisionPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        res
          .url()
          .includes(
            `/api/sessions/${encodeURIComponent(sid)}/tool-approvals/${encodeURIComponent(liveApproval?.approvalId ?? "")}/decision`,
          ),
    );
    await inboxDetail.getByTestId("approval-deny-btn").click();
    const decisionRes = await decisionPromise;
    expect(decisionRes.status()).toBe(200);
    const decisionJson = (await decisionRes.json()) as {
      approval: { status: string; securityWarning?: string };
    };
    expect(decisionJson.approval.status).toBe("denied");
    expect(decisionJson.approval.securityWarning).toBe(rawXssWarning);

    const inboxFallbackEntry = page.locator("#inbox-item-tool-approval\\:apr-5070-fallback");
    await expect(inboxFallbackEntry).toBeVisible();
    await inboxFallbackEntry.click();
    const fallbackDetail = inboxInspector.getByTestId("approval-review-ambiguous-fallback");
    await expect(fallbackDetail).toBeVisible();
    await expect(
      fallbackDetail.getByTestId("approval-review-fallback-security-warning-text"),
    ).toContainText("폴백 경고 <U+202E>숨은문자");
    await expect(
      fallbackDetail.getByTestId("approval-review-fallback-invisible-chars-warning"),
    ).toContainText(/1개|1 invisible/);
    await expect(inboxInspector.getByTestId("inbox-inspector-invisible-chars-warning")).toHaveCount(
      0,
    );
    const fallbackInspectorText = (await inboxInspector.textContent()) ?? "";
    expect(fallbackInspectorText.split("폴백 경고 <U+202E>숨은문자").length - 1).toBe(1);

    const toastSession = (await api("POST", "/sessions", {
      projectId: project.project.id,
      role: "agent",
      provider: "agy",
      autonomy: "full",
      cwd: server.repo,
      purpose: "Long security warning attention toast E2E",
      title: "긴 보안 경고 알림 검증",
    })) as { session?: { id: string }; sessionId?: string };
    const toastSid = toastSession.session?.id ?? toastSession.sessionId ?? "";
    expect(toastSid).toBeTruthy();

    await api("POST", `/sessions/${encodeURIComponent(toastSid)}/messages`, {
      input: { text: "trigger long-warning toast", attachments: [] },
      whenBusy: "queue",
    });

    const attentionToast = page.getByTestId("attention-toast");
    await expect(attentionToast).toBeVisible({ timeout: 20_000 });
    const toastWarningSummary = attentionToast.getByTestId("attention-toast-warning-summary");
    await expect(toastWarningSummary).toBeVisible();
    const toastText = (await attentionToast.textContent()) ?? "";
    expect(toastText).not.toContain(longKoreanWarning);

    const openBtn = attentionToast.getByTestId("attention-toast-open-btn");
    const dismissBtn = attentionToast.getByTestId("attention-toast-dismiss-btn");

    for (const [width, height, label] of [
      [1280, 800, "1280"],
      [360, 360, "360"],
      [320, 640, "320"],
    ] as const) {
      await page.setViewportSize({ width, height });
      for (const theme of ["light", "dark"] as const) {
        await applyR2Theme(api, page, theme);
        await page.waitForTimeout(200);
        await expect(openBtn).toBeVisible();
        await expect(dismissBtn).toBeVisible();
        const openBox = await openBtn.boundingBox();
        const dismissBox = await dismissBtn.boundingBox();
        expect(openBox, `openBtn ${width}x${height} ${theme}`).not.toBeNull();
        expect(dismissBox, `dismissBtn ${width}x${height} ${theme}`).not.toBeNull();
        if (openBox) {
          expect(openBox.x, `openBtn.x ${width}x${height} ${theme}`).toBeGreaterThanOrEqual(0);
          expect(openBox.y, `openBtn.y ${width}x${height} ${theme}`).toBeGreaterThanOrEqual(0);
          expect(
            openBox.x + openBox.width,
            `openBtn.right ${width}x${height} ${theme}`,
          ).toBeLessThanOrEqual(width + 1);
          expect(
            openBox.y + openBox.height,
            `openBtn.bottom ${width}x${height} ${theme}`,
          ).toBeLessThanOrEqual(height + 1);
        }
        if (dismissBox) {
          expect(dismissBox.x, `dismissBtn.x ${width}x${height} ${theme}`).toBeGreaterThanOrEqual(
            0,
          );
          expect(dismissBox.y, `dismissBtn.y ${width}x${height} ${theme}`).toBeGreaterThanOrEqual(
            0,
          );
          expect(
            dismissBox.x + dismissBox.width,
            `dismissBtn.right ${width}x${height} ${theme}`,
          ).toBeLessThanOrEqual(width + 1);
          expect(
            dismissBox.y + dismissBox.height,
            `dismissBtn.bottom ${width}x${height} ${theme}`,
          ).toBeLessThanOrEqual(height + 1);
        }
        await openBtn.click({ trial: true });
        await dismissBtn.click({ trial: true });
        const toastBox = await attentionToast.boundingBox();
        const detailBtns = page.locator('[data-testid="approval-review-detail"] button');
        const detailBtnCount = await detailBtns.count();
        if (toastBox && detailBtnCount > 0) {
          for (let i = 0; i < detailBtnCount; i += 1) {
            const btnBox = await detailBtns.nth(i).boundingBox();
            if (!btnBox) continue;
            const overlapW = Math.max(
              0,
              Math.min(toastBox.x + toastBox.width, btnBox.x + btnBox.width) -
                Math.max(toastBox.x, btnBox.x),
            );
            const overlapH = Math.max(
              0,
              Math.min(toastBox.y + toastBox.height, btnBox.y + btnBox.height) -
                Math.max(toastBox.y, btnBox.y),
            );
            expect(
              overlapW * overlapH,
              `toast overlap with approval button #${i} at ${width}x${height} ${theme}`,
            ).toBe(0);
          }
        }
        expect(
          await page.evaluate(
            () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
          ),
          `toast overflow ${width}x${height} ${theme}`,
        ).toBe(true);
        if (shotDir && (label === "1280" || label === "320")) {
          await page.screenshot({
            path: join(shotDir, `5070-attention-toast-${label}-${theme}.png`),
            animations: "disabled",
          });
        }
      }
    }

    await openBtn.click();
    await expect(page).toHaveURL(new RegExp(`/sessions/${encodeURIComponent(toastSid)}`));
    await expect(attentionToast).toBeHidden();

    await page.setViewportSize({ width: 1280, height: 800 });
    await applyR2Theme(api, page, "light");
    const toastCard = page
      .locator('[data-testid^="approval-card-"]')
      .filter({ hasText: "WarnLongBash" })
      .first();
    await expect(toastCard).toBeVisible();
    await expect(toastCard.getByTestId("approval-security-warning-text")).toHaveText(
      longKoreanWarning,
    );
    await toastCard.getByTestId("approval-allow-once-btn").click();
    const toastConfirmDialog = page.getByTestId("approval-confirm-dialog");
    await expect(toastConfirmDialog).toBeVisible();
    await expect(
      toastConfirmDialog.getByTestId("approval-confirm-security-warning-text"),
    ).toHaveText(longKoreanWarning);
    const allowOncePromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        res.url().includes(`/api/sessions/${encodeURIComponent(toastSid)}/tool-approvals/`) &&
        res.url().endsWith("/decision"),
    );
    await toastConfirmDialog.getByTestId("approval-confirm-once-btn").click();
    const allowOnceRes = await allowOncePromise;
    expect(allowOnceRes.status()).toBe(200);
    const allowOnceJson = (await allowOnceRes.json()) as {
      approval: { status: string; securityWarning?: string };
    };
    expect(allowOnceJson.approval.status).toBe("approved");
    expect(allowOnceJson.approval.securityWarning).toBe(longKoreanWarning);
  } finally {
    await server.stop();
  }
});
