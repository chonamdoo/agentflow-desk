import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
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
    const loginExpiresAt = new Date(nowMs + 3_600_000).toISOString();

    writeFileSync(
      join(server.home, "provider-account-probes.json"),
      JSON.stringify(
        {
          [codexAccount.account.id]: {
            authState: "ready",
            verificationState: "verified",
            isolationStatus: "isolated_verified",
            identitySource: "cli_status",
            identitySubject: "codex-e2e@example.test",
            boundSubject: "codex-e2e@example.test",
            authGeneration: codexAccount.account.authGeneration ?? 1,
            lastCheckedAt: measuredAt,
            loginExpiresAt,
          },
          [claudeAccount.account.id]: {
            authState: "ready",
            verificationState: "verified",
            isolationStatus: "isolated_verified",
            identitySource: "cli_status",
            identitySubject: "claude-e2e@example.test",
            boundSubject: "claude-e2e@example.test",
            authGeneration: claudeAccount.account.authGeneration ?? 1,
            lastCheckedAt: measuredAt,
            loginExpiresAt,
          },
        },
        null,
        2,
      ),
      "utf8",
    );

    const db = new DatabaseSync(join(server.home, "agentflow.db"), { timeout: 5_000 });
    try {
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
    const sessionPosts: Array<{ url: string; body: Record<string, unknown> }> = [];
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
        sessionPosts.push({ url, body: req.postDataJSON() as Record<string, unknown> });
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${encodeURIComponent(projectId)}/new`);
    const snapshotRes = await page.request.get(`${server.url}/api/snapshot`, { headers });
    expect(snapshotRes.status()).toBe(200);
    const snapshotBody = (await snapshotRes.json()) as {
      providers?: Array<{ id: string; aliases?: string[]; minUsageIntervalSecs?: number }>;
    };
    const descriptors = snapshotBody.providers ?? [];
    expect(descriptors.length).toBeGreaterThan(0);
    for (const descriptor of descriptors) {
      expect(typeof descriptor.id).toBe("string");
      expect(Array.isArray(descriptor.aliases)).toBe(true);
      expect(typeof descriptor.minUsageIntervalSecs).toBe("number");
      expect(descriptor.minUsageIntervalSecs).toBeGreaterThan(0);
    }

    await expect(page.getByTestId("new-session")).toBeVisible();
    await page.getByTestId("new-session-settings-toggle").click();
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
    await expect(panel).toHaveAttribute("data-headroom-state", "insufficient_data");
    await expect(panel.getByTestId("headroom-state-message")).toContainText(
      "신원과 최신 사용량을 확인한 제공자가 두 개 이상 필요합니다.",
    );
    await expect(panel.getByTestId("headroom-apply-btn")).toHaveCount(0);

    const codexCandidate = panel.getByTestId("headroom-candidate-codex");
    await expect(codexCandidate).toBeVisible();
    await expect(codexCandidate).toContainText("남은 사용량 65%");
    await expect(codexCandidate).toContainText("주간 한도");
    await expect(codexCandidate).toContainText("초기화");
    await expect(codexCandidate).toContainText("측정");

    const claudeReason = panel.getByTestId("headroom-reason-claude");
    await expect(claudeReason).toBeVisible();
    await expect(claudeReason).toContainText("사용량을 추적하지 않아 비교에서 제외했습니다.");

    const evidenceDir = process.env.AF_EVIDENCE_DIR;
    if (evidenceDir) {
      const { mkdirSync } = await import("node:fs");
      const { join } = await import("node:path");
      mkdirSync(evidenceDir, { recursive: true });
      await page.setViewportSize({ width: 1440, height: 900 });
      await panel.scrollIntoViewIfNeeded();
      await page.evaluate(() => {
        document.documentElement.classList.remove("dark");
        document.documentElement.dataset.theme = "light";
      });
      await page.waitForTimeout(300);
      await page.screenshot({ path: join(evidenceDir, "headroom-light-1440.png") });
      await page.evaluate(() => {
        document.documentElement.classList.add("dark");
        document.documentElement.dataset.theme = "dark";
      });
      await page.waitForTimeout(300);
      await page.screenshot({ path: join(evidenceDir, "headroom-dark-1440.png") });
      await page.evaluate(() => {
        document.documentElement.classList.remove("dark");
        document.documentElement.dataset.theme = "light";
      });
    }

    await page.setViewportSize({ width: 390, height: 844 });
    const panelOverflow = await panel.evaluate((el) => el.scrollWidth - el.clientWidth);
    expect(panelOverflow).toBeLessThanOrEqual(1);
    const pageOverflow = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(pageOverflow).toBeLessThanOrEqual(1);
    await page.setViewportSize({ width: 1280, height: 800 });

    const composer = page.getByRole("combobox");
    await composer.fill("Verify explicit start after headroom check");
    await composer.press("Enter");

    await expect.poll(() => sessionPosts.length, { timeout: 15_000 }).toBe(1);
    const postBody = sessionPosts[0]?.body;
    expect(postBody?.headroomSelection).toBeUndefined();
    expect(postBody?.accountId).toBeUndefined();

    await expect(page).toHaveURL(/\/sessions\//, { timeout: 15_000 });
    await expect(page.getByTestId("provider-headroom")).toHaveCount(0);
    await expect(page.getByTestId("compare-headroom-btn")).toHaveCount(0);
    await expect(page.getByTestId("account-failover-section")).toHaveCount(0);

    expect(pageErrors).toEqual([]);
  } finally {
    await server.stop();
  }
});

test("PR 10 real-server recommended headroom Apply, live 409 headroom_changed, recheck, and 5-key headroomSelection Start", async ({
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

    const codexAccount = (await api("POST", "provider-accounts", {
      providerKind: "codex",
      label: "코덱스 추천",
      displayAlias: "코덱스 추천",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      enabled: true,
    })) as { account: { id: string; authGeneration?: number } };

    const agyAccount = (await api("POST", "provider-accounts", {
      providerKind: "agy",
      label: "에이지 기본",
      displayAlias: "에이지 기본",
      authMode: "subscription_cli",
      enabled: true,
    })) as { account: { id: string; authGeneration?: number } };

    await api("PATCH", `projects/${encodeURIComponent(projectId)}`, {
      defaultProvider: "agy",
      defaultAccounts: {
        codex: codexAccount.account.id,
        agy: agyAccount.account.id,
      },
    });

    const nowMs = Date.now();
    const measuredAt = new Date(nowMs - 15_000).toISOString();
    const resetsCodex = new Date(nowMs + 24 * 3_600_000).toISOString();
    const resetsAgy = new Date(nowMs + 12 * 3_600_000).toISOString();
    const loginExpiresAt = new Date(nowMs + 3_600_000).toISOString();

    writeFileSync(
      join(server.home, "provider-account-probes.json"),
      JSON.stringify(
        {
          [codexAccount.account.id]: {
            authState: "ready",
            verificationState: "verified",
            isolationStatus: "isolated_verified",
            identitySource: "cli_status",
            identitySubject: "codex-rec@example.test",
            boundSubject: "codex-rec@example.test",
            authGeneration: codexAccount.account.authGeneration ?? 1,
            lastCheckedAt: measuredAt,
            loginExpiresAt,
          },
          [agyAccount.account.id]: {
            authState: "ready",
            verificationState: "verified",
            isolationStatus: "isolated_verified",
            identitySource: "cli_status",
            identitySubject: "agy-rec@example.test",
            boundSubject: "agy-rec@example.test",
            authGeneration: agyAccount.account.authGeneration ?? 1,
            lastCheckedAt: measuredAt,
            loginExpiresAt,
          },
        },
        null,
        2,
      ),
      "utf8",
    );

    const dbPath = join(server.home, "agentflow.db");
    const seedWindows = (codexMeasuredIso: string, codexUsedPercent: number) => {
      const db = new DatabaseSync(dbPath, { timeout: 5_000 });
      try {
        db.prepare("DELETE FROM rate_limit_windows WHERE account_id IN (?, ?)").run(
          codexAccount.account.id,
          agyAccount.account.id,
        );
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
          codexAccount.account.id,
          "codex",
          codexAccount.account.authGeneration ?? 1,
          "weekly",
          codexUsedPercent,
          codexMeasuredIso,
          resetsCodex,
          codexMeasuredIso,
        );
        insertWindow.run(
          agyAccount.account.id,
          "agy",
          agyAccount.account.authGeneration ?? 1,
          "weekly",
          65,
          measuredAt,
          resetsAgy,
          measuredAt,
        );
      } finally {
        db.close();
      }
    };
    seedWindows(measuredAt, 20);

    const sessionPosts: Array<{ status: number; body: Record<string, unknown> }> = [];
    page.on("response", (res) => {
      const req = res.request();
      if (req.method() === "POST" && /\/api\/sessions(\?|$)/.test(req.url())) {
        sessionPosts.push({
          status: res.status(),
          body: req.postDataJSON() as Record<string, unknown>,
        });
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${encodeURIComponent(projectId)}/new`);
    const snapshotRes = await page.request.get(`${server.url}/api/snapshot`, { headers });
    expect(snapshotRes.status()).toBe(200);
    const snapshotBody = (await snapshotRes.json()) as {
      providers?: Array<{ id: string; aliases?: string[]; minUsageIntervalSecs?: number }>;
    };
    const descriptors = snapshotBody.providers ?? [];
    expect(descriptors.length).toBeGreaterThan(0);
    for (const descriptor of descriptors) {
      expect(typeof descriptor.id).toBe("string");
      expect(Array.isArray(descriptor.aliases)).toBe(true);
      expect(typeof descriptor.minUsageIntervalSecs).toBe("number");
      expect(descriptor.minUsageIntervalSecs).toBeGreaterThan(0);
    }

    await expect(page.getByTestId("new-session")).toBeVisible();

    await page.getByTestId("new-session-settings-toggle").click();
    await page.getByTestId("compare-headroom-btn").click();
    const panel = page.getByTestId("provider-headroom-panel");
    await expect(panel).toBeVisible();
    await expect(panel).toHaveAttribute("data-headroom-state", "recommended");
    await expect(panel.getByTestId("headroom-candidate-codex")).toContainText("남은 사용량 80%");
    await expect(panel.getByTestId("headroom-candidate-agy")).toContainText("남은 사용량 35%");

    await panel.getByTestId("headroom-apply-btn").click();
    await expect(panel.getByTestId("headroom-applied-badge")).toBeVisible();
    expect(sessionPosts).toHaveLength(0);

    const updatedMeasuredAt = new Date(Date.now() - 2_000).toISOString();
    seedWindows(updatedMeasuredAt, 25);

    const composer = page.getByRole("combobox", { name: "메시지" });
    await composer.fill("Keep draft across live 409 headroom_changed");
    await composer.press("Enter");

    const notice = page.getByTestId("new-session-start-notice");
    await expect(notice).toBeVisible({ timeout: 15_000 });
    await expect(notice).toHaveAttribute("data-notice-kind", "headroom_changed");
    await expectComposerValue(composer, "Keep draft across live 409 headroom_changed");
    expect(sessionPosts).toHaveLength(1);
    expect(sessionPosts[0]?.status).toBe(409);

    await page.getByTestId("headroom-recheck-from-notice-btn").click();
    await expect(panel).toHaveAttribute("data-headroom-state", "recommended");
    await expect(panel.getByTestId("headroom-candidate-codex")).toContainText("남은 사용량 75%");
    await panel.getByTestId("headroom-apply-btn").click();
    await expect(panel.getByTestId("headroom-applied-badge")).toBeVisible();

    await composer.press("Enter");
    await expect.poll(() => sessionPosts.length, { timeout: 15_000 }).toBe(2);
    expect(sessionPosts[1]?.status).toBeLessThan(300);

    const startBody = sessionPosts[1]?.body;
    expect(startBody?.provider).toBe("codex");
    expect(startBody?.accountId).toBeUndefined();
    const sel = startBody?.headroomSelection as Record<string, unknown> | undefined;
    expect(sel).toBeDefined();
    expect(Object.keys(sel ?? {}).sort()).toEqual([
      "authGeneration",
      "evaluatedAt",
      "limitingUsedPercentAt",
      "limitingWindowId",
      "provider",
    ]);
    expect(sel?.provider).toBe("codex");
    expect(sel?.limitingWindowId).toBe("weekly");
    expect(sel?.limitingUsedPercentAt).toBe(updatedMeasuredAt);
    expect(sel?.authGeneration).toBe(codexAccount.account.authGeneration ?? 1);

    await expect(page).toHaveURL(/\/sessions\//, { timeout: 15_000 });
    expect(pageErrors).toEqual([]);
  } finally {
    await server.stop();
  }
});
