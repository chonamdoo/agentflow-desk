import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const FOLLOW_UP = "U07 real mention and attachment persistence";
const EXPECTED_MESSAGE = `@README.md ${FOLLOW_UP}`;

let server: E2eServer;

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
      const snapshot = snapshotRes.ok ? ((await snapshotRes.json()) as { projects?: { id: string }[] }) : null;
      return {
        settingsStatus: settingsRes.status,
        snapshotStatus: snapshotRes.status,
        hasProject: Boolean(snapshot?.projects?.some((p) => p.id === expectedProjectId)),
      };
    }, project.id);
    expect(browserAuthCheck.settingsStatus).toBe(200);
    expect(browserAuthCheck.snapshotStatus).toBe(200);
    expect(browserAuthCheck.hasProject).toBe(true);

    await page.goto(`${origin}/projects/${encodeURIComponent(project.id)}/new`);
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
        scope: { kind: "write" },
        autonomy: "standard",
      },
    });
    expect(sessionRes.status(), await sessionRes.text()).toBe(201);
    const { session } = (await sessionRes.json()) as { session: { id: string } };

    await page.goto(`${origin}/sessions/${encodeURIComponent(session.id)}`);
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

    await expect
      .poll(
        async () => {
          const detailRes = await page.request.fetch(
            `${server.url}/api/sessions/${encodeURIComponent(session.id)}`,
            { headers: authHeaders },
          );
          if (!detailRes.ok()) return "";
          return await detailRes.text();
        },
        { timeout: 15_000 },
      )
      .toContain(EXPECTED_MESSAGE);

    expect(pageErrors).toEqual([]);
  });
});
