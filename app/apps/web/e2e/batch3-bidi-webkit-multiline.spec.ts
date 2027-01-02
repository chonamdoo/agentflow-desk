import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { COMPOSER_EDITOR_SELECTOR, expectComposerValue } from "./support/composer";
import { type E2eServer, startE2eServer } from "./support/server";

const SCREENSHOT_DIR = resolve(
  import.meta.dirname,
  "../../../../.agent-flow/verify/batch3-screenshots",
);

async function api<T>(server: E2eServer, page: Page, method: string, path: string, body?: unknown) {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

async function applyAppTheme(server: E2eServer, page: Page, theme: "dark" | "light") {
  await api(server, page, "PATCH", "/settings", {
    appearance: { theme, language: "ko" },
  });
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

function saveShotPath(name: string) {
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  return join(SCREENSHOT_DIR, name);
}

function startServerWithStubCodex() {
  return startE2eServer({
    env: (base, env) => {
      const bin = join(base, "codex-stub");
      writeFileSync(
        bin,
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
printf '%s\\n' '{"type":"thread.started","thread_id":"b3-thread"}' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"ok"}}' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
`,
        { mode: 0o755 },
      );
      return {
        ...env,
        AFDESK_TEST_PROVIDER_BIN: bin,
        AFDESK_TEST_DISCOVERY_BIN_CODEX: bin,
      };
    },
  });
}

test("#5102 approval, inbox, and settled history visualize bidi and zero-width chars", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await startServerWithStubCodex();
  try {
    await page.goto(server.launchUrl);
    await api(server, page, "POST", "/setup/complete", {});
    await applyAppTheme(server, page, "light");

    const project = await api<{ project: { id: string } }>(server, page, "POST", "/projects", {
      path: server.repo,
    });
    const started = await api<{ session?: { id: string }; sessionId?: string }>(
      server,
      page,
      "POST",
      "/sessions",
      {
        projectId: project.project.id,
        provider: "codex",
        input: { text: "Check hidden bidi characters" },
      },
    );
    const sid = started.session?.id ?? started.sessionId ?? "";
    expect(sid).toBeTruthy();

    const bidiCommand =
      "echo \u202E#safe\u2066 && rm\u200D-rf /tmp/x\u200B\uFEFF # 한글 👨‍👩‍👧‍👦 مرحبا שלום";
    const bidiTitle = "실행 승인 \u202E명령\u200B 확인 👨‍👩‍👧‍👦";
    const settledTitle = "처리 기록 \u202E승인됨\u2066 مرحبا שלום";
    const nowIso = new Date().toISOString();

    const sessionInfo = await api<{ session: { rootThreadId: string } }>(
      server,
      page,
      "GET",
      `/sessions/${encodeURIComponent(sid)}`,
    );
    const threadId = sessionInfo.session.rootThreadId;
    const turnId = "turn-bidi-e2e";
    const db = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      db.exec("PRAGMA busy_timeout = 5000;");
      db.prepare(
        `INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
         VALUES (?, ?, ?, 'completed', ?, ?)`,
      ).run(sid, turnId, threadId, nowIso, nowIso);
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
        toolName: "bash\u200B",
        toolInput: { command: bidiCommand },
        options: ["allow_once", "deny"],
      };
      db.prepare(
        `INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
         VALUES (?, ?, ?, ?, 100, 'approval_request', 'completed', ?, ?, ?)`,
      ).run(
        sid,
        "approval-settled-bidi",
        threadId,
        turnId,
        JSON.stringify(settledData),
        nowIso,
        nowIso,
      );
      db.prepare(
        `INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
         VALUES (?, ?, ?, ?, 101, 'approval_request', 'in_progress', ?, ?, ?)`,
      ).run(
        sid,
        "approval-pending-bidi",
        threadId,
        turnId,
        JSON.stringify(pendingData),
        nowIso,
        nowIso,
      );
      db.prepare(
        `INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, session_id, request_id, attempts, created_at, updated_at, resolved_at, resolution)
         VALUES ('inbox-bidi-open', 'approval', 'open', 'high', 'needs_you', ?, ?, ?, ?, 'req-bidi-pending', 1, ?, ?, NULL, NULL)`,
      ).run(bidiTitle, bidiCommand, project.project.id, sid, nowIso, nowIso);
      db.prepare(
        `INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, session_id, request_id, attempts, created_at, updated_at, resolved_at, resolution)
         VALUES ('inbox-bidi-settled', 'approval', 'resolved', 'high', 'needs_you', ?, ?, ?, ?, 'req-bidi-settled', 1, ?, ?, ?, ?)`,
      ).run(
        settledTitle,
        bidiCommand,
        project.project.id,
        sid,
        nowIso,
        nowIso,
        nowIso,
        JSON.stringify({ by: "codeden", note: "기록\u202E메모" }),
      );
    } finally {
      db.close();
    }

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/sessions/${encodeURIComponent(sid)}`);

    const pendingCard = page.getByTestId("approval-card-req-bidi-pending");
    await expect(pendingCard).toBeVisible();
    await expect(pendingCard.getByTestId("approval-invisible-chars-warning")).toBeVisible();
    const cmdEl = pendingCard.getByTestId("approval-command");
    await expect(cmdEl).toContainText("<U+202E>");
    await expect(cmdEl).toContainText("<U+2066>");
    await expect(cmdEl).toContainText("<U+200D>");
    await expect(cmdEl).toContainText("<U+200B>");
    await expect(cmdEl).toContainText("<U+FEFF>");
    await expect(cmdEl).toContainText("한글");
    await expect(cmdEl).toContainText("👨‍👩‍👧‍👦");
    await expect(cmdEl).toContainText("مرحبا");
    await expect(cmdEl).toContainText("שלום");

    const settledCard = page.getByTestId("approval-card-settled-req-bidi-settled");
    await expect(settledCard).toBeVisible();
    await expect(settledCard).toContainText("<U+202E>");
    await expect(settledCard).toContainText("<U+2066>");
    await expect(settledCard).toContainText("مرحبا");
    await expect(settledCard).toContainText("שלום");

    await page.screenshot({
      path: saveShotPath("5102-approval-1280-light.png"),
      animations: "disabled",
    });
    await page.setViewportSize({ width: 320, height: 640 });
    await pendingCard.scrollIntoViewIfNeeded();
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
      ),
    ).toBe(true);
    await page.screenshot({
      path: saveShotPath("5102-approval-320-light.png"),
      animations: "disabled",
    });
    await applyAppTheme(server, page, "dark");
    await pendingCard.scrollIntoViewIfNeeded();
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
      ),
    ).toBe(true);
    await page.screenshot({
      path: saveShotPath("5102-approval-320-dark.png"),
      animations: "disabled",
    });
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.screenshot({
      path: saveShotPath("5102-approval-1280-dark.png"),
      animations: "disabled",
    });

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/inbox`);
    const openInboxItem = page.locator("#inbox-item-inbox-bidi-open");
    await expect(openInboxItem).toBeVisible();
    await expect(openInboxItem).toContainText("<U+202E>");
    await expect(openInboxItem).toContainText("<U+200B>");
    await expect(openInboxItem).toContainText("👨‍👩‍👧‍👦");
    await openInboxItem.click();
    await expect(page.getByTestId("inbox-inspector")).toContainText("<U+202E>");
    await expect(page.getByTestId("inbox-inspector")).toContainText("<U+2066>");
    const settledInboxItem = page.locator("#inbox-item-inbox-bidi-settled");
    if ((await settledInboxItem.count()) > 0) {
      await expect(settledInboxItem).toContainText("기록<U+202E>메모");
    }
  } finally {
    await server.stop();
  }
});

test("#5085 multiline insertText right after typing or deleting keeps every line intact", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startServerWithStubCodex();
  try {
    await page.goto(server.launchUrl);
    await api(server, page, "POST", "/setup/complete", {});
    await applyAppTheme(server, page, "light");

    const project = await api<{ project: { id: string } }>(server, page, "POST", "/projects", {
      path: server.repo,
    });
    await page.goto(`${server.url}/projects/${encodeURIComponent(project.project.id)}/new`);

    const editor = page.locator(COMPOSER_EDITOR_SELECTOR).first();
    await expect(editor).toBeVisible();
    await editor.click();

    await page.keyboard.type("abc");
    await page.keyboard.insertText("L1\nL2\nL3");
    await expectComposerValue(editor, "abcL1\nL2\nL3");

    await page.keyboard.press("Backspace");
    await page.keyboard.insertText("\nL4\nL5");
    await expectComposerValue(editor, "abcL1\nL2\nL\nL4\nL5");

    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.press("Backspace");
    await page.keyboard.type("x");
    await page.keyboard.press("Backspace");
    await page.keyboard.insertText("첫째줄\n둘째줄\n셋째줄");
    await expectComposerValue(editor, "첫째줄\n둘째줄\n셋째줄");

    await page.keyboard.press("Shift+Enter");
    await page.keyboard.type("넷째줄");
    await expectComposerValue(editor, "첫째줄\n둘째줄\n셋째줄\n넷째줄");
  } finally {
    await server.stop();
  }
});
