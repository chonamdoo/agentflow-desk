import { Snapshot } from "@codeden/contracts";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const FOLLOW_UP = "U07 real mention and attachment persistence";
const EXPECTED_MESSAGE = `@README.md ${FOLLOW_UP}`;

interface SessionDetailResponse {
  items?: Array<{
    item?: {
      kind?: string;
      input?: {
        text?: string;
      };
    };
  }>;
  queuedMessages?: unknown[];
}

let server: E2eServer;

async function expectNoShortcutButtons(page: Page) {
  const box = page.locator("fieldset.message-box").first();
  await expect(box).toBeVisible({ timeout: 15_000 });
  await expect(box.locator(".message-shortcuts")).toHaveCount(0);
  await expect(box.getByRole("button", { name: /^@\s*(멘션|Mention)$/ })).toHaveCount(0);
  await expect(box.getByRole("button", { name: /^\/\s*(스킬|Skills)$/ })).toHaveCount(0);
}

test.describe("real af-desk-server composer mention caret determinism (#1169)", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer();
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("preserves exact predetermined text after 0ms post-mention typing, F5 reload, and real server send", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const authHeaders = { authorization: `Bearer ${server.token}` };
    const setupRes = await page.request.fetch(`${server.url}/api/setup/complete`, {
      method: "POST",
      headers: authHeaders,
      data: {},
    });
    expect(setupRes.status()).toBeLessThan(300);

    const projectRes = await page.request.fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: authHeaders,
      data: { name: "Mention Caret E2E", path: server.repo, defaultBranch: "main" },
    });
    expect(projectRes.status(), await projectRes.text()).toBe(201);
    const { project } = (await projectRes.json()) as { project: { id: string } };

    const origin = new URL(server.url).origin;
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${origin}/auth/callback?token=${encodeURIComponent(server.token)}`, {
      waitUntil: "networkidle",
    });

    const browserAuthCheck = await page.evaluate(async (expectedProjectId) => {
      const [settingsRes, snapshotRes] = await Promise.all([
        fetch("/api/settings"),
        fetch("/api/snapshot"),
      ]);
      const snapshot = snapshotRes.ok ? await snapshotRes.json() : null;
      return {
        settingsStatus: settingsRes.status,
        snapshotStatus: snapshotRes.status,
        snapshot,
        hasProject: Boolean(
          snapshot &&
            Array.isArray((snapshot as { projects?: { id: string }[] }).projects) &&
            (snapshot as { projects: { id: string }[] }).projects.some(
              (p) => p.id === expectedProjectId,
            ),
        ),
      };
    }, project.id);
    expect(browserAuthCheck.settingsStatus).toBe(200);
    expect(browserAuthCheck.snapshotStatus).toBe(200);
    expect(browserAuthCheck.hasProject).toBe(true);
    const preSessionSnapshot = Snapshot.safeParse(browserAuthCheck.snapshot);
    expect(
      preSessionSnapshot.success,
      preSessionSnapshot.success ? "" : JSON.stringify(preSessionSnapshot.error.issues.slice(0, 5)),
    ).toBe(true);

    await page.goto(`${origin}/projects/${encodeURIComponent(project.id)}/new`);
    await expectNoShortcutButtons(page);
    const newTextarea = page.locator("fieldset textarea").first();
    await expect(newTextarea).toBeVisible({ timeout: 15_000 });
    await newTextarea.click();
    await page.keyboard.type("@", { delay: 10 });

    const newReadmeOption = page.locator('[role="listbox"] [role="option"]', {
      hasText: "README.md",
    });
    await expect(newReadmeOption.first()).toBeVisible({ timeout: 10_000 });
    await newReadmeOption.first().click();

    const newPostMention = await newTextarea.evaluate((el) => {
      const ta = el as HTMLTextAreaElement;
      return { value: ta.value, start: ta.selectionStart, end: ta.selectionEnd };
    });
    expect(newPostMention.value).toBe("@README.md ");
    expect(newPostMention.start).toBe("@README.md ".length);
    expect(newPostMention.end).toBe("@README.md ".length);

    await page.keyboard.type(FOLLOW_UP, { delay: 0 });
    expect(await newTextarea.inputValue()).toBe(EXPECTED_MESSAGE);

    await page.reload({ waitUntil: "networkidle" });
    await expect(newTextarea).toBeVisible({ timeout: 15_000 });
    expect(await newTextarea.inputValue()).toBe(EXPECTED_MESSAGE);

    const sessionRes = await page.request.fetch(`${server.url}/api/sessions`, {
      method: "POST",
      headers: authHeaders,
      data: {
        projectId: project.id,
        provider: "claude",
        model: "claude-sonnet-4-6",
        purpose: "caret-determinism",
        role: "agent",
        workKey: "issue:1169",
        autonomy: "supervised",
        cwd: server.repo,
      },
    });
    expect(sessionRes.status(), await sessionRes.text()).toBe(201);
    const { session } = (await sessionRes.json()) as { session: { id: string } };

    const postSessionSnapshotRes = await page.request.fetch(`${server.url}/api/snapshot`, {
      headers: authHeaders,
    });
    expect(postSessionSnapshotRes.status()).toBe(200);
    const postSessionSnapshot = Snapshot.safeParse(await postSessionSnapshotRes.json());
    expect(
      postSessionSnapshot.success,
      postSessionSnapshot.success
        ? ""
        : JSON.stringify(postSessionSnapshot.error.issues.slice(0, 5)),
    ).toBe(true);

    await page.goto(`${origin}/sessions/${encodeURIComponent(session.id)}`);
    await expectNoShortcutButtons(page);
    const sessionTextarea = page.locator("fieldset textarea").first();
    await expect(sessionTextarea).toBeVisible({ timeout: 15_000 });
    await sessionTextarea.click();
    await page.keyboard.type("@", { delay: 10 });

    const sessionReadmeOption = page.locator('[role="listbox"] [role="option"]', {
      hasText: "README.md",
    });
    await expect(sessionReadmeOption.first()).toBeVisible({ timeout: 10_000 });
    await sessionReadmeOption.first().click();

    const sessionPostMention = await sessionTextarea.evaluate((el) => {
      const ta = el as HTMLTextAreaElement;
      return { value: ta.value, start: ta.selectionStart, end: ta.selectionEnd };
    });
    expect(sessionPostMention.value).toBe("@README.md ");
    expect(sessionPostMention.start).toBe("@README.md ".length);
    expect(sessionPostMention.end).toBe("@README.md ".length);

    await page.keyboard.type(FOLLOW_UP, { delay: 0 });
    expect(await sessionTextarea.inputValue()).toBe(EXPECTED_MESSAGE);

    const sendRespPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        res.url().endsWith(`/api/sessions/${encodeURIComponent(session.id)}/messages`),
      { timeout: 15_000 },
    );
    await page.keyboard.press("Enter");
    const sendResp = await sendRespPromise;
    expect(sendResp.status()).toBe(200);

    let persistedUserTexts: string[] = [];
    await expect
      .poll(
        async () => {
          const detailRes = await page.request.fetch(
            `${server.url}/api/sessions/${encodeURIComponent(session.id)}`,
            { headers: authHeaders },
          );
          if (!detailRes.ok()) return 0;
          const detail = (await detailRes.json()) as SessionDetailResponse;
          persistedUserTexts = (detail.items ?? [])
            .filter((entry) => entry.item?.kind === "user_message")
            .map((entry) => entry.item?.input?.text ?? "");
          return persistedUserTexts.length;
        },
        { timeout: 15_000 },
      )
      .toBe(1);

    expect(persistedUserTexts).toEqual([EXPECTED_MESSAGE]);
    expect(pageErrors).toEqual([]);
  });

  test("omits shortcut buttons and preserves @ and / typing across themes (#2241)", async ({
    page,
  }, info) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const authHeaders = { authorization: `Bearer ${server.token}` };
    const setupRes = await page.request.fetch(`${server.url}/api/setup/complete`, {
      method: "POST",
      headers: authHeaders,
      data: {},
    });
    expect(setupRes.status()).toBeLessThan(300);

    const snapshotRes = await page.request.fetch(`${server.url}/api/snapshot`, {
      headers: authHeaders,
    });
    expect(snapshotRes.status()).toBe(200);
    const snapshot = (await snapshotRes.json()) as {
      projects?: Array<{ id: string; path: string }>;
    };
    const normalizePath = (p: string) => p.replaceAll("\\", "/").toLowerCase();
    let projectId = snapshot.projects?.find(
      (entry) => normalizePath(entry.path) === normalizePath(server.repo),
    )?.id;
    if (!projectId) {
      const projectRes = await page.request.fetch(`${server.url}/api/projects`, {
        method: "POST",
        headers: authHeaders,
        data: { name: "Toolbar Simplification 2241", path: server.repo, defaultBranch: "main" },
      });
      expect(projectRes.status(), await projectRes.text()).toBe(201);
      const created = (await projectRes.json()) as { project: { id: string } };
      projectId = created.project.id;
    }

    const sessionRes = await page.request.fetch(`${server.url}/api/sessions`, {
      method: "POST",
      headers: authHeaders,
      data: {
        projectId,
        provider: "claude",
        model: "claude-sonnet-4-6",
        purpose: "toolbar-2241",
        role: "agent",
        workKey: "issue:2241",
        autonomy: "supervised",
        cwd: server.repo,
      },
    });
    expect(sessionRes.status(), await sessionRes.text()).toBe(201);
    const { session } = (await sessionRes.json()) as { session: { id: string } };

    const origin = new URL(server.url).origin;
    await page.goto(`${origin}/auth/callback?token=${encodeURIComponent(server.token)}`, {
      waitUntil: "networkidle",
    });

    for (const theme of ["dark", "light"] as const) {
      const settingsRes = await page.request.fetch(`${server.url}/api/settings`, {
        method: "PATCH",
        headers: authHeaders,
        data: { appearance: { theme, language: "ko" } },
      });
      expect(settingsRes.status(), await settingsRes.text()).toBeLessThan(300);
      await page.evaluate((preference) => {
        localStorage.setItem(
          "codeden.theme",
          JSON.stringify({ state: { preference }, version: 0 }),
        );
      }, theme);

      await page.setViewportSize({ width: 1280, height: 800 });
      await page.goto(`${origin}/home`, { waitUntil: "networkidle" });
      await expect
        .poll(() => page.locator("html").evaluate((el) => el.classList.contains("dark")))
        .toBe(theme === "dark");
      await expectNoShortcutButtons(page);

      await page.setViewportSize({ width: 390, height: 844 });
      await expectNoShortcutButtons(page);

      await page.setViewportSize({ width: 1280, height: 800 });
      await page.goto(`${origin}/sessions/${encodeURIComponent(session.id)}`, {
        waitUntil: "networkidle",
      });
      await expect
        .poll(() => page.locator("html").evaluate((el) => el.classList.contains("dark")))
        .toBe(theme === "dark");
      await expectNoShortcutButtons(page);

      const box = page.locator("fieldset.message-box").first();
      const tools = box.locator(".message-tools");
      await expect(box.locator("button.message-attach")).toBeVisible();
      await expect(box.locator('[data-composer-picker="model"]')).toBeVisible();
      await expect(box.locator(".message-voice button")).toBeVisible();
      await expect(box.locator("button[data-composer-submit]")).toBeVisible();

      for (const viewport of [
        { width: 390, height: 844 },
        { width: 360, height: 740 },
      ]) {
        await page.setViewportSize(viewport);
        await expectNoShortcutButtons(page);
        const overflow = await page.evaluate(
          () => document.documentElement.scrollWidth - window.innerWidth,
        );
        expect(overflow, `${theme} ${viewport.width}px overflow`).toBeLessThanOrEqual(0);
        await box.screenshot({
          path: info.outputPath(`composer-toolbar-${theme}-${viewport.width}.png`),
          animations: "disabled",
        });

        await expect(tools.locator("button.message-more")).toHaveCount(0);
        const inputTools = tools.getByRole("button", { name: /^(입력 도구|Input tools)$/ });
        await expect(inputTools).toBeVisible();
        await inputTools.click();
        await expect(
          page.getByRole("menuitem", { name: /^(파일 첨부|Attach files)$/ }),
        ).toBeVisible();
        await page
          .getByRole("menuitemcheckbox", { name: /^(더보기|More)$/, checked: false })
          .click();
        await expect(tools).toHaveAttribute("data-expanded", "true");
        await expectNoShortcutButtons(page);
        if (viewport.width === 390) {
          await box.screenshot({
            path: info.outputPath(`composer-toolbar-${theme}-390-expanded.png`),
            animations: "disabled",
          });
        }
        await inputTools.click();
        await page
          .getByRole("menuitemcheckbox", { name: /^(더보기|More)$/, checked: true })
          .click();
        await expect(tools).toHaveAttribute("data-expanded", "false");
      }

      await page.setViewportSize({ width: 390, height: 844 });
      const field = box.locator("textarea").first();
      await field.click();
      await page.keyboard.type("@", { delay: 10 });
      const mentionList = page.getByRole("listbox");
      await expect(mentionList.getByRole("option", { name: /README\.md/ }).first()).toBeVisible({
        timeout: 10_000,
      });
      await field.press("Escape");
      await expect(mentionList).toBeHidden();
      await page.keyboard.type("R", { delay: 10 });
      const reopenedMention = mentionList.getByRole("option", { name: /README\.md/ }).first();
      await expect(reopenedMention).toBeVisible({ timeout: 10_000 });
      await reopenedMention.click();
      const afterMention = await field.evaluate((el) => {
        const ta = el as HTMLTextAreaElement;
        return { value: ta.value, start: ta.selectionStart, end: ta.selectionEnd };
      });
      expect(afterMention).toEqual({
        value: "@README.md ",
        start: "@README.md ".length,
        end: "@README.md ".length,
      });
      await field.fill("");

      await field.click();
      await page.keyboard.type("/", { delay: 10 });
      const slashList = page.getByRole("listbox");
      await expect(slashList.getByRole("option").first()).toBeVisible({ timeout: 10_000 });
      await field.press("Escape");
      await expect(slashList).toBeHidden();
      await page.keyboard.type("b", { delay: 10 });
      await expect(slashList.getByRole("option", { name: /\/btw/ }).first()).toBeVisible({
        timeout: 10_000,
      });
      await field.press("Escape");
      await expect(slashList).toBeHidden();
      await field.fill("");
    }

    expect(pageErrors).toEqual([]);
  });
});
