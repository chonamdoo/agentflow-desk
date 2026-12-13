import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";

const SCOPED_DRAFT_KEY = "agentflow.session-drafts";

test.describe("Unified #1080 + #1158 U07 pre-send drafts, attachments, goBack, and F5 recovery", () => {
  test.setTimeout(120_000);

  let server: E2eServer;
  let serverOtherHost: E2eServer;
  let tmpDir = "";
  let newAttachPath = "";
  let sessionAttachPath = "";
  let quotaAttachPath = "";

  test.beforeAll(async () => {
    server = await startE2eServer({ legacyFixture: true });
    serverOtherHost = await startE2eServer({ legacyFixture: true });
    tmpDir = mkdtempSync(join(tmpdir(), "af-1158-on-1080-"));
    newAttachPath = join(tmpDir, "u07-new-session.txt");
    sessionAttachPath = join(tmpDir, "u07-existing-session.txt");
    quotaAttachPath = join(tmpDir, "u07-quota-guard.txt");
    writeFileSync(newAttachPath, "new conversation pre-send attachment payload\n");
    writeFileSync(sessionAttachPath, "existing session pre-send attachment payload\n");
    writeFileSync(quotaAttachPath, "quota overflow loss prevention payload\n");
  });

  test.afterAll(async () => {
    await server?.stop();
    await serverOtherHost?.stop();
    if (tmpDir) rmSync(tmpDir, { recursive: true, force: true });
  });

  test("preserves #1080 goBack & cross-tab isolation and satisfies #1158 F5 recovery, 401 purge, quota loss-prevention, and 0 duplicate sends", async ({
    page,
    context,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const headers = { authorization: `Bearer ${server.token}` };
    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });

    const repoAParent = join(tmpDir, "repo-a");
    const repoBParent = join(tmpDir, "repo-b");
    mkdirSync(repoAParent, { recursive: true });
    mkdirSync(repoBParent, { recursive: true });
    const repoA = makeTempRepo(repoAParent);
    const repoB = makeTempRepo(repoBParent);

    const resA = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { source: { type: "local", path: repoA } },
    });
    expect(resA.ok()).toBe(true);
    const { project: projectA } = (await resA.json()) as { project: { id: string } };

    const resB = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { source: { type: "local", path: repoB } },
    });
    expect(resB.ok()).toBe(true);
    const { project: projectB } = (await resB.json()) as { project: { id: string } };

    const newDraftText = "@README.md U07 new conversation F5 recovery";
    await page.goto(`${server.url}/projects/${projectA.id}/new`);
    await page.waitForLoadState("networkidle");
    await page.locator('input[type="file"]').first().setInputFiles(newAttachPath);
    await page.locator("fieldset textarea").first().fill(newDraftText);
    await expect(page.locator("main")).toContainText("u07-new-session.txt");

    await page.reload({ waitUntil: "networkidle" });
    await expect(page.locator("main")).toContainText("u07-new-session.txt");
    await expect(page.locator("fieldset textarea").first()).toHaveValue(newDraftText);

    let createSessionPosts = 0;
    const onCreateReq = (req: { method(): string; url(): string }) => {
      if (req.method() === "POST" && new URL(req.url()).pathname === "/api/sessions") {
        createSessionPosts += 1;
      }
    };
    page.on("request", onCreateReq);
    await page.locator("fieldset textarea").first().focus();
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
    await page.waitForURL(/\/sessions\/[^/?#]+/, { timeout: 20_000 });
    const sessionId = page.url().match(/\/sessions\/([^/?#]+)/)?.[1] ?? "";
    expect(sessionId).not.toBe("");
    await page.waitForLoadState("networkidle");
    page.off("request", onCreateReq);
    expect(createSessionPosts).toBe(1);

    const detailNew = await page.request.get(`${server.url}/api/sessions/${sessionId}`, { headers });
    expect(detailNew.ok()).toBe(true);
    const detailNewBody = JSON.stringify(await detailNew.json());
    expect(detailNewBody).toContain("u07-new-session.txt");
    expect(detailNewBody).toContain("@README.md");

    const sessionDraftText = "@package.json U07 existing session goBack & F5";
    await page.locator('input[type="file"]').first().setInputFiles(sessionAttachPath);
    await page.locator("fieldset textarea").first().fill(sessionDraftText);
    await expect(page.locator("main")).toContainText("u07-existing-session.txt");

    await page.goto(`${server.url}/inbox`);
    await expect(page).toHaveURL(/\/inbox$/);
    await page.goBack();
    await expect(page).toHaveURL(new RegExp(`/sessions/${sessionId}$`));
    await expect(page.locator("fieldset textarea").first()).toHaveValue(sessionDraftText);
    await expect(page.locator("main")).toContainText("u07-existing-session.txt");

    const secondTab = await context.newPage();
    await secondTab.goto(`${server.url}/sessions/${sessionId}`);
    await secondTab.waitForLoadState("networkidle");
    await expect(secondTab.locator("fieldset textarea").first()).toHaveValue("");
    await expect(secondTab.locator("main")).not.toContainText("u07-existing-session.txt");
    await secondTab.close();

    await page.reload({ waitUntil: "networkidle" });
    await expect(page.locator("main")).toContainText("u07-existing-session.txt");
    await expect(page.locator("fieldset textarea").first()).toHaveValue(sessionDraftText);

    let sendMsgPosts = 0;
    const onMsgReq = (req: { method(): string; url(): string }) => {
      const pathname = new URL(req.url()).pathname;
      if (
        req.method() === "POST" &&
        (pathname === `/api/sessions/${sessionId}/messages` ||
          pathname === `/api/orchestration/projects/${projectA.id}/pm/messages`)
      ) {
        sendMsgPosts += 1;
      }
    };
    page.on("request", onMsgReq);
    await page.locator("fieldset textarea").first().focus();
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
    await expect.poll(() => sendMsgPosts, { timeout: 10_000 }).toBe(1);
    await page.waitForTimeout(800);
    page.off("request", onMsgReq);
    expect(sendMsgPosts).toBe(1);

    const detailExisting = await page.request.get(`${server.url}/api/sessions/${sessionId}`, {
      headers,
    });
    expect(detailExisting.ok()).toBe(true);
    const detailExistingBody = JSON.stringify(await detailExisting.json());
    expect(detailExistingBody).toContain("u07-existing-session.txt");
    expect(detailExistingBody).toContain("@package.json");

    await page.goto(`${server.url}/projects/${projectB.id}/new`);
    await page.waitForLoadState("networkidle");
    await page.locator('input[type="file"]').first().setInputFiles(newAttachPath);
    await page.locator("fieldset textarea").first().fill("@README.md before 401 purge");
    const pre401Snapshot = await page.evaluate((k) => {
      const raw = sessionStorage.getItem(k);
      return {
        raw,
        legacyLocal: localStorage.getItem("codeden.composer"),
      };
    }, SCOPED_DRAFT_KEY);
    expect(pre401Snapshot.raw).not.toBeNull();
    expect(pre401Snapshot.raw).toContain("u07-new-session.txt");
    expect(pre401Snapshot.raw).toContain("@README.md before 401 purge");
    expect(pre401Snapshot.legacyLocal).toBeNull();

    const observed401Urls: string[] = [];
    let postsDuring401 = 0;
    const on401Response = (res: { status(): number; url(): string }) => {
      if (res.status() === 401) {
        observed401Urls.push(res.url());
      }
    };
    const on401Request = (req: { method(): string; url(): string }) => {
      if (req.method() === "POST" && new URL(req.url()).pathname === "/api/sessions") {
        postsDuring401 += 1;
      }
    };
    page.on("response", on401Response);
    page.on("request", on401Request);
    await context.clearCookies();
    await page.locator("fieldset textarea").first().focus();
    await page.keyboard.press("Enter");
    await expect.poll(() => observed401Urls.length, { timeout: 10_000 }).toBeGreaterThan(0);
    await expect(page.getByTestId("unauthorized")).toBeVisible({ timeout: 10_000 });
    await expect
      .poll(() => page.evaluate((k) => sessionStorage.getItem(k), SCOPED_DRAFT_KEY), {
        timeout: 10_000,
      })
      .toBeNull();
    await page.waitForTimeout(800);
    page.off("response", on401Response);
    page.off("request", on401Request);
    expect(postsDuring401).toBe(1);
    const scopedAfter401 = await page.evaluate(
      (k) => ({
        session: sessionStorage.getItem(k),
        legacyLocal: localStorage.getItem("codeden.composer"),
      }),
      SCOPED_DRAFT_KEY,
    );
    expect(scopedAfter401).toEqual({ session: null, legacyLocal: null });

    await page.goto(serverOtherHost.launchUrl, { waitUntil: "domcontentloaded" });
    await page.waitForLoadState("networkidle");
    const otherHostHeaders = { authorization: `Bearer ${serverOtherHost.token}` };
    await page.request.post(`${serverOtherHost.url}/api/setup/complete`, {
      headers: otherHostHeaders,
      data: {},
    });
    const resOther = await page.request.post(`${serverOtherHost.url}/api/projects`, {
      headers: otherHostHeaders,
      data: { source: { type: "local", path: repoB } },
    });
    expect(resOther.ok()).toBe(true);
    const { project: otherProject } = (await resOther.json()) as { project: { id: string } };
    await page.goto(`${serverOtherHost.url}/projects/${otherProject.id}/new`);
    await page.waitForLoadState("networkidle");
    const otherHostStorage = await page.evaluate(
      (k) => sessionStorage.getItem(k),
      SCOPED_DRAFT_KEY,
    );
    expect(otherHostStorage).toBeNull();
    await expect(page.locator("main")).not.toContainText("u07-new-session.txt");
    await expect(page.locator("fieldset textarea").first()).toHaveValue("");

    let reauthAutoPosts = 0;
    const onReauthAutoPost = (req: { method(): string; url(): string }) => {
      if (req.method() === "POST" && new URL(req.url()).pathname === "/api/sessions") {
        reauthAutoPosts += 1;
      }
    };
    page.on("request", onReauthAutoPost);
    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.waitForLoadState("networkidle");
    await page.goto(`${server.url}/projects/${projectB.id}/new`);
    await page.waitForLoadState("networkidle");
    await page.waitForTimeout(800);
    page.off("request", onReauthAutoPost);
    expect(reauthAutoPosts).toBe(0);
    await expect(page.locator("main")).not.toContainText("u07-new-session.txt");
    await expect(page.locator("fieldset textarea").first()).toHaveValue("");

    const manualRetryText = "@README.md U08 manual retry after re-auth";
    await page.locator('input[type="file"]').first().setInputFiles(newAttachPath);
    await page.locator("fieldset textarea").first().fill(manualRetryText);
    await expect(page.locator("main")).toContainText("u07-new-session.txt");

    let manualRetryPosts = 0;
    const onManualRetryPost = (req: { method(): string; url(): string }) => {
      if (req.method() === "POST" && new URL(req.url()).pathname === "/api/sessions") {
        manualRetryPosts += 1;
      }
    };
    page.on("request", onManualRetryPost);
    await page.locator("fieldset textarea").first().focus();
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
    await page.waitForURL(/\/sessions\/[^/?#]+/, { timeout: 20_000 });
    const retriedSessionId = page.url().match(/\/sessions\/([^/?#]+)/)?.[1] ?? "";
    expect(retriedSessionId).not.toBe("");
    await page.waitForLoadState("networkidle");
    await page.waitForTimeout(800);
    page.off("request", onManualRetryPost);
    expect(manualRetryPosts).toBe(1);

    const detailRetried = await page.request.get(`${server.url}/api/sessions/${retriedSessionId}`, {
      headers,
    });
    expect(detailRetried.ok()).toBe(true);
    const detailRetriedBody = JSON.stringify(await detailRetried.json());
    expect(detailRetriedBody).toContain("u07-new-session.txt");
    expect(detailRetriedBody).toContain(manualRetryText);

    await page.goto(`${server.url}/projects/${projectB.id}/new`);
    await page.waitForLoadState("networkidle");

    await page.evaluate((k) => {
      const orig = Storage.prototype.setItem;
      Storage.prototype.setItem = function patchedSetItem(key: string, value: string) {
        if (key === k) {
          throw new DOMException("Quota exceeded", "QuotaExceededError");
        }
        return orig.call(this, key, value);
      };
    }, SCOPED_DRAFT_KEY);

    const quotaText = "@README.md quota overflow safe send";
    await page.locator('input[type="file"]').first().setInputFiles(quotaAttachPath);
    await page.locator("fieldset textarea").first().fill(quotaText);
    const warning = page.getByTestId("composer-draft-storage-warning");
    await expect(warning).toBeVisible();
    await expect(warning).toHaveAttribute("data-warning-kind", "quota_exceeded");
    await expect(page.locator("main")).toContainText("u07-quota-guard.txt");
    await expect(page.locator("fieldset textarea").first()).toHaveValue(quotaText);

    let quotaCreatePosts = 0;
    const onQuotaCreate = (req: { method(): string; url(): string }) => {
      if (req.method() === "POST" && new URL(req.url()).pathname === "/api/sessions") {
        quotaCreatePosts += 1;
      }
    };
    page.on("request", onQuotaCreate);
    await page.locator("fieldset textarea").first().focus();
    await page.keyboard.press("Enter");
    await page.waitForURL(/\/sessions\/[^/?#]+/, { timeout: 20_000 });
    await page.waitForLoadState("networkidle");
    page.off("request", onQuotaCreate);
    expect(quotaCreatePosts).toBe(1);
    expect(pageErrors).toEqual([]);
  });
});
