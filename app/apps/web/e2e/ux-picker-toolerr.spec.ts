import { execFileSync } from "node:child_process";
import { mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  const res = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

function makeTempRepo(): { repo: string; cleanup: () => void } {
  const base = realpathSync.native(mkdtempSync(join(tmpdir(), "af-e2e-ux2a-")));
  const repo = join(base, "ux2a-demo");
  const git = (...args: string[]) => execFileSync("git", args, { cwd: repo, stdio: "ignore" });
  execFileSync("git", ["init", "-q", "-b", "main", repo], { stdio: "ignore" });
  git("config", "user.email", "e2e@agentflow.test");
  git("config", "user.name", "AgentFlow E2E");
  writeFileSync(join(repo, "README.md"), "# Demo repo\n");
  git("add", ".");
  git("commit", "-q", "-m", "init");
  return {
    repo,
    cleanup: () => rmSync(base, { recursive: true, force: true }),
  };
}

test("UX #1 & UX #3: model picker connect shortcut and inline tool-call error display", async ({
  page,
}) => {
  const baseUrl = env("CODEDEN_E2E_URL");
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
  const tempRepo = makeTempRepo();
  let createdAccountId: string | undefined;

  try {
    const { project } = await api<{ project: { id: string } }>(page, "POST", "/projects", {
      source: { type: "local", path: tempRepo.repo },
    });

    const [snapshotRes, accountsRes] = await Promise.all([
      api<{ runner?: { providers?: Array<{ id: string }> } }>(page, "GET", "/snapshot"),
      api<{
        accounts: Array<{
          account: { id: string; providerKind: string };
          status: { authState: string };
        }>;
      }>(page, "GET", "/provider-accounts"),
    ]);
    const supportedOrder = ["codex", "claude", "agy"];
    const presentIds = new Set(
      (snapshotRes.runner?.providers ?? []).map((p) => p.id).filter((id) => id !== "fake"),
    );
    const readyProviders = new Set(
      accountsRes.accounts
        .filter((entry) => entry.status.authState === "ready")
        .map((entry) => entry.account.providerKind),
    );
    const targetProvider =
      supportedOrder.find((id) => presentIds.has(id) && !readyProviders.has(id)) ??
      [...presentIds].find((id) => !readyProviders.has(id)) ??
      "codex";

    const createdAccount = await api<{ account: { id: string } }>(
      page,
      "POST",
      "/provider-accounts",
      {
        providerKind: targetProvider,
        label: "Reauth Test Account",
        authMode: "subscription_cli",
        profileIsolation: "isolated_dir",
      },
    );
    createdAccountId = createdAccount.account.id;

    await test.step("UX #1: model picker shows connect shortcut for provider needing setup/auth", async () => {
      await page.goto(`${baseUrl}/projects/${project.id}/new`);
      await page.getByRole("button", { name: /^(제공자와 모델|Provider and model):/ }).click();
      const picker = page.getByTestId("model-picker");
      await expect(picker).toBeVisible();

      const targetTab = picker.locator(`[data-picker-tab="${targetProvider}"]`);
      await expect(targetTab).toBeVisible();
      await targetTab.click();

      const notice = picker.locator("[data-picker-notice]");
      await expect(notice).toBeVisible();
      const connectBtn = picker
        .locator(
          '[data-testid="model-picker-connect-shortcut"], [data-testid="model-picker-setup-shortcut"]',
        )
        .first();
      await expect(connectBtn).toBeVisible();
      await connectBtn.click();
      await expect(picker).toBeHidden();
      await expect(page).toHaveURL(/\/(settings\/providers|setup)/);
    });

    await test.step("UX #3: failed tool calls render inline error summary without expanding raw logs", async () => {
      const started = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        purpose: "Tool error inline e2e",
        workKey: `task:e2e-ux3-${Date.now()}`,
        text: "Run failing command and MCP tool",
      });
      expect(started.status).toBe("started");

      interface SessionItemsResponse {
        session: { status: string };
        items: Array<{
          threadId: string;
          turnId: string;
          item: { id: string; kind: string };
        }>;
      }

      let snap!: SessionItemsResponse;
      await expect
        .poll(async () => {
          snap = await api<SessionItemsResponse>(page, "GET", `/sessions/${started.sessionId}`);
          return (
            snap.session.status === "idle" &&
            snap.items.some((r) => r.item.kind === "assistant_message")
          );
        })
        .toBe(true);

      const userRec = snap.items.find((r) => r.item.kind === "user_message");
      const assistantRec = snap.items.find((r) => r.item.kind === "assistant_message");
      if (!userRec || !assistantRec) {
        throw new Error("expected user_message and assistant_message records");
      }

      const now = new Date().toISOString();
      const db = new DatabaseSync(join(env("CODEDEN_E2E_HOME"), "agentflow.db"));
      try {
        db.exec("PRAGMA busy_timeout = 5000;");
        db.prepare("UPDATE items SET position = 3 WHERE session_id = ? AND id = ?").run(
          started.sessionId,
          assistantRec.item.id,
        );
        const insertItem = db.prepare(
          `INSERT INTO items (
            session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at
          ) VALUES (?, ?, ?, ?, ?, 'tool_call', 'failed', ?, ?, ?)`,
        );
        insertItem.run(
          started.sessionId,
          "ux3-cmd-fail",
          userRec.threadId,
          userRec.turnId,
          1,
          JSON.stringify({
            id: "ux3-cmd-fail",
            kind: "tool_call",
            status: "failed",
            toolKind: "command",
            toolName: "Bash",
            command: "cargo test --locked",
            exitCode: 101,
            output: {
              text: "Compiling demo v0.1.0\nerror[E0425]: cannot find value `missing`\n",
              truncated: false,
            },
          }),
          now,
          now,
        );
        insertItem.run(
          started.sessionId,
          "ux3-mcp-fail",
          userRec.threadId,
          userRec.turnId,
          2,
          JSON.stringify({
            id: "ux3-mcp-fail",
            kind: "tool_call",
            status: "failed",
            toolKind: "mcp",
            toolName: "mcp__docs__fetch",
            server: "docs",
            tool: "fetch",
            error: { code: "timeout", message: "Upstream request timed out" },
          }),
          now,
          now,
        );
      } finally {
        db.close();
      }

      await page.goto(`${baseUrl}/sessions/${started.sessionId}`);
      const inlineErrors = page.getByTestId("tool-call-error-inline");
      await expect(inlineErrors.first()).toBeVisible();
      await expect(page.getByText("timeout: Upstream request timed out")).toBeVisible();

      await page.getByRole("button", { name: /Ran 1 command|명령 1개 실행/ }).click();
      await expect(page.getByText("error[E0425]: cannot find value `missing`")).toBeVisible();
      await expect(page.getByText("Compiling demo v0.1.0")).toBeHidden();
    });
  } finally {
    if (createdAccountId) {
      await api(page, "DELETE", `/provider-accounts/${encodeURIComponent(createdAccountId)}`);
    }
    tempRepo.cleanup();
  }
});
