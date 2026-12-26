import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { type E2eServer, startE2eServer } from "./support/server";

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
  return async (stepId: string): Promise<string> => {
    const created = await api("POST", `/bots/${encodeURIComponent(bot.botId)}/approvals`, {
      runId: "run-ask",
      stepId,
      actionClass: "write_external",
      tool: "publish_post",
      target: `post ${stepId}`,
    });
    return created.approvalId;
  };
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
      for (const width of [390, 1440]) {
        await page.setViewportSize({ width, height: 900 });
        await page.goto(`${server.url}/inbox`);
        await expect(page.locator("html")).toHaveClass(theme === "dark" ? /dark/ : /^(?!.*dark)/);
        await expect(page.locator("#inbox-item-wait-1")).toBeVisible();
        const count = width < 768 ? "mobile-tab-inbox-count" : "sidebar-inbox-total-badge";
        await expect(page.getByTestId(count)).toHaveText("4");
        const name = `inbox-ko-${theme}-${width}.png`;
        await page.screenshot({ path: info.outputPath(name), fullPage: true });
      }
    }

    const badge = page.getByTestId("app-sidebar").getByTestId("sidebar-inbox-total-badge");
    const cards = page.getByTestId("inbox-bot-approvals").getByRole("article");
    await expect(cards).toHaveCount(3);
    for (const step of ["first", "second", "third"]) {
      await expect(cards.filter({ hasText: `post ${step}` })).toHaveCount(1);
    }

    const filters = page.getByTestId("inbox-filter-bar");
    await filters.getByRole("button", { name: /^리뷰/ }).click();
    await expect(cards).toHaveCount(0);
    await filters.getByRole("button", { name: /^응답 필요/ }).click();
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

    await page.getByTestId("inbox-view-sift").click();
    const siftView = page.getByTestId("inbox-sift-view").locator('[data-part="sift"]');
    await expect(siftView).toBeVisible();
    await expect(siftView.getByTestId("nara-sift-remaining")).toContainText("남은 수");
    await page.screenshot({ path: info.outputPath("inbox-nara-sift-390.png"), fullPage: true });
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
      ),
    ).toBeLessThanOrEqual(0);

    await page.getByTestId("inbox-view-sent").click();
    const sentView = page.getByTestId("inbox-sent-view").locator('[data-part="sent"]');
    await expect(sentView).toBeVisible();
    await page.screenshot({ path: info.outputPath("inbox-nara-sent-390.png"), fullPage: true });
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
      ),
    ).toBeLessThanOrEqual(0);

    await page.getByTestId("inbox-view-list").click();
    await expect(cards).toBeVisible();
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
        for (const width of [390, 1440]) {
          await page.setViewportSize({ width, height: 900 });
          await page.goto(`${server.url}/inbox`);
          await expect(cards).toHaveCount(1);
          await expect(cards).toContainText(notice);
          await expect(cards.getByRole("button")).toHaveText([label]);
          expect(await cards.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
          const name = `stopped-run-${language}-${theme}-${width}.png`;
          await page.screenshot({ path: info.outputPath(name), fullPage: true });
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
    await botWithRun(server, api);
    writeDb(server, (db) => db.exec("UPDATE bot_runs SET state = 'NEEDS_YOU'"));
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots`);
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

function buildSkillZip(
  entries: ReadonlyArray<{ readonly path: string; readonly content: string }>,
): Buffer {
  const crc32 = (bytes: Uint8Array): number => {
    let crc = 0xffffffff;
    for (const b of bytes) {
      crc ^= b;
      for (let i = 0; i < 8; i += 1) {
        crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
      }
    }
    return (crc ^ 0xffffffff) >>> 0;
  };
  const localChunks: Buffer[] = [];
  const centralChunks: Buffer[] = [];
  let offset = 0;
  for (const entry of entries) {
    const nameBytes = Buffer.from(entry.path, "utf8");
    const dataBytes = Buffer.from(entry.content, "utf8");
    const crc = crc32(dataBytes);
    const localHeader = Buffer.alloc(30);
    localHeader.writeUInt32LE(0x04034b50, 0);
    localHeader.writeUInt16LE(20, 4);
    localHeader.writeUInt32LE(crc, 14);
    localHeader.writeUInt32LE(dataBytes.length, 18);
    localHeader.writeUInt32LE(dataBytes.length, 22);
    localHeader.writeUInt16LE(nameBytes.length, 26);
    const centralHeader = Buffer.alloc(46);
    centralHeader.writeUInt32LE(0x02014b50, 0);
    centralHeader.writeUInt16LE(20, 4);
    centralHeader.writeUInt16LE(20, 6);
    centralHeader.writeUInt32LE(crc, 16);
    centralHeader.writeUInt32LE(dataBytes.length, 20);
    centralHeader.writeUInt32LE(dataBytes.length, 24);
    centralHeader.writeUInt16LE(nameBytes.length, 28);
    centralHeader.writeUInt32LE(offset, 42);
    localChunks.push(localHeader, nameBytes, dataBytes);
    centralChunks.push(centralHeader, nameBytes);
    offset += localHeader.length + nameBytes.length + dataBytes.length;
  }
  const centralSize = centralChunks.reduce((sum, chunk) => sum + chunk.length, 0);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(entries.length, 8);
  eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(centralSize, 12);
  eocd.writeUInt32LE(offset, 16);
  return Buffer.concat([...localChunks, ...centralChunks, eocd]);
}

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
