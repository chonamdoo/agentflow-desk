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
      `echo '{"type":"result","subtype":"success","is_error":true,"result":"Invalid API key · Please run /login","session_id":"cl-auth-refresh-1","api_error_status":401}'`,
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

test.describe("provider login status refresh after auth_required turn", () => {
  test.beforeAll(async () => {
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

  test.afterAll(async () => {
    await server?.stop();
  });

  test("updates displayed provider status via live websocket and re-probes only the failing provider", async ({
    page,
  }) => {
    await api(page, "POST", "/setup/complete", {});
    const project = await api<{ project: { id: string } }>(page, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const seededStatus = await api<SetupStatusResponse>(page, "GET", "/setup/status");
    expect(seededStatus.checks.find((check) => check.id === "claude")?.loggedIn).toBe(true);
    expect(seededStatus.checks.find((check) => check.id === "codex")?.loggedIn).toBe(true);

    await page.goto(server.launchUrl);
    const initialStatusResponse = page.waitForResponse((res) => {
      const parsed = new URL(res.url());
      return parsed.pathname === "/api/setup/status" && res.status() === 200;
    });
    await page.goto(`${server.url}/settings/providers`);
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
  });
});
