import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const MARKER = "[REDACTED sha256:0123456789ab]";
const NOTICE = {
  en: "Output hidden because it may contain secrets.",
  ko: "비밀 값이 있을 수 있어 출력을 가렸어요.",
};
const PARTIAL = `TOKEN=${MARKER}\ndone\n`;

let server: E2eServer;

test.beforeAll(async () => {
  server = await startE2eServer({ legacyFixture: true });
});

test.afterAll(async () => {
  await server.stop();
});

async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

const output = (text: string) => ({ text, truncated: false });

const TOOL_CALLS = [
  {
    id: "hidden-ok",
    status: "completed",
    toolKind: "command",
    toolName: "Bash",
    command: "cat .env",
    exitCode: 0,
    output: output(MARKER),
  },
  {
    id: "hidden-mcp",
    status: "completed",
    toolKind: "mcp",
    toolName: "mcp__vault__read",
    server: "vault",
    tool: "read",
    output: output(MARKER),
  },
  {
    id: "partial",
    status: "completed",
    toolKind: "command",
    toolName: "run_command",
    command: "grep TOKEN .env",
    exitCode: 0,
    output: output(PARTIAL),
  },
  {
    id: "hidden-failed",
    status: "failed",
    toolKind: "command",
    toolName: "acme_shell",
    command: "printenv",
    exitCode: 1,
    output: output(MARKER),
    error: { message: MARKER },
  },
];

interface SessionSnapshot {
  session: { status: string };
  items: Array<{ threadId: string; turnId: string; item: { id: string; kind: string } }>;
}

async function seedSession(page: Page) {
  const { project } = await api<{ project: { id: string } }>(page, "POST", "/projects", {
    source: { type: "local", path: server.repo },
  });
  const started = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
    projectId: project.id,
    role: "agent",
    provider: "claude",
    purpose: "Hidden tool output e2e",
    workKey: `task:e2e-hidden-${Date.now()}`,
    text: "Read the environment",
  });
  expect(started.status).toBe("started");

  let snapshot!: SessionSnapshot;
  await expect
    .poll(async () => {
      snapshot = await api<SessionSnapshot>(page, "GET", `/sessions/${started.sessionId}`);
      return (
        snapshot.session.status === "idle" &&
        snapshot.items.some((r) => r.item.kind === "assistant_message")
      );
    })
    .toBe(true);
  const user = snapshot.items.find((r) => r.item.kind === "user_message");
  const assistant = snapshot.items.find((r) => r.item.kind === "assistant_message");
  if (!user || !assistant) throw new Error("expected user and assistant messages");

  const now = new Date().toISOString();
  const db = new DatabaseSync(join(server.home, "agentflow.db"));
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    db.prepare("UPDATE items SET position = ? WHERE session_id = ? AND id = ?").run(
      TOOL_CALLS.length + 1,
      started.sessionId,
      assistant.item.id,
    );
    const insert = db.prepare(
      `INSERT INTO items (
        session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at
      ) VALUES (?, ?, ?, ?, ?, 'tool_call', ?, ?, ?, ?)`,
    );
    for (const [index, call] of TOOL_CALLS.entries()) {
      insert.run(
        started.sessionId,
        call.id,
        user.threadId,
        user.turnId,
        index + 1,
        call.status,
        JSON.stringify({ kind: "tool_call", ...call }),
        now,
        now,
      );
    }
  } finally {
    db.close();
  }
  return started.sessionId;
}

test("a wholly hidden tool output says why on a real server (#3170)", async ({ page }, info) => {
  await page.goto(server.launchUrl);
  await api(page, "POST", "/setup/complete", {});
  const sessionId = await seedSession(page);
  for (const theme of ["light", "dark"] as const) {
    for (const language of ["en", "ko"] as const) {
      for (const [width, height] of [
        [1440, 1100],
        [360, 1400],
      ] as const) {
        await test.step(`${theme} ${language} ${width}`, async () => {
          await api(page, "PATCH", "/settings", { appearance: { theme, language } });
          await page.setViewportSize({ width, height });
          await page.goto(`${server.url}/sessions/${sessionId}`);
          const notice = page.getByText(NOTICE[language], { exact: true });
          const inline = page.getByTestId("tool-call-error-inline");
          await expect(inline).toHaveText(NOTICE[language]);
          await expect(page.getByText("REDACTED")).toHaveCount(0);

          const group = page.getByRole("button", { name: /1 failed/ });
          await group.click();
          for (const row of [/cat \.env/, /vault · read/, /grep TOKEN/, /printenv/]) {
            await page.getByRole("button", { name: row }).click();
          }
          await expect(notice).toHaveCount(4);
          await expect(inline).toHaveCount(0);
          await expect(page.getByText("exit 1").first()).toBeVisible();
          await expect(page.getByText("No output")).toHaveCount(0);
          const shown = page.locator("pre").filter({ hasText: "REDACTED" });
          await expect(shown).toHaveText(PARTIAL);
          await expect(page.getByText("REDACTED")).toHaveCount(1);
          expect(
            await page.evaluate(
              () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
            ),
          ).toBe(0);
          await page.screenshot({
            path: info.outputPath(`${theme}-${language}-${width}.png`),
            animations: "disabled",
          });
        });
      }
    }
  }
});
