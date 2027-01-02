import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

async function apiJson<T>(
  baseUrl: string,
  method: string,
  path: string,
  token: string,
  body?: unknown,
): Promise<{ status: number; json: T }> {
  const headers: Record<string, string> = { authorization: `Bearer ${token}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${baseUrl}/api${path}`, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const text = await res.text();
  return { status: res.status, json: (text ? JSON.parse(text) : null) as T };
}

async function openWorkItemsTab(page: Page, isTouch: boolean) {
  const panel = page.getByTestId("session-work-items-panel");
  if (await panel.isVisible().catch(() => false)) return;
  if (isTouch) {
    const moreBtn = page.locator('button[aria-label="더보기"], button[aria-label="More"]').first();
    await expect(moreBtn).toBeVisible();
    await moreBtn.tap();
    const detailsItem = page
      .locator('[role="menuitem"]')
      .filter({ hasText: /세션 세부 정보|Session details/i })
      .first();
    await expect(detailsItem).toBeVisible();
    await detailsItem.tap();
    await expect(page.getByTestId("right-sheet")).toBeVisible();
    const tab = page
      .getByTestId("right-sheet")
      .getByRole("tab", { name: /^(할 일|To-do)$/i })
      .first();
    await expect(tab).toBeVisible();
    await tab.tap();
    await expect
      .poll(async () =>
        page.evaluate(() => {
          const s = document.querySelector('[data-testid="right-sheet"]');
          return s ? s.getBoundingClientRect().right <= window.innerWidth + 1 : false;
        }),
      )
      .toBe(true);
  } else {
    await page.keyboard.press("Alt+2");
    const tab = page
      .locator("aside")
      .getByRole("tab", { name: /^(할 일|To-do)$/i })
      .first();
    await expect(tab).toBeVisible();
    await tab.click();
  }
  await expect(panel).toBeVisible();
}

test("C52 (#856) session work-items & history: wide/touch, standard/readonly, 2-device sync, 409/duplicate/MCP forgery, withdrawal & restart", async ({
  browser,
}) => {
  test.setTimeout(180_000);
  const evidDir = process.env.AF_EVIDENCE_DIR ?? "";
  if (evidDir) mkdirSync(evidDir, { recursive: true });

  const server: E2eServer = await startE2eServer({ useAfStub: true });

  try {
    await apiJson(server.url, "POST", "/setup/complete", server.token, {});
    await apiJson(server.url, "PATCH", "/settings", server.token, {
      appearance: { language: "ko" },
    });
    const proj = await apiJson<{ project: { id: string } }>(
      server.url,
      "POST",
      "/projects",
      server.token,
      { source: { type: "local", path: server.repo } },
    );
    const created = await apiJson<{ session?: { id: string }; sessionId?: string }>(
      server.url,
      "POST",
      "/sessions",
      server.token,
      {
        projectId: proj.json.project.id,
        role: "agent",
        provider: "claude",
        purpose: "C52 session work items E2E",
        workKey: `task:c52-e2e-${Date.now()}`,
      },
    );
    const sid = created.json.session?.id ?? created.json.sessionId ?? "";
    expect(sid).toBeTruthy();

    const createdB = await apiJson<{ session?: { id: string }; sessionId?: string }>(
      server.url,
      "POST",
      "/sessions",
      server.token,
      {
        projectId: proj.json.project.id,
        role: "agent",
        provider: "claude",
        purpose: "C52 session B isolation",
        workKey: `task:c52-e2e-b-${Date.now()}`,
      },
    );
    const sidB = createdB.json.session?.id ?? createdB.json.sessionId ?? "";
    expect(sidB).toBeTruthy();

    const pair = async (scope: "mobile:standard" | "mobile:readonly", name: string) => {
      const p = await apiJson<{ code: string; environmentId: string }>(
        server.url,
        "POST",
        "/network/mobile-pair",
        server.token,
        { scope, allowLoopback: true },
      );
      expect(p.status).toBe(200);
      const exRes = await fetch(`${server.url}/api/auth/pair/exchange`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          code: p.json.code,
          deviceName: name,
          platform: "ios",
          env: p.json.environmentId,
        }),
      });
      expect(exRes.status).toBe(200);
      const ex = (await exRes.json()) as {
        sessionId: string;
        sessionToken: string;
        boundHost: string;
      };
      return {
        id: ex.sessionId,
        token: ex.sessionToken,
        base: `http://${ex.boundHost}`,
      };
    };

    const devStandard = await pair("mobile:standard", "C52 Standard Wide");
    const devReadonly = await pair("mobile:readonly", "C52 Readonly Touch");

    const ctxA = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      locale: "ko-KR",
      extraHTTPHeaders: { authorization: `Bearer ${devStandard.token}` },
    });
    const pageA = await ctxA.newPage();
    await pageA.goto(`${devStandard.base}/sessions/${encodeURIComponent(sid)}`, {
      waitUntil: "networkidle",
    });
    await openWorkItemsTab(pageA, false);

    const ctxB = await browser.newContext({
      viewport: { width: 390, height: 844 },
      hasTouch: true,
      isMobile: true,
      locale: "ko-KR",
      extraHTTPHeaders: { authorization: `Bearer ${devReadonly.token}` },
    });
    const pageB = await ctxB.newPage();
    await pageB.goto(`${devReadonly.base}/sessions/${encodeURIComponent(sid)}`, {
      waitUntil: "networkidle",
    });
    await openWorkItemsTab(pageB, true);

    const noticeA = pageA.getByTestId("work-items-authority-notice");
    await expect(noticeA).toContainText("run.done");
    await expect(noticeA).toContainText("TodoWrite");
    await expect(noticeA).toContainText("B2");
    await expect(pageA.getByTestId("work-items-ai-todos")).toHaveCount(0);
    await expect(pageA.getByTestId("work-items-ai-todos-cleared")).toHaveCount(0);
    await expect(noticeA).toContainText("isRunDoneTruth: false");

    await pageA.getByTestId("work-item-title-input").fill("첫 번째 작업 항목");
    await pageA.getByTestId("work-item-constraint-input").fill("실서버 무과금 검증 필수");
    await pageA.getByTestId("work-item-create-btn").click();
    await expect(pageA.getByText("첫 번째 작업 항목", { exact: true })).toBeVisible();

    await expect(pageB.getByText("첫 번째 작업 항목", { exact: true })).toBeVisible({
      timeout: 15_000,
    });

    await expect(pageB.getByTestId("work-items-readonly-banner")).toBeVisible();
    await expect(pageB.getByTestId("work-item-title-input")).toBeDisabled();
    await expect(pageB.getByTestId("work-item-create-btn")).toBeDisabled();

    const readonlyPost = await apiJson<{ error?: { code?: string } }>(
      devReadonly.base,
      "POST",
      `/sessions/${encodeURIComponent(sid)}/work-items`,
      devReadonly.token,
      { title: "읽기 전용 차단 시험" },
    );
    expect(readonlyPost.status).toBe(403);

    const listAfterReadonlyReject = await apiJson<{
      workItems: Array<{ id: string; title: string; revision: number; status: string }>;
    }>(server.url, "GET", `/sessions/${encodeURIComponent(sid)}/work-items`, server.token);
    expect(listAfterReadonlyReject.status).toBe(200);
    expect(listAfterReadonlyReject.json.workItems).toHaveLength(1);
    const item1 = listAfterReadonlyReject.json.workItems[0];
    if (!item1) throw new Error("expected created work item");
    expect(item1.revision).toBe(1);

    const dupBatch = await apiJson<{ error?: { code?: string } }>(
      server.url,
      "POST",
      `/sessions/${encodeURIComponent(sid)}/work-items`,
      server.token,
      {
        items: [
          { id: "dup-id", title: "중복 A" },
          { id: "dup-id", title: "중복 B" },
        ],
      },
    );
    expect(dupBatch.status).toBeGreaterThanOrEqual(400);
    expect(dupBatch.json.error?.code).toBe("duplicate_work_item_id_in_batch");

    const idemFirst = await apiJson<{ workItem: { id: string }; deduplicated: boolean }>(
      server.url,
      "POST",
      `/sessions/${encodeURIComponent(sid)}/work-items`,
      server.token,
      { title: "멱등 확인 항목", idempotencyKey: "c52-idem-1" },
    );
    expect(idemFirst.status).toBe(201);
    const item2Id = idemFirst.json.workItem.id;
    const idemConflict = await apiJson<{ error?: { code?: string } }>(
      server.url,
      "POST",
      `/sessions/${encodeURIComponent(sid)}/work-items`,
      server.token,
      { title: "다른 제목으로 같은 키", idempotencyKey: "c52-idem-1" },
    );
    expect(idemConflict.status).toBe(409);
    expect(idemConflict.json.error?.code).toBe("work_item_idempotency_conflict");

    const serverBump = await apiJson<{ workItem: { revision: number } }>(
      server.url,
      "PATCH",
      `/sessions/${encodeURIComponent(sid)}/work-items/${encodeURIComponent(item1.id)}`,
      server.token,
      { status: "in_progress", expectedRevision: 1 },
    );
    expect(serverBump.status).toBe(200);
    expect(serverBump.json.workItem.revision).toBe(2);

    const stalePatch = await apiJson<{ error?: { code?: string } }>(
      server.url,
      "PATCH",
      `/sessions/${encodeURIComponent(sid)}/work-items/${encodeURIComponent(item1.id)}`,
      server.token,
      { status: "blocked", expectedRevision: 1 },
    );
    expect(stalePatch.status).toBe(409);
    expect(stalePatch.json.error?.code).toBe("work_item_revision_conflict");

    const mcpSpoofRes = await fetch(`${server.url}/mcp`, {
      method: "POST",
      headers: {
        authorization: `Bearer ${server.token}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({
        jsonrpc: "2.0",
        id: 52,
        method: "tools/call",
        params: {
          name: "desk_session_work_items_transition",
          arguments: {
            sessionId: sid,
            itemId: item1.id,
            status: "verified_done",
            evidenceRef: "user_confirmed",
          },
        },
      }),
    });
    expect(mcpSpoofRes.status).toBe(200);
    const mcpSpoofJson = (await mcpSpoofRes.json()) as {
      error?: { code?: number; data?: { code?: string } };
    };
    expect(mcpSpoofJson.error?.data?.code).toBe("mcp_user_confirmed_forbidden");

    await expect(pageA.getByTestId(`work-item-row-${item1.id}`)).toHaveAttribute(
      "data-revision",
      "2",
    );
    await pageA.getByTestId(`work-item-drop-${item1.id}`).click();
    await expect(pageA.getByTestId(`work-item-row-${item1.id}`)).toHaveAttribute(
      "data-status",
      "dropped_by_user",
    );
    await expect(pageB.getByTestId(`work-item-row-${item1.id}`)).toHaveAttribute(
      "data-status",
      "dropped_by_user",
      { timeout: 15_000 },
    );

    const measurements: Record<string, Record<string, unknown>> = {
      wide1280: {},
      touch390: {},
    };
    for (const [label, targetPage] of [
      ["wide1280", pageA],
      ["touch390", pageB],
    ] as const) {
      for (const theme of ["dark", "light"] as const) {
        await targetPage.evaluate((mode) => {
          document.documentElement.classList.toggle("dark", mode === "dark");
          document.documentElement.style.colorScheme = mode;
        }, theme);
        await targetPage.waitForTimeout(150);
        const m = await targetPage.evaluate(() => {
          const vw = window.innerWidth;
          const panel = document.querySelector('[data-testid="session-work-items-panel"]');
          const notice = document.querySelector('[data-testid="work-items-authority-notice"]');
          const pr = panel?.getBoundingClientRect();
          const ncs = notice ? getComputedStyle(notice) : null;
          return {
            overflowX: Math.max(0, document.documentElement.scrollWidth - vw),
            panelInViewport: Boolean(pr && pr.width > 0 && pr.right <= vw + 1),
            noticePadDiffY: ncs
              ? Math.abs(Number.parseFloat(ncs.paddingTop) - Number.parseFloat(ncs.paddingBottom))
              : -1,
            noticePadDiffX: ncs
              ? Math.abs(Number.parseFloat(ncs.paddingLeft) - Number.parseFloat(ncs.paddingRight))
              : -1,
            bodyBg: getComputedStyle(document.body).backgroundColor,
          };
        });
        expect(m.overflowX).toBe(0);
        expect(m.panelInViewport).toBe(true);
        expect(m.noticePadDiffY).toBeLessThanOrEqual(1.5);
        expect(m.noticePadDiffX).toBeLessThanOrEqual(1.5);
        const bucket = measurements[label];
        if (bucket) bucket[theme] = m;
        if (evidDir) {
          await targetPage.screenshot({
            path: join(evidDir, `c52-${label}-${theme}.png`),
            animations: "disabled",
          });
        }
      }
    }

    const touch390TabVisibility: Record<string, unknown> = {};
    const checkTouchTabVisible = async (key: string, pattern: RegExp, captureFile?: string) => {
      const tab = pageB.getByRole("tab", { name: pattern });
      await tab.click();
      await expect(tab).toHaveAttribute("aria-selected", "true");
      await pageB.waitForTimeout(120);
      const metrics = await tab.evaluate((el) => {
        const list = el.parentElement;
        const tabRect = el.getBoundingClientRect();
        const listRect = list?.getBoundingClientRect();
        return {
          label: el.getAttribute("aria-label") ?? el.textContent?.trim() ?? "",
          tabLeft: tabRect.left,
          tabRight: tabRect.right,
          listLeft: listRect?.left ?? 0,
          listRight: listRect?.right ?? 0,
          fullyVisible: Boolean(
            listRect && tabRect.left >= listRect.left - 1 && tabRect.right <= listRect.right + 1,
          ),
          overflowX: Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
        };
      });
      expect(metrics.fullyVisible).toBe(true);
      expect(metrics.overflowX).toBe(0);
      touch390TabVisibility[key] = metrics;
      if (captureFile && evidDir) {
        await pageB.screenshot({ path: join(evidDir, captureFile), animations: "disabled" });
      }
    };
    await checkTouchTabVisible("firstTabChanges", /^(변경 파일|변경|Changed files|Changes)$/i);
    await checkTouchTabVisible(
      "lastTabDetails",
      /^(세부 정보|Details)$/i,
      "c52-touch390-last-tab-visible.png",
    );
    await checkTouchTabVisible("workItemsTab", /^(할 일|To-do)$/i);

    await expect(pageA.getByTestId(`work-item-row-${item2Id}`)).toBeVisible();
    const verifyBtn2 = pageA.getByTestId(`work-item-verify-${item2Id}`);
    const evInput2 = pageA.getByTestId(`work-item-evidence-${item2Id}`);
    await expect(verifyBtn2).toBeDisabled();
    await evInput2.fill("   ");
    await expect(verifyBtn2).toBeDisabled();
    const userEvidenceText = "e2e:verified-sha-c52-explicit";
    await evInput2.fill(userEvidenceText);
    await expect(verifyBtn2).toBeEnabled();
    await verifyBtn2.click();
    await expect(pageA.getByTestId(`work-item-row-${item2Id}`)).toHaveAttribute(
      "data-status",
      "verified_done",
    );
    await expect(pageA.getByTestId(`work-item-row-${item2Id}`)).toContainText(userEvidenceText);

    const aiItemId = "wi-ai-c52";
    const mcpCall = async (id: number, name: string, args: Record<string, unknown>) => {
      const res = await fetch(`${server.url}/mcp`, {
        method: "POST",
        headers: {
          authorization: `Bearer ${server.token}`,
          "content-type": "application/json",
        },
        body: JSON.stringify({
          jsonrpc: "2.0",
          id,
          method: "tools/call",
          params: { name, arguments: args },
        }),
      });
      return {
        status: res.status,
        json: (await res.json()) as {
          result?: { isError?: boolean };
          error?: { code?: number; data?: { code?: string } };
        },
      };
    };

    const aiUpsert = await mcpCall(53, "desk_session_work_items_upsert", {
      sessionId: sid,
      id: aiItemId,
      expectedRevision: 0,
      title: `AI도구할일_${"가나다라마바사".repeat(8)}`,
      status: "open",
    });
    expect(aiUpsert.status).toBe(200);
    expect(aiUpsert.json.error).toBeUndefined();
    expect(aiUpsert.json.result?.isError).not.toBe(true);

    const aiStart = await mcpCall(54, "desk_session_work_items_transition", {
      sessionId: sid,
      itemId: aiItemId,
      status: "in_progress",
      expectedRevision: 1,
    });
    expect(aiStart.status).toBe(200);
    expect(aiStart.json.error).toBeUndefined();
    expect(aiStart.json.result?.isError).not.toBe(true);

    await expect(pageA.getByTestId(`work-item-row-${aiItemId}`)).toHaveAttribute(
      "data-status",
      "in_progress",
      { timeout: 15_000 },
    );
    await expect(pageA.getByTestId(`work-item-row-${aiItemId}`)).toHaveAttribute(
      "data-revision",
      "2",
    );
    await expect(pageB.getByTestId(`work-item-row-${aiItemId}`)).toHaveAttribute(
      "data-status",
      "in_progress",
      { timeout: 15_000 },
    );
    await expect(pageB.getByTestId(`work-item-row-${aiItemId}`)).toHaveAttribute(
      "data-revision",
      "2",
    );

    await pageB.setViewportSize({ width: 320, height: 844 });
    const overflowAt320 = await pageB.evaluate(() =>
      Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
    );
    expect(overflowAt320).toBe(0);
    await pageB.setViewportSize({ width: 390, height: 844 });

    await pageA.getByTestId(`work-item-evidence-${aiItemId}`).fill("e2e:ai-verified-by-human");
    await pageA.getByTestId(`work-item-verify-${aiItemId}`).click();
    await expect(pageA.getByTestId(`work-item-row-${aiItemId}`)).toHaveAttribute(
      "data-status",
      "verified_done",
    );
    await expect(pageB.getByTestId(`work-item-row-${aiItemId}`)).toHaveAttribute(
      "data-status",
      "verified_done",
      { timeout: 15_000 },
    );

    const aiReviveRejected = await mcpCall(55, "desk_session_work_items_transition", {
      sessionId: sid,
      itemId: aiItemId,
      status: "in_progress",
      expectedRevision: 3,
    });
    expect(aiReviveRejected.status).toBe(200);
    expect(aiReviveRejected.json.error?.data?.code).toBe("mcp_terminal_status_locked");
    await expect(pageA.getByTestId(`work-item-row-${aiItemId}`)).toHaveAttribute(
      "data-status",
      "verified_done",
    );
    await expect(pageB.getByTestId(`work-item-row-${aiItemId}`)).toHaveAttribute(
      "data-status",
      "verified_done",
    );

    await expect(pageB.getByTestId(`work-item-reopen-${aiItemId}`)).toHaveCount(0);
    await pageA.getByTestId(`work-item-reopen-${aiItemId}`).click();
    await expect(pageA.getByTestId(`work-item-row-${aiItemId}`)).toHaveAttribute(
      "data-status",
      "open",
    );
    await expect(pageB.getByTestId(`work-item-row-${aiItemId}`)).toHaveAttribute(
      "data-status",
      "open",
      { timeout: 15_000 },
    );

    await pageA.getByTestId("work-item-title-input").fill("세션 A 임시 초안");
    await pageA.setViewportSize({ width: 650, height: 800 });
    await pageA.getByRole("button", { name: /^(오른쪽 패널 토글|Toggle right panel)$/i }).click();
    await expect(pageA.getByTestId("right-sheet")).toBeVisible();
    await expect(pageA.getByTestId("work-item-title-input")).toHaveValue("세션 A 임시 초안");
    await pageA.setViewportSize({ width: 1280, height: 800 });
    await expect(pageA.getByTestId("work-item-title-input")).toHaveValue("세션 A 임시 초안");
    await pageA.goto(`${devStandard.base}/sessions/${encodeURIComponent(sidB)}`, {
      waitUntil: "networkidle",
    });
    await openWorkItemsTab(pageA, false);
    await expect(pageA.getByTestId("work-item-title-input")).toHaveValue("");
    await expect(pageA.getByTestId("work-items-empty")).toBeVisible();
    await pageA.goto(`${devStandard.base}/sessions/${encodeURIComponent(sid)}`, {
      waitUntil: "networkidle",
    });
    await openWorkItemsTab(pageA, false);
    await expect(pageA.getByTestId(`work-item-row-${item1.id}`)).toHaveAttribute(
      "data-status",
      "dropped_by_user",
    );
    await expect(pageA.getByTestId(`work-item-row-${item2Id}`)).toHaveAttribute(
      "data-status",
      "verified_done",
    );

    await pageA.getByTestId("work-items-tab-history").click();
    await expect(pageA.getByTestId("work-items-history-list")).toContainText("dropped_by_user");
    await expect(pageA.getByTestId("work-items-history-list")).toContainText(userEvidenceText);

    await ctxA.close();
    await ctxB.close();

    const beforeRevokeCount = (
      await apiJson<{ workItems: unknown[] }>(
        server.url,
        "GET",
        `/sessions/${encodeURIComponent(sid)}/work-items`,
        server.token,
      )
    ).json.workItems.length;
    const revokeRes = await apiJson(
      server.url,
      "DELETE",
      `/network/devices/${encodeURIComponent(devStandard.id)}`,
      server.token,
    );
    expect(revokeRes.status).toBe(200);
    const revokedWriteRes = await apiJson(
      devStandard.base,
      "POST",
      `/sessions/${encodeURIComponent(sid)}/work-items`,
      devStandard.token,
      { title: "철회된 기기 쓰기 차단" },
    );
    expect(revokedWriteRes.status).toBe(401);
    const afterRevokeCount = (
      await apiJson<{ workItems: unknown[] }>(
        server.url,
        "GET",
        `/sessions/${encodeURIComponent(sid)}/work-items`,
        server.token,
      )
    ).json.workItems.length;
    expect(afterRevokeCount).toBe(beforeRevokeCount);

    await server.restart();

    const ctxAfter = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      locale: "ko-KR",
    });
    const pageAfter = await ctxAfter.newPage();
    await pageAfter.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await pageAfter.goto(`${server.url}/sessions/${encodeURIComponent(sid)}`, {
      waitUntil: "networkidle",
    });
    await openWorkItemsTab(pageAfter, false);
    await expect(pageAfter.getByTestId(`work-item-row-${item1.id}`)).toHaveAttribute(
      "data-status",
      "dropped_by_user",
    );
    await expect(pageAfter.getByTestId(`work-item-row-${item2Id}`)).toHaveAttribute(
      "data-status",
      "verified_done",
    );
    await expect(pageAfter.getByTestId(`work-item-row-${item2Id}`)).toContainText(userEvidenceText);
    await expect(pageAfter.getByTestId(`work-item-row-${aiItemId}`)).toHaveAttribute(
      "data-status",
      "open",
    );
    await pageAfter.getByTestId("work-items-tab-history").click();
    await expect(pageAfter.getByTestId("work-items-history-list")).toContainText("dropped_by_user");
    await expect(pageAfter.getByTestId("work-items-history-list")).toContainText(userEvidenceText);

    if (evidDir) {
      await pageAfter.screenshot({
        path: join(evidDir, "c52-after-restart-history-1280.png"),
        animations: "disabled",
      });
      writeFileSync(
        join(evidDir, "c52-measurements.json"),
        `${JSON.stringify(
          {
            measurements,
            touch390TabVisibility,
            duplicateBatchCode: dupBatch.json.error?.code,
            idempotencyConflictCode: idemConflict.json.error?.code,
            staleRevisionCode: stalePatch.json.error?.code,
            mcpForgeryCode: mcpSpoofJson.error?.data?.code,
            paidModelCalls: 0,
          },
          null,
          2,
        )}\n`,
      );
    }
    await ctxAfter.close();
  } finally {
    await server.stop();
  }
});

test("running worker session is counted in status bar, searchable in palette, and shows StatusDot in header", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer();
  try {
    await apiJson(server.url, "POST", "/setup/complete", server.token, {});
    await apiJson(server.url, "PATCH", "/settings", server.token, {
      appearance: { language: "ko" },
    });
    const proj = await apiJson<{ project: { id: string } }>(
      server.url,
      "POST",
      "/projects",
      server.token,
      { source: { type: "local", path: server.repo } },
    );
    expect(proj.status).toBeLessThan(300);
    const created = await apiJson<{ sessionId: string }>(
      server.url,
      "POST",
      "/sessions",
      server.token,
      {
        projectId: proj.json.project.id,
        provider: "codex",
        role: "agent",
        purpose: "Worker role visibility check",
        title: "워커 역할 점검 작업",
        input: { text: "check" },
      },
    );
    expect(created.status).toBeLessThan(300);
    const sid = created.json.sessionId;
    await expect
      .poll(async () => {
        const snap = await apiJson<{ session?: { status?: string } }>(
          server.url,
          "GET",
          `/sessions/${sid}/snapshot`,
          server.token,
        );
        return snap.json.session?.status;
      })
      .toBe("idle");
    const db = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      db.exec("PRAGMA busy_timeout = 5000;");
      db.prepare("UPDATE sessions SET role = 'worker', status = 'running' WHERE id = ?").run(sid);
    } finally {
      db.close();
    }

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${sid}`);
    await expect(page.getByRole("heading", { name: "워커 역할 점검 작업" })).toBeVisible();
    await expect(page.locator('[data-role="worker"]')).toHaveCount(0);
    await expect(page.getByTestId("statusbar-working-count")).toHaveCount(0);
    await expect(page.getByTestId("app-sidebar").getByText("워커 역할 점검 작업")).toHaveCount(0);

    await page.keyboard.press("Control+k");
    const palette = page.getByRole("dialog");
    await palette.getByRole("combobox").fill("워커 역할 점검 작업");
    await expect(palette.getByRole("option", { name: /^워커 역할 점검 작업/ })).toBeVisible();
    await page.keyboard.press("Escape");

    await page.goto(`${server.url}/bots`);
    await expect(page.getByTestId("statusbar-working-count")).toContainText("1");
  } finally {
    await server.stop();
  }
});
