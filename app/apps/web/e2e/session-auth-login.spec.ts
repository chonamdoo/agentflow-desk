import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;
type Rejection = "OAuth token has expired" | "Invalid API key";
let loginLog = "";

function writeRejectedClaude(bin: string, log: string, reason: Rejection): string {
  mkdirSync(bin, { recursive: true });
  const path = join(bin, "claude");
  writeFileSync(
    path,
    [
      "#!/bin/sh",
      'if [ "$1" = "--version" ]; then',
      "  echo '2.1.300 (Claude Code)'",
      "  exit 0",
      "fi",
      'if [ "$1" = "auth" ] && [ "$2" = "status" ]; then',
      `  echo '{"loggedIn":true,"authMethod":"oauth","email":"dev@example.com"}'`,
      "  exit 0",
      "fi",
      'if [ "$1" = "login" ] || [ "$1" = "auth" ]; then',
      `  echo "$*" >> '${log}'`,
      "  echo 'fake sign-in finished'",
      "  exit 0",
      "fi",
      `echo '{"type":"result","subtype":"success","is_error":true,"result":"${reason} · Please run /login","session_id":"cl-auth-1","api_error_status":401}'`,
      "exit 1",
      "",
    ].join("\n"),
    { mode: 0o755 },
  );
  return path;
}

async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  expect(res.status(), `${method} ${path}`).toBeLessThan(300);
  return (await res.json()) as T;
}

interface SnapshotRow {
  item: { kind: string; error?: { code: string; message: string } };
}

test.describe("a turn the provider rejects for authentication", () => {
  async function rejectedTurn(page: Page, reason: Rejection) {
    test.setTimeout(120_000);
    server = await startE2eServer({
      pinPath: true,
      env: (base, env) => {
        const fakeBin = join(base, "fake-bin");
        loginLog = join(base, "login.log");
        const claude = writeRejectedClaude(fakeBin, loginLog, reason);
        const out: NodeJS.ProcessEnv = {};
        for (const [key, value] of Object.entries(env)) {
          if (key.toLowerCase() !== "path") out[key] = value;
        }
        return {
          ...out,
          PATH: [fakeBin, "/usr/bin", "/bin"].join(":"),
          AFDESK_TEST_PROVIDER_BIN: claude,
        };
      },
    });
    await page.goto(server.launchUrl);
    await api(page, "POST", "/setup/complete", {});
    const project = await api<{ project: { id: string } }>(page, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const created = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
      projectId: project.project.id,
      provider: "claude",
      purpose: "Signed-out provider",
      input: { text: "hello" },
    });
    expect(created.status).toBe("started");
    const sid = created.sessionId;

    let error: { code: string; message: string } | undefined;
    await expect
      .poll(
        async () => {
          const snap = await api<{ items: SnapshotRow[] }>(
            page,
            "GET",
            `/sessions/${sid}/snapshot`,
          );
          error = snap.items.find((row) => row.item.kind === "error")?.item.error;
          return error?.code;
        },
        { timeout: 60_000 },
      )
      .toBe(reason === "Invalid API key" ? "auth_check_delayed" : "auth_required");

    await page.goto(`${server.url}/sessions/${sid}`);
    const headline = (error?.message ?? "").split("\n")[0] ?? "";
    expect(headline).toContain(reason);
    return { headline, sid };
  }

  test.afterEach(async () => {
    await server?.stop();
  });

  test("keeps an ambiguous 401 separate from expired sign-in for subscriptions", async ({
    page,
  }) => {
    const { headline } = await rejectedTurn(page, "Invalid API key");
    await expect(page.getByText(headline).first()).toBeVisible();
    await expect(page.locator(".auth-recovery")).toHaveCount(0);
    expect(readFileSync(loginLog, { encoding: "utf8", flag: "a+" })).toBe("");
  });

  test("offers the provider sign-in on the error card", async ({ page }) => {
    const { headline, sid } = await rejectedTurn(page, "OAuth token has expired");
    const card = page
      .getByRole("status")
      .filter({ hasText: /Claude 로그인이 만료됐어요|Your Claude sign-in expired/ });
    await expect(card.locator("strong")).toBeVisible();
    const details = card.locator("details");
    await expect(details).toHaveJSProperty("open", false);
    const signIn = card.getByRole("button", { name: /^(Sign in again|다시 로그인)$/ });
    await expect(signIn).toBeVisible();
    await details.locator("summary").click();
    await expect(details.getByText(headline).first()).toBeVisible();
    await expect(signIn).toBeVisible();

    const draft = page.locator(".message-box .message-body");
    await draft.fill("확인 후 이어서 작업해 줘");
    await signIn.click();
    const dialog = page.getByRole("dialog");
    await expect(dialog).toContainText(/(Sign in|로그인) · Claude Code/);
    await expect
      .poll(() => readFileSync(loginLog, { encoding: "utf8", flag: "a+" }))
      .toContain("login");
    const recheck = page.waitForRequest(
      (req) => req.url().includes("/api/setup/status") && req.url().includes("refresh=1"),
    );
    await dialog.getByRole("button", { name: /^(Done, re-check|완료, 다시 확인)$/ }).click();
    await recheck;
    await expect(dialog).toBeHidden();
    await expect(page).toHaveURL(`${server.url}/sessions/${sid}`);
    await expectComposerValue(draft, "확인 후 이어서 작업해 줘");
  });
});
