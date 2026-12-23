import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;
let claudeStateFile = "";
let claudeHitsFile = "";
let codexHitsFile = "";

function writeFakeProviderClis(
  binDir: string,
  stateFile: string,
  claudeHits: string,
  codexHits: string,
): string {
  mkdirSync(binDir, { recursive: true });
  writeFileSync(stateFile, "in\n", "utf8");

  const claudePath = join(binDir, "claude");
  writeFileSync(
    claudePath,
    [
      "#!/bin/sh",
      'if [ "$1" = "--version" ]; then',
      "  echo '2.1.300 (Claude Code)'",
      "  exit 0",
      "fi",
      'if [ "$1" = "auth" ]; then',
      `  read -r state < '${stateFile}'`,
      `  echo hit >> '${claudeHits}'`,
      '  if [ "$state" = "in" ]; then',
      `    echo '{"loggedIn":true,"authMethod":"oauth","email":"dev@example.com"}'`,
      "  else",
      `    echo '{"loggedIn":false}'`,
      "  fi",
      "  exit 0",
      "fi",
      `read -r state < '${stateFile}'`,
      'if [ "$state" = "in" ]; then',
      `  echo '{"type":"assistant","message":{"id":"msg-1","role":"assistant","content":[{"type":"text","text":"resumed"}]},"session_id":"cl-auth-refresh-1"}'`,
      `  echo '{"type":"result","subtype":"success","is_error":false,"result":"resumed","session_id":"cl-auth-refresh-1"}'`,
      "  exit 0",
      "fi",
      'if [ "$state" = "ambiguous" ]; then',
      `echo '{"type":"result","subtype":"success","is_error":true,"result":"Invalid API key · Please run /login","session_id":"cl-auth-refresh-1","api_error_status":401}'`,
      "  exit 1",
      "fi",
      `echo '{"type":"result","subtype":"success","is_error":true,"result":"OAuth token has expired, please log in","session_id":"cl-auth-refresh-1","api_error_status":401}'`,
      "exit 1",
      "",
    ].join("\n"),
    { mode: 0o755 },
  );

  const codexPath = join(binDir, "codex");
  writeFileSync(
    codexPath,
    [
      "#!/bin/sh",
      'if [ "$1" = "--version" ]; then',
      "  echo 'codex-cli 0.160.0'",
      "  exit 0",
      "fi",
      'if [ "$1" = "login" ] && [ "$2" = "status" ]; then',
      `  echo hit >> '${codexHits}'`,
      "  echo 'Logged in using ChatGPT'",
      "  exit 0",
      "fi",
      "exit 1",
      "",
    ].join("\n"),
    { mode: 0o755 },
  );

  return claudePath;
}

