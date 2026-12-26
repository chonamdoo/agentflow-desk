import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { openFactoryProject, startFactoryServer } from "./support/factory-server";
import { startLoopbackProxy } from "./support/loopback-proxy";
import type { E2eServer } from "./support/server";

let server: E2eServer;

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startFactoryServer();
});

test.afterAll(async () => {
  await server?.stop();
});

test("post-merge watch gates cards/settings while disabled, resumes on real server, and renders enabled UI via loopback proxy", async ({
  page,
}) => {
  const { id } = await openFactoryProject(server, page);
  const headers = { authorization: `Bearer ${server.token}` };
  const api = `${server.url}/api/projects/${id}`;

  const snap = (await (
    await page.request.get(`${server.url}/api/snapshot`, { headers })
  ).json()) as {
    capabilities: { items: Record<string, { state: string; reason?: string }> };
  };
  expect(snap.capabilities.items["factory.regression_watch"]).toEqual({
    state: "unavailable",
    reason: "disabled",
  });

  const patch = async (path: string, data: object) => {
    const res = await page.request.patch(`${server.url}/api${path}`, { headers, data });
    expect(res.ok(), await res.text()).toBe(true);
  };
  const put = async (path: string, data: object) => {
    const res = await page.request.put(`${server.url}/api${path}`, { headers, data });
    expect(res.ok(), await res.text()).toBe(true);
  };

  await patch("/settings", { appearance: { language: "ko", theme: "light" } });
  await put(`/projects/${id}/vision`, { vision: "# Vision\n- Watch deployments safely\n" });
  await put(`/projects/${id}/autonomy`, {
    mode: "software_factory",
    limits: { dailyBudgetUsd: 25 },
  });

  const refusedEnable = await page.request.put(`${api}/autonomy`, {
    headers,
    data: {
      mode: "software_factory",
      limits: {
        dailyBudgetUsd: 25,
        postMergeWatch: { enabled: true },
      },
    },
  });
  expect(refusedEnable.status()).toBe(503);
  expect(((await refusedEnable.json()) as { error?: { code?: string } }).error?.code).toBe(
    "capability_unavailable",
  );

  await expect
    .poll(async () => {
      const res = await page.request.get(`${api}/factory`, { headers });
      const body = (await res.json()) as { loop?: { loop?: { lastPassAt?: string | null } } };
      return body.loop?.loop?.lastPassAt ?? null;
    })
    .not.toBeNull();

  const now = 1_766_700_000;
  const seedDb = () => {
    const db = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      db.exec("PRAGMA busy_timeout = 5000;");
      const loopRow = db.prepare("SELECT loop FROM factory_loops WHERE project_id = ?").get(id) as
        | { loop: string }
        | undefined;
      const loopObj = loopRow ? (JSON.parse(loopRow.loop) as Record<string, unknown>) : {};
      loopObj.pausedReason = "regression";
      db.prepare(
        "INSERT INTO factory_loops (project_id, state, loop, updated_at) VALUES (?, 'paused', ?, ?) ON CONFLICT(project_id) DO UPDATE SET state = 'paused', loop = excluded.loop, updated_at = excluded.updated_at",
      ).run(id, JSON.stringify(loopObj), new Date().toISOString());

      const insertItem = db.prepare(
        "INSERT OR REPLACE INTO factory_items (id, project_id, stage, work_key, item, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
      );
      insertItem.run(
        "watch-running",
        id,
        "watching",
        "issue:codeden-e2e/factory-demo#101",
        JSON.stringify({
          id: "watch-running",
          issue: {
            repo: "codeden-e2e/factory-demo",
            number: 101,
            title: "Payments deploy watch",
            author: "owner",
            labels: [],
            created_at: now,
          },
          work_type: "feature",
          trust: "trusted",
          last_request_id: null,
          postMerge: {
            result: "watching",
            failedSignals: [],
            since: now,
            until: now + 7200,
          },
          data: { stage: "watching", merge_sha: "abc1234567890", since: now },
        }),
        "2026-12-26T00:00:00Z",
        "2026-12-26T00:05:00Z",
      );

      insertItem.run(
        "watch-unknown",
        id,
        "merged",
        "issue:codeden-e2e/factory-demo#102",
        JSON.stringify({
          id: "watch-unknown",
          issue: {
            repo: "codeden-e2e/factory-demo",
            number: 102,
            title: "No deployment record merge",
            author: "owner",
            labels: [],
            created_at: now,
          },
          work_type: "bug",
          trust: "trusted",
          last_request_id: null,
          postMerge: {
            result: "unknown",
            failedSignals: [],
            noDeploymentRecord: true,
            since: now,
            until: now + 7200,
          },
          data: { stage: "merged", merge_sha: "def1234567890" },
        }),
        "2026-12-26T00:00:00Z",
        "2026-12-26T00:10:00Z",
      );

      insertItem.run(
        "watch-failed",
        id,
        "merged",
        "issue:codeden-e2e/factory-demo#103",
        JSON.stringify({
          id: "watch-failed",
          issue: {
            repo: "codeden-e2e/factory-demo",
            number: 103,
            title: "Checkout regression merge",
            author: "owner",
            labels: [],
            created_at: now,
          },
          work_type: "bug",
          trust: "trusted",
          last_request_id: null,
          postMerge: {
            result: "failed",
            failedSignals: ["deployment"],
            since: now,
            until: now + 7200,
            revert: {
              number: 42,
              url: "https://github.com/codeden-e2e/factory-demo/pull/42",
              check: "exact",
            },
          },
          data: { stage: "merged", merge_sha: "ghi1234567890" },
        }),
        "2026-12-26T00:00:00Z",
        "2026-12-26T00:15:00Z",
      );
    } finally {
      db.close();
    }
  };
  seedDb();
  const factoryAfterSeed = (await (
    await page.request.get(`${api}/factory`, { headers })
  ).json()) as { loop?: { state?: string; loop?: { pausedReason?: string } } };
  if (factoryAfterSeed.loop?.loop?.pausedReason !== "regression") {
    seedDb();
  }
  await expect
    .poll(async () => {
      const res = await page.request.get(`${api}/factory`, { headers });
      const body = (await res.json()) as { loop?: { loop?: { pausedReason?: string } } };
      return body.loop?.loop?.pausedReason;
    })
    .toBe("regression");

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(`${server.url}/projects/${id}?tab=work`);
  const banner = page.getByTestId("factory-paused-banner");
  await expect(banner).toContainText("병합 뒤 실패가 확인돼 공장을 멈췄어요");
  await expect(banner).not.toContainText("Paused: regression");
  await expect(page.getByRole("button", { name: "Resume" })).toBeVisible();
  await expect(page.getByTestId("factory-post-merge-section")).toHaveCount(0);

  await page.getByRole("button", { name: "Settings" }).click();
  await expect(page.getByTestId("limits-editor")).toBeVisible();
  await expect(page.getByTestId("factory-post-merge-settings")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("limits-editor")).toHaveCount(0);

  const proxy = await startLoopbackProxy({
    target: server.url,
    keepAlive: false,
    onRequest: async (ctx) => {
      if (ctx.pathname === "/api/snapshot") {
        const up = await ctx.forward();
        const body = up.json<{ capabilities: { items: Record<string, object> } }>();
        body.capabilities.items["factory.regression_watch"] = { state: "available" };
        const { "content-length": _len, ...resHeaders } = up.headers;
        return { status: up.status, headers: resHeaders, body: JSON.stringify(body) };
      }
      return undefined;
    },
  });

  try {
    await page.goto(proxy.rewriteUrl(server.launchUrl));
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${proxy.url}/projects/${id}?tab=work`);
    const section = page.getByTestId("factory-post-merge-section");
    await expect(section).toContainText("감시 중");
    await expect(section).toContainText("확인 못 함");
    await expect(section).toContainText("지정한 환경의 배포 기록이 없습니다.");
    await expect(section).toContainText("실패 신호: 배포");
    await expect(section.getByTestId("factory-post-merge-revert-link")).toContainText("#42");
    await expect(section.getByTestId("factory-post-merge-revert-check")).toContainText(
      "이 병합을 그대로 되돌리는 내용입니다",
    );

    const evidenceDir = process.env.EVIDENCE_DIR;
    if (evidenceDir) {
      mkdirSync(evidenceDir, { recursive: true });
      await section.scrollIntoViewIfNeeded();
      await page.screenshot({ path: join(evidenceDir, "deploy-watch-light-1440.png") });
      await page.setViewportSize({ width: 320, height: 740 });
      await section.scrollIntoViewIfNeeded();
      expect(
        await page.evaluate(
          () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
        ),
      ).toBe(0);
      await page.screenshot({ path: join(evidenceDir, "deploy-watch-light-320.png") });

      await page.setViewportSize({ width: 1440, height: 900 });
      await page.getByRole("button", { name: "Settings" }).click();
      const settings = page.getByTestId("factory-post-merge-settings");
      await expect(settings).toBeVisible();
      await settings.scrollIntoViewIfNeeded();
      await page.screenshot({ path: join(evidenceDir, "deploy-watch-settings-light-1440.png") });
      await page.keyboard.press("Escape");

      await patch("/settings", { appearance: { language: "ko", theme: "dark" } });
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.reload();
      await expect(page.getByTestId("factory-post-merge-section")).toBeVisible();
      await page.getByTestId("factory-post-merge-section").scrollIntoViewIfNeeded();
      await page.screenshot({ path: join(evidenceDir, "deploy-watch-dark-1440.png") });

      await page.setViewportSize({ width: 320, height: 740 });
      await page.getByTestId("factory-post-merge-section").scrollIntoViewIfNeeded();
      expect(
        await page.evaluate(
          () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
        ),
      ).toBe(0);
      await page.screenshot({ path: join(evidenceDir, "deploy-watch-dark-320.png") });

      await page.setViewportSize({ width: 1440, height: 900 });
      await page.getByRole("button", { name: "Settings" }).click();
      const darkSettings = page.getByTestId("factory-post-merge-settings");
      await expect(darkSettings).toBeVisible();
      await darkSettings.scrollIntoViewIfNeeded();
      await page.screenshot({ path: join(evidenceDir, "deploy-watch-settings-dark-1440.png") });
      await page.keyboard.press("Escape");
    }

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${proxy.url}/projects/${id}/factory/watch-failed`);
    const itemCard = page.getByTestId("factory-post-merge-card");
    await expect(itemCard).toContainText("실패");
    await expect(itemCard).toContainText("실패 신호: 배포");
    await expect(itemCard.getByTestId("factory-post-merge-revert-link")).toContainText("#42");
    await expect(itemCard.getByTestId("factory-post-merge-revert-check")).toContainText(
      "이 병합을 그대로 되돌리는 내용입니다",
    );

    await page.goto(`${server.url}/projects/${id}?tab=work`);
    await page.getByRole("button", { name: "Resume" }).click();
    await expect(page.getByTestId("factory-paused-banner")).toHaveCount(0);
  } finally {
    await proxy.close();
  }
});
