import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";

const SCOPED_DRAFT_KEY = "agentflow.session-drafts";

test.describe("Unified #1080 + #1158 U07 pre-send drafts, attachments, goBack, and F5 recovery", () => {
  test.setTimeout(120_000);

  let server: E2eServer;
  let tmpDir = "";
  let newAttachPath = "";
  let sessionAttachPath = "";
  let quotaAttachPath = "";

  test.beforeAll(async () => {
    server = await startE2eServer({ legacyFixture: true });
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
      if (
        req.method() === "POST" &&
        new URL(req.url()).pathname === `/api/sessions/${sessionId}/messages`
      ) {
        sendMsgPosts += 1;
      }
    };
    page.on("request", onMsgReq);
    await page.locator("fieldset textarea").first().focus();
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
    await page.waitForTimeout(1500);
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
    const hasScopedBefore401 = await page.evaluate(
      (k) => sessionStorage.getItem(k) !== null && localStorage.getItem("codeden.composer") === null,
      SCOPED_DRAFT_KEY,
    );
    expect(hasScopedBefore401).toBe(true);

    await context.clearCookies();
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForTimeout(1000);
    const scopedAfter401 = await page.evaluate(
      (k) => ({
        session: sessionStorage.getItem(k),
        legacyLocal: localStorage.getItem("codeden.composer"),
      }),
      SCOPED_DRAFT_KEY,
    );
    expect(scopedAfter401).toEqual({ session: null, legacyLocal: null });

    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.waitForLoadState("networkidle");
    await page.goto(`${server.url}/projects/${projectB.id}/new`);
    await page.waitForLoadState("networkidle");
    await expect(page.locator("main")).not.toContainText("u07-new-session.txt");
    await expect(page.locator("fieldset textarea").first()).toHaveValue("");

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
