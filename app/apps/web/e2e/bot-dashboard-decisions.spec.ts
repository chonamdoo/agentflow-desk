import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("adding a decision keeps the ones already saved", async ({ page }) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: object) => {
      const response = await page.request.post(`${server.url}/api${path}`, { headers, data });
      expect(response.ok(), await response.text()).toBe(true);
      return response.json();
    };
    await post("/setup/complete", {});
    const { bot } = (await post("/bots", {
      displayName: "Admissions helper",
      slug: "admissions-helper",
      role: "Answers application questions",
    })) as { bot: { botId: string } };
    const dashboard = `/bots/${encodeURIComponent(bot.botId)}/dashboard`;
    await post(`${dashboard}/decisions`, {
      decisionItems: [
        {
          itemId: "deadline",
          title: "Close applications on the 20th",
          reason: "The review takes ten days",
          status: "resolved",
          evidenceLinks: [{ kind: "work_item", targetId: "wi-1", label: "Schedule" }],
        },
      ],
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots`);
    await page.getByText("Admissions helper").first().click();
    await page
      .getByRole("button", { name: /^설정( 열기)?$/ })
      .first()
      .click();
    const section = page.getByTestId("bot-dashboard-decisions-section");
    await expect(section).toContainText("Close applications on the 20th");

    await post(`${dashboard}/decisions`, {
      decisionItems: [
        {
          itemId: "deadline",
          title: "Close applications on the 20th",
          reason: "The review takes ten days",
          status: "resolved",
          evidenceLinks: [{ kind: "work_item", targetId: "wi-1", label: "Schedule" }],
        },
        { itemId: "phone", title: "Answer by phone too", status: "open" },
      ],
    });
    for (const title of ["Send a reminder first", "Reply in Korean"]) {
      await page.getByTestId("bot-dashboard-decision-title-input").fill(title);
      await page.getByTestId("bot-dashboard-decision-submit-btn").click();
      await expect(section).toContainText(title);
    }

    const saved = await page.request.get(`${server.url}/api${dashboard}`, { headers });
    const { decisionItems } = (await saved.json()) as {
      decisionItems: Array<{ itemId: string; title: string; status: string }>;
    };
    expect(decisionItems.map((item) => item.title)).toEqual([
      "Close applications on the 20th",
      "Answer by phone too",
      "Send a reminder first",
      "Reply in Korean",
    ]);
    expect(new Set(decisionItems.map((item) => item.itemId)).size).toBe(4);
    expect(decisionItems[0]).toMatchObject({
      itemId: "deadline",
      reason: "The review takes ten days",
      status: "resolved",
      evidenceLinks: [{ kind: "work_item", targetId: "wi-1", label: "Schedule" }],
    });
    await expect(section.getByRole("listitem")).toHaveCount(4);
  } finally {
    await server.stop();
  }
});

test("confirming a decision keeps concurrent items and evidence links and blocks readonly sessions", async ({
  page,
  browser,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: object) => {
      const response = await page.request.post(`${server.url}/api${path}`, { headers, data });
      expect(response.ok(), await response.text()).toBe(true);
      return response.json();
    };
    const patch = async (path: string, data: object) => {
      const response = await page.request.patch(`${server.url}/api${path}`, { headers, data });
      expect(response.ok(), await response.text()).toBe(true);
      return response.json();
    };
    await post("/setup/complete", {});
    await patch("/settings", { appearance: { language: "ko" } });
    const { bot } = (await post("/bots", {
      displayName: "Decision confirm helper",
      slug: "decision-confirm-helper",
      role: "Tracks decisions",
    })) as { bot: { botId: string } };
    const dashboard = `/bots/${encodeURIComponent(bot.botId)}/dashboard`;
    const evidenceLinks = [{ kind: "work_item", targetId: "wi-1", label: "Schedule" }];
    const baseItems = [
      {
        itemId: "deadline",
        title: "Close applications on the 20th",
        reason: "The review takes ten days",
        status: "resolved",
        evidenceLinks,
      },
      {
        itemId: "phone",
        title: "Answer by phone too",
        status: "open",
        evidenceLinks,
      },
      {
        itemId: "skipped",
        title: "Use fax",
        status: "dismissed",
      },
    ];
    await post(`${dashboard}/decisions`, { decisionItems: baseItems });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots`);
    await page.getByText("Decision confirm helper").first().click();
    await page
      .getByRole("button", { name: /^설정( 열기)?$/ })
      .first()
      .click();
    const section = page.getByTestId("bot-dashboard-decisions-section");
    await expect(section.getByTestId("bot-dashboard-decision-status-deadline")).toHaveText("확정");
    await expect(section.getByTestId("bot-dashboard-decision-status-skipped")).toHaveText("닫음");
    await expect(section.getByTestId("bot-dashboard-decision-confirm-phone")).toHaveText(
      "확정하기",
    );

    const added = {
      itemId: "followup",
      title: "Send a reminder first",
      status: "open",
    };
    await post(`${dashboard}/decisions`, { decisionItems: [...baseItems, added] });
    await section.getByTestId("bot-dashboard-decision-confirm-phone").click();
    await expect(section.getByTestId("bot-dashboard-decision-status-phone")).toHaveText("확정");
    await expect(section.getByTestId("bot-dashboard-decision-confirm-phone")).toHaveCount(0);
    await expect(section.getByTestId("bot-dashboard-decision-confirm-followup")).toBeVisible();

    const afterConfirm = (await (
      await page.request.get(`${server.url}/api${dashboard}`, { headers })
    ).json()) as {
      decisionItems: Array<{
        itemId: string;
        status: string;
        evidenceLinks: Array<{ kind: string; targetId: string; label: string }>;
      }>;
    };
    expect(afterConfirm.decisionItems.map((item) => item.itemId)).toEqual([
      "deadline",
      "phone",
      "skipped",
      "followup",
    ]);
    expect(afterConfirm.decisionItems[0]?.evidenceLinks).toEqual([
      expect.objectContaining({ kind: "work_item", targetId: "wi-1", label: "Schedule" }),
    ]);
    expect(afterConfirm.decisionItems[1]).toMatchObject({
      itemId: "phone",
      status: "resolved",
      evidenceLinks: [
        expect.objectContaining({ kind: "work_item", targetId: "wi-1", label: "Schedule" }),
      ],
    });

    await post(`${dashboard}/decisions`, {
      decisionItems: afterConfirm.decisionItems.filter((item) => item.itemId !== "followup"),
    });
    await section.getByTestId("bot-dashboard-decision-confirm-followup").click();
    await expect(page.getByTestId("bot-dashboard-status")).toContainText("그 사이 없어진 항목");
    await expect(section.getByTestId("bot-dashboard-decision-followup")).toHaveCount(0);

    const afterMissing = (await (
      await page.request.get(`${server.url}/api${dashboard}`, { headers })
    ).json()) as { decisionItems: Array<{ itemId: string }> };
    expect(afterMissing.decisionItems.map((item) => item.itemId)).toEqual([
      "deadline",
      "phone",
      "skipped",
    ]);

    await post(`${dashboard}/decisions`, {
      decisionItems: [
        ...afterMissing.decisionItems,
        { itemId: "readonly-check", title: "Reader check", status: "open" },
      ],
    });
    const pairRes = await page.request.post(`${server.url}/api/network/mobile-pair`, {
      headers,
      data: { scope: "mobile:readonly", allowLoopback: true },
    });
    expect(pairRes.ok(), await pairRes.text()).toBe(true);
    const pair = (await pairRes.json()) as { code: string; environmentId: string };
    const exchangeRes = await page.request.post(`${server.url}/api/auth/pair/exchange`, {
      data: {
        code: pair.code,
        deviceName: "Dashboard Reader",
        scope: "mobile:readonly",
        env: pair.environmentId,
      },
    });
    expect(exchangeRes.ok(), await exchangeRes.text()).toBe(true);
    const device = (await exchangeRes.json()) as {
      sessionToken: string;
      scope: string;
      boundHost: string;
    };
    expect(device.scope).toBe("mobile:readonly");

    const readerContext = await browser.newContext({
      extraHTTPHeaders: { authorization: `Bearer ${device.sessionToken}` },
    });
    try {
      const reader = await readerContext.newPage();
      await reader.goto(`http://${device.boundHost}/bots`);
      await reader.getByText("Decision confirm helper").first().click();
      await reader
        .getByRole("button", { name: /^설정( 열기)?$/ })
        .first()
        .click();
      const readerSection = reader.getByTestId("bot-dashboard-decisions-section");
      await readerSection.getByTestId("bot-dashboard-decision-confirm-readonly-check").click();
      await expect(reader.getByTestId("bot-dashboard-status")).toContainText("보기만 권한");
      await expect(
        readerSection.getByTestId("bot-dashboard-decision-confirm-readonly-check"),
      ).toHaveCount(0);
      await expect(
        readerSection.getByTestId("bot-dashboard-decision-status-readonly-check"),
      ).toHaveText("정하기 전");
    } finally {
      await readerContext.close();
    }

    const finalState = (await (
      await page.request.get(`${server.url}/api${dashboard}`, { headers })
    ).json()) as { decisionItems: Array<{ itemId: string; status: string }> };
    expect(finalState.decisionItems.find((item) => item.itemId === "readonly-check")?.status).toBe(
      "open",
    );
  } finally {
    await server.stop();
  }
});