function hitCount(path: string): number {
  try {
    const raw = readFileSync(path, "utf8");
    return raw.split("\n").filter((line) => line.length > 0).length;
  } catch {
    return 0;
  }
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

interface SetupStatusResponse {
  checks: { id: string; loggedIn: boolean | null; state: string }[];
}

interface SnapshotRow {
  item: { kind: string; error?: { code: string; message: string } };
}

test.describe("provider login status after OAuth 401", () => {
  test.beforeEach(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      pinPath: true,
      env: (base, env) => {
        const fakeBin = join(base, "fake-bin");
        claudeStateFile = join(base, "claude.state");
        claudeHitsFile = join(base, "claude.hits");
        codexHitsFile = join(base, "codex.hits");
        const claudeBin = writeFakeProviderClis(
          fakeBin,
          claudeStateFile,
          claudeHitsFile,
          codexHitsFile,
        );
        const out: NodeJS.ProcessEnv = {};
        for (const [key, value] of Object.entries(env)) {
          if (key.toLowerCase() !== "path") out[key] = value;
        }
        return {
          ...out,
          PATH: [fakeBin, "/usr/bin", "/bin"].join(":"),
          AFDESK_ISOLATED_BIN_DIR: fakeBin,
          AFDESK_TEST_PROVIDER_BIN: claudeBin,
          AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
        };
      },
    });
  });

  test.afterEach(async () => {
    await server?.stop();
  });

  test("updates displayed provider status via live websocket and re-probes only the failing provider", async ({
    page,
  }) => {
    await api(page, "PATCH", "/settings", { appearance: { language: "en" } });
    await api(page, "POST", "/setup/complete", {});
    const project = await api<{ project: { id: string } }>(page, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const seededStatus = await api<SetupStatusResponse>(page, "GET", "/setup/status");
    expect(seededStatus.checks.find((check) => check.id === "claude")?.loggedIn).toBe(true);
    expect(seededStatus.checks.find((check) => check.id === "codex")?.loggedIn).toBe(true);

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/providers`, { waitUntil: "commit" });
    const initialStatusResponse = page.waitForResponse((res) => {
      const parsed = new URL(res.url());
      return parsed.pathname === "/api/setup/status" && res.status() === 200;
    });
    const initialStatus = (await (await initialStatusResponse).json()) as SetupStatusResponse;
    expect(initialStatus.checks.find((check) => check.id === "claude")?.loggedIn).toBe(true);
    expect(initialStatus.checks.find((check) => check.id === "codex")?.loggedIn).toBe(true);

    const claudeControls = page.getByTestId("provider-toggle-claude").locator("..");
    const codexControls = page.getByTestId("provider-toggle-codex").locator("..");

    await expect(claudeControls).toBeVisible();
    await expect(codexControls).toBeVisible();
    await expect(claudeControls).toContainText("Ready");
    await expect(claudeControls.locator('[data-r="ok"]')).toBeVisible();
    await expect(codexControls).toContainText("Ready");
    await expect(codexControls.locator('[data-r="ok"]')).toBeVisible();

    const claudeHitsBefore = hitCount(claudeHitsFile);
    const codexHitsBefore = hitCount(codexHitsFile);
    expect(claudeHitsBefore).toBeGreaterThan(0);
    expect(codexHitsBefore).toBeGreaterThan(0);

    writeFileSync(claudeStateFile, "out\n", "utf8");

    const cachedStatus = await api<SetupStatusResponse>(page, "GET", "/setup/status");
    const cachedClaude = cachedStatus.checks.find((check) => check.id === "claude");
    expect(cachedClaude?.loggedIn).toBe(true);
    expect(hitCount(claudeHitsFile)).toBe(claudeHitsBefore);

    const statusRequests: string[] = [];
    page.on("request", (req) => {
      if (req.url().includes("/api/setup/status")) {
        statusRequests.push(req.url());
      }
    });

    const created = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
      projectId: project.project.id,
      provider: "claude",
      purpose: "Expired provider login",
      input: { text: "hello" },
    });
    expect(created.status).toBe("started");

    await expect
      .poll(
        async () => {
          const snap = await api<{ items: SnapshotRow[] }>(
            page,
            "GET",
            `/sessions/${created.sessionId}/snapshot`,
          );
          return snap.items.find((row) => row.item.kind === "error")?.item.error?.code;
        },
        { timeout: 30_000 },
      )
      .toBe("auth_required");

    await expect(claudeControls).toContainText("Not signed in");
    await expect(claudeControls.locator('[data-r="warn"]')).toBeVisible();
    await expect(codexControls).toContainText("Ready");
    await expect(codexControls.locator('[data-r="ok"]')).toBeVisible();

    expect(
      statusRequests.some((url) => {
        const parsed = new URL(url);
        return parsed.pathname === "/api/setup/status" && !parsed.searchParams.has("refresh");
      }),
    ).toBe(true);
    expect(hitCount(claudeHitsFile)).toBeGreaterThan(claudeHitsBefore);
    expect(hitCount(codexHitsFile)).toBe(codexHitsBefore);

    const sends: string[] = [];
    page.on("request", (request) => {
      if (request.method() === "POST" && new URL(request.url()).pathname.endsWith("/messages")) {
        sends.push(new URL(request.url()).pathname);
      }
    });
    await api(page, "PATCH", "/settings", { appearance: { language: "ko" } });
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/sessions/${created.sessionId}`);
    const login = page.getByRole("button", { name: "다시 로그인", exact: true });
    const retry = page.getByRole("button", { name: "이 요청만 다시 시도", exact: true });
    await expect(login).toBeVisible();
    await expect(page.getByText(/OAuth token has expired/)).toHaveCount(1);
    await expect(page.getByText(/답변하지 못했어요|Turn failed/)).toHaveCount(0);
    const draft = page.getByRole("combobox", { name: "메시지", exact: true });
    await page.screenshot({ path: test.info().outputPath("expired.png") });
    await draft.fill("다음 요청은 초안으로 보존");
    await login.click();
    const dialog = page.getByRole("dialog");
    await expect(dialog).toBeVisible();
    await expect(retry).toHaveCount(0);
    writeFileSync(claudeStateFile, "in\n", "utf8");
    await dialog.getByRole("button", { name: "완료, 다시 확인" }).click();
    await expect(retry).toBeVisible();
    await expect(login).toHaveCount(0);
    await expect(draft).toHaveValue("다음 요청은 초안으로 보존");
    expect(sends).toEqual([]);
    await page.screenshot({ path: test.info().outputPath("signed-in.png") });
    await retry.click();
    const path = `/sessions/${created.sessionId}/snapshot`;
    await expect
      .poll(async () => {
        const snap = await api<{ items: { item: { kind: string; input?: { text: string } } }[] }>(
          page,
          "GET",
          path,
        );
        return snap.items
          .filter(({ item }) => item.kind === "user_message")
          .map(({ item }) => item.input?.text);
      })
      .toEqual(["hello", "hello"]);
    await expect
      .poll(async () => {
        const snap = await api<{ turns: { status: string }[] }>(page, "GET", path);
        return snap.turns.map((turn) => turn.status);
      })
      .toEqual(["failed", "completed"]);
    await expect(page.getByText("resumed", { exact: true })).toBeVisible();
    expect(sends).toEqual([`/api/sessions/${created.sessionId}/messages`]);
    await expect(draft).toHaveValue("다음 요청은 초안으로 보존");
    await expect(retry).toHaveCount(0);
  });

  test("keeps an ambiguous 401 distinct from an expired login", async ({ page }) => {
    await api(page, "PATCH", "/settings", { appearance: { language: "ko" } });
    await api(page, "POST", "/setup/complete", {});
    const project = await api<{ project: { id: string } }>(page, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const initial = await api<SetupStatusResponse>(page, "GET", "/setup/status");
    expect(initial.checks.find((check) => check.id === "claude")?.loggedIn).toBe(true);
    await page.goto(server.launchUrl);
    writeFileSync(claudeStateFile, "ambiguous\n", "utf8");
    const created = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
      projectId: project.project.id,
      provider: "claude",
      purpose: "Ambiguous provider response",
      input: { text: "hello" },
    });
    expect(created.status).toBe("started");
    const path = `/sessions/${created.sessionId}/snapshot`;
    await expect
      .poll(
        async () => {
          const snap = await api<{ items: SnapshotRow[] }>(page, "GET", path);
          return snap.items.find((row) => row.item.kind === "error")?.item.error?.code;
        },
        { timeout: 30_000 },
      )
      .toBe("auth_check_delayed");
    await page.goto(`${server.url}/sessions/${created.sessionId}`);
    await expect(page.getByText(/Invalid API key/).first()).toBeVisible();
    await expect(page.getByRole("button", { name: "다시 로그인", exact: true })).toHaveCount(0);
    await expect(
      page.getByRole("button", { name: "이 요청만 다시 시도", exact: true }),
    ).toHaveCount(0);
    const snap = await api<{ turns: { status: string }[] }>(page, "GET", path);
    expect(snap.turns.map((turn) => turn.status)).toEqual(["failed"]);
    await page.screenshot({ path: test.info().outputPath("ambiguous.png") });
  });
});
