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
    const textarea = page.locator("fieldset textarea").first();
    const mention = async (file: string, suffix: string) => {
      await textarea.click();
      await page.keyboard.type("@");
      await page.getByRole("listbox").getByRole("option").filter({ hasText: file }).first().click();
      await expect(textarea).toHaveValue(`@${file} `);
      await page.keyboard.type(suffix, { delay: 0 });
      await expect(textarea).toHaveValue(`@${file} ${suffix}`);
    };
    const persistedInputs = async (sessionId: string) => {
      const detail = await page.request.get(`${server.url}/api/sessions/${sessionId}`, { headers });
      expect(detail.ok()).toBe(true);
      const body: {
        items: Array<{
          item: {
            kind: string;
            input?: { text: string; attachments?: Array<{ name?: string }> };
          };
        }>;
      } = await detail.json();
      return body.items
        .filter(({ item }) => item.kind === "user_message")
        .map(({ item }) => ({
          text: item.input?.text,
          attachments: item.input?.attachments?.map((attachment) => attachment.name),
        }));
    };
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

    await page.goto(`${server.url}/`, { waitUntil: "networkidle" });
    await expect(textarea).toBeEnabled();
    await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);
    await textarea.fill("/pm");
    const target = page.getByTestId("home-project-target-select");
    await expect(target).toBeVisible();
    await target.selectOption(projectA.id);
    await expect(textarea).toHaveValue("");
    await textarea.fill("Only for the first project's PM");
    await page.reload({ waitUntil: "networkidle" });
    await expect(page.getByTestId("home-project-target-picker")).toBeVisible();
    await expect(target).toHaveValue(projectA.id);
    await expect(textarea).toHaveValue("Only for the first project's PM");
    await textarea.fill("");
    await page.getByTestId("home-project-target-clear").click();
    await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);

    const newSuffix = "U07 new conversation F5 recovery";
    const newDraftText = `@README.md ${newSuffix}`;
    await page.goto(`${server.url}/projects/${projectA.id}/new`);
    await page.waitForLoadState("networkidle");
    await page.locator('input[type="file"]').first().setInputFiles(newAttachPath);
    await mention("README.md", newSuffix);
    await expect(page.locator("main")).toContainText("u07-new-session.txt");

    let createSessionPosts = 0;
    const onCreateReq = (req: { method(): string; url(): string }) => {
      if (req.method() === "POST" && new URL(req.url()).pathname === "/api/sessions") {
        createSessionPosts += 1;
      }
    };
    page.on("request", onCreateReq);
    await page.reload({ waitUntil: "networkidle" });
    await expect(page.locator("main")).toContainText("u07-new-session.txt");
    await expect(textarea).toHaveValue(newDraftText);
    expect(createSessionPosts).toBe(0);
    await page.locator("fieldset textarea").first().focus();
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
    await page.waitForURL(/\/sessions\/[^/?#]+/, { timeout: 20_000 });
    const sessionId = page.url().match(/\/sessions\/([^/?#]+)/)?.[1] ?? "";
    expect(sessionId).not.toBe("");
    await page.waitForLoadState("networkidle");
    page.off("request", onCreateReq);
    expect(createSessionPosts).toBe(1);

    const firstInput = { text: newDraftText, attachments: ["u07-new-session.txt"] };
    await expect.poll(() => persistedInputs(sessionId)).toEqual([firstInput]);

    const sessionSuffix = "U07 existing session goBack & F5";
    const sessionDraftText = `@package.json ${sessionSuffix}`;
    await page.locator('input[type="file"]').first().setInputFiles(sessionAttachPath);
    await mention("package.json", sessionSuffix);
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
    await page.reload({ waitUntil: "networkidle" });
    await expect(page.locator("main")).toContainText("u07-existing-session.txt");
    await expect(textarea).toHaveValue(sessionDraftText);
    expect(sendMsgPosts).toBe(0);
    expect(await persistedInputs(sessionId)).toEqual([firstInput]);
    try {
      await context.setOffline(true);
      await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(false);
      await textarea.press("Enter");
      expect(sendMsgPosts).toBe(0);
      await expect(textarea).toHaveValue(sessionDraftText);
      await expect(page.locator("main")).toContainText("u07-existing-session.txt");
    } finally {
      await context.setOffline(false);
    }
    await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(true);
    await expect(textarea).toBeEnabled();
    await expect(textarea).toHaveValue(sessionDraftText);
    expect(sendMsgPosts).toBe(0);
    await page.locator("fieldset textarea").first().focus();
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
    await expect.poll(() => sendMsgPosts, { timeout: 10_000 }).toBe(1);
    await expect
      .poll(() => persistedInputs(sessionId), { timeout: 15_000 })
      .toEqual([firstInput, { text: sessionDraftText, attachments: ["u07-existing-session.txt"] }]);
    page.off("request", onMsgReq);
    expect(sendMsgPosts).toBe(1);

    await page.goto(`${server.url}/projects/${projectB.id}/new`);
    await page.waitForLoadState("networkidle");
    await page.locator('input[type="file"]').first().setInputFiles(newAttachPath);
    await page.locator("fieldset textarea").first().fill("@README.md before 401 purge");
    await expect(page.locator("main")).toContainText("u07-new-session.txt");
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

    const [peer] = await Promise.all([
      context.waitForEvent("page"),
      page.evaluate(() => {
        window.open(location.href, "_blank");
      }),
    ]);
    await peer.waitForLoadState("networkidle");
    const peerDraft = peer.locator("fieldset textarea").first();
    await expect(peerDraft).toHaveValue("");
    await expect(peer.locator("main")).not.toContainText("u07-new-session.txt");
    await peerDraft.fill("Independent second tab");
    await peer.reload({ waitUntil: "networkidle" });
    await expect(peerDraft).toHaveValue("Independent second tab");
    await expect(textarea).toHaveValue("@README.md before 401 purge");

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
    await page.waitForLoadState("networkidle");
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
    await expect(peer.getByTestId("unauthorized")).toBeVisible();
    expect(await peer.evaluate((k) => sessionStorage.getItem(k), SCOPED_DRAFT_KEY)).toBeNull();
    await peer.close();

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
    await expect(textarea).toBeEnabled();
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
    page.off("request", onManualRetryPost);
    expect(manualRetryPosts).toBe(1);

    await expect
      .poll(() => persistedInputs(retriedSessionId))
      .toEqual([{ text: manualRetryText, attachments: ["u07-new-session.txt"] }]);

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
    const quotaSessionId = page.url().match(/\/sessions\/([^/?#]+)/)?.[1] ?? "";
    expect(quotaSessionId).not.toBe("");
    await expect
      .poll(() => persistedInputs(quotaSessionId))
      .toEqual([{ text: quotaText, attachments: ["u07-quota-guard.txt"] }]);
    expect(pageErrors).toEqual([]);
  });
});