test("confirming a dashboard on one page updates another open page without reload", async ({
  page,
  browser,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: object) => {
      const response = await page.request.post(`${server.url}/api${path}`, { headers, data });
      expect(response.ok(), await response.text()).toBe(true);
      return response.json();
    };
    await post("/setup/complete", {});
    const { bot } = (await post("/bots", {
      displayName: "Live dashboard bot",
      slug: "live-dashboard-bot",
      role: "Tracks live goal",
    })) as { bot: { botId: string } };
    const dashboardPath = `/bots/${encodeURIComponent(bot.botId)}/dashboard`;
    const previewRes = (await post(`${dashboardPath}/preview`, {
      goal: "Ship live dashboard sync",
      milestones: [{ title: "First check", status: "planned" }],
    })) as { preview: { previewSha256: string } };

    const otherContext = await browser.newContext();
    try {
      const otherPage = await otherContext.newPage();
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/bots`);
      await page.getByText("Live dashboard bot").first().click();
      await page
        .getByRole("button", { name: /^설정( 열기)?$/ })
        .first()
        .click();

      await otherPage.goto(server.launchUrl);
      await otherPage.goto(`${server.url}/bots`);
      await otherPage.getByText("Live dashboard bot").first().click();
      await otherPage
        .getByRole("button", { name: /^설정( 열기)?$/ })
        .first()
        .click();

      await expect(page.getByTestId("bot-dashboard-state")).toHaveText("preview");
      await expect(otherPage.getByTestId("bot-dashboard-state")).toHaveText("preview");

      await post(`${dashboardPath}/confirm`, {
        confirm: true,
        previewSha256: previewRes.preview.previewSha256,
        requestId: "req-live-sync-1",
      });

      await expect(otherPage.getByTestId("bot-dashboard-state")).toHaveText("confirmed");
      await expect(otherPage.getByTestId("bot-dashboard-goal")).toContainText(
        "Ship live dashboard sync",
      );
    } finally {
      await otherContext.close();
    }
  } finally {
    await server.stop();
  }
});

test("unknown decision status renders unknown badge and hides confirm button", async ({ page }) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: object) => {
      const response = await page.request.post(`${server.url}/api${path}`, { headers, data });
      expect(response.ok(), await response.text()).toBe(true);
      return response.json();
    };
    const patch = async (path: string, data: object) => {
      const response = await page.request.patch(`${server.url}/api${path}`, { headers, data });
      expect(response.ok(), await response.text()).toBe(true);
      return response.json();
    };
    await post("/setup/complete", {});
    await patch("/settings", { appearance: { language: "ko", theme: "light" } });
    const { bot } = (await post("/bots", {
      displayName: "Unknown status helper",
      slug: "unknown-status-helper",
      role: "Tracks decisions",
    })) as { bot: { botId: string } };
    const dashboard = `/bots/${encodeURIComponent(bot.botId)}/dashboard`;
    await post(`${dashboard}/decisions`, {
      decisionItems: [
        { itemId: "open-row", title: "Confirm phone support", status: "open" },
        { itemId: "deferred-row", title: "Defer fax channel", status: "open" },
      ],
    });

    const db = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      db.exec("PRAGMA busy_timeout = 5000;");
      const row = db
        .prepare("SELECT decision_items_json FROM bot_dashboards WHERE bot_id = ?")
        .get(bot.botId) as { decision_items_json: string } | undefined;
      if (!row) throw new Error("Missing bot_dashboards row");
      const items = JSON.parse(row.decision_items_json) as Array<{
        itemId: string;
        status: string;
      }>;
      const updated = items.map((item) =>
        item.itemId === "deferred-row" ? { ...item, status: "deferred" } : item,
      );
      db.prepare("UPDATE bot_dashboards SET decision_items_json = ? WHERE bot_id = ?").run(
        JSON.stringify(updated),
        bot.botId,
      );
    } finally {
      db.close();
    }

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}/bots`);
    await page.getByText("Unknown status helper").first().click();
    await page
      .getByRole("button", { name: /^설정( 열기)?$/ })
      .first()
      .click();

    const section = page.getByTestId("bot-dashboard-decisions-section");
    await expect(section.getByTestId("bot-dashboard-decision-status-deferred-row")).toHaveText(
      "상태를 알 수 없음",
    );
    await expect(section.getByTestId("bot-dashboard-decision-confirm-deferred-row")).toHaveCount(0);
    await expect(section.getByTestId("bot-dashboard-decision-confirm-open-row")).toBeVisible();
    await expect(section.getByTestId("bot-dashboard-decision-confirm-open-row")).toHaveText(
      "확정하기",
    );

    const evidenceDir = process.env.EVIDENCE_DIR;
    if (evidenceDir) {
      mkdirSync(evidenceDir, { recursive: true });
      await section.scrollIntoViewIfNeeded();
      await page.screenshot({ path: join(evidenceDir, "decisions-light-1440.png") });
      await page.setViewportSize({ width: 320, height: 700 });
      await section.scrollIntoViewIfNeeded();
      const overflowLight320 = await page.evaluate(
        () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
      );
      expect(overflowLight320).toBe(0);
      await page.screenshot({ path: join(evidenceDir, "decisions-light-320.png") });

      await patch("/settings", { appearance: { language: "ko", theme: "dark" } });
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.reload();
      await page.getByText("Unknown status helper").first().click();
      await page
        .getByRole("button", { name: /^설정( 열기)?$/ })
        .first()
        .click();
      const darkSection = page.getByTestId("bot-dashboard-decisions-section");
      await expect(
        darkSection.getByTestId("bot-dashboard-decision-status-deferred-row"),
      ).toHaveText("상태를 알 수 없음");
      await darkSection.scrollIntoViewIfNeeded();
      await page.screenshot({ path: join(evidenceDir, "decisions-dark-1440.png") });

      await page.setViewportSize({ width: 320, height: 700 });
      await darkSection.scrollIntoViewIfNeeded();
      const overflowDark320 = await page.evaluate(
        () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
      );
      expect(overflowDark320).toBe(0);
      await page.screenshot({ path: join(evidenceDir, "decisions-dark-320.png") });
    }
  } finally {
    await server.stop();
  }
});

