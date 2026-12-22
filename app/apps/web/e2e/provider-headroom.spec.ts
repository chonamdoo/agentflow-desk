import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { makeTempRepo, startE2eServer } from "./support/server";

test("PR 10 new-session provider headroom comparison and confirmation on real af-desk-server without route mocking", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ useAfStub: true });
  const repoPath = makeTempRepo(server.home);
  const headers = { authorization: `Bearer ${server.token}` };
  const pageErrors: string[] = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));

  try {
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api/${path}`, {
        headers,
        method,
        ...(data !== undefined ? { data } : {}),
      });
      expect(res.ok(), `${method} ${path} failed: ${res.status()} ${await res.text()}`).toBe(true);
      return res.json();
    };

    await api("POST", "setup/complete", {});
    await api("PATCH", "settings", { appearance: { language: "ko", theme: "light" } });

    const createdProject = (await api("POST", "projects", {
      source: { type: "local", path: repoPath },
    })) as { project: { id: string } };
    const projectId = createdProject.project.id;

    const claudeAccount = (await api("POST", "provider-accounts", {
      providerKind: "claude",
      label: "클로드 기본",
      displayAlias: "클로드 기본",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      enabled: true,
    })) as { account: { id: string; authGeneration?: number } };

    const codexAccount = (await api("POST", "provider-accounts", {
      providerKind: "codex",
      label: "코덱스 기본",
      displayAlias: "코덱스 기본",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      enabled: true,
    })) as { account: { id: string; authGeneration?: number } };

    await api("PATCH", `projects/${encodeURIComponent(projectId)}`, {
      defaultProvider: "claude",
      defaultAccounts: {
        claude: claudeAccount.account.id,
        codex: codexAccount.account.id,
      },
    });

    const nowMs = Date.now();
    const measuredAt = new Date(nowMs - 15_000).toISOString();
    const resetsClaude = new Date(nowMs + 2 * 3_600_000).toISOString();
    const resetsCodex = new Date(nowMs + 24 * 3_600_000).toISOString();

    const db = new DatabaseSync(join(server.home, "agentflow.db"), { timeout: 5_000 });
    try {
      const tables = db
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .all() as Array<{ name: string }>;
      const hasStatusTable = tables.some((row) => row.name === "provider_account_status");
      if (hasStatusTable) {
        const upsertStatus = db.prepare(
          `INSERT INTO provider_account_status (
            account_id,
            auth_state,
            verification_state,
            isolation_status,
            identity_source,
            auth_generation,
            last_checked_at
          ) VALUES (?, 'ready', 'verified', 'isolated_verified', 'cli_status', ?, ?)
          ON CONFLICT(account_id) DO UPDATE SET
            auth_state = 'ready',
            verification_state = 'verified',
            isolation_status = 'isolated_verified',
            identity_source = 'cli_status',
            auth_generation = excluded.auth_generation,
            last_checked_at = excluded.last_checked_at`,
        );
        upsertStatus.run(
          claudeAccount.account.id,
          claudeAccount.account.authGeneration ?? 1,
          measuredAt,
        );
        upsertStatus.run(
          codexAccount.account.id,
          codexAccount.account.authGeneration ?? 1,
          measuredAt,
        );
      }

      const insertWindow = db.prepare(
        `INSERT INTO rate_limit_windows (
          account_id,
          provider,
          auth_generation,
          window_id,
          status,
          used_percent,
          used_percent_at,
          resets_at,
          observed_at,
          session_id,
          observation_source
        ) VALUES (?, ?, ?, ?, 'ok', ?, ?, ?, ?, NULL, 'official_cli')`,
      );
      insertWindow.run(
        claudeAccount.account.id,
        "claude",
        claudeAccount.account.authGeneration ?? 1,
        "5h",
        78,
        measuredAt,
        resetsClaude,
        measuredAt,
      );
      insertWindow.run(
        codexAccount.account.id,
        "codex",
        codexAccount.account.authGeneration ?? 1,
        "weekly",
        35,
        measuredAt,
        resetsCodex,
        measuredAt,
      );
    } finally {
      db.close();
    }

    const headroomGets: string[] = [];
    const sessionPosts: Array<{ url: string; body: unknown }> = [];
    page.on("request", (req) => {
      const url = req.url();
      if (
        req.method() === "GET" &&
        url.includes("/api/usage/limits") &&
        url.includes("headroom=new_task")
      ) {
        headroomGets.push(url);
      }
      if (req.method() === "POST" && /\/api\/sessions(\?|$)/.test(url)) {
        sessionPosts.push({ url, body: req.postDataJSON() });
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${encodeURIComponent(projectId)}/new`);
    await expect(page.getByTestId("new-session")).toBeVisible();
    await expect(page.getByTestId("compare-headroom-btn")).toBeVisible();
    await expect(page.getByTestId("account-failover-section")).toHaveCount(0);

    await page.waitForTimeout(300);
    expect(headroomGets).toHaveLength(0);
    expect(sessionPosts).toHaveLength(0);

    const headroomResponsePromise = page.waitForResponse(
      (res) =>
        res.request().method() === "GET" &&
        res.url().includes("/api/usage/limits") &&
        res.url().includes("headroom=new_task"),
    );
    await page.getByTestId("compare-headroom-btn").click();
    const headroomRes = await headroomResponsePromise;
    expect(headroomRes.status()).toBe(200);
    expect(headroomGets).toHaveLength(1);
    expect(headroomGets[0]).toContain(`projectId=${encodeURIComponent(projectId)}`);
    expect(sessionPosts).toHaveLength(0);

    const panel = page.getByTestId("provider-headroom-panel");
    await expect(panel).toBeVisible();
    const headroomState = await panel.getAttribute("data-headroom-state");
    expect(["recommended", "insufficient_data", "tie", "unavailable"]).toContain(headroomState);

    await page.setViewportSize({ width: 390, height: 844 });
    const panelOverflow = await panel.evaluate((el) => el.scrollWidth - el.clientWidth);
    expect(panelOverflow).toBeLessThanOrEqual(1);
    const pageOverflow = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(pageOverflow).toBeLessThanOrEqual(1);
    await page.setViewportSize({ width: 1280, height: 800 });

    if (headroomState === "recommended") {
      await expect(panel.getByTestId("headroom-keep-btn")).toBeVisible();
      await expect(panel.getByTestId("headroom-apply-btn")).toBeVisible();
      await panel.getByTestId("headroom-apply-btn").click();
      await expect(panel.getByTestId("headroom-applied-badge")).toBeVisible();
      expect(sessionPosts).toHaveLength(0);
    }

    const composer = page.getByRole("combobox");
    await composer.fill("Verify explicit start after headroom check");
    await composer.press("Enter");

    await expect.poll(() => sessionPosts.length, { timeout: 15_000 }).toBe(1);
    await expect(page).toHaveURL(/\/sessions\//, { timeout: 15_000 });
    await expect(page.getByTestId("provider-headroom")).toHaveCount(0);
    await expect(page.getByTestId("compare-headroom-btn")).toHaveCount(0);
    await expect(page.getByTestId("account-failover-section")).toHaveCount(0);

    expect(pageErrors).toEqual([]);
  } finally {
    await server.stop();
  }
});
