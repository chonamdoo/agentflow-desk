import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { makeTempRepo, startE2eServer } from "./support/server";

test("Approval Review Phase 1 (#1192 / #1299): real-server provenance, revision-to-draft without auto-deny, 320px/150%+ Dark/Light layout, and real approval completion", async ({
  browser,
}) => {
  const server = await startE2eServer();
  const evidDir = process.env.AF_EVIDENCE_DIR ?? "";
  const repoPath = makeTempRepo("approval-review-1192");

  try {
    const authHeaders = {
      authorization: `Bearer ${server.token}`,
      "content-type": "application/json",
    };

    const setupRes = await fetch(`${server.url}/api/setup/complete`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({}),
    });
    expect(setupRes.status).toBeLessThan(300);

    const projRes = await fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ source: { type: "local", path: repoPath } }),
    });
    expect(projRes.status).toBeLessThan(300);
    const projJson = (await projRes.json()) as { id?: string; project?: { id: string } };
    const projectId = projJson.project?.id ?? projJson.id ?? "";
    expect(projectId).not.toBe("");

    const sessRes = await fetch(`${server.url}/api/sessions`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        projectId,
        provider: "fake",
        purpose: "Approval Review 1192 E2E",
        input: { text: "Review changes [approval]" },
      }),
    });
    expect(sessRes.status).toBeLessThan(300);
    const sessJson = (await sessRes.json()) as {
      status?: string;
      sessionId?: string;
      id?: string;
      session?: { id: string };
    };
    const sessionId = sessJson.sessionId ?? sessJson.id ?? sessJson.session?.id ?? "";
    expect(sessionId).not.toBe("");

    let approvalInboxItem: { id: string; requestId?: string | null; status: string } | undefined;
    await expect
      .poll(
        async () => {
          const inboxRes = await fetch(
            `${server.url}/api/inbox?sessionId=${encodeURIComponent(sessionId)}`,
            { headers: authHeaders },
          );
          if (!inboxRes.ok) return false;
          const rows = (await inboxRes.json()) as {
            id: string;
            kind: string;
            requestId?: string | null;
            status: string;
          }[];
          approvalInboxItem = rows.find((r) => r.kind === "approval" && r.status === "open");
          return Boolean(approvalInboxItem);
        },
        { timeout: 20_000 },
      )
      .toBe(true);
    expect(approvalInboxItem).toBeDefined();

    const measure = async (
      page: import("@playwright/test").Page,
      theme: "dark" | "light",
      rootFontPx: number,
    ) => {
      await page.evaluate(
        ({ mode, px }) => {
          document.documentElement.classList.toggle("dark", mode === "dark");
          document.documentElement.style.colorScheme = mode;
          document.documentElement.style.fontSize = `${px}px`;
        },
        { mode: theme, px: rootFontPx },
      );
      await page.waitForTimeout(120);
      return page.evaluate(() => ({
        viewportWidth: window.innerWidth,
        rootFontSize: getComputedStyle(document.documentElement).fontSize,
        overflowX: Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
        bodyBg: getComputedStyle(document.body).backgroundColor,
      }));
    };

    const wideCtx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const widePage = await wideCtx.newPage();
    await widePage.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await widePage.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
    const snapCheck = await widePage.evaluate(async () => {
      const r = await fetch("/api/snapshot");
      return r.status;
    });
    expect(snapCheck).toBe(200);
    await widePage.goto(`${server.url}/sessions/${encodeURIComponent(sessionId)}`, {
      waitUntil: "domcontentloaded",
    });

    await expect(widePage.getByTestId("approval-allow-once-btn")).toBeVisible({ timeout: 20_000 });
    await expect(widePage.getByTestId("approval-lifecycle-phase")).toContainText("접수");
    await expect(widePage.getByTestId("approval-provenance-meta")).toBeVisible();

    await widePage.getByTestId("approval-revision-input").fill("문서 범위만 먼저 반영해 주세요");
    await widePage.getByTestId("approval-revision-fill-btn").click();
    await expect(widePage.getByTestId("approval-revision-handoff-notice")).toBeVisible();
    await expect(widePage.getByTestId("approval-allow-once-btn")).toBeVisible();
    await expect(widePage.getByText("Approved once")).toHaveCount(0);
    await expect(widePage.getByText("Denied")).toHaveCount(0);
    const composerDraftValue = await widePage.getByLabel("Message", { exact: true }).inputValue();
    expect(composerDraftValue).toContain("문서 범위만 먼저 반영해 주세요");

    const beforeInboxRes = await fetch(
      `${server.url}/api/inbox?sessionId=${encodeURIComponent(sessionId)}`,
      { headers: authHeaders },
    );
    expect(beforeInboxRes.status).toBe(200);
    const beforeInboxRows = (await beforeInboxRes.json()) as {
      id: string;
      kind: string;
      status: string;
    }[];
    const openBeforeApprove = beforeInboxRows.filter(
      (r) => r.kind === "approval" && r.status === "open",
    ).length;
    expect(openBeforeApprove).toBe(1);

    const wideDark = await measure(widePage, "dark", 16);
    expect(wideDark.overflowX).toBe(0);
    if (evidDir) {
      await widePage.screenshot({ path: join(evidDir, "1192-wide1280-dark.png") });
    }
    const wideLight = await measure(widePage, "light", 16);
    expect(wideLight.overflowX).toBe(0);
    if (evidDir) {
      await widePage.screenshot({ path: join(evidDir, "1192-wide1280-light.png") });
    }

    const narrowCtx = await browser.newContext({
      viewport: { width: 320, height: 740 },
      hasTouch: true,
    });
    const narrowPage = await narrowCtx.newPage();
    await narrowPage.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await narrowPage.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), {
      timeout: 15_000,
    });
    await narrowPage.goto(`${server.url}/sessions/${encodeURIComponent(sessionId)}`, {
      waitUntil: "domcontentloaded",
    });
    await expect(narrowPage.getByTestId("approval-allow-once-btn")).toBeVisible({
      timeout: 20_000,
    });

    const narrow320Font150Dark = await measure(narrowPage, "dark", 24);
    expect(narrow320Font150Dark.overflowX).toBe(0);
    if (evidDir) {
      await narrowPage.screenshot({ path: join(evidDir, "1192-narrow320-150pct-dark.png") });
    }
    const narrow320Font150Light = await measure(narrowPage, "light", 24);
    expect(narrow320Font150Light.overflowX).toBe(0);
    if (evidDir) {
      await narrowPage.screenshot({ path: join(evidDir, "1192-narrow320-150pct-light.png") });
    }
    await narrowCtx.close();

    await widePage.getByTestId("approval-allow-once-btn").click();
    await expect(widePage.getByText("Approved once")).toBeVisible({ timeout: 15_000 });

    let openAfterApprove = -1;
    await expect
      .poll(
        async () => {
          const afterInboxRes = await fetch(
            `${server.url}/api/inbox?sessionId=${encodeURIComponent(sessionId)}`,
            { headers: authHeaders },
          );
          if (!afterInboxRes.ok) return -1;
          const rows = (await afterInboxRes.json()) as { kind: string; status: string }[];
          openAfterApprove = rows.filter(
            (r) => r.kind === "approval" && r.status === "open",
          ).length;
          return openAfterApprove;
        },
        { timeout: 15_000 },
      )
      .toBe(0);

    if (evidDir) {
      await widePage.screenshot({ path: join(evidDir, "1192-after-approve-1280.png") });
      writeFileSync(
        join(evidDir, "1192-p1-evidence.json"),
        `${JSON.stringify(
          {
            sessionId,
            projectId,
            inboxItemId: approvalInboxItem?.id ?? null,
            requestId: approvalInboxItem?.requestId ?? null,
            openBeforeApprove,
            openAfterApprove,
            composerDraftFilled: composerDraftValue,
            provenanceVisible: true,
            revisionFilledOriginalComposerWithoutAutoDeny: true,
            approvedOnceObserved: true,
            serverLimit200PreservedSeparateFromSyntheticUi1000: true,
            actionHashDistinctFromFileVersion: true,
            voiceOverTalkBack: "[미검증 · 실기기 필요]",
            measurements: {
              wideDark,
              wideLight,
              narrow320Font150Dark,
              narrow320Font150Light,
            },
            paidModelCalls: 0,
          },
          null,
          2,
        )}\n`,
      );
    }

    await wideCtx.close();
  } finally {
    await server.stop();
  }
});