test("stale decision add never reverts an item resolved on another device", async ({ page }) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: object) => {
      const response = await page.request.post(`${server.url}/api${path}`, { headers, data });
      return { ok: response.ok(), status: response.status(), body: await response.json() };
    };
    const patch = async (path: string, data: object) => {
      const response = await page.request.patch(`${server.url}/api${path}`, { headers, data });
      expect(response.ok(), await response.text()).toBe(true);
      return response.json();
    };
    expect((await post("/setup/complete", {})).ok).toBe(true);
    await patch("/settings", { appearance: { language: "ko" } });
    const created = await post("/bots", {
      displayName: "Decision race helper",
      slug: "decision-race-helper",
      role: "Tracks concurrent decisions",
    });
    expect(created.ok).toBe(true);
    const botId = (created.body as { bot: { botId: string } }).bot.botId;
    const dashboard = `/bots/${encodeURIComponent(botId)}/dashboard`;
    const evidenceLinks = [{ kind: "work_item", targetId: "wi-race", label: "Schedule" }];
    const initialItems = [
      {
        itemId: "deadline",
        title: "Close applications on the 20th",
        reason: "Review takes ten days",
        status: "resolved",
        evidenceLinks,
      },
      {
        itemId: "phone",
        title: "Answer by phone too",
        status: "open",
        evidenceLinks,
      },
    ];
    const seeded = await post(`${dashboard}/decisions`, { decisionItems: initialItems });
    expect(seeded.ok).toBe(true);
    const staleVersion = (seeded.body as { decisionsVersion: string }).decisionsVersion;
    expect(staleVersion).toBeTruthy();

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.goto(`${server.url}/bots`);
    await page.getByText("Decision race helper").first().click();
    await page
      .getByRole("button", { name: /^설정( 열기)?$/ })
      .first()
      .click();
    const section = page.getByTestId("bot-dashboard-decisions-section");
    await expect(section.getByTestId("bot-dashboard-decision-confirm-phone")).toHaveText(
      "확정하기",
    );

    const decisionsPath = `/api${dashboard}/decisions`;
    const postStatuses: number[] = [];
    const postVersions: Array<string | undefined> = [];
    page.on("response", (response) => {
      if (
        response.request().method() === "POST" &&
        new URL(response.url()).pathname === decisionsPath
      ) {
        postStatuses.push(response.status());
        const body = response.request().postDataJSON() as
          | { expectedDecisionsVersion?: string }
          | undefined;
        postVersions.push(body?.expectedDecisionsVersion);
      }
    });

    const db = new DatabaseSync(join(server.home, "agentflow.db"));
    let committed = false;
    try {
      db.exec("PRAGMA busy_timeout = 5000;");
      const row = db
        .prepare("SELECT decision_items_json FROM bot_dashboards WHERE bot_id = ?")
        .get(botId) as { decision_items_json: string } | undefined;
      if (!row) throw new Error("Missing bot_dashboards row");
      const currentItems = JSON.parse(row.decision_items_json) as Array<{
        itemId: string;
        status: string;
      }>;
      const resolvedByDeviceB = currentItems.map((item) =>
        item.itemId === "phone" ? { ...item, status: "resolved" } : item,
      );

      db.exec("BEGIN IMMEDIATE;");
      db.prepare("UPDATE bot_dashboards SET decision_items_json = ? WHERE bot_id = ?").run(
        JSON.stringify(resolvedByDeviceB),
        botId,
      );

      const firstPost = page.waitForRequest(
        (request) =>
          request.method() === "POST" && new URL(request.url()).pathname === decisionsPath,
      );
      await page.getByTestId("bot-dashboard-decision-title-input").fill("Keep phone resolved");
      await page.getByTestId("bot-dashboard-decision-submit-btn").click();
      await firstPost;

      db.exec("COMMIT;");
      committed = true;
    } finally {
      if (!committed) {
        try {
          db.exec("ROLLBACK;");
        } catch {
          void 0;
        }
      }
      db.close();
    }

    await expect.poll(() => postStatuses).toEqual([409, 200]);
    expect(postVersions[0]).toBe(staleVersion);
    expect(postVersions[1]).toBeTruthy();
    expect(postVersions[1]).not.toBe(staleVersion);

    await expect(section).toContainText("Keep phone resolved");
    await expect(section.getByTestId("bot-dashboard-decision-status-phone")).toHaveText("확정");
    await expect(section.getByTestId("bot-dashboard-decision-confirm-phone")).toHaveCount(0);

    const saved = (await (
      await page.request.get(`${server.url}/api${dashboard}`, { headers })
    ).json()) as {
      decisionItems: Array<{
        itemId: string;
        title: string;
        status: string;
        evidenceLinks: Array<{ kind: string; targetId: string; label: string }>;
      }>;
    };
    expect(saved.decisionItems.map((item) => item.title)).toEqual([
      "Close applications on the 20th",
      "Answer by phone too",
      "Keep phone resolved",
    ]);
    expect(saved.decisionItems.find((item) => item.itemId === "phone")?.status).toBe("resolved");
    expect(saved.decisionItems.find((item) => item.itemId === "deadline")).toMatchObject({
      status: "resolved",
      evidenceLinks: [expect.objectContaining({ targetId: "wi-race" })],
    });
  } finally {
    await server.stop();
  }
});
